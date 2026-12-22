//! The window's code block runs.
//!
//! Run on a shell code block in a pane's surface
//! ([`aiden_surface::Output::Run`]) runs its code here, in the folder its
//! `md` node names (`cwd`: `~` the home, a relative path under the pane's
//! folder; one that is no folder here reports so) or else the pane's
//! ([`crate::snippet`]), and what it writes goes back to the block's view as
//! it comes ([`poll`]).
//!
//! Runs happen in this window's process on this machine, so only a pane
//! whose program runs here offers Run ([`here`]): not one on a remote Aiden
//! host, nor a program reached over ssh. A run ends with its pane, its
//! surface's view or its code block ([`forget`]); Stop interrupts it
//! ([`stop`]). Windows, iOS and the browser run nothing: Run reports why.

#[cfg(all(unix, hosts))]
use std::mem;

use aiden_i18n::tr;
use aiden_term::SurfaceId;
use aiden_thread::Wake;
use aiden_surface::{Ran, RunId, Shell};

use super::Aiden;
#[cfg(all(unix, hosts))]
use crate::snippet::{End, Snippet};
use crate::{
	program::Program,
	session::{Session, hosts},
};

/// What a Run asked of a pane that doesn't offer it reports.
/// The window's runs.
#[derive(Default)]
pub struct Runs {
	/// Wakes the window when a run has something to show.
	#[cfg(all(unix, hosts))]
	wake: Wake,
	/// The runs under way.
	#[cfg(all(unix, hosts))]
	jobs: Vec<Job>,
}

/// One run under way.
#[cfg(all(unix, hosts))]
struct Job {
	/// Its pane.
	pane:    u64,
	/// The surface whose code block it runs.
	surface: SurfaceId,
	/// What its view knows it as.
	id:      RunId,
	/// What runs it.
	shell:   Shell,
	/// Its folder's name (the phone's toast names it).
	dir:     String,
	/// The process (dropping it kills it).
	snippet: Snippet,
}

#[cfg(all(unix, hosts))]
impl Job {
	/// Whether it is run `id` of surface `surface` in pane `pane`.
	fn is(&self, pane: u64, surface: SurfaceId, id: RunId) -> bool {
		self.pane == pane && self.surface == surface && self.id == id
	}
}

impl Runs {
	/// Sets the window's wake, which runs call when they have something to
	/// show.
	pub fn set_wake(&mut self, wake: Wake) {
		#[cfg(all(unix, hosts))]
		{
			self.wake = wake;
		}
		#[cfg(not(all(unix, hosts)))]
		let _ = wake;
	}
}

/// Whether pane `pane`'s shell code blocks offer Run
/// ([`aiden_surface::Env::run_code`]): its program runs on this machine,
/// in a directory here, and is not a connection to another one (ssh).
pub fn here(session: &Session, pane: u64) -> bool {
	cfg!(all(unix, hosts))
		&& hosts::on_this_machine(hosts::host_of(pane))
		&& session.pane(pane).is_some_and(|p| {
			p.dir.host.is_none()
				&& p
					.commands
					.running
					.as_ref()
					.is_none_or(|r| Program::of_line(&r.line) != Program::Ssh)
		})
}

/// Starts run `id` of a code block in surface `surface` of pane `pane`.
///
/// `code` with `shell` in folder `named` (its `md` node's `cwd`, resolved
/// against the pane's folder) or the pane's; a pane that doesn't offer Run
/// ([`here`]), or a named folder that isn't one, reports why at once.
pub fn start(
	app: &mut Aiden,
	pane: u64,
	surface: SurfaceId,
	id: RunId,
	shell: Shell,
	code: String,
	named: Option<&str>,
) {
	#[cfg(all(unix, hosts))]
	if here(&app.session, pane)
		&& let Some(base) = app.session.pane(pane).map(|p| p.dir.path.clone())
	{
		let cwd = match named {
			Some(named) => {
				let mut cwd = std::path::PathBuf::new();
				let home = Session::shell_home(hosts::host_of(pane));
				crate::pathlink::resolve(&mut cwd, named, &base, &home);
				if !cwd.is_dir() {
					let why = tr!(
						"stage.runs.no_folder",
						cwd_display = aiden_i18n::Arg::display(&(cwd.display())),
					);
					report(app, pane, surface, id, Ran::Failed(&why));
					return;
				}
				cwd
			},
			None => base,
		};
		tracing::debug!(pane, ?id, ?shell, cwd = %cwd.display(), "running a code block");
		let wake = app.runs.wake.clone();
		let dir = cwd
			.file_name()
			.map_or_else(|| cwd.display().to_string(), |n| n.to_string_lossy().into_owned());
		let snippet = Snippet::start(shell, code, cwd, wake);
		app.runs
			.jobs
			.push(Job { pane, surface, id, shell, dir, snippet });
		super::phone_peek::run_started(app);
		return;
	}
	#[cfg(not(all(unix, hosts)))]
	let _ = (shell, code, named);
	report(app, pane, surface, id, Ran::Failed(&tr!("stage.runs.elsewhere")));
}

