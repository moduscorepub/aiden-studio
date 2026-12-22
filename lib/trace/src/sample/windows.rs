//! Windows: each thread that ran since the last turn is suspended
//! (`SuspendThread`), its registers read (`GetThreadContext`) and its stack
//! copied, and it runs on; the copy is then unwound by the system's unwind
//! tables (`RtlLookupFunctionEntry`, `RtlVirtualUnwind`), which every module
//! carries on x86-64 and ARM64, frame pointers or not. Chromium's Windows
//! sampling profiler works the same way.
//!
//! While a thread is suspended the sampler calls nothing that could wait on
//! it (no allocation, lock or log, and not the unwinder: looking a function
//! up may take the loader's lock): only `GetThreadContext` and
//! `VirtualQuery`, system calls, and a copy of the committed stack between
//! its pointer and its top. In the copy, and in the registers, every address
//! inside the original stack is then moved to the same place in the copy, so
//! the unwinder, which follows saved stack and frame pointers, reads only the
//! copy.

use std::{io, ops::Range, ptr};

use windows_sys::{
	Win32::{
		Foundation::{CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0},
		System::{
			Diagnostics::{
				Debug::{
					CONTEXT, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind,
					UNW_FLAG_NHANDLER,
				},
				ToolHelp::{
					CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
					Thread32Next,
				},
			},
			LibraryLoader::{
				GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
				GetModuleFileNameW, GetModuleHandleExW,
			},
			Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_READWRITE, VirtualQuery},
			Threading::{
				GetCurrentProcessId, GetCurrentThreadId, GetProcessIdOfThread, GetThreadDescription,
				OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
				THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME, THREAD_SYNCHRONIZE,
				WaitForSingleObject,
			},
			WindowsProgramming::QueryThreadCycleTime,
		},
	},
	core::PWSTR,
};

use super::{MAX_DEPTH, Samples, Symbol};

/// How many turns the thread list stays before it is read again.
const REFRESH: u32 = 16;

/// The most of a stack copied, in words (512 KiB): a thread whose stack is
/// deeper gives only its interrupted instruction.
const STACK_WORDS: usize = 512 * 1024 / WORD;

/// A stack word's size.
const WORD: usize = size_of::<usize>();

/// The alignment a stack keeps (both ABIs): the copy keeps the original's
/// offset from it.
const STACK_ALIGN: usize = 16;

/// The registers of a thread, where the system wants them: 16-byte aligned
/// (the x86-64 vector fields' alignment, which `windows-sys` does not
/// declare).
#[repr(C, align(16))]
struct Context(CONTEXT);

/// x86-64's registers.
#[cfg(target_arch = "x86_64")]
mod arch {
	use windows_sys::Win32::System::Diagnostics::Debug::{
		CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64,
	};

	use super::WORD;

	/// What `GetThreadContext` reads: rip and rsp, and the integer
	/// registers.
	pub(super) const FLAGS: u32 = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;

	/// The instruction pointer.
	pub(super) const fn pc(context: &CONTEXT) -> usize {
		context.Rip as usize
	}

	/// The stack pointer.
	pub(super) const fn sp(context: &CONTEXT) -> usize {
		context.Rsp as usize
	}

	/// The integer registers, which may hold stack addresses.
	pub(super) fn registers(context: &mut CONTEXT) -> impl Iterator<Item = &mut u64> {
		[
			&mut context.Rax,
			&mut context.Rcx,
			&mut context.Rdx,
			&mut context.Rbx,
			&mut context.Rsp,
			&mut context.Rbp,
			&mut context.Rsi,
			&mut context.Rdi,
			&mut context.R8,
			&mut context.R9,
			&mut context.R10,
			&mut context.R11,
			&mut context.R12,
			&mut context.R13,
			&mut context.R14,
			&mut context.R15,
		]
		.into_iter()
	}

	/// Unwinds the interrupted function when it has no unwind data, a leaf
	/// (it saves nothing and leaves rsp alone): its return address is at
	/// rsp, in `copy`. `false` when rsp is not in `copy`.
	pub(super) fn leaf(context: &mut CONTEXT, copy: &[usize]) -> bool {
		let ret = sp(context)
			.checked_sub(copy.as_ptr().addr())
			.filter(|offset| offset.is_multiple_of(WORD))
			.and_then(|offset| copy.get(offset / WORD));
		let Some(&ret) = ret else {
			return false;
		};
		context.Rip = ret as u64;
		context.Rsp += WORD as u64;
		true
	}
}

