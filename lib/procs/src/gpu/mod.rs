//! GPU utilization per process and per device, from each platform's own
//! accounting (one module per platform).

use std::collections::HashMap;

// Pure parsing, so its tests run on every host.
#[cfg(any(target_os = "linux", test))]
mod fdinfo;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod none;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::Gpu;
#[cfg(target_os = "macos")]
pub use mac::Gpu;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub use none::Gpu;
#[cfg(windows)]
pub use windows::Gpu;

/// GPU use of one process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
	/// Percent of the GPU since the previous reading.
	pub busy:   Option<f32>,
	/// Bytes of GPU memory attributed.
	pub memory: Option<u64>,
}

/// One GPU reading.
#[derive(Debug, Default)]
pub struct Reading {
	/// Device utilization 0..=100.
	pub device: Option<f32>,
	/// Processes with GPU state.
	pub procs:  HashMap<u32, Usage>,
	/// Usage of the processes missing from `procs`.
	pub rest:   Usage,
	/// Bytes of memory the GPU has in use, where the platform tells.
	pub memory: Option<u64>,
	/// The GPU's cores, where the platform tells.
	pub cores:  Option<u32>,
}

impl Reading {
	/// GPU use of `pid`.
	pub fn usage(&self, pid: u32) -> Usage {
		self.procs.get(&pid).copied().unwrap_or(self.rest)
	}
}
