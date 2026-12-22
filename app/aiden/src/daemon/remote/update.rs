//! `aiden remote update`: brings this machine's system service (`aiden remote
//! install`), or as its user a user's own service (`aiden remote install
//! --user`), to the newest artifactory.rbc.com/artifactory/aiden-release build of its target.
//!
//! Run from the installation the service runs: as root for the system
//! service (`sudo aiden remote update`), as the user for theirs, root's own
//! included (`aiden remote update`, restarting it through their systemd
//! manager or launchd's per-user domain). The build service serves anyone,
//! so it asks without a sign-in. It installs the build as an update does
//! ([`update::install_newest`]: checked, unpacked, swapped in, the programs
//! still running the old build keeping it) and restarts the
//! service if it runs, which tells connected windows: they reconnect at
//! once, and each user's session daemon becomes the new build in place as
//! their first window does ([`super::login`]), every program running on.
//!
//! A Windows host has the user's own service alone: `aiden remote update`
//! updates the installation its sign-in entry runs (`HKCU` `Run` value
//! `ca.rbc.aidenstudio.remote`), wherever this Aiden runs from, and restarts it
//! through its pipe (`control`): asked to stop, then started again
//! detached, as `aiden remote install` starts it.
//!
//! Either service also updates over the link, and starts itself again as
//! the new build (`serve`). A user's own service installs the build a window
//! resolved for its target ([`over_link`], `ClientMsg::Update`), downloading
//! only what the build service's short-lived link names. The system
//! service, root, installs no build a client names: the window asks it to
//! (`ClientMsg::Fetch`, which carries nothing else) and it installs the
//! newest build the build service names, as `sudo aiden remote update` does
//! ([`fetched`]). Whoever may log in may so bring it to the newest build,
//! and to nothing else. Neither knows of Aiden accounts: the build
//! service answers anyone.

#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;
use std::{path::Path, process::ExitCode};

#[cfg(unix)]
use aiden_os::user::Account;

#[cfg(windows)]
use super::install;
#[cfg(unix)]
use super::install::{SYSTEMD_UNIT, launchd_service, user_service_path};
use super::proto::Build;
use crate::update::{self, Install};

/// How long a Windows service asked to stop gets to close its connections
/// and exit.
#[cfg(windows)]
const STOP_WAIT: Duration = Duration::from_secs(10);
/// What `aiden remote update` says once it restarted the service.
fn restarted() -> std::borrow::Cow<'static, str> {
	if cfg!(windows) {
		aiden_i18n::tr!("daemon.remote_update.restarted_1_1")
	} else {
		aiden_i18n::tr!("daemon.remote_update.restarted_1_2")
	}
}
/// What `aiden remote update` says when the service it updated is stopped.
fn stopped() -> std::borrow::Cow<'static, str> {
	if cfg!(windows) {
		aiden_i18n::tr!("daemon.remote_update.stopped_1_1")
	} else {
		aiden_i18n::tr!("daemon.remote_update.stopped_1_2")
	}
}

/// The installation a service running `exe` updates over the link: a
/// packaged build in a folder it may write ([`over_link`] for a user's own
/// service, [`fetched`] for the system service).
pub(super) fn updatable(exe: &Path) -> Option<Install> {
	match update::installation(exe) {
		Ok(install) => Some(install),
		Err(why) => {
			tracing::info!(why = %why, "this service takes no updates over the link");
			None
		},
	}
}

/// Installs `build`, which a window resolved for this service's target,
/// over `install`, reporting bytes downloaded and the build's size:
/// `Ok(true)` once it is in place (the caller starts it in this one's
/// stead), `Ok(false)` when `running` — the commit this service runs — is
/// already that build.
///
/// # Errors
/// The download failed its checks, the package isn't signed like this
/// Aiden (macOS), or the swap failed and was rolled back.
pub(super) fn over_link(
	build: Build,
	install: &Install,
	running: Option<&str>,
	progress: &mut dyn FnMut(u64, u64),
) -> Result<bool, String> {
	let _span = tracing::debug_span!("remote_update_over_link").entered();
	if running == Some(build.commit.as_str()) {
		return Ok(false);
	}
	let offer = update::Offer::from(build);
	tracing::info!(build = %offer.release.label(), bytes = offer.size, "update over the link started");
	update::install_offer(&offer, install, progress)?;
	Ok(true)
}