/// ARM64's registers.
#[cfg(target_arch = "aarch64")]
mod arch {
	use windows_sys::Win32::System::Diagnostics::Debug::{
		CONTEXT, CONTEXT_CONTROL_ARM64, CONTEXT_INTEGER_ARM64,
	};

	/// What `GetThreadContext` reads: pc, sp, fp and lr, and x0–x28.
	pub(super) const FLAGS: u32 = CONTEXT_CONTROL_ARM64 | CONTEXT_INTEGER_ARM64;

	/// The instruction pointer.
	pub(super) const fn pc(context: &CONTEXT) -> usize {
		context.Pc as usize
	}

	/// The stack pointer.
	pub(super) const fn sp(context: &CONTEXT) -> usize {
		context.Sp as usize
	}

	/// The integer registers (x0–x28, fp, lr) and sp, which may hold stack
	/// addresses.
	pub(super) fn registers(context: &mut CONTEXT) -> impl Iterator<Item = &mut u64> {
		// SAFETY: both views of the union are the same 31 plain integers.
		let x = unsafe { &mut context.Anonymous.X };
		x.iter_mut().chain(std::iter::once(&mut context.Sp))
	}

	/// Unwinds the interrupted function when it has no unwind data, a leaf
	/// (it saves nothing and leaves sp alone): it returns to lr.
	pub(super) const fn leaf(context: &mut CONTEXT, _copy: &[usize]) -> bool {
		// SAFETY: as in `registers`.
		context.Pc = unsafe { context.Anonymous.Anonymous.Lr };
		true
	}
}

/// The calling thread's system id (`GetCurrentThreadId`).
pub fn current_tid() -> u64 {
	// SAFETY: `GetCurrentThreadId` has no preconditions.
	u64::from(unsafe { GetCurrentThreadId() })
}

/// A single thread to sample on demand, even when it has not run.
pub(crate) struct Target(u32);

impl Target {
	/// Records the calling thread's Windows thread id.
	pub(crate) fn current() -> Self {
		// SAFETY: no preconditions.
		Self(unsafe { GetCurrentThreadId() })
	}

	/// Samples this thread from another thread.
	pub(crate) fn capture(&self, frames: &mut [usize; MAX_DEPTH]) -> super::Capture {
		let access = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION;
		// SAFETY: no preconditions; null when refused or ended.
		let handle = unsafe { OpenThread(access, 0, self.0) };
		if handle.is_null() {
			return super::Capture::default();
		}
		// SAFETY: the handle is open with query access. Never suspend a thread
		// in another process if the original id has since been reused.
		let own = unsafe { GetProcessIdOfThread(handle) == GetCurrentProcessId() };
		let depth = if own {
			capture_stack(handle, &mut Context(CONTEXT::default()), &mut stack_buffer(), frames)
		} else {
			0
		};
		close(handle);
		super::Capture { depth, note: None }
	}
}

/// A thread the sampler knows.
struct Thread {
	/// Its handle (suspend, context, limited query and synchronize access).
	handle: HANDLE,
	/// Its system id.
	tid:    u32,
	/// Its CPU cycles at the last turn.
	cycles: u64,
	/// Turns it stays sampled since its cycles last moved ([`BUSY_TURNS`]).
	busy:   u32,
}

/// How many turns a thread stays sampled after its cycle count last moved:
/// the count may advance only at clock interrupts (every 15.6 ms by
/// default) while the thread runs on, so a busy thread must not drop out
/// between them; one that went idle drops out within this many turns.
const BUSY_TURNS: u32 = 20;

/// The sampler of this process's threads.
pub(super) struct Sampler {
	/// The threads known, with their handles (one each).
	threads: Vec<Thread>,
	/// Turns until the thread list is read again.
	refresh: u32,
	/// The registers of the thread being sampled.
	context: Context,
	/// Its stack's copy, [`STACK_WORDS`] and room to keep its alignment.
	stack:   Box<[usize]>,
	/// One walk's frames.
	frames:  [usize; MAX_DEPTH],
}

