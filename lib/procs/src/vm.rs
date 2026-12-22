//! macOS's virtual memory statistics: what physical memory holds
//! ([`MemoryParts`], as Activity Monitor splits it) and the memory pressure.

use std::ffi::c_void;

use crate::vitals::{MemoryParts, Pressure};

/// Reads `host_statistics64` on the host port it took once (each
/// `mach_host_self` call adds a reference to the port).
pub struct Vm {
	/// The host's name port.
	port: libc::mach_port_t,
	/// Bytes per page, as the statistics count them.
	page: u64,
}

impl Vm {
	/// Takes the host port and the page size.
	pub fn new() -> Self {
		// SAFETY: takes no arguments; returns the host's name port, which
		// stays valid for the process's life.
		#[expect(
			deprecated,
			reason = "libc points at the mach2 crate, which the workspace doesn't carry"
		)]
		// SAFETY: `mach_host_self` takes no arguments and returns this task's host port.
		let port = unsafe { libc::mach_host_self() };
		// SAFETY: `sysconf` reads a constant of the system.
		let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
		Self { port, page: u64::try_from(page).unwrap_or(4096) }
	}

	/// What physical memory holds now; `None` when the kernel won't tell.
	pub fn parts(&self) -> Option<MemoryParts> {
		let mut count = libc::HOST_VM_INFO64_COUNT;
		// SAFETY: a plain C struct of integers, valid zeroed.
		let mut stat: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
		// SAFETY: `stat` has room for `count` integers, as the flavor
		// asks; the kernel writes at most that many and updates `count`.
		let status = unsafe {
			libc::host_statistics64(
				self.port,
				libc::HOST_VM_INFO64,
				(&raw mut stat).cast::<libc::integer_t>(),
				&raw mut count,
			)
		};
		if status != libc::KERN_SUCCESS {
			tracing::debug!(status, "host_statistics64 failed");
			return None;
		}
		let pages = |n: u32| u64::from(n).saturating_mul(self.page);
		let (internal, purgeable) = (stat.internal_page_count, stat.purgeable_count);
		Some(MemoryParts {
			app:        pages(internal.saturating_sub(purgeable)),
			wired:      pages(stat.wire_count),
			compressed: pages(stat.compressor_page_count),
			cached:     pages(stat.external_page_count.saturating_add(purgeable)),
		})
	}
}

/// The memory pressure now (`kern.memorystatus_vm_pressure_level`); `None`
/// when the kernel won't tell.
pub fn pressure() -> Option<Pressure> {
	let mut level: libc::c_int = 0;
	let mut size = size_of::<libc::c_int>();
	// SAFETY: the name is NUL-terminated, and `level` has room for the
	// `int` the entry holds (`size` says so).
	let status = unsafe {
		libc::sysctlbyname(
			c"kern.memorystatus_vm_pressure_level".as_ptr(),
			(&raw mut level).cast::<c_void>(),
			&raw mut size,
			std::ptr::null_mut(),
			0,
		)
	};
	if status != 0 {
		return None;
	}
	// The kernel's levels: 1 normal, 2 warn, 4 critical.
	match level {
		1 => Some(Pressure::Normal),
		2 => Some(Pressure::Elevated),
		4 => Some(Pressure::Critical),
		_ => None,
	}
}
