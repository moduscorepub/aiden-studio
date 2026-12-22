//! Windows without a Luau VM (browsers) render Aiden's built-in bundles
//! (`view::bundled`) through a private VM here, on the daemon that owns the
//! model's data. A step names a bundle only by the hash of a source this
//! daemon was built with, so no Lua crosses the wire; each view lives under
//! its connection and frames go back to that connection alone. A bundle's
//! capabilities come from its `daemon` grants, over this daemon's state. One
//! thread holds every VM: the server loop never runs Lua.
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Instant};

use flume::{Receiver, RecvTimeoutError, Sender, unbounded};
use aiden_extensions::{
	catalog::UiBundle,
	replica::{
		Hosted, Script, Step, ViewFrame, ViewOp,
		cap::{Access, Caps, Wake},
	},
};

use super::{Daemon, Note, Notes};
use crate::view::bundled::{BUNDLES, Bundle, Poke};

#[cfg(hosts)]
type Boards = crate::caps::daemon::BoardTargets;
#[cfg(not(hosts))]
type Boards = ();

/// Most views one connection may hold.
const VIEWS_PER_CONNECTION: usize = 32;

enum Job {
	Step {
		conn: u64,
		view: u64,
		op:   ViewOp,
	},
	/// A view's capability has news ([`Poke`]).
	Poke {
		conn: u64,
		view: u64,
	},
	Gone(u64),
}

/// The views thread's queue.
pub(super) struct Views {
	tx: Sender<Job>,
}
impl Views {
	fn start(notes: Arc<Notes>, boards: Boards) -> Option<Self> {
		let (tx, rx) = unbounded();
		let pokes = tx.clone();
		aiden_thread::Builder::new("aiden-bundled-views", aiden_thread::Qos::User)
			.spawn(move || serve(&rx, &pokes, &notes, &boards))
			.map_err(|error| tracing::warn!(%error, "cannot start the bundled view thread"))
			.ok()?;
		Some(Self { tx })
	}

	/// Retire every view of a connection that left, with its timers.
	pub(super) fn leave(&self, conn: u64) {
		let _ = self.tx.send(Job::Gone(conn));
	}
}

impl Daemon {
	/// A window's step of one of its bundled views.
	pub(super) fn bundled_view(&mut self, from: u64, view: u64, packet: &[u8]) {
		if !self.clients.get(&from).is_some_and(|c| {
			c.conn.ready && c.conn.kind.is_window() && c.conn.version >= super::wire::PLUGIN_UI_LEVEL
		}) {
			return;
		}
		let op = match ViewOp::decode(packet) {
			Ok(op) => op,
			Err(error) => {
				tracing::debug!(from, view, %error, "malformed bundled view step");
				return;
			},
		};
		if self.hubs.views.is_none() {
			#[cfg(hosts)]
			let boards = Arc::clone(&self.hubs.boards);
			#[cfg(not(hosts))]
			let boards = ();
			self.hubs.views = Views::start(Arc::clone(&self.notes), boards);
		}
		if let Some(views) = &self.hubs.views {
			let _ = views.tx.send(Job::Step { conn: from, view, op });
		}
	}
}

/// One window's view: its VM and what keeps its capabilities talking.
struct View {
	bundle: Option<&'static Bundle>,
	data:   serde_json::Value,
	hosted: Hosted,
	/// Publishes the capabilities' news on this thread.
	pump:   Option<Rc<dyn Fn()>>,
	/// The VM's listener (its providers hold it weakly).
	wake:   Option<Rc<Wake>>,
	/// A provider published since the last refresh.
	stale:  Rc<Cell<bool>>,
}
impl View {
	/// A VM for the bundle, granted the daemon's capabilities for it.
	fn script(&mut self, conn: u64, boards: &Boards, poke: Poke) -> Result<Script, String> {
		let bundle = self.bundle.ok_or("unknown built-in view")?;
		self.pump = None;
		self.wake = None;
		let vm = if bundle.name == "board" {
			#[cfg(hosts)]
			{
				let caps = Caps::default();
				caps.grant("board", crate::caps::daemon::board_cap(Arc::clone(boards), poke));
				let access = Access::new("aiden.board", "board", conn, None, vec![
					String::from("board"),
					String::from("board.write"),
				]);
				Script::with_caps(bundle.script(), caps.lease(access))?
			}
			#[cfg(not(hosts))]
			{
				let _ = boards;
				Script::new(bundle.script())?
			}
		} else if let Some(grant) = bundle.daemon {
			let crate::view::bundled::DaemonGrant { caps, pump } = grant(poke);
			let access = Access::new("aiden.procs", "procs", conn, None, vec![String::from("procs")]);
			self.pump = Some(pump);
			Script::with_caps(bundle.script(), caps.lease(access))?
		} else {
			return Script::new(bundle.script());
		};
		let stale = self.stale.clone();
		let wake: Rc<Wake> = Rc::new(move |_: Option<&mut aiden_ui::Document>| stale.set(true));
		vm.listen(wake.clone());
		self.wake = Some(wake);
		Ok(vm)
	}