#[expect(
	clippy::non_send_fields_in_send_ty,
	reason = "thread handles, owned; see the safety comment"
)]
// SAFETY: the handles are process-wide kernel handles, usable from any
// thread, and the sampler owns them (closed on drop) as it owns its buffers.
unsafe impl Send for Sampler {}

impl Sampler {
	/// A sampler of this process's threads.
	///
	/// # Errors
	/// Never on Windows: threads the system will not open are skipped.
	#[expect(clippy::unnecessary_wraps, reason = "the backend contract: other systems can fail")]
	pub(super) fn new() -> io::Result<Self> {
		Ok(Self {
			threads: Vec::new(),
			refresh: 0,
			context: Context(CONTEXT::default()),
			stack:   stack_buffer(),
			frames:  [0; MAX_DEPTH],
		})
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
		for thread in &mut self.threads {
			if u64::from(thread.tid) == me {
				continue;
			}
			// A count the system does not keep (Wine) leaves every thread
			// sampled.
			match cycles(thread.handle) {
				Some(cycles) if cycles != thread.cycles => {
					thread.cycles = cycles;
					thread.busy = BUSY_TURNS;
				},
				Some(_) => thread.busy = thread.busy.saturating_sub(1),
				None => thread.busy = BUSY_TURNS,
			}
			if thread.busy == 0 {
				continue;
			}
			let depth =
				capture_stack(thread.handle, &mut self.context, &mut self.stack, &mut self.frames);
			out.push(u64::from(thread.tid), &self.frames[..depth]);
		}
	}

	/// Reads the process's thread list: new threads are opened (named in
	/// `out`), ended ones closed.
	fn list(&mut self, out: &mut Samples) {
		// An ended thread's id may already be a new thread's: dropped first.
		self.threads.retain(|thread| {
			// SAFETY: `handle` is open with synchronize access; a zero
			// timeout only polls.
			let ended = unsafe { WaitForSingleObject(thread.handle, 0) } == WAIT_OBJECT_0;
			if ended {
				close(thread.handle);
			}
			!ended
		});
		// SAFETY: no preconditions; it answers a handle or
		// `INVALID_HANDLE_VALUE`.
		let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
		if snapshot == INVALID_HANDLE_VALUE {
			return;
		}
		// SAFETY: no preconditions.
		let pid = unsafe { GetCurrentProcessId() };
		let mut entry =
			THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
		// SAFETY: `snapshot` is a thread snapshot; `entry` is writable and its
		// `dwSize` set, as both require.
		let mut more = unsafe { Thread32First(snapshot, &raw mut entry) } != 0;
		while more {
			let tid = entry.th32ThreadID;
			if entry.th32OwnerProcessID == pid && !self.threads.iter().any(|t| t.tid == tid) {
				self.open(tid, out);
			}
			// SAFETY: as `Thread32First`.
			more = unsafe { Thread32Next(snapshot, &raw mut entry) } != 0;
		}
		close(snapshot);
	}

	/// Opens thread `tid` and names it in `out`; skipped when the system
	/// refuses it.
	fn open(&mut self, tid: u32, out: &mut Samples) {
		let access = THREAD_SUSPEND_RESUME
			| THREAD_GET_CONTEXT
			| THREAD_QUERY_LIMITED_INFORMATION
			| THREAD_SYNCHRONIZE;
		// SAFETY: no preconditions; null when refused or ended.
		let handle = unsafe { OpenThread(access, 0, tid) };
		if handle.is_null() {
			return;
		}
		let cycles = cycles(handle).unwrap_or_default();
		self.threads.push(Thread { handle, tid, cycles, busy: 0 });
		if let Some(name) = description(handle) {
			out.name(u64::from(tid), name);
		}
	}
}

impl Drop for Sampler {
	fn drop(&mut self) {
		for thread in &self.threads {
			close(thread.handle);
		}
	}
}

/// Closes `handle`.
fn close(handle: HANDLE) {
	// SAFETY: `handle` is open and owned by the caller, which forgets it.
	unsafe { CloseHandle(handle) };
}