/// Interrupts run `id` of surface `surface` of pane `pane` (Stop).
#[cfg_attr(
	not(all(unix, hosts)),
	expect(clippy::missing_const_for_fn, reason = "only a Unix desktop runs code blocks")
)]
pub fn stop(app: &mut Aiden, pane: u64, surface: SurfaceId, id: RunId) {
	#[cfg(all(unix, hosts))]
	if let Some(job) = app.runs.jobs.iter().find(|job| job.is(pane, surface, id)) {
		job.snippet.interrupt();
	}
	#[cfg(not(all(unix, hosts)))]
	let _ = (app, pane, surface, id);
}

/// Ends run `id` of surface `surface` of pane `pane`, whose code block is
/// gone: it is killed and reports nothing more.
#[cfg_attr(
	not(all(unix, hosts)),
	expect(clippy::missing_const_for_fn, reason = "only a Unix desktop runs code blocks")
)]
pub fn forget(app: &mut Aiden, pane: u64, surface: SurfaceId, id: RunId) {
	#[cfg(all(unix, hosts))]
	app.runs.jobs.retain(|job| !job.is(pane, surface, id));
	#[cfg(not(all(unix, hosts)))]
	let _ = (app, pane, surface, id);
}

/// Shows the views what their runs wrote and how they ended.
///
/// One [`Ran::Output`] per run since the last poll, then its end. Runs that
/// ended go, and so do those whose pane or surface view is gone (killing
/// them). True when a view was shown anything: the pane views sync again.
#[cfg_attr(
	not(all(unix, hosts)),
	expect(clippy::missing_const_for_fn, reason = "only a Unix desktop runs code blocks")
)]
pub fn poll(app: &mut Aiden) -> bool {
	#[cfg(all(unix, hosts))]
	{
		if app.runs.jobs.is_empty() {
			return false;
		}
		let phone = super::phone::on(app);
		let Aiden { ui, stage, runs, .. } = app;
		let stage_root = stage.root();
		let mut shown = false;
		runs.jobs.retain_mut(|job| {
			let Some(views) = stage
				.surfaces_only_mut(job.pane)
				.filter(|v| v.mounts(job.surface))
			else {
				tracing::debug!(pane = job.pane, id = ?job.id, "code block run's view is gone");
				return false;
			};
			let drained = job.snippet.drain();
			if !drained.output.is_empty() {
				shown |= views.ran(ui, job.surface, job.id, Ran::Output(&drained.output));
			}
			let Some(end) = drained.end else {
				return true;
			};
			let ran = match &end {
				End::Exited { code, took } => {
					Ran::Exited { code: *code, ms: took.as_secs_f64() * 1000.0 }
				},
				End::Failed(why) => Ran::Failed(why),
			};
			shown |= views.ran(ui, job.surface, job.id, ran);
			if phone {
				let end = super::phone_peek::RunEnd {
					pane:    job.pane,
					surface: job.surface,
					id:      job.id,
					shell:   job.shell,
					dir:     mem::take(&mut job.dir),
					how:     match end {
						End::Exited { code, .. } => super::phone_peek::RunHow::Exited(code),
						End::Failed(why) => super::phone_peek::RunHow::Failed(why),
					},
				};
				// This drain can add enough output to push the footer behind the
				// dock.
				ui.after_for(stage_root, 0.0, move |doc| {
					super::defer(doc, move |app| super::phone_peek::run_ended(app, end));
				});
			}
			false
		});
		shown
	}
	#[cfg(not(all(unix, hosts)))]
	{
		let _ = app;
		false
	}
}

/// Shows surface `surface`'s view of pane `pane` what became of run `id`.
fn report(app: &mut Aiden, pane: u64, surface: SurfaceId, id: RunId, ran: Ran<'_>) {
	let Aiden { ui, stage, .. } = app;
	if let Some(views) = stage.surfaces_only_mut(pane) {
		views.ran(ui, surface, id, ran);
	}
}
