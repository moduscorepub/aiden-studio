//! The `SCStream` of one display: complete frames in BGRA at native
//! resolution go to the [`Sink`] with the rectangles that changed.

use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
	AnyThread, DefinedClass, define_class, msg_send,
	rc::Retained,
	runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_core_foundation::{CFArray, CFDictionary, CGRect};
use objc2_core_graphics::{
	CGDirectDisplayID, CGRectMakeWithDictionaryRepresentation, kCGColorSpaceSRGB,
};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
	CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
	CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
	CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
	kCVReturnSuccess,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString};
use objc2_screen_capture_kit::{
	SCContentFilter, SCDisplay, SCFrameStatus, SCStream, SCStreamConfiguration, SCStreamDelegate,
	SCStreamFrameInfoContentRect, SCStreamFrameInfoDirtyRects, SCStreamFrameInfoScaleFactor,
	SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
};
use parking_lot::Mutex;

use super::{ANSWER, Geometry, Handoff, active_displays, capture_failure, gone};
use crate::{
	Failure, FailureKind, Rect,
	source::{Frame, Sink},
};

/// Frames `ScreenCaptureKit` may hold for us: the one being read, one ready
/// and one being drawn.
const QUEUE_DEPTH: isize = 3;

/// A running `SCStream`. Dropping it stops the stream and waits until no
/// frame handler runs any more.
pub struct Capture {
	/// The stream.
	stream: Retained<SCStream>,
	/// Its output and delegate.
	output: Retained<Output>,
	/// The serial queue frames arrive on.
	queue:  DispatchRetained<DispatchQueue>,
}

// SAFETY: `SCStream` may be started and stopped from any thread (its
// results come through completion handlers on its own queues); `Output` is
// only read through its ivars, which are `Send + Sync`; dispatch queues are
// thread-safe.
#[expect(clippy::non_send_fields_in_send_ty, reason = "see the safety comment")]
unsafe impl Send for Capture {}

impl Capture {
	/// Starts streaming `display` (`id`, `geometry`) into `sink`, waiting
	/// until `ScreenCaptureKit` confirms. `cursor`: frames draw the pointer.
	///
	/// # Errors
	///
	/// [`FailureKind::CapturePermission`] when the person declined capture,
	/// [`FailureKind::DisplayGone`] when the display went away meanwhile,
	/// [`FailureKind::Other`] when the stream cannot start.
	pub fn start(
		display: &SCDisplay,
		id: CGDirectDisplayID,
		geometry: Geometry,
		cursor: bool,
		sink: Sink,
	) -> Result<Self, Failure> {
		let output = Output::new(id, sink);
		let queue = DispatchQueue::new("ca.rbc.aidenstudio.screen.capture", None);
		// SAFETY: the filter, configuration and stream are built as
		// ScreenCaptureKit documents; every setter takes a value of its
		// property's type; the output conforms to both protocols it is
		// registered for and outlives the stream (`Capture` holds both).
		let stream = unsafe {
			let filter = SCContentFilter::initWithDisplay_excludingWindows(
				SCContentFilter::alloc(),
				display,
				&NSArray::<SCWindow>::new(),
			);
			let config = SCStreamConfiguration::new();
			config.setWidth(geometry.width as usize);
			config.setHeight(geometry.height as usize);
			config.setScalesToFit(false);
			config.setPixelFormat(kCVPixelFormatType_32BGRA);
			config.setColorSpaceName(kCGColorSpaceSRGB);
			config.setShowsCursor(cursor);
			config.setMinimumFrameInterval(CMTime::new(1, 60));
			config.setQueueDepth(QUEUE_DEPTH);
			let stream = SCStream::initWithFilter_configuration_delegate(
				SCStream::alloc(),
				&filter,
				&config,
				Some(ProtocolObject::from_ref(&*output)),
			);
			stream
				.addStreamOutput_type_sampleHandlerQueue_error(
					ProtocolObject::from_ref(&*output),
					SCStreamOutputType::Screen,
					Some(&queue),
				)
				.map_err(|error| {
					Failure::new(FailureKind::Other, error.localizedDescription().to_string())
				})?;
			stream
		};
		let capture = Self { stream, output, queue };
		let (tx, rx) = flume::bounded::<Handoff<Option<Retained<NSError>>>>(1);
		let handler = RcBlock::new(move |error: *mut NSError| {
			// SAFETY: the error is a valid object or null for the handler's
			// duration; retaining keeps it past it.
			let _ = tx.try_send(Handoff(unsafe { Retained::retain(error) }));
		});
		// SAFETY: the handler matches the method's block type; the stream
		// copies it.
		unsafe {
			capture
				.stream
				.startCaptureWithCompletionHandler(Some(&handler));
		};
		match rx.recv_timeout(super::ANSWER) {
			Ok(Handoff(None)) => Ok(capture),
			Ok(Handoff(Some(error))) => Err(stop_failure(&error, id)),
			Err(_) => Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("mac.did_not_start"))),
		}
	}
}