/// The CPU cycles `thread` has used; `None` when the system cannot tell.
fn cycles(thread: HANDLE) -> Option<u64> {
	let mut cycles = 0;
	// SAFETY: `thread` is open with limited query access; `cycles` is
	// writable.
	(unsafe { QueryThreadCycleTime(thread, &raw mut cycles) } != 0).then_some(cycles)
}

/// The name `thread` was given (`SetThreadDescription`), if any.
fn description(thread: HANDLE) -> Option<String> {
	let mut text: PWSTR = ptr::null_mut();
	// SAFETY: `thread` is open with limited query access; on success the
	// system points `text` at a NUL-terminated string it allocated
	// (`LocalAlloc`), freed below.
	if unsafe { GetThreadDescription(thread, &raw mut text) } < 0 || text.is_null() {
		return None;
	}
	let mut len = 0;
	// SAFETY: `text` is NUL-terminated: the reads stop at its NUL.
	while unsafe { *text.add(len) } != 0 {
		len += 1;
	}
	// SAFETY: `len` units precede the NUL.
	let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
	// SAFETY: `text` came from `GetThreadDescription`, allocated by
	// `LocalAlloc`, and is not used after.
	unsafe { LocalFree(text.cast()) };
	(!name.is_empty()).then_some(name)
}

/// Suspends `thread`, reads its registers into `context` and copies its
/// stack into `buffer` ([`copy_stack`]), and resumes it: where the copy
/// lies in `buffer` (empty when the stack could not be copied); `None` when
/// the thread could not be suspended or read.
fn take(thread: HANDLE, context: &mut Context, buffer: &mut [usize]) -> Option<Range<usize>> {
	// SAFETY: `thread` is open with suspend access and is not the calling
	// thread. Until it is resumed nothing below allocates, locks or logs.
	if unsafe { SuspendThread(thread) } == u32::MAX {
		return None;
	}
	context.0.ContextFlags = arch::FLAGS;
	// SAFETY: `thread` is open with context access; `context` is writable
	// and aligned as required. The call also waits for the suspension,
	// which `SuspendThread` only requests, to take effect.
	let copied = (unsafe { GetThreadContext(thread, &raw mut context.0) } != 0)
		.then(|| copy_stack(arch::sp(&context.0), buffer));
	// SAFETY: suspended just above.
	unsafe { ResumeThread(thread) };
	copied
}

fn stack_buffer() -> Box<[usize]> {
	vec![0; STACK_WORDS + STACK_ALIGN / WORD].into_boxed_slice()
}

/// Captures the interrupted PC and unwinds the stack once the thread resumes.
fn capture_stack(
	thread: HANDLE,
	context: &mut Context,
	stack: &mut [usize],
	frames: &mut [usize; MAX_DEPTH],
) -> usize {
	let Some(copied) = take(thread, context, stack) else {
		return 0;
	};
	if copied.is_empty() {
		frames[0] = arch::pc(&context.0);
		1
	} else {
		let copy = &mut stack[copied];
		rewrite(&mut context.0, copy);
		unwind(&mut context.0, copy, frames)
	}
}

/// Copies the suspended thread's stack from `sp` to its top into `buffer`,
/// at the same offset from [`STACK_ALIGN`] as the original: where the copy
/// lies in `buffer`, empty when `sp` is not in committed read-write memory
/// or the stack is deeper than [`STACK_WORDS`].
fn copy_stack(sp: usize, buffer: &mut [usize]) -> Range<usize> {
	let mut info = MEMORY_BASIC_INFORMATION::default();
	// SAFETY: `info` is writable and its size given; a system call that
	// takes no lock of this process's code.
	let queried = unsafe {
		VirtualQuery(
			ptr::with_exposed_provenance(sp),
			&raw mut info,
			size_of::<MEMORY_BASIC_INFORMATION>(),
		)
	};
	if queried == 0
		|| info.State != MEM_COMMIT
		|| info.Protect & PAGE_GUARD != 0
		|| info.Protect & PAGE_READWRITE == 0
		|| !sp.is_multiple_of(WORD)
	{
		return 0..0;
	}
	// The committed part of a stack is one region, up to the stack's top.
	let top = info.BaseAddress.addr() + info.RegionSize;
	let len = (top - sp) / WORD;
	let start = ((STACK_ALIGN - buffer.as_ptr().addr() % STACK_ALIGN) % STACK_ALIGN
		+ sp % STACK_ALIGN)
		/ WORD;
	let Some(copy) = buffer.get_mut(start..start + len) else {
		return 0..0;
	};
	// SAFETY: `[sp, top)` is committed read-write memory (`VirtualQuery`)
	// of the thread's stack, which stays mapped while the thread is
	// suspended and does not change under the read; `copy` holds `len`
	// words and is not part of it.
	unsafe {
		ptr::copy_nonoverlapping(ptr::with_exposed_provenance::<usize>(sp), copy.as_mut_ptr(), len);
	}
	start..start + len
}

