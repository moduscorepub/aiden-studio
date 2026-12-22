//! What the stream does not carry: the pointer (its shape, from
//! `NSCursor.currentSystemCursor`, and its position) and changes to the
//! display layout. A thread polls both about 30 times a second and tells the
//! [`Sink`] only what changed; Quartz's display reconfiguration callback
//! wakes it to report a layout change at once.

use std::{
	ffi::c_void,
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
	thread::JoinHandle,
	time::Duration,
};

use flume::RecvTimeoutError;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSCursor;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
	CGBitmapContextCreate, CGColorSpace, CGContext, CGDirectDisplayID, CGDisplayBounds,
	CGDisplayChangeSummaryFlags, CGDisplayCopyDisplayMode, CGDisplayMode,
	CGDisplayRegisterReconfigurationCallback, CGDisplayRemoveReconfigurationCallback, CGError,
	CGEvent, CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use parking_lot::Mutex;
use aiden_color::PremulRgba8;
use aiden_thread::{Builder, Qos};

use super::{Geometry, active_displays, px};
use crate::{Failure, FailureKind, proto::Cursor, source::Sink};

/// How often the pointer is looked at.
const TICK: Duration = Duration::from_millis(33);

/// Ticks between two looks at the display layout without a callback.
const LAYOUT_TICKS: u32 = 30;

/// Follows the pointer and the display layout for one session. Dropping it
/// unregisters its callback and stops its thread before it returns.
pub struct Watch {
	/// Stops the thread (by sending or by being dropped).
	stop:   Option<flume::Sender<()>>,
	/// The thread.
	thread: Option<JoinHandle<()>>,
	/// Its registration with the reconfiguration callback.
	token:  usize,
}

/// Whether `NSCursor.currentSystemCursor` tells the pointer's shape here
/// (macOS may stop answering it); when it does not, frames draw the pointer.
pub fn cursor_supported() -> bool {
	autoreleasepool(|_| {
		#[expect(deprecated, reason = "the only public way to read another process's pointer shape")]
		NSCursor::currentSystemCursor().is_some()
	})
}

impl Watch {
	/// Starts watching `display` (at `geometry`) for `sink`; `shapes`: the
	/// pointer's shape is sent as [`Cursor`]s, else frames draw it.
	///
	/// # Errors
	///
	/// [`FailureKind::Other`] when the thread cannot start.
	pub fn start(
		display: CGDirectDisplayID,
		geometry: Geometry,
		shapes: bool,
		sink: Sink,
	) -> Result<Self, Failure> {
		let poke = Arc::new(AtomicBool::new(false));
		let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
		POKES.lock().push((token, poke.clone()));
		// SAFETY: the callback only reads its token (an integer, not a
		// pointer) and is removed in `Drop` with the same pair.
		let error = unsafe {
			CGDisplayRegisterReconfigurationCallback(
				Some(reconfigured),
				std::ptr::without_provenance_mut(token),
			)
		};
		if error != CGError::Success {
			tracing::debug!(error = error.0, "no display reconfiguration callback");
		}
		let (stop, stopped) = flume::bounded(1);
		// Unregisters again if the thread cannot start.
		let mut watch = Self { stop: Some(stop), thread: None, token };
		let thread = Builder::new("mac-screen-watch", Qos::User)
			.spawn(move || run(display, geometry, shapes, &sink, &stopped, &poke))
			.map_err(|error| {
				Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!("mac.follow_pointer", error = aiden_i18n::Arg::display(&error)),
				)
			})?;
		watch.thread = Some(thread);
		Ok(watch)
	}
}

