//! The Windows sandbox: a job object per tab (`Local\<name>`), holding its
//! panes' launchers and everything they start to the tab's ceilings (a hard
//! CPU rate cap, a job-wide memory limit).
//!
//! Each launcher opens the job (making it when it is the first), sets its
//! ceilings again (the tab's may have changed), joins it and runs the
//! program as a child on the pane's console, which the job holds as well.
//! The last launcher to exit closes the job, which ends what is left in it.

use std::{
	io,
	os::windows::{
		ffi::OsStrExt as _,
		io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
	},
	process::{Command, ExitCode},
};

use windows_sys::{
	Win32::{
		Foundation::{FALSE, TRUE},
		System::{
			Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
			JobObjects::{
				AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
				JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT_JOB_MEMORY,
				JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
				JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectCpuRateControlInformation,
				JobObjectExtendedLimitInformation, SetInformationJobObject,
			},
			Threading::GetCurrentProcess,
		},
	},
	core::BOOL,
};

use super::Args;
use crate::limits::Limits;

/// Why the sandbox couldn't be made or the program run in it.
#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
	/// A system call failed.
	#[error("{what}: {source}")]
	Io {
		/// What was being done.
		what:   &'static str,
		/// Why it failed.
		#[source]
		source: io::Error,
	},
}

impl Error {
	/// The launcher's exit code.
	pub(super) const fn code(&self) -> u8 {
		match self {
			Self::Io { .. } => 1,
		}
	}
}

/// `what` failed with `source`.
const fn io(what: &'static str) -> impl FnOnce(io::Error) -> Error {
	move |source| Error::Io { what, source }
}

/// `what` failed with this thread's last error.
fn last_error(what: &'static str) -> Error {
	io(what)(io::Error::last_os_error())
}

/// Runs `args`' program in its tab's job, exiting with its exit code.
pub(super) fn run(args: Args) -> Result<ExitCode, Error> {
	let job = open_job(&args.name)?;
	limit(&job, args.limits)?;
	// SAFETY: both handles are open: the job's, and this process's
	// pseudo-handle.
	if unsafe { AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) } == 0 {
		return Err(last_error("can't join the sandbox's job"));
	}
	// Ctrl+C and Ctrl+Break are the program's (it shares the console); the
	// launcher waits on. A handler, not ignoring them, which the program
	// would inherit.
	// SAFETY: `swallow` is a valid handler for the process's life.
	if unsafe { SetConsoleCtrlHandler(Some(swallow), TRUE) } == 0 {
		return Err(last_error("can't leave Ctrl+C to the program"));
	}
	let status = Command::new(&args.program)
		.args(&args.arguments)
		.status()
		.map_err(io("the program didn't start"))?;
	let code = status.code().unwrap_or(1);
	// An exit code beyond a byte (an NTSTATUS) exits as it is.
	Ok(u8::try_from(code).map_or_else(|_| std::process::exit(code), ExitCode::from))
}

/// Swallows Ctrl+C and Ctrl+Break; leaves other console events (the console
/// closing) to the default handler.
const unsafe extern "system" fn swallow(event: u32) -> BOOL {
	if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
		TRUE
	} else {
		FALSE
	}
}

/// The job `Local\<name>`, made when no launcher of the sandbox has it open.
fn open_job(name: &str) -> Result<OwnedHandle, Error> {
	let name = std::ffi::OsStr::new(&format!("Local\\{name}"))
		.encode_wide()
		.chain([0])
		.collect::<Vec<u16>>();
	// SAFETY: no attributes; `name` is NUL-terminated and alive for the
	// call. An existing job of that name is opened instead.
	let job = unsafe { CreateJobObjectW(std::ptr::null(), name.as_ptr()) };
	if job.is_null() {
		return Err(last_error("can't make the sandbox's job"));
	}
	// SAFETY: a fresh handle this function owns.
	Ok(unsafe { OwnedHandle::from_raw_handle(job) })
}

/// Sets `job`'s ceilings to `limits`, clearing an unset one; the job ends
/// what it holds when its last handle closes.
fn limit(job: &OwnedHandle, limits: Limits) -> Result<(), Error> {
	let mut memory = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
	memory.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
	if let Some(mib) = limits.memory_mib {
		memory.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
		memory.JobMemoryLimit = usize::try_from(u64::from(mib.get()) << 20)
			.map_err(|_| io("the memory limit")(io::ErrorKind::InvalidInput.into()))?;
	}
	set(job, JobObjectExtendedLimitInformation, &memory, "can't set the sandbox's memory limit")?;
	let mut cpu = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
	if let Some(cpus) = limits.cpus {
		cpu.ControlFlags = JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
		cpu.Anonymous.CpuRate = cpu_rate(cpus.get(), logical_cpus());
	}
	set(job, JobObjectCpuRateControlInformation, &cpu, "can't set the sandbox's CPU limit")
}

/// Sets `info` of class `class` on `job`.
fn set<T>(job: &OwnedHandle, class: i32, info: &T, what: &'static str) -> Result<(), Error> {
	let size =
		u32::try_from(size_of::<T>()).map_err(|_| io(what)(io::ErrorKind::InvalidInput.into()))?;
	// SAFETY: `info` is the structure `class` names, alive for the call; the
	// job's handle is open.
	let set = unsafe {
		SetInformationJobObject(job.as_raw_handle(), class, std::ptr::from_ref(info).cast(), size)
	};
	if set == 0 {
		Err(last_error(what))
	} else {
		Ok(())
	}
}

/// This machine's logical CPUs.
fn logical_cpus() -> u32 {
	std::thread::available_parallelism()
		.ok()
		.and_then(|count| u32::try_from(count.get()).ok())
		.unwrap_or(1)
}

/// The job's CPU rate for `cpus` of `logical` CPUs, in hundredths of a
/// percent of the whole machine (1 to 10000).
fn cpu_rate(cpus: u16, logical: u32) -> u32 {
	(u32::from(cpus) * 10_000 / logical.max(1)).clamp(1, 10_000)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The rate is a share of the whole machine, never zero nor above it.
	#[test]
	fn cpu_rates_stay_in_range() {
		assert_eq!(cpu_rate(4, 16), 2500);
		assert_eq!(cpu_rate(1, 20_000), 1);
		assert_eq!(cpu_rate(32, 16), 10_000);
	}
}
