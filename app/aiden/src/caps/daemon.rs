//! The daemon's [`Backend`] and the broker the plugin runtime leases from
//! ([`aiden_extensions::host::Broker`]): a browser connection's UI VMs, run
//! on the plugin workers, reach this machine's panes (as the runtime lists
//! them), its host settings and their own connection's clipboard, through the
//! same providers and the same authorization as a native window's
//! instances. `procs` is the same provider the built-in Procs view's
//! browser VM gets ([`crate::view::procs::cap::daemon_grants`]). `settings`
//! are the browser's own: `get` reads what that window last said of them
//! ([`ViewerSettings`], `Request::ViewerSettings`), a change goes to that
//! connection ([`aiden_extensions::effect::Effect::Setting`]) where its
//! settings model applies it, and reads after it see the change at once.
//!
//! `board` reaches only the board blocks the connection's own window
//! structure holds ([`BoardTargets`], kept by the daemon from what its
//! windows publish): a pane id the plugin names resolves to that block's
//! file, never a path the plugin supplies, and nothing outside its window.
//! It reads and writes that file through checked directory handles (never
//! following a symbolic link), using the exact same `board` capability
//! contract as desktop and iOS windows (`blocks`, `read`, `snapshot`, and
//! `board.write` + gesture-checked edits).

use std::{
	cell::RefCell,
	collections::HashMap,
	path::{Path, PathBuf},
	rc::Rc,
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
	},
};

/// Each window connection's own settings a plugin UI reads, as it last said
/// them.
pub type ViewerSettings = Arc<RwLock<HashMap<u64, Json>>>;

use parking_lot::{Mutex, RwLock};
use serde_json::{Value as Json, json};
use aiden_board::{Board as TaskBoard, History};
use aiden_extensions::{
	host::{Broker, BrokerCx, BrokerGrant, PaneInfo, Poke},
	replica::cap::{Access, Caps, Reply, Signal},
};

use super::{Backend, Job, QUEUE_MAX, Query, window::Flight};
use crate::plugins::ops::{app_id, lua_id};

/// One lease's backend on a plugin worker.
struct Daemon {
	panes:  Arc<RwLock<Vec<PaneInfo>>>,
	copy:   Rc<dyn Fn(String)>,
	set:    Rc<dyn Fn(String, Json)>,
	/// The connection's own settings, as it said them.
	viewer: ViewerSettings,
	/// The connection.
	conn:   u64,
	poke:   Poke,
	flight: RefCell<Vec<Flight>>,
	signal: Signal,
}

impl Daemon {
	fn dir(&self, pane: Option<u64>) -> Option<std::path::PathBuf> {
		let pane = pane?;
		let panes = self.panes.read();
		panes
			.iter()
			.find(|p| p.pane == pane)
			.and_then(|p| p.cwd.clone())
			.map(std::path::PathBuf::from)
	}

	/// Settles the directory work that finished and lets the VM read it.
	fn pump(&self) {
		let landed = super::window::land(&self.flight);
		if landed.is_empty() {
			return;
		}
		for (reply, result) in landed {
			reply.settle(result);
		}
		self.signal.publish(None);
	}
}

impl Backend for Daemon {
	fn submit(&self, job: Job) {
		let Job { query, pane, reply, .. } = job;
		let result = match &query {
			q if q.in_pane_dir() => {
				if self.flight.borrow().len() >= QUEUE_MAX {
					Err(String::from("too many capability requests in flight"))
				} else if let Some(dir) = self.dir(pane) {
					let (tx, rx) = flume::bounded(1);
					let poke = self.poke.clone();
					let spawned = aiden_thread::Builder::new("plugin-cap", aiden_thread::Qos::User)
						.spawn(move || {
							let _ = tx.send(super::io::run(&query, &dir));
							poke();
						});
					match spawned {
						Ok(_) => {
							self.flight.borrow_mut().push((rx, reply));
							return;
						},
						Err(error) => Err(error.to_string()),
					}
				} else {
					Err(String::from("the pane has no directory on this host"))
				}
			},
			Query::SessionPanes => {
				let rows: Vec<Json> = self
					.panes
					.read()
					.iter()
					.map(|p| {
						json!({
							"pane": p.pane, "title": p.title, "cwd": p.cwd,
							"program": p.program, "busy": p.busy,
						})
					})
					.collect();
				Ok(json!({ "panes": rows }))
			},
			Query::SettingsGet => self
				.viewer
				.read()
				.get(&self.conn)
				.cloned()
				.ok_or_else(|| String::from("this window has not said its settings yet")),
			// The browser's own settings: its window applies the change, and
			// reads here see it at once (the window's next word corrects a
			// value it refused).
			Query::SettingsSet { key, value } => {
				(self.set)(key.clone(), value.clone());
				if let Some(Json::Object(said)) = self.viewer.write().get_mut(&self.conn) {
					said.insert(key.clone(), value.clone());
				}
				Ok(json!(true))
			},
			Query::Copy(text) => {
				(self.copy)(text.clone());
				Ok(json!(true))
			},
			_ => Err("not a daemon request".into()),
		};
		reply.settle(result);
	}

