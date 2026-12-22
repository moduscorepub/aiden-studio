//! Apple systems: each thread that ran since the last turn is suspended
//! (Mach `thread_suspend`), its registers read (`thread_get_state`) and its
//! frame-pointer chain walked within its stack, then it runs on. Apple's
//! ABIs keep frame pointers on arm64 and x86-64, so the chain covers system
//! code too.
//!
//! While a thread is suspended the sampler calls nothing that could wait on
//! it (no allocation, lock or log): only Mach calls and plain reads of the
//! suspended stack, bounded by the mapped memory around its stack pointer
//! (`mach_vm_region`) within the stack pthreads gave it: the extent pthreads
//! reports alone can reach pages never mapped (the main thread's, sized by
//! the stack limit).

use std::{
	ffi::{CStr, c_int},
	io,
	mem::MaybeUninit,
};

use libc::{kern_return_t, mach_msg_type_number_t, mach_port_t};

use super::{MAX_DEPTH, Samples, Symbol};

unsafe extern "C" {
	fn thread_suspend(thread: mach_port_t) -> kern_return_t;
	fn thread_resume(thread: mach_port_t) -> kern_return_t;
	fn thread_get_state(
		thread: mach_port_t,
		flavor: c_int,
		state: *mut u32,
		count: *mut mach_msg_type_number_t,
	) -> kern_return_t;
	fn mach_port_deallocate(task: mach_port_t, name: mach_port_t) -> kern_return_t;
	#[cfg(target_os = "macos")]
	fn mach_thread_self() -> mach_port_t;
	fn mach_vm_region(
		task: mach_port_t,
		address: *mut u64,
		size: *mut u64,
		flavor: c_int,
		info: *mut u32,
		count: *mut mach_msg_type_number_t,
		object_name: *mut mach_port_t,
	) -> kern_return_t;
	/// This task's port, set before any code runs and never changed.
	static mach_task_self_: mach_port_t;
}

/// `KERN_SUCCESS`.
const OK: kern_return_t = 0;

/// How many turns the thread list stays before it is read again.
const REFRESH: u32 = 16;

/// Return addresses saved by arm64e system code carry a pointer
/// authentication code above the address bits: masked off.
const ADDRESS_BITS: usize = (1 << 47) - 1;

/// The registers a walk starts from.
struct Regs {
	pc: usize,
	fp: usize,
	sp: usize,
}

/// `ARM_THREAD_STATE64`: x0–x28, fp, lr, sp, pc, cpsr and padding.
#[cfg(target_arch = "aarch64")]
fn regs(thread: mach_port_t) -> Option<Regs> {
	const FLAVOR: c_int = 6;
	let mut state = [0_usize; 34];
	let mut count = 68;
	// SAFETY: `state` holds `count` 32-bit words, the size of the flavor's
	// state, which the kernel fills.
	let kr = unsafe { thread_get_state(thread, FLAVOR, state.as_mut_ptr().cast(), &raw mut count) };
	(kr == OK).then(|| Regs { fp: state[29], sp: state[31], pc: state[32] })
}

/// `x86_THREAD_STATE64`: rax … r15, rip, rflags, cs, fs, gs.
#[cfg(target_arch = "x86_64")]
fn regs(thread: mach_port_t) -> Option<Regs> {
	const FLAVOR: c_int = 4;
	let mut state = [0_usize; 21];
	let mut count = 42;
	// SAFETY: as for arm64: `count` words, the flavor's state.
	let kr = unsafe { thread_get_state(thread, FLAVOR, state.as_mut_ptr().cast(), &raw mut count) };
	(kr == OK).then(|| Regs { fp: state[6], sp: state[7], pc: state[16] })
}

/// The calling thread's system id (`pthread_threadid_np`), which
/// `THREAD_IDENTIFIER_INFO` gives for the sampled ones.
pub fn current_tid() -> u64 {
	let mut tid = 0;
	// SAFETY: a null thread is the calling one; `tid` is writable.
	unsafe { libc::pthread_threadid_np(0, &raw mut tid) };
	tid
}

/// A single thread to sample on demand, even when it has not run.
#[cfg(target_os = "macos")]
pub(crate) struct Target {
	port:  mach_port_t,
	stack: (usize, usize),
}

