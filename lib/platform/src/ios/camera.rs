//! The camera on iOS: an `AVCaptureSession` from the back camera into an
//! `AVCaptureVideoDataOutput`, whose delegate turns each frame it keeps up
//! with (bi-planar 4:2:0, full range) into a
//! [`Frame`](crate::camera::Frame) on a serial queue of its own.
//!
//! The session starts and stops on a second serial queue, since both block
//! until the hardware answers. Buffers come in the sensor's orientation,
//! landscape with the Home button on the right; each frame is turned upright
//! for the interface orientation the window last laid out in
//! ([`set_interface_orientation`]). The permission is `AVCaptureDevice`'s:
//! the app's `Info.plist` must say why it asks (`NSCameraUsageDescription`),
//! or iOS ends the app when it does.

use std::{
	ptr, slice,
	sync::atomic::{AtomicU32, Ordering},
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
	AnyThread, DefinedClass, define_class, msg_send,
	rc::Retained,
	runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_av_foundation::{
	AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
	AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureOutput,
	AVCaptureSession, AVCaptureSessionPreset1280x720, AVCaptureVideoDataOutput,
	AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaType, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
	CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
	CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
	CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
	CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
	kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVReturnSuccess,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use parking_lot::Mutex;

use crate::camera::{CameraConfig, CameraError, Frame, Planes, Sink};

/// Clockwise degrees that turn the back camera's buffers upright in the
/// window's interface orientation; portrait until the window lays out.
static ROTATION: AtomicU32 = AtomicU32::new(90);

/// Takes the window's `UIInterfaceOrientation` each time it lays out;
/// unknown (0) keeps the last one.
pub fn set_interface_orientation(orientation: isize) {
	let rotation = match orientation {
		// Portrait.
		1 => 90,
		// Portrait upside down.
		2 => 270,
		// Landscape, Home button on the right: the sensor's own.
		3 => 0,
		// Landscape, Home button on the left.
		4 => 180,
		_ => return,
	};
	ROTATION.store(rotation, Ordering::Relaxed);
}

/// `AVMediaTypeVideo`.
fn video() -> &'static AVMediaType {
	// SAFETY: an immutable AVFoundation constant, set whenever the framework
	// is loaded.
	unsafe { AVMediaTypeVideo }.expect("AVFoundation defines AVMediaTypeVideo")
}

/// What the user said about the camera so far.
fn status() -> AVAuthorizationStatus {
	// SAFETY: video is one of the two media types the method takes.
	unsafe { AVCaptureDevice::authorizationStatusForMediaType(video()) }
}

pub fn access() -> bool {
	status() == AVAuthorizationStatus::Authorized
}

pub fn request_access(done: impl FnOnce(bool) + Send + 'static) {
	let status = status();
	// Denied or restricted: iOS asks once, then only Settings can change it.
	if status != AVAuthorizationStatus::NotDetermined {
		done(status == AVAuthorizationStatus::Authorized);
		return;
	}
	let done = Mutex::new(Some(done));
	let handler = RcBlock::new(move |granted: Bool| {
		let done = done.lock().take();
		if let Some(done) = done {
			tracing::info!(granted = granted.as_bool(), "camera permission answered");
			done(granted.as_bool());
		}
	});
	// SAFETY: video is one of the two media types the method takes; the
	// handler matches its block type, and AVFoundation copies it.
	unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video(), &handler) };
}

/// The back wide-angle camera, else the system's default one.
fn back_camera() -> Option<Retained<AVCaptureDevice>> {
	// SAFETY: immutable AVFoundation constants of the types the methods
	// take.
	unsafe {
		AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
			AVCaptureDeviceTypeBuiltInWideAngleCamera,
			Some(video()),
			AVCaptureDevicePosition::Back,
		)
		.or_else(|| AVCaptureDevice::defaultDeviceWithMediaType(video()))
	}
}

/// A session handed to the queue that starts and stops it.
struct Session(Retained<AVCaptureSession>);

// SAFETY: an `AVCaptureSession` may be started and stopped from any thread;
// Apple's own samples do so on a serial queue of their own, as here.
#[expect(clippy::non_send_fields_in_send_ty, reason = "see the safety comment")]
unsafe impl Send for Session {}

impl Session {
	/// Starts the session; blocks until it runs or fails.
	fn start(&self) {
		// SAFETY: see `Session`.
		unsafe { self.0.startRunning() };
	}

	/// Stops the session; blocks until it has.
	fn stop(&self) {
		// SAFETY: see `Session`.
		unsafe { self.0.stopRunning() };
	}
}

/// A running camera: its session, the delegate that hands frames to the
/// sink, and the queue that starts and stops the session. (The video
/// output holds the frames' queue.)
pub struct Camera {
	/// The session, running or about to.
	session: Retained<AVCaptureSession>,
	/// The video output's delegate.
	output:  Retained<Output>,
	/// Where the session starts and stops.
	control: DispatchRetained<DispatchQueue>,
}

impl Drop for Camera {
	fn drop(&mut self) {
		// A frame being delivered finishes first; none follows.
		self.output.ivars().sink.lock().take();
		let session = Session(self.session.clone());
		self.control.exec_async(move || {
			session.stop();
			tracing::info!("camera stopped");
		});
	}
}