	fn signal(&self) -> &Signal {
		&self.signal
	}
}

/// Each window connection's board blocks: pane id → the block's file, as
/// that connection's window structure holds them.
pub type BoardTargets = Arc<RwLock<HashMap<u64, HashMap<u64, PathBuf>>>>;

/// Largest board file a browser lease reads.
const BOARD_MAX: usize = 4 << 20;

/// One disk-backed board cached across capability calls so generations, card
/// ids, and undo history hold while the file is unchanged on disk.
struct CachedBoard {
	board:    TaskBoard,
	history:  History,
	disk:     Option<String>,
	missing:  bool,
	epoch:    u64,
	revision: u64,
}

impl Default for CachedBoard {
	fn default() -> Self {
		Self {
			board:    TaskBoard::template(),
			history:  History::new(),
			disk:     None,
			missing:  false,
			epoch:    crate::view::board::api::epoch(),
			revision: 0,
		}
	}
}

impl CachedBoard {
	/// Refreshes from disk when the file changed (or is newly missing); links
	/// and non-regular files are refused without following.
	fn sync(&mut self, path: &Path) -> Result<(), String> {
		match std::fs::symlink_metadata(path) {
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
				if self.disk.is_some() || !self.missing {
					self.board = TaskBoard::template();
					self.history.clear();
					self.disk = None;
					self.missing = true;
					self.epoch = crate::view::board::api::epoch();
					self.revision += 1;
				}
				Ok(())
			},
			_ => {
				let text = super::io::read_selected(path, BOARD_MAX)?;
				if self.disk.as_deref() != Some(text.as_str()) || self.missing {
					let mut next = TaskBoard::parse(text.trim_start_matches('\u{feff}'));
					next.keep_ids(&self.board);
					self.board = next;
					self.history.clear();
					self.disk = Some(text);
					self.missing = false;
					self.epoch = crate::view::board::api::epoch();
					self.revision += 1;
				}
				Ok(())
			},
		}
	}
}

/// The `board` provider of a daemon/browser lease: reads and writes the
/// connection's own board blocks through checked directory handles.
struct Board {
	targets:  BoardTargets,
	cache:    Mutex<HashMap<PathBuf, CachedBoard>>,
	revision: AtomicU64,
	signal:   Signal,
	poke:     Poke,
}

impl Board {
	fn new(targets: BoardTargets, poke: Poke) -> Self {
		Self {
			targets,
			cache: Mutex::default(),
			revision: AtomicU64::new(0),
			signal: Signal::default(),
			poke,
		}
	}

	/// Board block `args.pane` (a Lua id, [`app_id`]) of the lease's
	/// connection, by its file.
	fn target(&self, cx: &Access, args: &Json) -> Result<PathBuf, String> {
		let pane = args
			.get("pane")
			.and_then(Json::as_i64)
			.map(app_id)
			.ok_or("name a board block's pane")?;
		self
			.targets
			.read()
			.get(&cx.host)
			.and_then(|blocks| blocks.get(&pane))
			.cloned()
			.ok_or_else(|| String::from("no such board block in this window"))
	}

	fn read(&self, cx: &Access, args: &Json) -> Result<Json, String> {
		let path = self.target(cx, args)?;
		let mut cache = self.cache.lock();
		let cached = cache.entry(path.clone()).or_default();
		cached.sync(&path)?;
		let rows: Vec<crate::view::board::api::ReadRow> = cached
			.board
			.lanes
			.iter()
			.flat_map(|lane| {
				lane
					.cards
					.iter()
					.map(move |card| crate::view::board::api::ReadRow {
						id:       card.id.0,
						lane:     lane.id.0,
						title:    lane.title.clone(),
						text:     card.text.clone(),
						done:     card.done(),
						selected: false,
					})
			})
			.collect();
		Ok(crate::view::board::api::read_rows_json(
			&rows,
			cached.revision,
			cached.epoch,
			&crate::view::read::Caps::clamp(args),
		))
	}

