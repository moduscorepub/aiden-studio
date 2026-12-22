//! File reads and stats a surface view asks of the window
//! ([`Output::ReadFile`], [`Output::StatFile`]).
//!
//! Reads are a full-screen diff's unchanged lines (`aiden_surface::page`),
//! a peek at a file's text, a link's hover preview (its first bytes alone).
//! Each takes the file through its machine's hub ([`file::fetch_range`]),
//! resolved against the pane's working directory as a `media` node's path is
//! ([`surface_media::place`]; a `file://` URL as ⌘-click reads it), and goes
//! back to the view that asked as UTF-8 text, or why not
//! ([`View::file_read`]). A stat asks the hub what a link's path is, for the
//! icon the link wears ([`View::file_stat`]).
//!
//! [`Output::ReadFile`]: aiden_surface::Output::ReadFile
//! [`Output::StatFile`]: aiden_surface::Output::StatFile
//! [`View::file_read`]: aiden_surface::View::file_read
//! [`View::file_stat`]: aiden_surface::View::file_stat

use aiden_i18n::tr;
use aiden_term::SurfaceId;
use aiden_surface::{FileKind, ReadId};

use super::{Aiden, file, surface_media};
use crate::{files::wire::EntryKind, session::file::FileRef};

/// What a read's fetch key starts with. A read goes under the pane that
/// asked ([`file::fetch_bytes`] keeps answers only for blocks that are
/// panes), beside the pane's other reads (its images), so it takes back
/// only the keys it gave ([`file::fetched_bytes_under`]).
const KEY: &str = "surface-read:";

/// The reads under way.
#[derive(Default)]
pub struct SurfaceReads {
	/// Each read: its fetch key and who asked.
	asked: Vec<Asked>,
	/// The last fetch key given.
	last:  u64,
}

/// A read under way: the fetch's key, surface `surface` of pane `pane` that
/// asked under `id`, and the most bytes it reads.
struct Asked {
	key:     String,
	pane:    u64,
	surface: SurfaceId,
	id:      ReadId,
	limit:   Option<u64>,
}

/// The file `path` names for pane `pane`: a `file://` URL decoded, any other
/// path from the pane's working directory, on the pane's machine.
fn file_of(app: &Aiden, pane: u64, path: &str) -> Result<file::HubPath, String> {
	let (host, cwd) = surface_media::place(app, pane)?;
	Ok(file::HubPath::at(host, path, cwd))
}

/// Most names go straight to the hub. If local resolution must run first,
/// keep the original pane's directory and request id, not its later focus.
fn submit(
	app: &mut Aiden,
	pane: u64,
	surface: SurfaceId,
	id: ReadId,
	path: file::HubPath,
	send: impl FnOnce(&mut Aiden, &FileRef) + 'static,
) {
	match path {
		file::HubPath::Ready(file) => send(app, &file),
		file::HubPath::Resolve(path) => file::worker_io(
			app,
			file::ReadOwner::Viewer(pane),
			move || file::HubPath::resolve(&path),
			move |app, file| {
				if app.session.pane(pane).is_some()
					&& app
						.stage
						.surfaces(pane)
						.is_some_and(|views| views.mounts(surface))
				{
					send(app, &file);
				} else {
					app.surface_reads.asked.retain(|a| a.id != id);
				}
			},
		),
	}
}

/// Reads file `path` (at most `limit` bytes of it) for read `id` of surface
/// `surface` of pane `pane`.
pub fn ask(
	app: &mut Aiden,
	pane: u64,
	surface: SurfaceId,
	id: ReadId,
	path: &str,
	limit: Option<u64>,
) {
	let file = match file_of(app, pane, path) {
		Ok(file) => file,
		Err(why) => {
			if give(app, pane, surface, id, Err(why)) {
				app.render();
			}
			return;
		},
	};
	let reads = &mut app.surface_reads;
	reads.last += 1;
	let key = format!("{KEY}{}", reads.last);
	reads
		.asked
		.push(Asked { key: key.clone(), pane, surface, id, limit });
	submit(app, pane, surface, id, file, move |app, file| {
		tracing::debug!(pane, path = %file.path.display(), "surface file read asked");
		file::fetch_range(app, pane, file, 0..limit.unwrap_or(u64::MAX), key);
	});
}

/// Asks what `path` is for stat `id` of surface `surface` of pane `pane`.
pub fn stat(app: &mut Aiden, pane: u64, surface: SurfaceId, id: ReadId, path: &str) {
	let Ok(file) = file_of(app, pane, path) else {
		give_stat(app, pane, surface, id, FileKind::Missing, true);
		return;
	};
	// `file::poll` already runs one coalesced `app.render()` after draining all
	// stat replies in the batch; avoid triggering a full `view_render` per
	// reply.
	submit(app, pane, surface, id, file, move |app, file| {
		file::stat(app, file, move |app, stat| {
			let kind = match stat.map(|s| s.kind) {
				Ok(EntryKind::Dir) => FileKind::Dir,
				Ok(EntryKind::File | EntryKind::Other) => FileKind::File,
				Err(_) => FileKind::Missing,
			};
			give_stat(app, pane, surface, id, kind, false);
		});
	});
}

/// Hands stat `id`'s answer to surface `surface` of pane `pane`, when its
/// view is still there.
fn give_stat(
	app: &mut Aiden,
	pane: u64,
	surface: SurfaceId,
	id: ReadId,
	kind: FileKind,
	render_now: bool,
) {
	let given = app
		.stage
		.surfaces_only_mut(pane)
		.is_some_and(|views| views.file_stat(surface, id, kind));
	if given && render_now {
		app.render();
	}
}