pub fn open(
	config: CameraConfig,
	sink: impl FnMut(Frame) + Send + 'static,
) -> Result<Camera, CameraError> {
	if !access() {
		return Err(CameraError::Denied);
	}
	let device = back_camera().ok_or(CameraError::NoCamera)?;
	// SAFETY: a capture device; the error comes back as a result.
	let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
		.map_err(|error| CameraError::Failed(error.localizedDescription().to_string()))?;
	let output = Output::new(sink, config);
	let frames = DispatchQueue::new("aiden-platform.camera.frames", None);
	let control = DispatchQueue::new("aiden-platform.camera", None);
	// SAFETY: the session is configured as AVFoundation documents, between
	// begin and commit; every setter takes a value of its property's type
	// (the pixel format key is a `CFString`, toll-free bridged with
	// `NSString`); the delegate outlives the output's use of it (`Camera`
	// holds it) and its queue is serial.
	let session = unsafe {
		let session = AVCaptureSession::new();
		session.beginConfiguration();
		if session.canSetSessionPreset(AVCaptureSessionPreset1280x720) {
			session.setSessionPreset(AVCaptureSessionPreset1280x720);
		}
		if !session.canAddInput(&input) {
			return Err(CameraError::Failed(String::from("the camera's input was refused")));
		}
		session.addInput(&input);
		let data = AVCaptureVideoDataOutput::new();
		let key: &NSString = &*ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast();
		let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
		let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&**format]);
		data.setVideoSettings(Some(&settings));
		data.setAlwaysDiscardsLateVideoFrames(true);
		data.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*output)), Some(&frames));
		if !session.canAddOutput(&data) {
			return Err(CameraError::Failed(String::from("the camera's output was refused")));
		}
		session.addOutput(&data);
		session.commitConfiguration();
		session
	};
	tracing::info!(rotation = ROTATION.load(Ordering::Relaxed), "starting the camera");
	let starting = Session(session.clone());
	control.exec_async(move || starting.start());
	Ok(Camera { session, output, control })
}

/// What the video output's delegate keeps.
struct OutputIvars {
	/// Where frames go, until the camera is dropped.
	sink:   Mutex<Option<Sink>>,
	/// The frames the sink asked for.
	config: CameraConfig,
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `Output` does not implement `Drop`; AVFoundation calls it on the frames
	//   queue, and its ivars are `Send + Sync`.
	#[unsafe(super(NSObject))]
	#[ivars = OutputIvars]
	struct Output;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for Output {}

	// SAFETY: the method signature matches
	// `AVCaptureVideoDataOutputSampleBufferDelegate`.
	unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Output {
		#[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
		fn did_output(
			&self,
			_output: &AVCaptureOutput,
			buffer: &CMSampleBuffer,
			_connection: &AVCaptureConnection,
		) {
			self.deliver(buffer);
		}
	}
);

impl Output {
	/// A delegate handing frames `config` describes to `sink`.
	fn new(sink: impl FnMut(Frame) + Send + 'static, config: CameraConfig) -> Retained<Self> {
		let this =
			Self::alloc().set_ivars(OutputIvars { sink: Mutex::new(Some(Box::new(sink))), config });
		// SAFETY: `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Hands the frame in `buffer` to the sink, upright, cropped and scaled.
	fn deliver(&self, buffer: &CMSampleBuffer) {
		let mut sink = self.ivars().sink.lock();
		let Some(sink) = sink.as_mut() else {
			return;
		};
		// SAFETY: a video data output's sample buffers hold a pixel buffer.
		let Some(pixels) = (unsafe { buffer.image_buffer() }) else {
			return;
		};
		if CVPixelBufferGetPixelFormatType(&pixels) != kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
			|| CVPixelBufferGetPlaneCount(&pixels) < 2
		{
			return;
		}
		// SAFETY: the buffer stays locked (readable) until the unlock below.
		if unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) }
			!= kCVReturnSuccess
		{
			return;
		}
		// SAFETY: locked above.
		let frame = unsafe { frame(&pixels, ROTATION.load(Ordering::Relaxed), self.ivars().config) };
		// SAFETY: locked above with the same flags.
		unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
		if let Some(frame) = frame {
			sink(frame);
		}
	}
}

/// The bi-planar 4:2:0 `pixels` (luma, then interleaved Cb and Cr) as an
/// upright frame `config` describes; `None` when a plane is missing.
///
/// # Safety
/// `pixels` must be locked for reading.
unsafe fn frame(pixels: &CVPixelBuffer, rotation: u32, config: CameraConfig) -> Option<Frame> {
	let plane = |index: usize| {
		let base = CVPixelBufferGetBaseAddressOfPlane(pixels, index);
		let row = CVPixelBufferGetBytesPerRowOfPlane(pixels, index);
		let rows = CVPixelBufferGetHeightOfPlane(pixels, index);
		// SAFETY: a locked buffer's plane holds `rows` rows of `row` bytes at
		// its base address.
		(!base.is_null())
			.then(|| (unsafe { slice::from_raw_parts(base.cast::<u8>(), row * rows) }, row))
	};
	let (y, y_row) = plane(0)?;
	let (uv, uv_row) = plane(1)?;
	let planes = Planes {
		width: u32::try_from(CVPixelBufferGetWidth(pixels)).ok()?,
		height: u32::try_from(CVPixelBufferGetHeight(pixels)).ok()?,
		y,
		y_row,
		u: uv,
		v: uv.get(1..)?,
		uv_row,
		uv_pixel: 2,
	};
	Some(crate::camera::frame(&planes, rotation, config))
}