	fn snapshot(&self, cx: &Access, args: &Json) -> Result<Json, String> {
		let path = self.target(cx, args)?;
		let mut cache = self.cache.lock();
		let cached = cache.entry(path.clone()).or_default();
		cached.sync(&path)?;
		Ok(crate::view::board::api::snapshot_json(
			&cached.board,
			cached.epoch,
			cached.missing,
			cached.history.can_undo(),
			cached.history.can_redo(),
		))
	}

	fn write_op(&self, cx: &Access, op: &str, args: &Json) -> Result<Json, String> {
		cx.write("board")?;
		if !crate::view::board::api::EDITS.contains(&op) {
			return Err(format!("unknown call: {op}"));
		}
		let path = self.target(cx, args)?;
		let folder = path.parent().ok_or("board path has no folder")?;
		let name = path
			.file_name()
			.and_then(|n| n.to_str())
			.ok_or("board path must be UTF-8")?
			.to_owned();
		let changed = {
			let mut cache = self.cache.lock();
			let cached = cache.entry(path.clone()).or_default();
			cached.sync(&path)?;
			let generation = args
				.get("generation")
				.and_then(Json::as_u64)
				.ok_or("name the generation read gave")?;
			if generation != cached.epoch {
				return Err(String::from("stale card id; read the board again"));
			}
			let before_board = cached.board.clone();
			let before_history = cached.history.clone();
			let out = match op {
				"undo" => {
					if let Some(prev) = cached.history.undo(cached.board.clone()) {
						cached.board = prev;
						json!(true)
					} else {
						json!(false)
					}
				},
				"redo" => {
					if let Some(next) = cached.history.redo(cached.board.clone()) {
						cached.board = next;
						json!(true)
					} else {
						json!(false)
					}
				},
				_ => crate::view::board::api::apply_ids(&mut cached.board, cached.epoch, op, args)?,
			};
			if cached.board != before_board {
				let mut text = cached.board.to_markdown();
				if cached
					.disk
					.as_deref()
					.is_some_and(|s| s.starts_with('\u{feff}'))
				{
					text = format!("\u{feff}{text}");
				}
				if let Err(error) =
					super::io::run(&Query::FilesWrite { path: name, text: text.clone() }, folder)
				{
					cached.board = before_board;
					cached.history = before_history;
					return Err(error);
				}
				if !matches!(op, "undo" | "redo") {
					cached.history.record(before_board);
				}
				cached.disk = Some(text);
				cached.missing = false;
				cached.revision += 1;
				(out, true)
			} else {
				(out, false)
			}
		};
		if changed.1 {
			self.revision.fetch_add(1, Ordering::Relaxed);
			self.signal.publish(None);
			(self.poke)();
		}
		Ok(changed.0)
	}
}

impl aiden_extensions::replica::cap::Capability for Board {
	/// `blocks`, `read {pane, from?, rows?, chars?}`, `snapshot {pane}` of a
	/// board block in the lease's own window.
	fn request(&self, cx: &Access, op: &str, args: &Json) -> Result<Json, String> {
		match op {
			"blocks" => {
				let targets = self.targets.read();
				let cache = self.cache.lock();
				let mut list: Vec<(u64, u64)> = targets
					.get(&cx.host)
					.into_iter()
					.flat_map(|blocks| blocks.iter())
					.map(|(pane, path)| (*pane, cache.get(path).map_or(0, |c| c.revision)))
					.collect();
				list.sort_unstable_by_key(|(pane, _)| *pane);
				Ok(Json::Array(
					list
						.into_iter()
						.map(|(pane, revision)| json!({ "pane": lua_id(pane), "revision": revision }))
						.collect(),
				))
			},
			"read" => self.read(cx, args),
			"snapshot" => self.snapshot(cx, args),
			_ => Err(format!("unknown request: {op}")),
		}
	}

	/// `read` or a `board.write` + gesture-checked edit of block `args.pane`.
	fn call(&self, cx: &Access, op: &str, args: &Json, reply: Reply) {
		let result = if op == "read" {
			self.read(cx, args)
		} else {
			self.write_op(cx, op, args)
		};
		reply.settle(result);
	}