/// Installs the newest build of this service's target over `install`, as
/// the build service names it: the system service installs as root no
/// build a client names, so the client chooses only when. Reports bytes
/// downloaded and the download's size: `Ok(true)` once the build is in
/// place (the caller starts it in this one's stead), `Ok(false)` when this
/// service runs it already.
///
/// # Errors
/// The build service failed or has no build for this target, the download
/// failed its checks, the package isn't signed like this Aiden (macOS), or
/// the swap failed and was rolled back.
pub(super) fn fetched(
	install: &Install,
	progress: &mut dyn FnMut(u64, u64),
) -> Result<bool, String> {
	let _span = tracing::debug_span!("remote_update_fetched").entered();
	let installed = update::install_newest(
		&update::build_url(),
		install,
		&mut |release, bytes| {
			tracing::info!(build = %release.label(), bytes, "update fetched over the link started");
		},
		progress,
	)?;
	Ok(installed.is_some())
}

/// `aiden remote update`.
pub(super) fn main(args: &[String]) -> ExitCode {
	let _span = tracing::debug_span!("remote_update").entered();
	if !args.is_empty() {
		aiden_trace::errln!("{}", aiden_i18n::tr!("daemon.remote_update.usage_update"));
		return ExitCode::from(2);
	}
	let fail = |message: &str| {
		aiden_trace::errln!(
			"{}",
			aiden_i18n::tr!(
				"daemon.remote_update.update",
				message = aiden_i18n::Arg::display(&message),
			)
		);
		ExitCode::FAILURE
	};
	// This user's own service (root's too), else, as root, the system's.
	#[cfg(unix)]
	let (user, exe) = {
		let user =
			Account::current().is_some_and(|account| user_service_path(&account.home).exists());
		if !user && !aiden_os::user::is_root() {
			return fail(
				"run it as root, as the service runs: sudo aiden remote update (or install your own \
				 with aiden remote install --user)",
			);
		}
		let exe = std::env::current_exe()
			.and_then(|exe| exe.canonicalize())
			.map_err(|e| {
				aiden_i18n::tr!(
					"daemon.remote_update.find_itself",
					e = aiden_i18n::Arg::display(&e),
				)
			});
		(user, exe)
	};
	// The user's own service alone, from the program its sign-in entry runs.
	#[cfg(windows)]
	let (user, exe) = match install::sign_in_command().and_then(|words| words.into_iter().next()) {
		Some(exe) => (true, Ok(std::path::PathBuf::from(exe))),
		None => {
			return fail(
				"Aiden's remote service isn't installed here: set it up with aiden remote install",
			);
		},
	};
	let install = match exe.and_then(|exe| update::installation(&exe)) {
		Ok(install) => install,
		Err(why) => return fail(&why),
	};
	let current =
		format!("{} ({})", crate::VERSION, crate::short_commit(crate::commit().unwrap_or_default()));
	let installed = update::install_newest(
		&update::build_url(),
		&install,
		&mut |release, size| {
			#[expect(clippy::cast_precision_loss, reason = "a size in MB for people")]
			let mb = size as f64 / 1e6;
			aiden_trace::outln!(
				"{}",
				aiden_i18n::tr!(
					"daemon.remote_update.downloading_mb",
					label = aiden_i18n::Arg::display(&release.label()),
					mb = format!("{:.1}", mb),
				)
			);
		},
		&mut |_, _| {},
	);
	match installed {
		Ok(Some(release)) => {
			aiden_trace::outln!(
				"{}",
				aiden_i18n::tr!(
					"daemon.remote_update.installed",
					label = aiden_i18n::Arg::display(&release.label()),
					current = aiden_i18n::Arg::display(&current),
				)
			);
		},
		Ok(None) => {
			aiden_trace::outln!(
				"{}",
				aiden_i18n::tr!(
					"daemon.remote_update.newest_build",
					current = aiden_i18n::Arg::display(&current),
				)
			);
			return ExitCode::SUCCESS;
		},
		Err(why) => return fail(&why),
	}
	match running(user) {
		Ok(false) => aiden_trace::outln!("{}", stopped()),
		Ok(true) => match restart(user) {
			Ok(()) => aiden_trace::outln!("{}", restarted()),
			Err(why) => {
				return fail(&aiden_i18n::tr!(
					"daemon.remote_update.restart_service",
					why = aiden_i18n::Arg::display(&why),
				));
			},
		},
		Err(why) => {
			return fail(&aiden_i18n::tr!(
				"daemon.remote_update.restart_service_run_new_build",
				why = aiden_i18n::Arg::display(&why),
			));
		},
	}
	ExitCode::SUCCESS
}

