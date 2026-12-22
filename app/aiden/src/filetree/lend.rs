//! Who reads the git status of the repository the Files pane shows.
//!
//! Three readers may want one checkout's `git status`: the Files engine (its
//! tree's marks and header, on every change the watcher reports,
//! [`aiden_files::worker`]), an open repository's worker (the git views'
//! working tree, richer: renames, every untracked file, line counts) and
//! the pane headers ([`crate::gitinfo`]). One run per change serves them
//! all, by this rule:
//!
//! - While a git view on screen shows the repository holding the Files pane's
//!   root (on this machine, the pane showing, the repository read once), the
//!   engine lends its runs there
//!   ([`aiden_files::worker::Worker::lend_status`]): a run falling due asks
//!   that repository to refresh instead, and each status read the repository
//!   applies goes back to the engine
//!   ([`aiden_git::repo::RepoSession::worktree_status`]), which sends the
//!   tree its delta as from its own run. The engine's watcher is then the
//!   repository's clock: the git view's periodic poll sits out ([`lent_to`],
//!   `crate::view::git`), and a finished command or window focus asks the
//!   engine, not the repository.
//! - Otherwise the engine runs `git status` itself.
//! - Either way the pane headers in that checkout show the Files root's summary
//!   ([`super::covers`]) instead of reading it themselves.
//!
//! Without the Files pane, the pane headers in a repository a git view
//! keeps reading show that read ([`git_covers`]), so a terminal and a git
//! view on one checkout also cost one run per change.
//!
//! Remote hosts keep their engine's own runs (it runs in their daemon), as
//! does a build without in-process git or engine (a browser tab).

#[cfg(native)]
use std::path::Path;
use std::path::PathBuf;

#[cfg(native)]
use aiden_files::proto::Request;
use aiden_git::repos::Place;

use crate::session::{Session, hosts};

/// The lend's state ([`super::Files::lend`]).
#[derive(Default)]
#[cfg_attr(wasm, allow(dead_code, reason = "a browser tab runs no engine of its own"))]
pub struct Lend {
	/// The repositories on screen in the git views and the Files pane's git
	/// tabs, as they last named them ([`shown`]).
	shown:    Vec<Place>,
	/// The lent repository: the engine's spelling of its root, and the
	/// place the git views open it at.
	to:       Option<(PathBuf, Place)>,
	/// The engine's asks taken ([`aiden_files::worker::Worker::status_asks`]).
	asks:     u64,
	/// The repository's status read last supplied
	/// ([`aiden_git::repo::StatusRead::count`]); `None` before one.
	supplied: Option<u64>,
	/// The last match of a root's repository among [`Self::shown`]: the
	/// repository as the engine spelled it, the shown places then, and the
	/// one that is the same directory.
	matched:  Option<(PathBuf, Vec<Place>, Option<Place>)>,
}

/// Names the repositories on screen in the git views and the Files pane's
/// git tabs (every render of them), then hands the status over again.
pub fn shown(session: &mut Session, roots: &[Place]) {
	let lend = &mut session.files.lend;
	if lend.shown != roots {
		lend.shown = roots.to_vec();
		sync(session);
	}
}

/// The repository the Files engine lends its status runs to, as the git
/// views open it; `None` while it runs them itself.
pub fn lent_to(session: &Session) -> Option<&Place> {
	session.files.lend.to.as_ref().map(|(_, place)| place)
}

/// The repositories git views on screen keep reading, as covers for the
/// pane headers there ([`crate::gitinfo::Cover`]).
///
/// Each on this machine with a status read landed, unfailed, that a file
/// watch keeps fresh ([`crate::gitwatch`]) or that is no older than
/// [`crate::gitinfo::cover_lasts`]; not the lent one, which the Files
/// root's cover already names ([`super::covers`]).
#[cfg(native)]
pub fn git_covers(session: &Session) -> Vec<crate::gitinfo::Cover> {
	let now = web_time::Instant::now();
	let lent = lent_to(session);
	session
		.files
		.lend
		.shown
		.iter()
		.filter(|place| place.host == hosts::LOCAL && Some(*place) != lent)
		.filter_map(|place| {
			let repo = session.repos.get(place)?;
			let read = repo.status_read();
			let at = read.at.filter(|_| !read.failed)?;
			let live = session.gitwatch.covers(place);
			let fresh = now.saturating_duration_since(at) < crate::gitinfo::cover_lasts(read.took);
			(live || fresh).then(|| crate::gitinfo::Cover {
				root: place.root.clone(),
				summary: repo.worktree_summary(),
				reads: read.count,
				live,
			})
		})
		.collect()
}