#[cfg(target_os = "macos")]
impl Target {
	/// Retains the calling thread's Mach port and records its stack bounds.
	pub(crate) fn current() -> Self {
		// SAFETY: both calls identify the calling thread; Mach returns a send
		// right we own.
		let (port, pthread) = unsafe { (mach_thread_self(), libc::pthread_self()) };
		Self { port, stack: stack_extent(pthread) }
	}

	/// Samples this thread from another thread.
	pub(crate) fn capture(&self, frames: &mut [usize; MAX_DEPTH]) -> super::Capture {
		super::Capture { depth: walk_suspended(self.port, self.stack, frames), note: None }
	}
}

#[cfg(target_os = "macos")]
impl Drop for Target {
	fn drop(&mut self) {
		deallocate(self.port);
	}
}

/// A thread the sampler knows.
struct Thread {
	/// Its port in this task.
	port:  mach_port_t,
	/// Its system id.
	tid:   u64,
	/// Its CPU time (ns) at the last turn.
	cpu:   u64,
	/// Its stack's extent, lowest address first: a walk reads only inside.
	stack: (usize, usize),
	/// Whether the last thread list named it.
	seen:  bool,
}

/// The sampler of this task's threads.
pub(super) struct Sampler {
	/// The threads known, with their ports (one reference each).
	threads: Vec<Thread>,
	/// Turns until the thread list is read again.
	refresh: u32,
	/// One walk's frames.
	frames:  [usize; MAX_DEPTH],
}

impl Sampler {
	/// A sampler of this task's threads.
	///
	/// # Errors
	/// Never on Apple systems.
	#[expect(clippy::unnecessary_wraps, reason = "the backend contract: other systems can fail")]
	pub(super) const fn new() -> io::Result<Self> {
		Ok(Self { threads: Vec::new(), refresh: 0, frames: [0; MAX_DEPTH] })
	}

	/// Takes the stack of every thread but the caller that ran since the
	/// last turn into `out`, naming threads seen for the first time.
	pub(super) fn sample(&mut self, out: &mut Samples) {
		if self.refresh == 0 {
			self.refresh = REFRESH;
			self.list(out);
		}
		self.refresh -= 1;
		let me = current_tid();
		for i in 0..self.threads.len() {
			let thread = &mut self.threads[i];
			if thread.tid == me {
				continue;
			}
			let Some(cpu) = extended(thread.port).map(|info| cpu_ns(&info)) else {
				continue;
			};
			if cpu == thread.cpu {
				continue;
			}
			thread.cpu = cpu;
			let (port, stack, tid) = (thread.port, thread.stack, thread.tid);
			let depth = walk_suspended(port, stack, &mut self.frames);
			out.push(tid, &self.frames[..depth]);
		}
	}

	/// Reads the task's thread list: new threads are added (named in
	/// `out`), gone ones dropped.
	fn list(&mut self, out: &mut Samples) {
		let mut list: libc::thread_act_array_t = std::ptr::null_mut();
		let mut count: mach_msg_type_number_t = 0;
		// SAFETY: `task_threads` fills `list` with `count` ports it allocates
		// in this task; both are writable.
		let kr = unsafe { libc::task_threads(task(), &raw mut list, &raw mut count) };
		if kr != OK || list.is_null() {
			return;
		}
		// SAFETY: the kernel wrote `count` ports at `list`.
		let ports = unsafe { std::slice::from_raw_parts(list, count as usize) };
		for thread in &mut self.threads {
			thread.seen = false;
		}
		for &port in ports {
			if let Some(known) = self.threads.iter_mut().find(|t| t.port == port) {
				known.seen = true;
				// One reference per port is enough.
				deallocate(port);
				continue;
			}
			match describe(port) {
				Some((tid, stack, cpu, name)) => {
					self
						.threads
						.push(Thread { port, tid, cpu, stack, seen: true });
					if !name.is_empty() {
						out.name(tid, name);
					}
				},
				None => deallocate(port),
			}
		}
		self.threads.retain(|thread| {
			if !thread.seen {
				deallocate(thread.port);
			}
			thread.seen
		});
		// SAFETY: `list` is the array `task_threads` allocated, `count` ports
		// long.
		unsafe {
			libc::vm_deallocate(task(), list.addr(), count as usize * size_of::<mach_port_t>());
		}
	}
}