impl Drop for Capture {
	fn drop(&mut self) {
		let _span = tracing::debug_span!("screen_capture_stop").entered();
		self.output.ivars().stopping.store(true, Ordering::Relaxed);
		let (tx, rx) = flume::bounded::<()>(1);
		let handler = RcBlock::new(move |_: *mut NSError| {
			let _ = tx.try_send(());
		});
		// SAFETY: the handler matches the method's block type; the stream
		// copies it. Stopping a stream that already stopped answers with an
		// error, which changes nothing here.
		unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&handler)) };
		if rx.recv_timeout(ANSWER).is_err() {
			tracing::warn!("the screen capture did not confirm it stopped");
		}
		// SAFETY: the output was added for this type.
		let _ = unsafe {
			self.stream.removeStreamOutput_type_error(
				ProtocolObject::from_ref(&*self.output),
				SCStreamOutputType::Screen,
			)
		};
		// A frame handler that started before the stream stopped finishes
		// before this returns: the queue is serial.
		self.queue.exec_sync(|| {});
	}
}

/// What the stream's output keeps.
struct OutputIvars {
	/// The shared display.
	display:  CGDirectDisplayID,
	/// Where frames go.
	sink:     Sink,
	/// Set while the stream is being stopped on purpose: no failure then.
	stopping: AtomicBool,
	/// The changed rectangles of the frame being delivered, reused.
	dirty:    Mutex<Vec<Rect>>,
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `Output` does not implement `Drop`; ScreenCaptureKit calls it on the
	//   sample handler queue and its own, and its ivars are `Send + Sync`.
	#[unsafe(super(NSObject))]
	#[ivars = OutputIvars]
	struct Output;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for Output {}

	// SAFETY: the method signature matches `SCStreamOutput`.
	unsafe impl SCStreamOutput for Output {
		#[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
		fn did_output(&self, _stream: &SCStream, buffer: &CMSampleBuffer, kind: SCStreamOutputType) {
			if kind == SCStreamOutputType::Screen {
				self.deliver(buffer);
			}
		}
	}

	// SAFETY: the method signature matches `SCStreamDelegate`.
	unsafe impl SCStreamDelegate for Output {
		#[unsafe(method(stream:didStopWithError:))]
		fn did_stop(&self, _stream: &SCStream, error: &NSError) {
			let ivars = self.ivars();
			if !ivars.stopping.load(Ordering::Relaxed) {
				let failure = stop_failure(error, ivars.display);
				tracing::debug!(kind = ?failure.kind, "screen capture stopped");
				ivars.sink.fail(failure);
			}
		}
	}
);

impl Output {
	/// An output delivering `display`'s frames into `sink`.
	fn new(display: CGDirectDisplayID, sink: Sink) -> Retained<Self> {
		let this = Self::alloc().set_ivars(OutputIvars {
			display,
			sink,
			stopping: AtomicBool::new(false),
			dirty: Mutex::new(Vec::new()),
		});
		// SAFETY: `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Hands a complete frame in `buffer` to the sink; skips idle, blank and
	/// suspended ones (nothing changed, or nothing to show).
	fn deliver(&self, buffer: &CMSampleBuffer) {
		let _span = tracing::trace_span!("screen_frame").entered();
		// SAFETY: a sample buffer of a screen stream carries one attachments
		// dictionary keyed by `SCStreamFrameInfo` strings (CFArray and
		// CFDictionary are toll-free bridged with their Foundation classes).
		let Some(info) = (unsafe { attachments(buffer) }) else {
			return;
		};
		// SAFETY: an immutable ScreenCaptureKit constant.
		let status = info.objectForKey(unsafe { SCStreamFrameInfoStatus });
		if status
			.and_then(|status| status.downcast::<NSNumber>().ok())
			.map(|status| status.integerValue())
			!= Some(SCFrameStatus::Complete.0)
		{
			return;
		}
		// SAFETY: a screen stream's sample buffers hold a pixel buffer.
		let Some(pixels) = (unsafe { buffer.image_buffer() }) else {
			return;
		};
		if CVPixelBufferGetPixelFormatType(&pixels) != kCVPixelFormatType_32BGRA {
			return;
		}
		// SAFETY: the buffer stays locked (readable) until the unlock below.
		if unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) }
			!= kCVReturnSuccess
		{
			return;
		}
		let base = CVPixelBufferGetBaseAddress(&pixels);
		let stride = CVPixelBufferGetBytesPerRow(&pixels);
		let (width, height) = (CVPixelBufferGetWidth(&pixels), CVPixelBufferGetHeight(&pixels));
		if !base.is_null()
			&& stride >= width * 4
			&& let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height))
		{
			// SAFETY: a locked BGRA pixel buffer holds `height` rows of
			// `stride` bytes at its base address.
			let bytes =
				unsafe { std::slice::from_raw_parts(base.cast::<u8>(), stride * height as usize) };
			let mut dirty = self.ivars().dirty.lock();
			dirty.clear();
			// SAFETY: as for the status above.
			unsafe { dirty_rects(&info, width, height, &mut dirty) };
			self
				.ivars()
				.sink
				.frame(&Frame { width, height, stride, pixels: bytes, dirty: &dirty });
		}
		// SAFETY: locked above with the same flags.
		unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
	}
}