	fn revision(&self) -> u64 {
		self.revision.load(Ordering::Relaxed)
	}

	fn signal(&self) -> &Signal {
		&self.signal
	}
}

/// A daemon `board` provider over `targets`, waking `poke` on edits.
pub(crate) fn board_cap(
	targets: BoardTargets,
	poke: Poke,
) -> Rc<dyn aiden_extensions::replica::cap::Capability> {
	Rc::new(Board::new(targets, poke))
}

/// The broker the daemon hands its plugin runtime: `targets` are its
/// connections' board blocks.
pub fn broker(targets: BoardTargets, viewers: ViewerSettings) -> Broker {
	Arc::new(move |access: &Rc<Access>, cx: BrokerCx| {
		let BrokerCx { poke, panes, copy, set } = cx;
		let backend = Rc::new(Daemon {
			panes,
			copy,
			set,
			viewer: Arc::clone(&viewers),
			conn: access.host,
			poke: poke.clone(),
			flight: RefCell::default(),
			signal: Signal::default(),
		});
		let caps = Caps::default();
		let shared: Rc<dyn Backend> = backend.clone();
		super::grant(&caps, &shared);
		caps.grant("board", board_cap(Arc::clone(&targets), poke.clone()));
		let procs = access
			.allows("procs")
			.then(|| crate::view::procs::cap::daemon_grants(poke));
		if let Some(grant) = &procs
			&& let Ok(provider) = grant.caps.get("procs")
		{
			caps.grant("procs", provider);
		}
		let procs_pump = procs.map(|g| g.pump);
		BrokerGrant {
			caps,
			pump: Some(Rc::new(move || {
				backend.pump();
				if let Some(pump) = &procs_pump {
					pump();
				}
			})),
		}
	})
}

#[cfg(test)]
mod tests {
	use aiden_extensions::replica::cap::Inbox;

	use super::*;

	#[test]
	fn a_browser_lease_copies_to_its_own_connection_and_reads_only_listed_panes() {
		let copied = Rc::new(RefCell::new(Vec::<String>::new()));
		let sink = copied.clone();
		let panes = Arc::new(RwLock::new(vec![PaneInfo {
			pane:    4,
			cwd:     Some("/nowhere/at/all".into()),
			program: "zsh".into(),
			title:   "zsh".into(),
			busy:    false,
		}]));
		let access = Access::new(
			"p",
			"main",
			9,
			Some(4),
			["session", "clipboard", "files"].map(String::from).to_vec(),
		);
		let grant = broker(BoardTargets::default(), ViewerSettings::default())(&access, BrokerCx {
			poke: Arc::new(|| {}),
			panes,
			copy: Rc::new(move |text| sink.borrow_mut().push(text)),
			set: Rc::new(|_, _| {}),
		});
		let caps = grant.caps.lease(access.clone());
		let inbox = Inbox::default();
		let call = |name: &str, op: &str, args: Json, ticket: u64| {
			caps
				.get(name)
				.unwrap()
				.call(&access, op, &args, Reply::new(ticket, &inbox));
		};
		call("session", "panes", Json::Null, 1);
		access.during_gesture(|| call("clipboard", "copy", json!({ "text": "hi" }), 2));
		call("clipboard", "copy", json!({ "text": "sneaky" }), 3);
		assert_eq!(
			*copied.borrow(),
			["hi"],
			"only under a gesture, only through its connection's sink"
		);
		assert!(caps.get("git").is_err() && caps.get("procs").is_err(), "unapproved names stay out");
		let answers = inbox.borrow();
		assert_eq!(answers[0].1.as_ref().unwrap()["panes"][0]["pane"], 4);
		assert!(answers.iter().any(|(t, r)| *t == 3 && r.is_err()));
	}