impl Drop for Sampler {
	fn drop(&mut self) {
		for thread in &self.threads {
			deallocate(thread.port);
		}
	}
}

/// This task's port.
fn task() -> mach_port_t {
	// SAFETY: `mach_task_self_` is set before any code runs and never changes.
	unsafe { mach_task_self_ }
}

/// Drops this task's reference to `port`.
fn deallocate(port: mach_port_t) {
	// SAFETY: `port` is a name this task holds a reference to.
	unsafe { mach_port_deallocate(task(), port) };
}

/// Thread `port`'s extended info (CPU times, name); `None` once it ended.
fn extended(port: mach_port_t) -> Option<libc::thread_extended_info> {
	let mut info = MaybeUninit::<libc::thread_extended_info>::zeroed();
	let mut count = libc::THREAD_EXTENDED_INFO_COUNT;
	// SAFETY: `info` holds `count` words, the flavor's size.
	let kr = unsafe {
		libc::thread_info(
			port,
			libc::THREAD_EXTENDED_INFO.cast_unsigned(),
			info.as_mut_ptr().cast(),
			&raw mut count,
		)
	};
	// SAFETY: the kernel filled it.
	(kr == OK).then(|| unsafe { info.assume_init() })
}

/// The CPU time (ns, user and system) `info` reports.
const fn cpu_ns(info: &libc::thread_extended_info) -> u64 {
	info.pth_user_time.saturating_add(info.pth_system_time)
}

/// Thread `port`'s system id, stack extent, CPU time and name; `None` once
/// it ended.
fn describe(port: mach_port_t) -> Option<(u64, (usize, usize), u64, String)> {
	let mut ident = MaybeUninit::<libc::thread_identifier_info>::zeroed();
	let mut count = libc::THREAD_IDENTIFIER_INFO_COUNT;
	// SAFETY: as in `extended`, for the identifier flavor.
	let kr = unsafe {
		libc::thread_info(
			port,
			libc::THREAD_IDENTIFIER_INFO.cast_unsigned(),
			ident.as_mut_ptr().cast(),
			&raw mut count,
		)
	};
	if kr != OK {
		return None;
	}
	// SAFETY: the kernel filled it.
	let tid = unsafe { ident.assume_init() }.thread_id;
	// SAFETY: `port` names a thread of this task; for a thread pthreads did
	// not create, it answers null.
	let pthread = unsafe { libc::pthread_from_mach_thread_np(port) };
	let stack = stack_extent(pthread);
	let info = extended(port)?;
	// SAFETY: `pth_name` is a NUL-terminated C string the kernel wrote.
	let name = unsafe { CStr::from_ptr(info.pth_name.as_ptr()) }
		.to_string_lossy()
		.into_owned();
	Some((tid, stack, cpu_ns(&info), name))
}

/// The pthread stack, or unknown for a thread pthreads did not create.
fn stack_extent(pthread: libc::pthread_t) -> (usize, usize) {
	if pthread == 0 {
		return (0, 0);
	}
	// SAFETY: the callers pass the calling pthread or a thread whose Mach port
	// they hold; both functions only read its descriptor.
	let (top, size) = unsafe {
		(libc::pthread_get_stackaddr_np(pthread).addr(), libc::pthread_get_stacksize_np(pthread))
	};
	(top.saturating_sub(size), top)
}

/// Suspends thread `port`, walks its frames within `stack` into `frames`
/// and resumes it: how many frames it wrote (0 when it could not be
/// suspended).
fn walk_suspended(
	port: mach_port_t,
	stack: (usize, usize),
	frames: &mut [usize; MAX_DEPTH],
) -> usize {
	// SAFETY: `port` names a thread of this task. Until it is resumed
	// nothing below allocates, locks or logs.
	if unsafe { thread_suspend(port) } != OK {
		return 0;
	}
	let depth = regs(port).map_or(0, |regs| {
		let mapped = readable(regs.sp);
		let (low, high) = match (mapped, stack) {
			(Some((low, high)), (0, 0)) => (low, high),
			(Some((low, high)), (bottom, top)) => (low.max(bottom), high.min(top)),
			// Not in mapped memory: no frame record can be read.
			(None, _) => (0, 0),
		};
		walk(&regs, (low, high), frames)
	});
	// SAFETY: suspended just above.
	unsafe { thread_resume(port) };
	depth
}