/// Which repository a local command may need to refresh. The session
/// resolves shell paths and aliases on a worker, not while pumping output.
#[cfg(native)]
pub(crate) fn command_root(files: &super::Files) -> Option<&Path> {
	files
		.root()
		.filter(|root| root.key.host == hosts::LOCAL && files.backend_shown(root.key.host))?
		.repo
		.as_deref()
}

/// Refresh only if the Files pane still shows the same repository.
#[cfg(native)]
pub(crate) fn command_finished(files: &super::Files, root: &Path) {
	if command_root(files) == Some(root) {
		files.send(hosts::LOCAL, Request::Refresh);
	}
}

/// Brings the lend in step with what shows.
///
/// Lends or takes the runs back as the Files root and the git views
/// change, takes the engine's asks to the repository, and gives the engine
/// each status read the repository applied. Cheap when nothing moved;
/// called whenever either side wakes.
pub fn sync(session: &mut Session) {
	#[cfg(native)]
	{
		let target = target(session);
		let files = &mut session.files;
		let lend = &mut files.lend;
		let Some(engine) = files
			.backends
			.iter()
			.find_map(|(host, backend)| match backend {
				super::Backend::Local(worker) if *host == hosts::LOCAL => Some(worker),
				_ => None,
			})
		else {
			lend.to = None;
			return;
		};
		if lend.to != target {
			tracing::debug!(to = ?target.as_ref().map(|(_, place)| &place.root), "files status lent");
			engine.lend_status(target.as_ref().map(|(repo, _)| repo.clone()));
			lend.asks = engine.status_asks();
			lend.supplied = None;
			lend.to = target;
		}
		let Some((repo, place)) = &lend.to else {
			return;
		};
		let asks = engine.status_asks();
		if asks != lend.asks {
			lend.asks = asks;
			session.repos.refresh(place);
		}
		let Some(repository) = session.repos.get(place) else {
			return;
		};
		let read = repository.status_read();
		if lend.supplied == Some(read.count) {
			return;
		}
		lend.supplied = Some(read.count);
		let status = if read.failed {
			Err(String::from("the repository's status read failed"))
		} else {
			Ok(repository.worktree_status())
		};
		engine.supply_status(repo.clone(), status, read.took);
	}
	#[cfg(wasm)]
	let _ = session;
}

/// What the engine should lend its runs to now: the repository holding the
/// shown root, on this machine, when a git view on screen shows it and its
/// first read landed.
#[cfg(native)]
fn target(session: &mut Session) -> Option<(PathBuf, Place)> {
	let files = &mut session.files;
	if !hosts::runs_git_here(hosts::LOCAL) || !files.backend_shown(hosts::LOCAL) {
		return None;
	}
	let root = files.root().filter(|r| r.opened)?;
	let repo = root.repo.clone()?;
	let place = matching(&mut files.lend, &repo)?;
	session.repos.get(&place).filter(|r| r.ready)?;
	Some((repo, place))
}

/// The shown place that is the repository at `repo` (one spelling of its
/// root or another: `/tmp` and `/private/tmp`), matched again only when
/// either side changed.
#[cfg(native)]
fn matching(lend: &mut Lend, repo: &Path) -> Option<Place> {
	if let Some((at, shown, found)) = &lend.matched
		&& at == repo
		&& *shown == lend.shown
	{
		return found.clone();
	}
	let local = || {
		lend
			.shown
			.iter()
			.filter(|p| p.host == aiden_git::repos::LOCAL)
	};
	let found = local().find(|p| p.root == repo).cloned().or_else(|| {
		let real = std::fs::canonicalize(repo).ok()?;
		local()
			.find(|p| std::fs::canonicalize(&p.root).is_ok_and(|r| r == real))
			.cloned()
	});
	lend.matched = Some((repo.to_path_buf(), lend.shown.clone(), found.clone()));
	found
}

#[cfg(all(test, native))]
mod tests {
	use super::*;

	#[test]
	fn a_shown_repository_is_matched_through_another_spelling_of_its_root() {
		let home = tempfile::tempdir().expect("a directory");
		let real = std::fs::canonicalize(home.path()).expect("its real path");
		let repo = real.join("repo");
		std::fs::create_dir(&repo).expect("the repository");
		#[cfg(unix)]
		let link = {
			let link = real.join("link");
			std::os::unix::fs::symlink(&repo, &link).expect("a link");
			link
		};
		#[cfg(not(unix))]
		let link = repo.clone();
		let mut lend = Lend { shown: vec![Place::local(repo.clone())], ..Lend::default() };
		assert_eq!(matching(&mut lend, &link), Some(Place::local(repo.clone())));
		lend.shown = vec![Place::new(1, repo.clone())];
		assert_eq!(matching(&mut lend, &repo), None, "another host's checkout is not this one");
	}
}