	#[test]
	fn a_browser_reads_back_its_own_settings_after_a_change() {
		let viewers = ViewerSettings::default();
		viewers.write().insert(9, json!({ "font_size": 13 }));
		viewers.write().insert(10, json!({ "font_size": 20 }));
		let sent = Rc::new(RefCell::new(Vec::new()));
		let sink = sent.clone();
		let access = Access::new(
			"p",
			"main",
			9,
			None,
			["settings", "settings.write"].map(String::from).to_vec(),
		);
		let grant = broker(BoardTargets::default(), viewers)(&access, BrokerCx {
			poke:  Arc::new(|| {}),
			panes: Arc::default(),
			copy:  Rc::new(|_| {}),
			set:   Rc::new(move |key, value| sink.borrow_mut().push((key, value))),
		});
		let caps = grant.caps.lease(access.clone());
		let inbox = Inbox::default();
		let call = |op: &str, args: Json| {
			caps
				.get("settings")
				.unwrap()
				.call(&access, op, &args, Reply::new(1, &inbox));
			inbox.borrow_mut().pop().unwrap().1
		};
		assert_eq!(call("get", Json::Null).unwrap()["font_size"], 13, "its own window's value");
		access
			.during_gesture(|| call("set", json!({ "key": "font_size", "value": 15 })))
			.unwrap();
		assert_eq!(*sent.borrow(), [(String::from("font_size"), json!(15))], "sent to its window");
		assert_eq!(call("get", Json::Null).unwrap()["font_size"], 15, "read after write");
	}

	#[cfg(unix)]
	#[test]
	fn a_browser_board_lease_reads_and_writes_only_its_windows_bound_board_under_a_gesture() {
		let tmp = tempfile::tempdir().unwrap();
		let file = tmp.path().join("todo.md");
		std::fs::write(&file, "## A\n- [ ] One\n").unwrap();
		let other = tmp.path().join("other.md");
		std::fs::write(&other, "## B\n- [ ] Two\n").unwrap();
		let targets = BoardTargets::default();
		targets.write().insert(9, [(5, file.clone())].into());
		targets.write().insert(10, [(6, other.clone())].into());
		std::os::unix::fs::symlink(&other, tmp.path().join("alias.md")).unwrap();
		targets
			.write()
			.insert(11, [(7, tmp.path().join("alias.md"))].into());
		let access =
			Access::new("p", "main", 9, Some(4), ["board", "board.write"].map(String::from).to_vec());
		let grant = broker(Arc::clone(&targets), ViewerSettings::default())(&access, BrokerCx {
			poke:  Arc::new(|| {}),
			panes: Arc::default(),
			copy:  Rc::new(|_| {}),
			set:   Rc::new(|_, _| {}),
		});
		let caps = grant.caps.lease(access.clone());
		let inbox = Inbox::default();
		let call = |op: &str, args: Json| {
			caps
				.get("board")
				.unwrap()
				.call(&access, op, &args, Reply::new(1, &inbox));
			inbox.borrow_mut().pop().unwrap().1
		};
		assert!(call("read", json!({ "pane": 6 })).is_err(), "another connection's board");
		assert!(call("read", json!({ "path": other })).is_err(), "never a path the plugin names");
		let page = call("read", json!({ "pane": 5 })).unwrap();
		assert!(page.to_string().contains("One"));
		let card = page["rows"][0]["id"].clone();
		let generation = page["generation"].clone();
		let edit = json!({ "pane": 5, "generation": generation, "card": card, "done": true });
		assert!(call("check", edit.clone()).is_err(), "writes need a user gesture");
		let read_only = Access::new("p", "main", 9, Some(4), vec!["board".into()]);
		let ro_caps = grant.caps.lease(read_only.clone());
		read_only.during_gesture(|| {
			ro_caps
				.get("board")
				.unwrap()
				.call(&read_only, "check", &edit, Reply::new(3, &inbox));
		});
		assert!(inbox.borrow_mut().pop().unwrap().1.is_err(), "writes need board.write");
		access.during_gesture(|| call("check", edit)).unwrap();
		assert_eq!(std::fs::read_to_string(&file).unwrap(), "## A\n- [x] One\n", "saved atomically");
		access
			.during_gesture(|| call("undo", json!({ "pane": 5, "generation": generation })))
			.unwrap();
		assert_eq!(std::fs::read_to_string(&file).unwrap(), "## A\n- [ ] One\n", "undo restored it");
		// A board bound through a link is not followed.
		let other_window = Access::new("p", "main", 11, Some(4), vec!["board".into()]);
		let other_caps = grant.caps.lease(other_window.clone());
		other_caps.get("board").unwrap().call(
			&other_window,
			"read",
			&json!({ "pane": 7 }),
			Reply::new(2, &inbox),
		);
		assert!(inbox.borrow_mut().pop().unwrap().1.is_err());
	}
}
