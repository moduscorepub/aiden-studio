//! Files agents write to their `local://` space, hung off their sheets.
//!
//! omp keeps what a session writes to `local://` in a directory beside its
//! session file: `…/<session>.jsonl` has `…/<session>/local/`. A sheet whose
//! pane runs an omp session on this machine ([`Pane::omp_local_dir`]) gets
//! a tile for each file its agent writes there: a file block, Markdown shown
//! rendered, tied to the sheet by a thread like anything else that hangs
//! off it ([`Session::hang_file`](crate::session::Session::hang_file)).
//! Spills (`<n>.log`: a tool's output the harness kept whole) are the
//! harness's own and get none.
//!
//! Nothing watches the directories. An agent writes while it works, and a
//! working agent draws: a sheet's directory is read, off the UI thread
//! ([`Reader`]), when the sheet is first watched and each time its agent's
//! screen changed since the last read, at most once per [`GAP`] (the
//! reader's own pace, in real time: no timer of the document's is
//! involved). Agents at rest cost nothing, and neither does a plane out of
//! sight: what was written meanwhile shows once it is back.
//!
//! A file is offered once per version (its modification time), so a tile
//! the user closed stays closed until the agent writes the file again. A
//! sheet the plane held when it first showed offers nothing its agent wrote
//! before (its tiles came back with it); a sheet that arrives later, or
//! whose agent starts another session, offers everything that session
//! wrote. No more than [`MAX_TILES`] of them hang off a sheet at once, the
//! newest first in line.
//!
//! [`Pane::omp_local_dir`]: crate::session::Pane::omp_local_dir

use std::{
	fs, io,
	path::{Path, PathBuf},
	sync::Arc,
	thread,
	time::{Duration, Instant, SystemTime},
};

use flume::{Receiver, Sender};
use aiden_hash::HashMap;
use aiden_thread::{Builder, Qos, Wake};

use super::{
	Aiden, arrive,
	chrome::{self, Badge},
	reframe, shown,
};
use crate::{layout::Node, session::file::FileRef, view::services::Capability};

/// How long after a directory's read its next one waits: a burst of its
/// agent's output is one read.
const GAP: Duration = Duration::from_millis(500);
/// How many of its agent's files hang off a sheet at once.
const MAX_TILES: usize = 6;

/// A file of a `local://` directory: its name and when it was last written.
type Entry = (String, SystemTime);

/// One sheet's `local://` directory.
struct Watched {
	/// The sheet.
	pane:    u64,
	/// This watch's directory. A new watch gets a distinct identity even
	/// when the same sheet switches away and back to the same path.
	dir:     Arc<PathBuf>,
	/// Its files as last read, each with the modification time it was
	/// offered (or passed over) at.
	offered: HashMap<String, SystemTime>,
	/// What it held before its first read is offered too.
	backlog: bool,
	/// It was read at least once.
	read:    bool,
	/// Its agent's screen as of the last read asked for.
	version: u64,
	/// Its agent drew since the last read was asked for.
	stale:   bool,
	/// A read is asked for and not back yet.
	reading: bool,
}

impl Watched {
	/// Takes a read of the directory and answers what of it is news: the
	/// files new or written since they were last offered, oldest first.
	/// Nothing on the first read of a directory without a backlog.
	fn take(&mut self, files: Vec<Entry>) -> Vec<Entry> {
		let first = !std::mem::replace(&mut self.read, true);
		let news = if first && !self.backlog {
			Vec::new()
		} else {
			files
				.iter()
				.filter(|(name, at)| self.offered.get(name) != Some(at))
				.cloned()
				.collect()
		};
		// A file gone and back is news again.
		self.offered = files.into_iter().collect();
		news
	}
}

/// The thread reading a Workplane's directories, each no sooner than
/// [`GAP`] after its last read: dropping it ends the thread once the read
/// under way is done.
struct Reader {
	/// The directories to read, each for its sheet.
	ask:   Sender<(u64, Arc<PathBuf>)>,
	/// What it read of each.
	found: Receiver<(u64, Arc<PathBuf>, Vec<Entry>)>,
}