impl Drop for Watch {
	fn drop(&mut self) {
		// SAFETY: the pair registered in `start`.
		unsafe {
			CGDisplayRemoveReconfigurationCallback(
				Some(reconfigured),
				std::ptr::without_provenance_mut(self.token),
			);
		}
		POKES.lock().retain(|(token, _)| *token != self.token);
		drop(self.stop.take());
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

/// Each running watch's token and the flag that wakes it.
static POKES: Mutex<Vec<(usize, Arc<AtomicBool>)>> = parking_lot::const_mutex(Vec::new());

/// The next watch's token.
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

/// Quartz's display reconfiguration callback: once a change completed,
/// the watch with this token reports the layout.
unsafe extern "C-unwind" fn reconfigured(
	_display: CGDirectDisplayID,
	flags: CGDisplayChangeSummaryFlags,
	token: *mut c_void,
) {
	if flags.contains(CGDisplayChangeSummaryFlags::BeginConfigurationFlag) {
		return;
	}
	let token = token.addr();
	if let Some((_, poke)) = POKES.lock().iter().find(|(id, _)| *id == token) {
		poke.store(true, Ordering::Relaxed);
	}
}

/// The watch's thread: until `stop` closes, sends the pointer's position
/// and shape when they change, and the layout when a callback pokes or a
/// periodic look finds it changed.
fn run(
	display: CGDirectDisplayID,
	geometry: Geometry,
	shapes: bool,
	sink: &Sink,
	stop: &flume::Receiver<()>,
	poke: &AtomicBool,
) {
	let mut at = None;
	let mut shape = None;
	let mut layout = Layout::now();
	let mut tick = 0_u32;
	if !shapes {
		sink.cursor(None);
	}
	loop {
		match stop.recv_timeout(TICK) {
			Err(RecvTimeoutError::Timeout) => {},
			_ => return,
		}
		let _span = tracing::trace_span!("screen_watch").entered();
		autoreleasepool(|_| {
			let now = pointer(display, geometry.scale);
			if at != Some(now) {
				at = Some(now);
				sink.cursor_at(now.x, now.y);
			}
			if shapes {
				let now = cursor_shape(geometry.scale);
				if shape.as_ref() != Some(&now) {
					sink.cursor(now.clone());
					shape = Some(now);
				}
			}
		});
		tick = tick.wrapping_add(1);
		let poked = poke.swap(false, Ordering::Relaxed);
		if poked || tick.is_multiple_of(LAYOUT_TICKS) {
			let now = Layout::now();
			if poked || now != layout {
				layout = now;
				sink.displays_changed();
			}
		}
	}
}

/// Where the pointer is, in `display`'s px (outside its size when the
/// pointer is on another display).
fn pointer(display: CGDirectDisplayID, scale: f64) -> aiden_math::Vec2 {
	let event = CGEvent::new(None);
	let at = CGEvent::location(event.as_deref());
	let origin = CGDisplayBounds(display).origin;
	let at = aiden_math::DVec2::new(at.x, at.y);
	let origin = aiden_math::DVec2::new(origin.x, origin.y);
	((at - origin) * scale).as_vec2()
}

/// The system pointer's shape at `scale` px per point; `None` when macOS
/// does not tell it (hidden, or no answer).
fn cursor_shape(scale: f64) -> Option<Cursor> {
	#[expect(deprecated, reason = "the only public way to read another process's pointer shape")]
	let cursor = NSCursor::currentSystemCursor()?;
	let image = cursor.image();
	let size = image.size();
	let (width, height) = (px(size.width * scale), px(size.height * scale));
	if width == 0 || height == 0 {
		return None;
	}
	let mut rect =
		CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(f64::from(width), f64::from(height)));
	// SAFETY: `rect` is a valid place to read and write; no context or hints.
	let picture = unsafe { image.CGImageForProposedRect_context_hints(&raw mut rect, None, None) }?;
	let (columns, rows) = (width as usize, height as usize);
	let mut premul = vec![PremulRgba8::default(); columns * rows];
	// SAFETY: an immutable CoreGraphics color-space name constant.
	let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
	let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
	// SAFETY: `premul` holds `rows` rows of `columns × 4` bytes and outlives
	// the context, which is dropped before `premul` is read.
	let context = unsafe {
		CGBitmapContextCreate(
			premul.as_mut_ptr().cast(),
			columns,
			rows,
			8,
			columns * 4,
			Some(&space),
			info,
		)
	}?;
	let bounds =
		CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(f64::from(width), f64::from(height)));
	CGContext::draw_image(Some(&context), bounds, Some(&picture));
	drop(context);
	let hotspot = cursor.hotSpot();
	Some(Cursor {
		width,
		height,
		hotspot: [px(hotspot.x * scale).min(width - 1), px(hotspot.y * scale).min(height - 1)],
		rgba: premul
			.iter()
			.flat_map(|pixel| pixel.unpremultiply().0)
			.collect(),
	})
}

/// The active displays, where they are and their modes' sizes: a change
/// is a layout change.
#[derive(Debug, PartialEq)]
struct Layout(Vec<(CGDirectDisplayID, aiden_math::DRect, [usize; 2])>);

impl Layout {
	/// The layout now.
	fn now() -> Self {
		Self(
			active_displays()
				.into_iter()
				.map(|id| {
					let bounds = CGDisplayBounds(id);
					let mode = CGDisplayCopyDisplayMode(id);
					(
						id,
						aiden_math::DRect::new(
							bounds.origin.x,
							bounds.origin.y,
							bounds.size.width,
							bounds.size.height,
						),
						[
							CGDisplayMode::pixel_width(mode.as_deref()),
							CGDisplayMode::pixel_height(mode.as_deref()),
						],
					)
				})
				.collect(),
		)
	}
}