/// The readable mapping holding `address`: its first address and the one
/// past its end. A kernel call: safe while a thread is suspended.
fn readable(address: usize) -> Option<(usize, usize)> {
	/// `VM_REGION_BASIC_INFO_64`, nine words, the protection first.
	const FLAVOR: c_int = 9;
	/// `VM_PROT_READ`.
	const READ: u32 = 1;
	let (mut start, mut size) = (address as u64, 0_u64);
	let mut info = [0_u32; 9];
	let mut count = 9;
	let mut object = 0;
	// SAFETY: every out pointer is writable and `info` holds `count` words.
	let kr = unsafe {
		mach_vm_region(
			task(),
			&raw mut start,
			&raw mut size,
			FLAVOR,
			info.as_mut_ptr(),
			&raw mut count,
			&raw mut object,
		)
	};
	let (start, end) =
		(usize::try_from(start).ok()?, usize::try_from(start.saturating_add(size)).ok()?);
	// The region answered is the first at or above `address`.
	(kr == OK && start <= address && address < end && info[0] & READ != 0).then_some((start, end))
}

/// The frames from `regs`: the interrupted instruction, then each frame
/// record's return address while the chain stays inside `stack` and climbs.
fn walk(regs: &Regs, (low, high): (usize, usize), frames: &mut [usize; MAX_DEPTH]) -> usize {
	frames[0] = regs.pc & ADDRESS_BITS;
	let mut depth = 1;
	let floor = regs.sp.max(low);
	let mut fp = regs.fp;
	while depth < MAX_DEPTH
		&& fp >= floor
		&& fp.is_multiple_of(align_of::<usize>())
		&& fp.saturating_add(2 * size_of::<usize>()) <= high
	{
		let record = std::ptr::with_exposed_provenance::<usize>(fp);
		// SAFETY: the record's two words lie inside the thread's stack, which
		// is mapped while the thread lives (its port is held), and the thread
		// is suspended, so they do not change under the read.
		let (next, ret) = unsafe { (record.read_volatile(), record.add(1).read_volatile()) };
		let ret = ret & ADDRESS_BITS;
		if ret == 0 {
			break;
		}
		frames[depth] = ret;
		depth += 1;
		if next <= fp {
			break;
		}
		fp = next;
	}
	depth
}

/// [`super::symbol`] for Apple systems: the executable's code by its own
/// symbol table ([`executable`]), other modules' by `dladdr`.
pub(super) fn symbol(address: usize) -> Option<Symbol> {
	executable::symbol(address).or_else(|| super::dladdr_symbol(address))
}

/// The executable's own symbol table, sorted once. `dladdr` scans an
/// image's whole table for every address it names: a development build's
/// hundreds of thousands of symbols make that milliseconds an address, and
/// a profile's frames took the writer minutes to name, holding the profile
/// (and the window stopping it) meanwhile.
mod executable {
	use std::{
		ffi::{CStr, c_char},
		sync::LazyLock,
	};

	use crate::sample::{Symbol, module_name};

	unsafe extern "C" {
		/// The Mach-O header of loaded image `index` (0: the executable).
		fn _dyld_get_image_header(index: u32) -> *const u8;
		/// The path of loaded image `index`.
		fn _dyld_get_image_name(index: u32) -> *const c_char;
	}

	/// `MH_MAGIC_64`.
	const MAGIC: u32 = 0xfeed_facf;
	/// `MH_EXECUTE`.
	const EXECUTE: u32 = 0x2;
	/// The size of a `mach_header_64`.
	const HEADER_SIZE: usize = 32;
	/// `LC_SEGMENT_64`.
	const SEGMENT: u32 = 0x19;
	/// `LC_SYMTAB`.
	const SYMTAB: u32 = 0x2;
	/// `N_STAB`: a debugger entry.
	const STAB: u8 = 0xe0;
	/// `N_TYPE`.
	const TYPE: u8 = 0x0e;
	/// `N_SECT`: defined in a section.
	const SECT: u8 = 0x0e;
	/// The size of an `nlist_64`.
	const NLIST_SIZE: usize = 16;

