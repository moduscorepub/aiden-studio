//! The synthetic recorder: while process monitors sample the synthetic
//! process table ([`aiden_procs::synthetic`], headless runs) the processes
//! shown are not this machine's, so a recording samples nothing real. It
//! samples until it is stopped or its duration runs out, then writes the
//! same profile every time: Aiden's main thread drawing frames, its render
//! thread, its process sampler and an idle runtime worker.

use std::time::{Duration, Instant};

use super::{Error, Meta, folded::Folder, record::Job};

/// How often a waiting recording checks whether it was stopped.
const STEP: Duration = Duration::from_millis(10);

/// The frames every main-thread stack starts with.
const MAIN: &[(&str, &str)] = &[
	("start", "dyld"),
	("main", "aiden"),
	("std::rt::lang_start_internal", "aiden"),
	("aiden::main", "aiden"),
	("aiden_window::app::run", "aiden"),
];

/// The frames every other thread's stack starts with.
const SPAWNED: &[(&str, &str)] = &[
	("thread_start", "libsystem_pthread.dylib"),
	("_pthread_start", "libsystem_pthread.dylib"),
	("aiden_thread::Builder::spawn::{{closure}}", "aiden"),
];

/// A stack's frames: function and binary of each.
type Frames = &'static [(&'static str, &'static str)];

/// The stacks: thread, whether it starts as [`MAIN`] (else [`SPAWNED`]), the
/// frames after that (name, binary) and the samples (one per ms) that caught
/// it.
#[rustfmt::skip]
const STACKS: &[(&str, bool, Frames, u64)] = &[
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden_ui::layout::compute", "aiden"), ("aiden_layout::flex::place", "aiden")], 412),
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden_ui::layout::compute", "aiden"), ("aiden_ui::text::shape", "aiden")], 238),
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden_ui::paint::emit", "aiden"), ("aiden_ui::paint::emit::glyphs", "aiden")], 286),
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden::view::Aiden::tick", "aiden"), ("aiden::view::procs::sync", "aiden"), ("aiden::view::procs::table::arrange", "aiden")], 174),
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden::view::Aiden::tick", "aiden"), ("aiden::view::procs::sync", "aiden"), ("aiden::view::procs::sync_meters", "aiden")], 96),
	("main", true, &[("aiden_window::app::App::frame", "aiden"), ("aiden::view::Aiden::tick", "aiden"), ("aiden::view::terminal::draw", "aiden"), ("aiden_term::grid::Grid::rows", "aiden")], 220),
	("main", true, &[("aiden_window::app::App::wait", "aiden"), ("CFRunLoopRunSpecific", "CoreFoundation"), ("mach_msg2_trap", "libsystem_kernel.dylib")], 574),
	("aiden-render", false, &[("aiden_gpu::renderer::Renderer::run", "aiden"), ("aiden_gpu::renderer::Renderer::encode", "aiden"), ("aiden_gpu::batch::Batch::push", "aiden")], 210),
	("aiden-render", false, &[("aiden_gpu::renderer::Renderer::run", "aiden"), ("aiden_gpu::renderer::Renderer::submit", "aiden"), ("wgpu_core::device::queue::Queue::submit", "aiden")], 380),
	("aiden-render", false, &[("aiden_gpu::renderer::Renderer::run", "aiden"), ("parking_lot::condvar::Condvar::wait", "aiden"), ("psynch_cvwait", "libsystem_kernel.dylib")], 1410),
	("procs", false, &[("aiden_procs::monitor::run", "aiden"), ("aiden_procs::sampler::Sampler::sample", "aiden"), ("sysinfo::System::refresh_processes_specifics", "aiden")], 90),
	("procs", false, &[("aiden_procs::monitor::run", "aiden"), ("parking_lot::condvar::Condvar::wait_until", "aiden"), ("psynch_cvwait", "libsystem_kernel.dylib")], 1910),
	("tokio-runtime-worker", false, &[("tokio::runtime::scheduler::multi_thread::worker::run", "aiden"), ("tokio::runtime::driver::Driver::park", "aiden"), ("kevent", "libsystem_kernel.dylib")], 2000),
];

/// Waits until `job` is stopped or its duration ran out, then writes the
/// synthetic profile to `job.out`.
pub(super) fn record(job: &Job) -> Result<(), Error> {
	if let Some(dir) = job.out.parent() {
		std::fs::create_dir_all(dir)
			.map_err(|err| Error::Failed(format!("{}: {err}", dir.display())))?;
	}
	let _ = job.sleep_until(Instant::now() + job.duration, STEP);
	let mut folder = Folder::new();
	let mut main = 0;
	for &(thread, on_main, frames, samples) in STACKS {
		let base = if on_main { MAIN } else { SPAWNED };
		folder.add(
			thread,
			base
				.iter()
				.chain(frames)
				.map(|&(name, module)| (name, Some(module))),
			samples,
		);
		if on_main {
			main += samples;
		}
	}
	let meta = Meta {
		process: String::from("aiden"),
		pid: job.pid,
		path: Some(String::from("/Applications/Aiden Studio.app/Contents/MacOS/aiden")),
		tool: String::from("synthetic"),
		interval_us: 1000,
		duration_ms: main,
		..Meta::default()
	};
	folder.write(&job.out, &meta).map_err(Error::from)
}