/// Moves every word of `copy` and every integer register of `context` that
/// holds an address in the original stack (from `context`'s stack pointer,
/// `copy.len()` words up) to the same place in `copy`.
fn rewrite(context: &mut CONTEXT, copy: &mut [usize]) {
	let low = arch::sp(context);
	let high = low + copy.len() * WORD;
	let base = copy.as_mut_ptr().expose_provenance();
	let moved = |word: usize| {
		if (low..high).contains(&word) {
			word - low + base
		} else {
			word
		}
	};
	for word in copy.iter_mut() {
		*word = moved(*word);
	}
	for register in arch::registers(context) {
		*register = moved(*register as usize) as u64;
	}
}

/// The frames of the stack `copy` from `context` (rewritten into it): the
/// interrupted instruction, then each caller's return address, while the
/// unwind tables know the code, the stack pointer stays in `copy` and climbs,
/// and the address is not 0.
fn unwind(context: &mut CONTEXT, copy: &[usize], frames: &mut [usize; MAX_DEPTH]) -> usize {
	let low = copy.as_ptr().addr();
	let range = low..low + copy.len() * WORD;
	let mut depth = 0;
	loop {
		let (pc, sp) = (arch::pc(context), arch::sp(context));
		if pc == 0 {
			break;
		}
		frames[depth] = pc;
		depth += 1;
		if depth == MAX_DEPTH || !range.contains(&sp) {
			break;
		}
		let mut base = 0;
		// SAFETY: a lookup in the loaded modules' (and registered) unwind
		// tables; null for code outside them. No thread is suspended.
		let entry = unsafe { RtlLookupFunctionEntry(pc as _, &raw mut base, ptr::null_mut()) };
		if entry.is_null() {
			// Only the interrupted function may lack unwind data (a leaf);
			// a caller without it is code outside every module (generated
			// code), where the walk ends.
			if depth > 1 || !arch::leaf(context, copy) {
				break;
			}
		} else {
			let mut handler = ptr::null_mut();
			let mut frame = 0;
			// SAFETY: `entry` is `pc`'s function in the module loaded at
			// `base`; `context`'s stack addresses point into `copy`, so the
			// unwinder reads the copy and writes only `context`, `handler`
			// and `frame`.
			unsafe {
				RtlVirtualUnwind(
					UNW_FLAG_NHANDLER,
					base,
					pc as _,
					entry,
					context,
					&raw mut handler,
					&raw mut frame,
					ptr::null_mut(),
				)
			};
		}
		// A leaf on ARM64 returns to lr without moving sp; anything else
		// that does not climb loops.
		let next = arch::sp(context);
		if next < sp || (next == sp && arch::pc(context) == pc) {
			break;
		}
	}
	depth
}

/// [`super::symbol`] for Windows: the module and offset, never a name (the
/// symbol files are not here, and `DbgHelp` is not thread-safe).
pub(super) fn symbol(address: usize) -> Option<Symbol> {
	let mut module: HMODULE = ptr::null_mut();
	// SAFETY: with `FROM_ADDRESS` the name argument is an address in the
	// module, not read as a string; with `UNCHANGED_REFCOUNT` no reference
	// is taken; `module` is writable.
	let found = unsafe {
		GetModuleHandleExW(
			GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
			ptr::with_exposed_provenance(address),
			&raw mut module,
		)
	};
	if found == 0 || module.is_null() {
		return None;
	}
	let mut path = [0_u16; 1024];
	// SAFETY: it writes at most `path.len()` units into `path`.
	let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
	let path = String::from_utf16_lossy(&path[..len.min(path.len())]);
	let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
	Some(Symbol { module: file, offset: address - module.addr(), name: None })
}
