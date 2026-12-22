//! The host clock (`QueryPerformanceCounter`) and the [`Pacer`], the frame
//! clock: a thread that waits for each composition (`DwmFlush`) while frames
//! are wanted and posts one tick per display refresh to the window, like a
//! paused-when-idle `CADisplayLink` (a window timer ticks instead when the OS
//! refuses the thread).

use std::{
	mem, ptr,
	sync::{
		Arc, LazyLock, OnceLock,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	thread::{self, Thread},
	time::Duration,
};

use aiden_thread::{Builder, Qos};
use windows_sys::Win32::{
	Foundation::HWND,
	Graphics::{
		Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
		Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW},
	},
	System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
	UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer},
};

/// The timer procedure of a [`Pacer`] the OS refused its thread: posts the
/// tick message, which is the timer's id.
unsafe extern "system" fn post_tick(hwnd: HWND, _message: u32, id: usize, _time: u32) {
	// SAFETY: posting to a window handle is thread-safe.
	unsafe { PostMessageW(hwnd, id as u32, 0, 0) };
}

/// Refresh interval assumed when the system reports none (60 Hz).
const FALLBACK_PERIOD: f64 = 1.0 / 60.0;

/// `QueryPerformanceCounter` ticks per second.
static FREQUENCY: LazyLock<f64> = LazyLock::new(|| {
	let mut frequency = 0;
	// SAFETY: writes the frequency to a valid `i64`; never fails on Windows XP
	// and later.
	unsafe { QueryPerformanceFrequency(&mut frequency) };
	frequency as f64
});

/// Current time in seconds on the `QueryPerformanceCounter` clock (the
/// clock DWM timing uses).
pub fn now() -> f64 {
	let mut count = 0;
	// SAFETY: writes the counter to a valid `i64`; never fails on Windows XP
	// and later.
	unsafe { QueryPerformanceCounter(&mut count) };
	count as f64 / *FREQUENCY
}