	/// A segment's link-time extent and where it lies in the file.
	struct Segment {
		vmaddr:   usize,
		vmsize:   usize,
		fileoff:  usize,
		filesize: usize,
	}

	/// A symbol of the table.
	struct Function {
		/// Its offset in the executable.
		offset: u32,
		/// Its name's offset in the string table.
		name:   u32,
	}

	/// The executable's symbols in its code.
	struct Table {
		/// By offset.
		functions: Vec<Function>,
		/// The string table, mapped while the process runs.
		names:     &'static [u8],
	}

	/// The loaded executable.
	struct Executable {
		/// Where it is loaded (its header).
		base:   usize,
		/// Its `__TEXT` segment's size: its code lies in `base..base + text`.
		text:   usize,
		/// Its file name.
		module: String,
		/// Its symbols; `None` in a shipped build, which has none.
		table:  Option<Table>,
	}

	/// The executable, read at the first address asked for.
	static EXECUTABLE: LazyLock<Option<Executable>> = LazyLock::new(Executable::read);

	/// Where `address` lies in the executable, with the name of the symbol
	/// it is in; `None` outside the executable's code, or when its tables
	/// do not parse.
	pub(super) fn symbol(address: usize) -> Option<Symbol> {
		EXECUTABLE.as_ref()?.symbol(address)
	}