/// Whether every read asked came back (`media wait` waits for it).
pub const fn settled(app: &Aiden) -> bool {
	app.surface_reads.asked.is_empty()
}

/// Gives the views the reads that ended.
pub fn poll(app: &mut Aiden) {
	// A closed pane's reads end unanswered: their views went with it.
	let Aiden { session, surface_reads, .. } = &mut *app;
	surface_reads
		.asked
		.retain(|a| session.pane(a.pane).is_some());
	let mut panes: Vec<u64> = surface_reads.asked.iter().map(|a| a.pane).collect();
	panes.sort_unstable();
	panes.dedup();
	let mut changed = false;
	for pane in panes {
		for (key, fetched) in file::fetched_bytes_under(app, pane, KEY) {
			let Some(at) = app.surface_reads.asked.iter().position(|a| a.key == key) else {
				continue;
			};
			let Asked { surface, id, limit, .. } = app.surface_reads.asked.swap_remove(at);
			tracing::debug!(pane, read = fetched.is_ok(), "surface file read ended");
			let text = fetched.and_then(|bytes| {
				// A read cut short ends at its last whole line.
				let whole = match limit {
					Some(limit) if u64::try_from(bytes.len()).is_ok_and(|n| n >= limit) => bytes
						.iter()
						.rposition(|&b| b == b'\n')
						.map_or(&bytes[..0], |end| &bytes[..=end]),
					_ => &bytes[..],
				};
				String::from_utf8(whole.to_vec())
					.map_err(|_| tr!("stage.surface_read.it_is_not_text").into_owned())
			});
			changed |= give(app, pane, surface, id, text);
		}
	}
	if changed {
		app.render_heard();
	}
}

/// Hands read `id`'s answer to surface `surface` of pane `pane`, when its
/// view is still there.
fn give(
	app: &mut Aiden,
	pane: u64,
	surface: SurfaceId,
	id: ReadId,
	text: Result<String, String>,
) -> bool {
	app.stage
		.surfaces_only_mut(pane)
		.is_some_and(|views| views.file_read(surface, id, text))
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::{FileRef, file::HubPath};
	use crate::session::hosts::HostId;

	fn requested(host: HostId, cwd: &Path, path: &str) -> FileRef {
		match HubPath::at(host, path, cwd.to_owned()) {
			HubPath::Ready(file) => file,
			HubPath::Resolve(path) => HubPath::resolve(&path),
		}
	}

	#[test]
	fn remote_links_stay_on_the_panes_host() {
		let cwd = Path::new("/work/docs");
		for (written, expected) in [
			("../src/lib.rs", "/work/src/lib.rs"),
			("~/project/../../shared", "~/../shared"),
			("file://box/home/me/a%20b#L3", "/home/me/a b"),
		] {
			let file = requested(3, cwd, written);
			assert_eq!(file.host, 3);
			assert_eq!(file.path, Path::new(expected));
		}
	}

	#[cfg(unix)]
	#[test]
	fn parent_of_a_symlink_and_parent_of_a_missing_directory() {
		use crate::session::hosts::LOCAL;

		let dir = tempfile::tempdir().unwrap();
		let cwd = dir.path();
		std::fs::create_dir_all(cwd.join("other/sub")).unwrap();
		std::os::unix::fs::symlink("other/sub", cwd.join("link")).unwrap();
		std::fs::write(cwd.join("a"), b"here").unwrap();
		std::fs::write(cwd.join("other/a"), b"there").unwrap();
		let read = |path| std::fs::read(requested(LOCAL, cwd, path).path).unwrap();
		assert_eq!(read("link/../a"), b"there");
		assert_eq!(read("missing/../a"), b"here");
	}

	#[cfg(unix)]
	#[test]
	fn hub_stats_and_reads_the_alias_at_io_time() {
		use std::{os::unix::fs::symlink, sync::Arc, time::Duration};

		use crate::{
			files::{
				hub::{Access, Hub, Sink},
				wire::{Reply, Request},
			},
			session::hosts::LOCAL,
		};

		let dir = tempfile::tempdir().unwrap();
		let cwd = dir.path();
		let alias = cwd.join("alias");
		std::fs::write(cwd.join("before"), b"old").unwrap();
		std::fs::write(cwd.join("after"), b"current").unwrap();
		symlink("before", &alias).unwrap();
		let file = requested(LOCAL, cwd, "alias");
		// A file block still takes its canonical identity immediately.
		let block = super::file::resolve_at(LOCAL, &alias, || cwd.to_owned());
		std::fs::remove_file(&alias).unwrap();
		symlink("after", &alias).unwrap();
		assert_eq!(std::fs::read(block).unwrap(), b"old");

		let hub = Hub::start(None).unwrap();
		let (tx, rx) = flume::unbounded();
		let conn = hub.attach(
			Access::View,
			Sink::Values(Arc::new(move |reply| {
				tx.send(reply).unwrap();
			})),
		);
		let path = aiden_files::proto::path_string(&file.path);
		hub.request(conn, Request::Stat { id: 1, path: path.clone() });
		hub.request(conn, Request::Bytes { id: 2, path, offset: 0, len: 7 });
		let mut results = (None, None);
		for _ in 0..2 {
			match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
				Reply::Stat { id: 1, path, stat: Ok(_) } => results.0 = Some(path),
				Reply::Bytes { id: 2, bytes, .. } => results.1 = Some(bytes),
				other => panic!("unexpected reply: {other:?}"),
			}
		}
		assert_eq!(Path::new(&results.0.unwrap()), cwd.join("after").canonicalize().unwrap());
		assert_eq!(results.1.as_deref(), Some(&b"current"[..]));
	}
}