/// The display refresh interval in seconds: DWM's composition rate, else the
/// primary display mode's frequency, else 60 Hz.
pub(super) fn refresh_period() -> f64 {
	// SAFETY: `DWM_TIMING_INFO` is plain data; all-zero is valid.
	let mut timing: DWM_TIMING_INFO = unsafe { mem::zeroed() };
	timing.cbSize = mem::size_of::<DWM_TIMING_INFO>() as u32;
	// SAFETY: a null window asks for the desktop's composition timing (the
	// only accepted value since Windows 8.1); `timing` is sized.
	let composed = unsafe { DwmGetCompositionTimingInfo(ptr::null_mut(), &mut timing) } >= 0;
	if composed && timing.qpcRefreshPeriod > 0 {
		return timing.qpcRefreshPeriod as f64 / *FREQUENCY;
	}
	// SAFETY: `DEVMODEW` is plain data; all-zero is valid.
	let mut mode: DEVMODEW = unsafe { mem::zeroed() };
	mode.dmSize = mem::size_of::<DEVMODEW>() as u16;
	// SAFETY: a null device name means the primary display; `mode` is sized.
	let listed = unsafe { EnumDisplaySettingsW(ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0;
	if listed && mode.dmDisplayFrequency > 1 {
		1.0 / f64::from(mode.dmDisplayFrequency)
	} else {
		FALLBACK_PERIOD
	}
}

/// The frame clock shared by the window's thread and the pacing thread.
pub struct Pacer {
	/// The window ticks are posted to.
	hwnd:    isize,
	/// The message posted per refresh.
	message: u32,
	/// The window wants ticks; the thread parks while this is off.
	wanted:  AtomicBool,
	/// A tick is posted and not yet handled (ticks never pile up).
	posted:  AtomicBool,
	/// The window is gone; the thread exits.
	stopped: AtomicBool,
	/// Refresh interval in seconds (`f64` bits).
	period:  AtomicU64,
	/// User ceiling in Hz (`f64` bits, zero without a cap).
	limit:   AtomicU64,
	/// Host time of the last synchronous resize frame (`f64` bits).
	resized: AtomicU64,
	/// The pacing thread, for unparking.
	thread:  OnceLock<Thread>,
}

impl Pacer {
	/// Starts the (idle) pacing thread for `hwnd`, which receives `message`
	/// once per display refresh while ticks are [wanted](Self::want).
	pub fn start(hwnd: HWND, message: u32) -> Arc<Self> {
		let pacer = Arc::new(Self {
			hwnd: hwnd as isize,
			message,
			wanted: AtomicBool::new(false),
			posted: AtomicBool::new(false),
			stopped: AtomicBool::new(false),
			period: AtomicU64::new(refresh_period().to_bits()),
			limit: AtomicU64::new(0),
			resized: AtomicU64::new(f64::NEG_INFINITY.to_bits()),
			thread: OnceLock::new(),
		});
		let worker = Arc::clone(&pacer);
		match Builder::new("aiden-vsync", Qos::Interactive).spawn(move || worker.run()) {
			Ok(handle) => {
				let _ = pacer.thread.set(handle.thread().clone());
			},
			Err(error) => {
				tracing::warn!(%error, "cannot start the frame pacing thread; ticking from a timer");
			},
		}
		pacer
	}

	/// Turns ticks on or off. Called on the window's thread: without the
	/// pacing thread it arms or ends the window's timer, whose id is the
	/// tick message ([`post_tick`]).
	pub fn want(&self, on: bool) {
		if self.wanted.swap(on, Ordering::AcqRel) == on {
			return;
		}
		let (hwnd, timer) = (self.hwnd as HWND, self.message as usize);
		match self.thread.get() {
			Some(thread) => {
				if on {
					thread.unpark();
				}
			},
			None if on => {
				let ms = (self.period() * 1000.0)
					.round()
					.clamp(1.0, f64::from(u32::MAX)) as u32;
				// SAFETY: arms a timer of this window, on its thread.
				unsafe { SetTimer(hwnd, timer, ms, Some(post_tick)) };
			},
			None => {
				// SAFETY: ends a timer of this window, on its thread.
				unsafe { KillTimer(hwnd, timer) };
			},
		}
	}

	/// The posted tick arrived; the next refresh may post another.
	pub fn ticked(&self) {
		self.posted.store(false, Ordering::Release);
	}

	/// Sets the ceiling; the pacing thread applies it at the next composition.
	pub(super) fn set_frame_limit(&self, hz: Option<f64>) {
		self
			.limit
			.store(hz.unwrap_or_default().to_bits(), Ordering::Relaxed);
	}

	/// Starts frame spacing again from a synchronous resize frame.
	pub(super) fn resized(&self, now: f64) {
		self.resized.store(now.to_bits(), Ordering::Relaxed);
	}

	/// A tick queued before a resize may arrive after the resize drew. Its
	/// frame is still subject to the new spacing from that resize.
	pub(super) fn allows_after_resize(&self, now: f64) -> bool {
		let cap = f64::from_bits(self.limit.load(Ordering::Relaxed));
		if cap <= 0.0 {
			return true;
		}
		let period = self.period();
		let n = crate::refreshes_per_frame(period.recip(), Some(cap));
		let resized = f64::from_bits(self.resized.load(Ordering::Relaxed));
		n == 1 || now >= resized + (f64::from(n) - 0.5) * period
	}

	/// The last measured refresh interval in seconds.
	pub fn period(&self) -> f64 {
		f64::from_bits(self.period.load(Ordering::Relaxed))
	}

	/// Ends the thread (the window is being destroyed).
	pub fn stop(&self) {
		self.stopped.store(true, Ordering::Release);
		if let Some(thread) = self.thread.get() {
			thread.unpark();
		}
	}

	/// Thread body: while ticks are wanted, wait for the next composition and
	/// post a tick unless one is still pending; park otherwise. `DwmFlush`
	/// returning early (composition idle, or no DWM) is padded to a full
	/// refresh so the window never ticks faster than the display.
	fn run(&self) {
		tracing::debug!("frame pacing started");
		let mut last_post = f64::NEG_INFINITY;
		let mut spacing = (0, 0);
		let mut min_interval = 0.0;
		loop {
			if self.stopped.load(Ordering::Acquire) {
				tracing::debug!("frame pacing stopped");
				return;
			}
			if !self.wanted.load(Ordering::Acquire) {
				thread::park();
				// The window may have moved to another display meanwhile.
				self
					.period
					.store(refresh_period().to_bits(), Ordering::Relaxed);
				continue;
			}
			let period = self.period();
			let start = now();
			// SAFETY: no arguments; blocks until the next composition.
			let flushed = unsafe { DwmFlush() } >= 0;
			let finished = now();
			let elapsed = finished - start;
			let tick = if !flushed || elapsed < period / 4.0 {
				thread::sleep(Duration::from_secs_f64((period - elapsed).max(0.0)));
				now()
			} else {
				finished
			};
			let limit = self.limit.load(Ordering::Relaxed);
			if spacing != (limit, period.to_bits()) {
				spacing = (limit, period.to_bits());
				let n = crate::refreshes_per_frame(period.recip(), Some(f64::from_bits(limit)));
				min_interval = if n == 1 {
					0.0
				} else {
					(f64::from(n) - 0.5) * period
				};
			}
			if min_interval > 0.0
				&& tick - last_post.max(f64::from_bits(self.resized.load(Ordering::Relaxed)))
					< min_interval
			{
				continue;
			}
			if !self.posted.swap(true, Ordering::AcqRel) {
				last_post = tick;
				// SAFETY: posting to a window handle is thread-safe.
				let posted = unsafe { PostMessageW(self.hwnd as HWND, self.message, 0, 0) } != 0;
				if !posted {
					tracing::debug!("frame pacing stopped, window gone");
					return;
				}
			}
		}
	}
}
