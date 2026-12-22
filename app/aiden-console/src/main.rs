//! `aiden.com`: Aiden's console launcher on Windows. `aiden.exe` is a
//! GUI-subsystem program (launching Aiden opens no console window), and
//! cmd and PowerShell neither wait for such a program nor hand it their
//! console. This console-subsystem program, installed as `aiden.com` beside
//! `aiden.exe`, is what a typed `aiden` runs (`PATHEXT` lists `.COM` before
//! `.EXE`): it runs the `aiden.exe` beside it with the same arguments and
//! this console's standard handles, waits for it and exits with its code,
//! so `aiden ls` prints where it was typed and `aiden open --wait` blocks.
//! `aiden.exe` runs in a job that ends it when the launcher ends (Ctrl+C, the
//! console closing); what it starts itself (the session daemon, windows)
//! leaves the job and keeps running.
//!
//! A `aiden` typed outside a console (Explorer's address bar, Run) gets no
//! console to wait in (`alone`): Windows 11 24H2 and later start the
//! launcher without one (its manifest's `detached` console allocation
//! policy, `build.rs`), older Windows open one for it alone, which it lets
//! go of at once so the window closes. It then starts `aiden.exe` and
//! returns without waiting.
//!
//! `aiden.exe` learns how it was started from `AIDEN_CONSOLE_LAUNCHER` (named
//! again in `app/aiden/src/main.rs`): either way a window launch (`aiden`,
//! `aiden DIR`) is a typed `aiden`, which opens a tab in the current
//! directory; one the launcher waits for first restarts itself outside the
//! job and returns at once.
//!
//! On other platforms `aiden` is a console program already and this
//! launcher only says so.

use std::io::Write as _;

use aiden_i18n::tr;

mod i18n;

#[cfg(windows)]
fn main() {
	let code = run().unwrap_or_else(|error| {
		let _ = writeln!(
			std::io::stderr(),
			"{}",
			tr!("error.launch", command = "aiden", reason = error.to_string())
		);
		1
	});
	std::process::exit(code);
}

/// Set on the `aiden.exe` the launcher starts: [`WAITED`] or [`DETACHED`].
#[cfg(windows)]
const LAUNCHER_ENV: &str = "AIDEN_CONSOLE_LAUNCHER";
/// [`LAUNCHER_ENV`] on a `aiden.exe` the launcher waits for in its console.
#[cfg(windows)]
const WAITED: &str = "waited";
/// [`LAUNCHER_ENV`] on a `aiden.exe` nobody waits for.
#[cfg(windows)]
const DETACHED: &str = "detached";

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
	let _ = writeln!(std::io::stderr(), "{}", unsupported_platform());
	std::process::ExitCode::FAILURE
}

#[cfg(any(not(windows), test))]
fn unsupported_platform() -> String {
	tr!(
		"error.unsupported_platform",
		launcher = "aiden-console",
		app = "Aiden",
		executable = "aiden.com",
		command = "aiden"
	)
}

/// Runs the `aiden.exe` beside this launcher with its arguments: in a
/// console with its standard handles, waiting for its exit code; [`alone`],
/// without the console (closing it) and without waiting (0).
///
/// # Errors
/// Finding this launcher, starting `aiden.exe` or waiting for it failed.
#[cfg(windows)]
fn run() -> std::io::Result<i32> {
	use std::process::{Command, Stdio};

	use windows_sys::Win32::System::Console::FreeConsole;

	let exe = std::env::current_exe()?.with_file_name("aiden.exe");
	let named = |error: std::io::Error| {
		let message =
			tr!("error.executable", path = exe.to_string_lossy(), reason = error.to_string());
		std::io::Error::new(error.kind(), message)
	};
	let mut command = Command::new(&exe);
	command.args(std::env::args_os().skip(1));
	if alone() {
		// First, so a console Windows opened for this launcher closes before
		// `aiden.exe` (a far larger image) starts.
		// SAFETY: no arguments; fails harmlessly without a console.
		unsafe { FreeConsole() };
		command
			.env(LAUNCHER_ENV, DETACHED)
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.map_err(named)?;
		return Ok(0);
	}
	let mut child = command.env(LAUNCHER_ENV, WAITED).spawn().map_err(named)?;
	let _job = kill_on_close(&child);
	// `code` is always there on Windows.
	Ok(child.wait()?.code().unwrap_or(1))
}

/// Whether nobody waits on this launcher in its console: no other process
/// is attached to it (Explorer's address bar, Run or a shortcut started the
/// launcher, which then has no console or one Windows opened for it alone)
/// and every standard handle is that console's or missing. A pipe, a file
/// or `NUL` there means a caller collects the output or waits for the exit
/// code (a program starting `aiden` with a hidden console of its own).
#[cfg(windows)]
fn alone() -> bool {
	use windows_sys::Win32::{
		Foundation::INVALID_HANDLE_VALUE,
		System::Console::{
			GetConsoleMode, GetConsoleProcessList, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
			STD_OUTPUT_HANDLE,
		},
	};

	let mut attached = [0_u32; 2];
	// SAFETY: a buffer of `attached.len()` process ids; 0 without a console,
	// the number attached (which may exceed the buffer) otherwise.
	let count = unsafe { GetConsoleProcessList(attached.as_mut_ptr(), attached.len() as u32) };
	count <= 1
		&& [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
			.into_iter()
			.all(|which| {
				// SAFETY: one of the three standard handle ids.
				let handle = unsafe { GetStdHandle(which) };
				let mut mode = 0;
				handle.is_null()
					|| handle == INVALID_HANDLE_VALUE
					// SAFETY: a handle this process holds and an out-parameter;
					// fails for anything but a console handle.
					|| unsafe { GetConsoleMode(handle, &raw mut mode) } != 0
			})
}

/// A job holding `child` that ends it when the job's last handle (the one
/// returned) closes, which the launcher's exit does however it exits. The
/// processes `child` starts leave the job silently (the session daemon and
/// windows outlive the command that started them); any it started before
/// joining were never in it. `None` when the job can't be set up: `child`
/// then merely outlives an interrupted launcher.
#[cfg(windows)]
fn kill_on_close(child: &std::process::Child) -> Option<std::os::windows::io::OwnedHandle> {
	use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

	use windows_sys::Win32::System::JobObjects::{
		AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
		JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
		JobObjectExtendedLimitInformation, SetInformationJobObject,
	};

	// SAFETY: no attributes, no name.
	let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
	if job.is_null() {
		return None;
	}
	// SAFETY: `job` is a fresh handle this function owns.
	let job = unsafe { OwnedHandle::from_raw_handle(job) };
	let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
	limits.BasicLimitInformation.LimitFlags =
		JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
	// SAFETY: `limits` is the extended limit information the class names,
	// alive for the call; both handles are open.
	let joined = unsafe {
		SetInformationJobObject(
			job.as_raw_handle(),
			JobObjectExtendedLimitInformation,
			(&raw const limits).cast(),
			size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
		) != 0
			&& AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
	};
	joined.then_some(job)
}