	fn open(&mut self, conn: u64, boards: &Boards, poke: Poke) -> Step {
		let vm = self.script(conn, boards, poke);
		self.hosted.open(move || vm, &self.data)
	}
}

fn serve(rx: &Receiver<Job>, pokes: &Sender<Job>, notes: &Notes, boards: &Boards) {
	let known: HashMap<String, &'static Bundle> = BUNDLES
		.iter()
		.map(|b| (UiBundle::content_hash(b.source), *b))
		.collect();
	let poke = |conn: u64, view: u64| -> Poke {
		let tx = pokes.clone();
		Arc::new(move || {
			let _ = tx.send(Job::Poke { conn, view });
		})
	};
	let mut views: HashMap<(u64, u64), View> = HashMap::new();
	loop {
		let due = views.values().filter_map(|v| v.hosted.due()).min();
		let job = match due {
			Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
			None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
		};
		match job {
			Ok(Job::Gone(conn)) => views.retain(|&(c, _), _| c != conn),
			Ok(Job::Poke { conn, view }) => {
				if let Some(pump) = views.get(&(conn, view)).and_then(|v| v.pump.clone()) {
					pump();
				}
			},
			Ok(Job::Step { conn, view, op }) => {
				let id = (conn, view);
				let step = match op {
					ViewOp::Open { bundle, data } => {
						if !views.contains_key(&id)
							&& views.keys().filter(|(c, _)| *c == conn).count() >= VIEWS_PER_CONNECTION
						{
							tracing::debug!(conn, "bundled view budget exceeded");
							continue;
						}
						let v = views.entry(id).or_insert_with(|| View {
							bundle: None,
							data:   serde_json::Value::Null,
							hosted: Hosted::default(),
							pump:   None,
							wake:   None,
							stale:  Rc::default(),
						});
						v.bundle = known.get(&bundle).copied();
						v.data = data;
						v.open(conn, boards, poke(conn, view))
					},
					ViewOp::Model(data) => {
						let Some(v) = views.get_mut(&id) else {
							continue;
						};
						v.data = data;
						v.hosted.model(&v.data)
					},
					ViewOp::Input(ev) => {
						let Some(v) = views.get_mut(&id) else {
							continue;
						};
						// The fault card's Reload builds the VM with its grants
						// again; everything else is the running VM's.
						if !v.hosted.running()
							&& (ev.key.as_str(), ev.name.as_str()) == ("retry", "click")
						{
							v.open(conn, boards, poke(conn, view))
						} else {
							v.hosted.input(&ev, || Err(String::from("no VM")), &v.data)
						}
					},
					ViewOp::Close => {
						views.remove(&id);
						continue;
					},
				};
				send(notes, conn, view, views.get_mut(&id), step);
			},
			Err(RecvTimeoutError::Timeout) => {
				let due: Vec<_> = views
					.iter()
					.filter(|(_, v)| v.hosted.is_due())
					.map(|(&id, _)| id)
					.collect();
				for id in due {
					let step = views.get_mut(&id).map(|v| v.hosted.tick());
					if let Some(step) = step {
						send(notes, id.0, id.1, views.get_mut(&id), step);
					}
				}
			},
			Err(RecvTimeoutError::Disconnected) => break,
		}
		// What providers published during this turn reaches the windows now.
		let stale: Vec<_> = views
			.iter()
			.filter(|(_, v)| v.stale.replace(false))
			.map(|(&id, _)| id)
			.collect();
		for id in stale {
			let step = views.get_mut(&id).map(|v| v.hosted.refresh());
			if let Some(step) = step {
				send(notes, id.0, id.1, views.get_mut(&id), step);
			}
		}
	}
}

fn send(notes: &Notes, conn: u64, view: u64, v: Option<&mut View>, step: Step) {
	let Some(v) = v else { return };
	if !step.reset && step.ops.is_empty() && step.sent.is_empty() {
		return;
	}
	let revision = v.hosted.revision() + 1;
	let base = v.hosted.commit(step.reset, revision);
	match (ViewFrame { base, revision, ops: step.ops, sent: step.sent }).encode() {
		Ok(packet) => {
			notes.send(Note::Bundled { conn, view, packet: packet.into() });
		},
		Err(error) => tracing::warn!(conn, view, %error, "bundled view frame dropped"),
	}
}