/// Whether the service (the user's own when `user`) runs (systemd) or is
/// loaded (launchd).
///
/// # Errors
/// The service manager could not be asked.
#[cfg(unix)]
fn running(user: bool) -> Result<bool, String> {
	if cfg!(target_os = "macos") {
		return launchd_service(user.then(aiden_os::user::uid))
			.map(|(_, out)| out.status.success())
			.map_err(|e| format!("launchctl print: {e}"));
	}
	status(systemctl(user, &["is-active", "--quiet"]).stderr(Stdio::null()))
}

/// Whether the user's own service runs, as its pipe says (Windows has no
/// other; `user` is always so).
///
/// # Errors
/// None: the pipe answers or nothing runs.
#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "the service managers elsewhere may not answer")]
fn running(user: bool) -> Result<bool, String> {
	debug_assert!(user, "Windows has no system service");
	Ok(install::user_running())
}

/// Restarts the user's own service (Windows has no other; `user` is
/// always so): asks it through its pipe to stop, which tells connected
/// windows, which reconnect, then starts it again as its sign-in entry
/// says ([`install::start_detached`]), so it runs the program installed
/// there now. Blocks.
///
/// # Errors
/// It runs out of reach (elevated) or did not stop within [`STOP_WAIT`],
/// or did not start again.
#[cfg(windows)]
pub(super) fn restart(user: bool) -> Result<(), String> {
	debug_assert!(user, "Windows has no system service");
	super::control::stop(STOP_WAIT)?;
	install::start_detached()
}

/// Restarts the service: it tells connected windows, which reconnect.
///
/// # Errors
/// The service manager could not be asked, or failed (it said why on
/// standard error).
#[cfg(unix)]
pub(super) fn restart(user: bool) -> Result<(), String> {
	let mut command = if cfg!(target_os = "macos") {
		let (job, _) = launchd_service(user.then(aiden_os::user::uid))
			.map_err(|e| format!("launchctl print: {e}"))?;
		let mut command = Command::new("/bin/launchctl");
		command.args(["kickstart", "-k", &job]);
		command
	} else {
		systemctl(user, &["restart"])
	};
	status(&mut command)?.ok_or_else(|| {
		aiden_i18n::tr!(
			"daemon.remote_update.failed",
			value_1 = aiden_i18n::Arg::display(&(command.get_program().display())),
		)
	})
}

/// The systemd command about the service, through the user's manager for their
/// own unit.
#[cfg(unix)]
fn systemctl(user: bool, args: &[&str]) -> Command {
	let mut command = Command::new("systemctl");
	if user {
		command.arg("--user");
	}
	command.args(args).arg(SYSTEMD_UNIT);
	command
}

/// Runs `command` without input or output: whether it succeeded.
///
/// # Errors
/// It could not start.
#[cfg(unix)]
fn status(command: &mut Command) -> Result<bool, String> {
	command
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.status()
		.map(|s| s.success())
		.map_err(|e| format!("{}: {e}", command.get_program().display()))
}