impl Reader {
	/// Starts the thread, which wakes the window through `wake` with every
	/// read.
	///
	/// # Errors
	/// When the thread cannot start.
	fn start(wake: Wake) -> io::Result<Self> {
		let (ask, asked) = flume::unbounded::<(u64, Arc<PathBuf>)>();
		let (tell, found) = flume::unbounded();
		Builder::new("aiden-local-files", Qos::Utility).spawn(move || {
			// When each directory was last read. Waiting out one's gap lets
			// the others' pass: nothing queues up behind it for long.
			let mut last: HashMap<Arc<PathBuf>, Instant> = HashMap::default();
			for (pane, dir) in &asked {
				if let Some(at) = last.get(&dir) {
					thread::sleep((*at + GAP).saturating_duration_since(Instant::now()));
				}
				let files = {
					let _span = tracing::debug_span!("workplane_files_read").entered();
					read(&dir)
				};
				last.insert(dir.clone(), Instant::now());
				if tell.send((pane, dir, files)).is_err() {
					break;
				}
				wake.wake();
			}
		})?;
		Ok(Self { ask, found })
	}
}

/// A Workplane's watch over what its sheets' agents write.
#[derive(Default)]
pub(super) struct Artifacts {
	/// The sheets with a directory to read.
	watched: Vec<Watched>,
	/// The sheets its plane held when it first showed: what their agents
	/// wrote before is no news.
	settled: Option<Vec<u64>>,
	/// What reads the directories, from the first read on.
	reader:  Option<Reader>,
}