	/// `N` bytes of `bytes` at `at`.
	fn bytes<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
		bytes.get(at..)?.first_chunk().copied()
	}

	fn u32_at(data: &[u8], at: usize) -> Option<u32> {
		bytes(data, at).map(u32::from_ne_bytes)
	}

	fn u64_at(data: &[u8], at: usize) -> Option<usize> {
		usize::try_from(u64::from_ne_bytes(bytes(data, at)?)).ok()
	}

	/// `len` bytes of memory at `address`.
	///
	/// # Safety
	/// They lie in one of the executable's segments, which dyld maps for as
	/// long as the process runs.
	const unsafe fn mapped(address: usize, len: usize) -> &'static [u8] {
		// SAFETY: the caller's.
		unsafe { std::slice::from_raw_parts(std::ptr::with_exposed_provenance(address), len) }
	}

	impl Executable {
		/// Reads image 0, the executable, where dyld mapped it: its load
		/// commands, then its symbol table; `None` when they do not parse.
		fn read() -> Option<Self> {
			// SAFETY: image 0 is the executable, loaded before any code runs
			// and never unloaded.
			let header = unsafe { _dyld_get_image_header(0) };
			if header.is_null() {
				return None;
			}
			let base = header.addr();
			// SAFETY: a Mach-O header, its load commands right behind it, in
			// the executable's first segment.
			let head = unsafe { mapped(base, HEADER_SIZE) };
			if u32_at(head, 0)? != MAGIC || u32_at(head, 12)? != EXECUTE {
				return None;
			}
			let (count, size) = (u32_at(head, 16)?, usize::try_from(u32_at(head, 20)?).ok()?);
			// SAFETY: as the header's.
			let mut commands = unsafe { mapped(base + HEADER_SIZE, size) };
			let (mut text, mut linkedit, mut symtab) = (None, None, None);
			for _ in 0..count {
				let len = usize::try_from(u32_at(commands, 4)?).ok()?.max(8);
				let (command, rest) = commands.split_at_checked(len)?;
				match u32_at(command, 0)? {
					SEGMENT => {
						let segment = Segment {
							vmaddr:   u64_at(command, 24)?,
							vmsize:   u64_at(command, 32)?,
							fileoff:  u64_at(command, 40)?,
							filesize: u64_at(command, 48)?,
						};
						match command.get(8..24)?.split(|&byte| byte == 0).next()? {
							b"__TEXT" => text = Some(segment),
							b"__LINKEDIT" => linkedit = Some(segment),
							_ => {},
						}
					},
					SYMTAB => symtab = Some(command),
					_ => {},
				}
				commands = rest;
			}
			let text = text?;
			// SAFETY: image 0's path, a C string dyld keeps while it is
			// loaded.
			let path = unsafe { _dyld_get_image_name(0) };
			let module = if path.is_null() {
				String::new()
			} else {
				// SAFETY: as above.
				module_name(unsafe { CStr::from_ptr(path) })
			};
			let table = if cfg!(aiden_shipping) {
				None
			} else {
				Some(Table::read(base, &text, &linkedit?, symtab?)?)
			};
			Some(Self { base, text: text.vmsize, module, table })
		}

		/// Where `address` lies in the executable's code, and its symbol.
		fn symbol(&self, address: usize) -> Option<Symbol> {
			let offset = address
				.checked_sub(self.base)
				.filter(|&offset| offset < self.text)?;
			let name = self.table.as_ref().and_then(|table| table.name(offset));
			Some(Symbol { module: self.module.clone(), offset, name })
		}
	}

	impl Table {
		/// The symbols in `text` of the executable loaded at `base`, from
		/// its `LC_SYMTAB` command `symtab`, whose tables lie in `linkedit`.
		fn read(base: usize, text: &Segment, linkedit: &Segment, symtab: &[u8]) -> Option<Self> {
			let loaded = base.wrapping_sub(text.vmaddr).wrapping_add(linkedit.vmaddr);
			// `len` bytes at file offset `offset`, inside `__LINKEDIT`.
			let linked = |offset: u32, len: usize| {
				let at = usize::try_from(offset)
					.ok()?
					.checked_sub(linkedit.fileoff)?;
				// SAFETY: inside `__LINKEDIT`, mapped while the process runs.
				(at.checked_add(len)? <= linkedit.filesize).then(|| unsafe { mapped(loaded + at, len) })
			};
			let count = usize::try_from(u32_at(symtab, 12)?).ok()?;
			let symbols = linked(u32_at(symtab, 8)?, count.checked_mul(NLIST_SIZE)?)?;
			let names = linked(u32_at(symtab, 16)?, usize::try_from(u32_at(symtab, 20)?).ok()?)?;
			let mut functions: Vec<Function> = symbols
				.as_chunks::<NLIST_SIZE>()
				.0
				.iter()
				.filter_map(|entry| {
					let kind = entry[4];
					if kind & STAB != 0 || kind & TYPE != SECT {
						return None;
					}
					let offset = u64_at(entry, 8)?
						.checked_sub(text.vmaddr)
						.filter(|&offset| offset < text.vmsize)?;
					Some(Function { offset: u32::try_from(offset).ok()?, name: u32_at(entry, 0)? })
				})
				.collect();
			functions.sort_unstable_by_key(|function| function.offset);
			Some(Self { functions, names })
		}

		/// The name of the nearest symbol at or before `offset`, without the
		/// underscore Mach-O puts before C names (as `dladdr` gives it).
		fn name(&self, offset: usize) -> Option<String> {
			let offset = u32::try_from(offset).ok()?;
			let index = self
				.functions
				.partition_point(|function| function.offset <= offset)
				.checked_sub(1)?;
			let name = self
				.names
				.get(usize::try_from(self.functions[index].name).ok()?..)?;
			let name = CStr::from_bytes_until_nul(name).ok()?.to_bytes();
			Some(String::from_utf8_lossy(name.strip_prefix(b"_").unwrap_or(name)).into_owned())
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The executable's own table names its code as `dladdr` does, and
	/// leaves everything else to `dladdr`.
	#[test]
	fn the_executable_table_names_code_as_dladdr_does() {
		let code = [
			(crate::image_base as *const (), "aiden_trace::native::image_base"),
			(crate::profile::now as *const (), "aiden_trace::profile::now"),
			(crate::sample::take as *const (), "aiden_trace::sample::take"),
		];
		for (function, name) in code {
			// A function's entry and an instruction inside it.
			for address in [function.addr(), function.addr() + 4] {
				let ours = crate::sample::symbol(address).expect("the executable's code");
				let theirs = crate::sample::dladdr_symbol(address).expect("a module's code");
				assert_eq!((&ours.module, ours.offset), (&theirs.module, theirs.offset));
				assert_eq!(ours.name.as_deref(), Some(name), "{address:#x}");
			}
		}
		let stack = (&raw const code).addr();
		assert_eq!(executable::symbol(stack), None, "not the executable's code");
	}
}
