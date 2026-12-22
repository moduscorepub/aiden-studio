//! Stack samples of a recording profile: the process's own threads,
//! sampled in process.
//!
//! While a profile records ([`crate::profile::start`]), the
//! `aiden-sampler` thread takes, every [`INTERVAL`], the stack of each
//! thread that ran since its previous turn (a thread asleep the whole
//! interval costs nothing and is not sampled), by the system's means
//! ([`Sampler`]):
//!
//! - Apple systems (`apple`): each thread suspended in turn (Mach), its
//!   registers read and its frame-pointer chain walked within its stack;
//!   Apple's ABIs always keep frame pointers.
//! - Linux and Android (`linux`): a signal parks the thread in its handler,
//!   which hands its registers over; the sampler walks the frame-pointer chain
//!   with reads that cannot fault, then lets it go. The workspace builds Linux
//!   code with frame pointers (`.cargo/config.toml`).
//! - Windows (`windows`): each thread suspended in turn, its stack copied and,
//!   once it runs again, the copy unwound by the system's unwind tables
//!   (`RtlVirtualUnwind`), which Windows code always has.
//!
//! A stack is the interrupted instruction's address, then the return
//! addresses outward, at most [`MAX_DEPTH`]. Code without frame pointers
//! (some system libraries) ends a walk early or skips frames. The writer
//! ([`crate::profile`]) names each address once per profile ([`symbol`]): the
//! module it lies in and its offset there, and the symbol where the module
//! has one (the executable's own symbol table, else `dladdr`; a shipped
//! executable has none: its offsets resolve against the build's symbols, as
//! crash reports' frames do).

#[cfg(unix)]
use std::ffi::CStr;
use std::{
	io,
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos};

cfg_select! {
	any(target_os = "macos", target_os = "ios") => {
		mod apple;
		use apple as system;
	},
	any(target_os = "linux", target_os = "android") => {
		mod linux;
		use linux as system;
	},
	windows => {
		mod windows;
		use windows as system;
	},
}

#[cfg(desktop)]
pub(crate) use system::Target;
pub use system::current_tid;

/// How often the sampler takes stacks.
pub const INTERVAL: Duration = Duration::from_millis(1);

/// The most frames a stack keeps, innermost first.
pub const MAX_DEPTH: usize = 256;

/// What [`Target::capture`] took.
#[cfg(desktop)]
#[derive(Debug, Default)]
pub(crate) struct Capture {
	/// How many frames it wrote.
	pub(crate) depth: usize,
	/// What the frames alone do not say: how they were found when the usual
	/// walk could not, or what the system says the thread is doing when it
	/// could not be stopped.
	pub(crate) note:  Option<String>,
}

/// One thread's stack at one instant ([`Samples::stacks`]).
#[derive(Clone, Copy, Debug)]
pub struct Stack {
	/// The thread, as the system numbers it ([`current_tid`]).
	pub tid:   u64,
	/// When ([`crate::profile`]'s clock, ns).
	pub at:    u64,
	/// Where its frames start in [`Samples::frames`].
	pub start: u32,
	/// How many frames it has.
	pub len:   u16,
}

/// Stacks taken and not yet written, and the names of the threads they
/// came from.
#[derive(Debug, Default)]
pub struct Samples {
	/// The stacks, oldest first.
	pub stacks: Vec<Stack>,
	/// Their frames, back to back: the interrupted instruction's address,
	/// then return addresses outward.
	pub frames: Vec<usize>,
	/// Threads first seen, with the name the system gives them.
	pub names:  Vec<(u64, String)>,
}

/// A thread whose stacks are dropped ([`quiet`]); 0 for none.
static QUIET: AtomicU64 = AtomicU64::new(0);

/// Drops the stacks of thread `tid` from now on: the profile writer's, whose
/// work (naming the frames of stacks) is the profiler's, not the process's.
pub fn quiet(tid: u64) {
	QUIET.store(tid, Ordering::Relaxed);
}

impl Samples {
	/// Adds thread `tid`'s stack `frames` (innermost first) taken now.
	pub fn push(&mut self, tid: u64, frames: &[usize]) {
		if frames.is_empty() || tid == QUIET.load(Ordering::Relaxed) {
			return;
		}
		let frames = &frames[..frames.len().min(MAX_DEPTH)];
		let start = u32::try_from(self.frames.len()).unwrap_or(u32::MAX);
		self.frames.extend_from_slice(frames);
		self.stacks.push(Stack {
			tid,
			at: crate::profile::now(),
			start,
			len: u16::try_from(frames.len()).unwrap_or(u16::MAX),
		});
	}

	/// Notes that thread `tid` is called `name`.
	pub fn name(&mut self, tid: u64, name: String) {
		self.names.push((tid, name));
	}

	/// Moves everything in `self` to the end of `into`.
	fn append_to(&mut self, into: &mut Self) {
		let base = u32::try_from(into.frames.len()).unwrap_or(u32::MAX);
		into.stacks.extend(
			self
				.stacks
				.drain(..)
				.map(|stack| Stack { start: stack.start.saturating_add(base), ..stack }),
		);
		into.frames.append(&mut self.frames);
		into.names.append(&mut self.names);
	}

	/// The frames of `stack`.
	pub fn frames_of(&self, stack: &Stack) -> &[usize] {
		let start = stack.start as usize;
		self
			.frames
			.get(start..start + usize::from(stack.len))
			.unwrap_or_default()
	}
}

/// What the sampler took and the writer has not written yet.
static TAKEN: Mutex<Samples> =
	Mutex::new(Samples { stacks: Vec::new(), frames: Vec::new(), names: Vec::new() });

