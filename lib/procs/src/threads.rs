//! Thread counts per process, which sysinfo does not expose.

use std::collections::HashMap;

/// Thread counts of the processes of the last refresh.
pub struct Threads {
	counts: HashMap<u32, u32>,
	/// Path and file buffer for `/proc` reads.
	#[cfg(target_os = "linux")]
	buf:    String,
}

impl Threads {
	pub fn new() -> Self {
		Self {
			counts: HashMap::new(),
			#[cfg(target_os = "linux")]
			buf: String::new(),
		}
	}

	/// Threads of `pid` at the last refresh; `None` when unreadable.
	pub fn get(&self, pid: u32) -> Option<u32> {
		self.counts.get(&pid).copied()
	}

	/// Reads the thread counts of `pids` (`proc_pidinfo` task info; processes we
	/// may not inspect stay unknown).
	#[cfg(target_os = "macos")]
	pub fn refresh(&mut self, pids: impl Iterator<Item = u32>) {
		self.counts.clear();
		let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
		for pid in pids {
			// SAFETY: `proc_taskinfo` is plain old data.
			let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
			// SAFETY: `info` is valid for `size` bytes.
			let got = unsafe {
				libc::proc_pidinfo(
					pid as libc::c_int,
					libc::PROC_PIDTASKINFO,
					0,
					(&raw mut info).cast(),
					size,
				)
			};
			if got == size {
				self.counts.insert(pid, info.pti_threadnum.max(0) as u32);
			}
		}
	}

	/// Reads the thread counts of `pids` (field 20 of `/proc/<pid>/stat`).
	#[cfg(target_os = "linux")]
	pub fn refresh(&mut self, pids: impl Iterator<Item = u32>) {
		self.counts.clear();
		for pid in pids {
			if let Some(count) = stat_threads(&mut self.buf, pid) {
				self.counts.insert(pid, count);
			}
		}
	}

	/// Reads the thread counts of every process (one Toolhelp snapshot).
	#[cfg(windows)]
	pub fn refresh(&mut self, _pids: impl Iterator<Item = u32>) {
		use windows_sys::Win32::{
			Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
			System::Diagnostics::ToolHelp::{
				CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
				TH32CS_SNAPPROCESS,
			},
		};

		self.counts.clear();
		// SAFETY: plain call; the handle is closed below.
		let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
		if snap == INVALID_HANDLE_VALUE {
			return;
		}
		let mut entry =
			PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		// SAFETY: `snap` is a process snapshot and `entry.dwSize` is set.
		let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
		while more {
			self.counts.insert(entry.th32ProcessID, entry.cntThreads);
			// SAFETY: as above.
			more = unsafe { Process32NextW(snap, &mut entry) } != 0;
		}
		// SAFETY: `snap` is a handle we own.
		unsafe { CloseHandle(snap) };
	}

	/// No thread counts on other systems.
	#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
	pub fn refresh(&mut self, _pids: impl Iterator<Item = u32>) {
		self.counts.clear();
	}
}

/// Field 20 (`num_threads`) of `/proc/<pid>/stat`, read through `buf`.
#[cfg(target_os = "linux")]
fn stat_threads(buf: &mut String, pid: u32) -> Option<u32> {
	use std::{fmt::Write, io::Read};

	buf.clear();
	let _ = write!(buf, "/proc/{pid}/stat");
	let mut file = std::fs::File::open(&*buf).ok()?;
	buf.clear();
	file.read_to_string(buf).ok()?;
	// The command name may hold spaces and parentheses; fields resume after the
	// last `)`.
	let rest = &buf[buf.rfind(')')? + 1..];
	// Field 3 (state) is the first after the name; field 20 is 17 further.
	rest.split_ascii_whitespace().nth(17)?.parse().ok()
}