/// Whether `name` is a spill: `<n>.log`, a tool's output kept whole.
fn spill(name: &str) -> bool {
	name
		.strip_suffix(".log")
		.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The files an agent wrote in `dir`, oldest first: its regular files but
/// spills and dotfiles. None while the directory is not there yet.
fn read(dir: &Path) -> Vec<Entry> {
	let Ok(entries) = fs::read_dir(dir) else {
		return Vec::new();
	};
	let mut files: Vec<Entry> = entries
		.flatten()
		.filter_map(|entry| {
			let name = entry.file_name().into_string().ok()?;
			if name.starts_with('.') || spill(&name) {
				return None;
			}
			let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
			Some((name, meta.modified().ok()?))
		})
		.collect();
	files.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
	files
}

/// Follows the session for Workplane `id`, which shows: watches the
/// directory of each sheet whose pane runs an omp session here, forgets
/// those of sheets gone or whose agent started another session, and reads
/// the ones whose agent drew since their last read.
pub(super) fn watch(app: &mut Aiden, id: u64) {
	let Aiden { stage, session, .. } = app;
	let tab = session.tabs.iter().find(|t| t.root == Node::Leaf(id));
	let (Some(tab), Some(view)) =
		(tab, stage.registered_mut::<crate::view::workplane::WorkplaneView>(id))
	else {
		return;
	};
	let files = &mut view.files;
	let settled = files
		.settled
		.get_or_insert_with(|| tab.sheets.iter().map(|s| s.pane).collect());
	let wanted: Vec<(u64, PathBuf)> = tab
		.sheets
		.iter()
		.filter_map(|s| Some((s.pane, session.pane(s.pane)?.omp_local_dir()?)))
		.collect();
	// An agent that started another session has another directory.
	let mut resumed = Vec::new();
	files.watched.retain(|w| {
		let same = wanted
			.iter()
			.any(|(pane, dir)| *pane == w.pane && dir == w.dir.as_ref());
		if !same && wanted.iter().any(|(pane, _)| *pane == w.pane) {
			resumed.push(w.pane);
		}
		same
	});
	for (pane, dir) in wanted {
		if files.watched.iter().any(|w| w.pane == pane) {
			continue;
		}
		files.watched.push(Watched {
			pane,
			dir: Arc::new(dir),
			offered: HashMap::default(),
			backlog: !settled.contains(&pane) || resumed.contains(&pane),
			read: false,
			version: 0,
			stale: true,
			reading: false,
		});
	}
	mark(app, id);
}

/// Notes which of Workplane `id`'s agents drew since their directories were
/// last read, and reads those ([`super::heard`]).
pub(super) fn heard(app: &mut Aiden, id: u64) {
	mark(app, id);
}

/// Marks stale the directories of Workplane `id` whose agent's screen
/// changed since their last read was asked for, and reads what is stale.
fn mark(app: &mut Aiden, id: u64) {
	let Aiden { stage, session, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::workplane::WorkplaneView>(id) else {
		return;
	};
	let mut stale = false;
	for w in &mut view.files.watched {
		let version = session
			.pane(w.pane)
			.and_then(|pane| pane.term.as_ref())
			.map_or(0, |term| term.screen().version());
		if version != w.version {
			w.version = version;
			w.stale = true;
		}
		stale |= w.stale && !w.reading;
	}
	if stale {
		flush(app, id);
	}
}

/// Asks the reader for Workplane `id`'s stale directories, one read at a
/// time each: what turns stale during a read is read after it.
fn flush(app: &mut Aiden, id: u64) {
	let wake = app.service_wake(Capability::Workplane);
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	let files = &mut view.files;
	for w in &mut files.watched {
		if !w.stale || w.reading {
			continue;
		}
		if files.reader.is_none() {
			match Reader::start(wake.clone()) {
				Ok(reader) => files.reader = Some(reader),
				Err(error) => {
					tracing::warn!(%error, "cannot start the reader of agents' files");
					return;
				},
			}
		}
		let asked = files
			.reader
			.as_ref()
			.is_some_and(|reader| reader.ask.send((w.pane, w.dir.clone())).is_ok());
		if !asked {
			// The reader is gone: the next read starts another.
			files.reader = None;
			return;
		}
		(w.reading, w.stale) = (true, false);
	}
}

/// The files of `dir` that hang off sheet `sheet` as tiles, each with its
/// tile.
fn hanging(app: &Aiden, sheet: u64, dir: &Path) -> Vec<(PathBuf, u64)> {
	app.session
		.tabs
		.iter()
		.find_map(|t| t.sheet(sheet))
		.map_or_default(|held| {
			held
				.tiles
				.iter()
				.filter_map(|t| Some((app.session.pane(t.pane)?.file()?.file.path.clone(), t.pane)))
				.filter(|(path, _)| path.starts_with(dir))
				.collect()
		})
}

/// Takes the reads that came back.
///
/// Each file that is news ([`Watched::take`]) and has room hangs off its
/// sheet as a tile badged new; one that hangs already is badged updated
/// ([`Badge`]). What turned stale meanwhile is read again. The stage's
/// Workplane subscription drains every reader that signalled readiness.
pub(super) fn poll(app: &mut Aiden) {
	for id in app
		.stage
		.registered_ids::<crate::view::workplane::WorkplaneView>()
	{
		let Some(view) = app
			.stage
			.registered_mut::<crate::view::workplane::WorkplaneView>(id)
		else {
			continue;
		};
		let files = &mut view.files;
		let Some(reader) = &files.reader else {
			continue;
		};
		let mut offers = Vec::new();
		for (pane, dir, read) in reader.found.try_iter() {
			// A sheet gone meanwhile, or on another session: nobody's news.
			let Some(w) = files
				.watched
				.iter_mut()
				.find(|w| w.pane == pane && Arc::ptr_eq(&w.dir, &dir))
			else {
				continue;
			};
			w.reading = false;
			// A tab can be hidden before its next watch pass. Never consume
			// an old session's files under a moved or restarted agent.
			if app.session.workplane_of(pane) != Some(id)
				|| app
					.session
					.pane(pane)
					.and_then(|p| p.omp_local_dir())
					.as_ref()
					!= Some(dir.as_ref())
			{
				continue;
			}
			let news = w.take(read);
			if !news.is_empty() {
				offers.push((pane, dir, news));
			}
		}
		// Each tile hung, with its sheet, and what each tile's agent did.
		let (mut hung, mut badges) = (Vec::new(), Vec::new());
		for (sheet, dir, mut news) in offers {
			let shown = hanging(app, sheet, &dir);
			news.retain(|(name, _)| {
				let path = dir.join(name);
				let Some(&(_, tile)) = shown.iter().find(|(held, _)| *held == path) else {
					return true;
				};
				badges.push((tile, Badge::Updated));
				false
			});
			// The newest take the room there is, hung oldest first.
			let room = MAX_TILES.saturating_sub(shown.len());
			for (name, _) in &news[news.len().saturating_sub(room)..] {
				if let Some(tile) = app.session.hang_file(sheet, FileRef::local(dir.join(name))) {
					hung.push((tile, sheet));
					badges.push((tile, Badge::New));
				}
			}
		}
		if !badges.is_empty()
			&& let Some(view) = app
				.stage
				.registered_mut::<crate::view::workplane::WorkplaneView>(id)
		{
			for (tile, badge) in badges {
				view.chrome.badge(tile, badge);
			}
			if shown(app) == Some(id) {
				chrome::sync(app, id);
			}
		}
		if !hung.is_empty() {
			tracing::debug!(workplane = id, tiles = hung.len(), "agents' files hung off their sheets");
			app.render();
			for &(tile, _) in &hung {
				arrive(app, tile);
			}
			// A sheet's tiles came together, in a row.
			hung.dedup_by_key(|&mut (_, sheet)| sheet);
			for (_, sheet) in hung {
				reframe(app, id, sheet);
			}
		}
		flush(app, id);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{session::Session, settings::Settings};

	/// A directory watched for sheet 1, with or without its backlog.
	fn watched(backlog: bool) -> Watched {
		Watched {
			pane: 1,
			dir: Arc::new(PathBuf::from("/s/local")),
			offered: HashMap::default(),
			backlog,
			read: false,
			version: 0,
			stale: false,
			reading: false,
		}
	}

	/// File `name` written `secs` after the epoch.
	fn file(name: &str, secs: u64) -> Entry {
		(name.to_owned(), SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
	}

	#[test]
	fn a_file_is_news_once_per_version_and_again_after_it_went() {
		let mut w = watched(true);
		assert_eq!(w.take(vec![file("plan.md", 1)]), [file("plan.md", 1)], "the backlog");
		assert_eq!(w.take(vec![file("plan.md", 1)]), [], "as it was: a tile closed stays closed");
		assert_eq!(
			w.take(vec![file("plan.md", 1), file("notes.md", 2)]),
			[file("notes.md", 2)],
			"only what came"
		);
		assert_eq!(
			w.take(vec![file("plan.md", 3), file("notes.md", 2)]),
			[file("plan.md", 3)],
			"written again"
		);
		assert_eq!(w.take(vec![file("notes.md", 2)]), []);
		assert_eq!(
			w.take(vec![file("notes.md", 2), file("plan.md", 3)]),
			[file("plan.md", 3)],
			"gone and back"
		);
	}

	#[test]
	fn what_a_settled_sheet_held_is_no_news_but_what_its_agent_writes_next_is() {
		let mut w = watched(false);
		assert_eq!(w.take(vec![file("plan.md", 1)]), []);
		assert_eq!(w.take(vec![file("plan.md", 1)]), []);
		assert_eq!(w.take(vec![file("plan.md", 2), file("more.md", 2)]), [
			file("plan.md", 2),
			file("more.md", 2)
		]);
	}

	#[test]
	fn a_read_lists_what_the_agent_wrote_oldest_first_without_spills() {
		let dir = tempfile::tempdir().expect("a directory");
		let at = |name: &str, secs: u64| {
			let path = dir.path().join(name);
			fs::write(&path, name).expect("written");
			let file = fs::File::options().write(true).open(&path).expect("opened");
			file
				.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
				.expect("dated");
		};
		at("notes.md", 30);
		at("plan.md", 20);
		at("data.json", 20);
		at("12.log", 40);
		at("build.log", 10);
		at(".hidden", 50);
		fs::create_dir(dir.path().join("sub")).expect("a folder");
		let names: Vec<String> = read(dir.path()).into_iter().map(|(name, _)| name).collect();
		assert_eq!(names, ["build.log", "data.json", "plan.md", "notes.md"]);
		assert_eq!(read(&dir.path().join("missing")), [], "not there yet");
	}

	#[test]
	fn the_reader_answers_each_directory_asked_and_wakes_the_window() {
		let dir = tempfile::tempdir().expect("a directory");
		fs::write(dir.path().join("plan.md"), "# Plan").expect("written");
		let (signal_tx, signal_rx) = flume::unbounded();
		let reader = Reader::start(Wake::new(move || {
			let _ = signal_tx.send(());
		}))
		.expect("a reader");
		reader
			.ask
			.send((7, Arc::new(dir.path().to_path_buf())))
			.expect("asked");
		signal_rx
			.recv_timeout(Duration::from_secs(10))
			.expect("the window wakes");
		let (pane, read, files) = reader.found.try_recv().expect("the read is in by then");
		let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
		assert_eq!((pane, read.as_path(), names), (7, dir.path(), vec!["plan.md"]));
	}

	#[test]
	fn only_a_session_of_this_machine_has_a_directory_to_read() {
		let mut s = Session::new(Settings::default(), PathBuf::from("/tmp"), true);
		let id = s.focus_id().expect("the first tab's shell");
		let pane = s.pane_mut(id).expect("its pane");
		assert_eq!(pane.omp_local_dir(), None, "no omp session");
		pane.agent.listed_omp_session =
			Some(String::from("/home/me/.omp/agent/sessions/w/2026_ab.cd.jsonl"));
		assert_eq!(
			pane.omp_local_dir(),
			Some(PathBuf::from("/home/me/.omp/agent/sessions/w/2026_ab.cd/local"))
		);
		// Over ssh the session file names another machine's.
		pane.dir.host = Some(String::from("build-box"));
		assert_eq!(pane.omp_local_dir(), None);
	}
}