/// Takes what the sampler took since the last call.
pub fn take() -> Samples {
	std::mem::take(&mut *TAKEN.lock())
}

/// The sampler of a recording profile; dropping it stops the thread.
pub struct Running {
	/// Cleared to stop the thread.
	run:    Arc<AtomicBool>,
	/// The thread, joined on drop.
	thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Running {
	fn drop(&mut self) {
		self.run.store(false, Ordering::Relaxed);
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

/// Starts sampling this process's threads every [`INTERVAL`] on a thread
/// of its own.
///
/// # Errors
/// The system refuses what sampling needs (a signal handler, the thread
/// list), or the thread cannot start.
pub fn start() -> io::Result<Running> {
	drop(take());
	let mut sampler = system::Sampler::new()?;
	let run = Arc::new(AtomicBool::new(true));
	let running = Arc::clone(&run);
	let thread = Builder::new("aiden-sampler", Qos::Interactive).spawn(move || {
		let mut batch = Samples::default();
		let mut next = Instant::now();
		while running.load(Ordering::Relaxed) {
			sampler.sample(&mut batch);
			batch.append_to(&mut TAKEN.lock());
			next += INTERVAL;
			let now = Instant::now();
			match next.checked_duration_since(now) {
				Some(wait) => std::thread::sleep(wait),
				// Behind (a long sample, a busy machine): skip the turns
				// missed rather than catch up.
				None => next = now,
			}
		}
	})?;
	Ok(Running { run, thread: Some(thread) })
}

/// Where an address of a stack lies ([`symbol`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
	/// The module's file name (`aiden`, `libsystem_kernel.dylib`).
	pub module: String,
	/// The address minus where the module is loaded.
	pub offset: usize,
	/// The nearest symbol's name, demangled; `None` where the module has no
	/// symbols (a shipped executable).
	pub name:   Option<String>,
}

/// Where `address` lies: its module, its offset there and the name of the
/// symbol it is in, where known. `None` outside every module (generated
/// code, a broken walk).
pub fn symbol(address: usize) -> Option<Symbol> {
	system::symbol(address).map(|mut symbol| {
		symbol.name = symbol.name.map(|name| demangle(&name));
		symbol
	})
}

/// `name` demangled when it is a Rust symbol (legacy or v0, without the
/// hash), else as it is.
fn demangle(name: &str) -> String {
	// Mach-O symbols carry a leading underscore.
	let bare = name
		.strip_prefix('_')
		.filter(|rest| rest.starts_with("_ZN") || rest.starts_with("_R"));
	match rustc_demangle::try_demangle(bare.unwrap_or(name)) {
		Ok(demangled) => format!("{demangled:#}"),
		Err(_) => name.to_owned(),
	}
}

/// [`symbol`] by `dladdr`, for Unix systems: the module's file name and load
/// address, and the nearest exported or local symbol. A shipped executable
/// has neither local symbols nor useful exported ones (`dladdr` would name
/// the nearest exported one, unrelated), so its addresses stay unnamed.
#[cfg(unix)]
fn dladdr_symbol(address: usize) -> Option<Symbol> {
	let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
	// SAFETY: `info` is writable; `dladdr` only reads the loader's tables
	// and fills it.
	let found = unsafe {
		libc::dladdr(std::ptr::without_provenance::<libc::c_void>(address), info.as_mut_ptr())
	};
	if found == 0 {
		return None;
	}
	// SAFETY: `dladdr` succeeded, so it filled `info`.
	let info = unsafe { info.assume_init() };
	let base = info.dli_fbase.addr();
	if base == 0 || address < base {
		return None;
	}
	let module = (!info.dli_fname.is_null())
		// SAFETY: `dladdr` points `dli_fname` at the module's path, a C
		// string the loader keeps while the module is loaded.
		.then(|| unsafe { CStr::from_ptr(info.dli_fname) })
		.map_or_default(module_name);
	let stripped = cfg!(aiden_shipping) && base == crate::image_base();
	let name = (!stripped && !info.dli_sname.is_null()).then(|| {
		// SAFETY: as `dli_fname`, for the symbol's name.
		let name = unsafe { CStr::from_ptr(info.dli_sname) };
		name.to_string_lossy().into_owned()
	});
	Some(Symbol { module, offset: address - base, name })
}

/// The file name of a module's `path` (`libsystem_kernel.dylib`).
#[cfg(unix)]
fn module_name(path: &CStr) -> String {
	let path = path.to_string_lossy();
	path.rsplit('/').next().unwrap_or(&path).to_owned()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rust_symbols_demangle_without_their_hash() {
		assert_eq!(
			demangle("__ZN4core3fmt5write17h0123456789abcdefE"),
			"core::fmt::write",
			"Mach-O legacy"
		);
		assert_eq!(demangle("_ZN4core3fmt5write17h0123456789abcdefE"), "core::fmt::write");
		assert_eq!(demangle("mach_msg2_trap"), "mach_msg2_trap", "C names stay");
	}

	#[test]
	fn appended_stacks_keep_their_frames() {
		let mut first = Samples::default();
		first.push(1, &[10, 11]);
		let mut all = Samples::default();
		first.append_to(&mut all);
		let mut second = Samples::default();
		second.push(2, &[20, 21, 22]);
		second.name(2, String::from("worker"));
		second.append_to(&mut all);
		let frames: Vec<&[usize]> = all.stacks.iter().map(|s| all.frames_of(s)).collect();
		assert_eq!(frames, [&[10, 11][..], &[20, 21, 22][..]]);
		assert_eq!(all.names, [(2, String::from("worker"))]);
		assert!(first.stacks.is_empty() && second.frames.is_empty(), "moved, not copied");
	}
}