/// The frame info of `buffer`.
///
/// # Safety
///
/// `buffer` must come from an `SCStream`.
unsafe fn attachments(
	buffer: &CMSampleBuffer,
) -> Option<Retained<NSDictionary<NSString, AnyObject>>> {
	// SAFETY: the caller's.
	let array = unsafe { buffer.sample_attachments_array(false) }?;
	// SAFETY: `CFArray` is toll-free bridged with `NSArray`; ScreenCaptureKit
	// fills it with one dictionary keyed by strings.
	let array: &NSArray<NSDictionary<NSString, AnyObject>> =
		unsafe { &*std::ptr::from_ref::<CFArray>(&array).cast() };
	array.firstObject()
}

/// Appends the frame's changed rectangles to `out`, in frame px and within
/// `width` × `height`; leaves it empty (all of it may have changed) when the
/// frame says nothing usable.
///
/// `ScreenCaptureKit` reports them in pixels of the captured content: its
/// rectangle (`SCStreamFrameInfoContentRect`, points) times the display's
/// scale (`SCStreamFrameInfoScaleFactor`), which is the frame itself at the
/// native size this stream asks for.
///
/// # Safety
///
/// `info` must be an `SCStream` frame's attachments.
unsafe fn dirty_rects(
	info: &NSDictionary<NSString, AnyObject>,
	width: u32,
	height: u32,
	out: &mut Vec<Rect>,
) {
	// SAFETY: immutable ScreenCaptureKit constants.
	let (dirty_key, content_key, scale_key) = unsafe {
		(SCStreamFrameInfoDirtyRects, SCStreamFrameInfoContentRect, SCStreamFrameInfoScaleFactor)
	};
	let Some(rects) = info.objectForKey(dirty_key) else {
		return;
	};
	let Ok(rects) = rects.downcast::<NSArray>() else {
		return;
	};
	let content = info
		.objectForKey(content_key)
		.and_then(|rect| rect_of(&rect));
	let factor = info
		.objectForKey(scale_key)
		.and_then(|factor| factor.downcast::<NSNumber>().ok())
		.map_or(1.0, |factor| factor.doubleValue());
	let scale = content
		.map(|content| content.size.width * factor)
		.filter(|&pixels| pixels > 0.0)
		.map_or(1.0, |pixels| f64::from(width) / pixels);
	for rect in &rects {
		let Some(rect) = rect_of(&rect) else { continue };
		let x0 = (rect.origin.x * scale).floor().clamp(0.0, f64::from(width));
		let y0 = (rect.origin.y * scale)
			.floor()
			.clamp(0.0, f64::from(height));
		let x1 = ((rect.origin.x + rect.size.width) * scale)
			.ceil()
			.clamp(0.0, f64::from(width));
		let y1 = ((rect.origin.y + rect.size.height) * scale)
			.ceil()
			.clamp(0.0, f64::from(height));
		if x1 > x0 && y1 > y0 {
			#[expect(
				clippy::cast_possible_truncation,
				clippy::cast_sign_loss,
				reason = "clamped to the frame"
			)]
			out.push(Rect {
				x:      x0 as u32,
				y:      y0 as u32,
				width:  (x1 - x0) as u32,
				height: (y1 - y0) as u32,
			});
		}
	}
}

/// The `CGRect` a dictionary representation
/// (`CGRectCreateDictionaryRepresentation`) holds.
fn rect_of(object: &AnyObject) -> Option<CGRect> {
	let dictionary = object.downcast_ref::<NSDictionary>()?;
	let mut rect = CGRect::default();
	// SAFETY: `NSDictionary` is toll-free bridged with `CFDictionary`; `rect`
	// is a valid place to write.
	let ok = unsafe {
		CGRectMakeWithDictionaryRepresentation(
			Some(&*std::ptr::from_ref::<NSDictionary>(dictionary).cast::<CFDictionary>()),
			&raw mut rect,
		)
	};
	ok.then_some(rect)
}

/// What the stream stopping with `error` means: the display went away, the
/// person withdrew consent, or something else.
fn stop_failure(error: &NSError, display: CGDirectDisplayID) -> Failure {
	if !active_displays().contains(&display) {
		return gone();
	}
	capture_failure(error)
}
