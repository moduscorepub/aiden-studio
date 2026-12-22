//! Captures the default output monitor through `PulseAudio` (including
//! `PipeWire`'s Pulse server).

use std::{
	borrow::Cow,
	ffi::{CStr, CString, c_char, c_int, c_void},
	path::Path,
	ptr::{self, NonNull},
	sync::{
		Arc, LazyLock,
		atomic::{AtomicBool, Ordering},
	},
	thread::JoinHandle,
};

use aiden_i18n::tr;
use aiden_thread::{Builder, Qos};

use super::{
	AudioError, Captured, Deliver, SystemCapture, capture_stopped, no_device, start_failure,
};
use crate::{
	app_identity,
	dl::{Library, api},
};

const AUDIO_RATE: u32 = SystemCapture::RATE;
const AUDIO_CHANNELS: u16 = SystemCapture::CHANNELS;

const PA_STREAM_RECORD: c_int = 2;
const PA_SAMPLE_FLOAT32LE: c_int = 5;
const PA_ERR_NOENTITY: c_int = 5;

// Ten milliseconds of interleaved stereo PCM.
const BLOCK_SAMPLES: usize = AUDIO_RATE as usize / 100 * AUDIO_CHANNELS as usize;
const BLOCK_BYTES: usize = size_of::<[f32; BLOCK_SAMPLES]>();

#[repr(C)]
struct PaSampleSpec {
	format:   c_int,
	rate:     u32,
	channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
	maxlength: u32,
	tlength:   u32,
	prebuf:    u32,
	minreq:    u32,
	fragsize:  u32,
}

api! {
	/// The recording functions from `libpulse-simple` and its `libpulse` dependency.
	struct Pulse {
		fn pa_simple_new(
			*const c_char,
			*const c_char,
			c_int,
			*const c_char,
			*const c_char,
			*const PaSampleSpec,
			*const c_void,
			*const PaBufferAttr,
			*mut c_int,
		) -> *mut c_void;
		fn pa_simple_read(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
		fn pa_simple_free(*mut c_void);
		fn pa_strerror(c_int) -> *const c_char;
	}
}

static PULSE: LazyLock<Option<Pulse>> = LazyLock::new(|| {
	let library = Library::open(&[c"libpulse-simple.so.0"])?;
	Pulse::load(library)
		.inspect_err(|err| tracing::warn!(%err, "libpulse-simple lacks a function"))
		.ok()
});

impl Pulse {
	fn error(&self, code: c_int) -> Cow<'_, str> {
		// SAFETY: The library stays loaded, and pa_strerror accepts any int.
		let raw = unsafe { (self.pa_strerror)(code) };
		if raw.is_null() {
			return Cow::Owned(code.to_string());
		}
		// SAFETY: A non-null result points to a static NUL-terminated error
		// string.
		unsafe { CStr::from_ptr(raw) }.to_string_lossy()
	}
}

/// Whether the `PulseAudio` client library is installed and usable.
pub(super) fn available() -> bool {
	PULSE.is_some()
}

/// Opens the named graphical session's default output monitor, or the process's
/// default server. The capture thread owns the stream and stops when the
/// capture is dropped.
pub(super) fn open(
	runtime_dir: Option<&Path>,
	mut deliver: Deliver,
) -> Result<Monitor, AudioError> {
	let api = PULSE
		.as_ref()
		.ok_or_else(|| AudioError::Unsupported(tr!("audio.pulse_missing").into_owned()))?;
	let server = runtime_dir
		.map(|dir| {
			let path = dir.join("pulse/native");
			let mut server = Vec::with_capacity(b"unix:".len() + path.as_os_str().len() + 1);
			server.extend_from_slice(b"unix:");
			server.extend_from_slice(path.as_os_str().as_encoded_bytes());
			CString::new(server)
		})
		.transpose()
		.map_err(|e| start_failure(&e))?;
	let (started, ready) = flume::bounded(1);
	let stop = Arc::new(AtomicBool::new(false));
	let stopping = Arc::clone(&stop);
	let thread = Builder::new("aiden-audio-capture", Qos::User)
		.spawn(move || {
			let mut stream = match Stream::open(api, server.as_deref()) {
				Ok(stream) => stream,
				Err(failure) => {
					let _ = started.send(Err(failure));
					return;
				},
			};
			if started.send(Ok(())).is_err() {
				return;
			}
			let mut block = [0.0; BLOCK_SAMPLES];
			while !stopping.load(Ordering::Relaxed) {
				match stream.read(&mut block) {
					Ok(()) => deliver(Captured::Samples(&block)),
					Err(failure) => {
						if !stopping.load(Ordering::Relaxed) {
							deliver(Captured::Failed(failure));
						}
						break;
					},
				}
			}
		})
		.map_err(|e| start_failure(&e))?;
	let capture = Monitor { stop, thread: Some(thread) };
	ready.recv().map_err(|e| start_failure(&e))??;
	Ok(capture)
}

/// Owns the monitor worker and its stop flag.
pub(super) struct Monitor {
	stop:   Arc<AtomicBool>,
	thread: Option<JoinHandle<()>>,
}

impl Drop for Monitor {
	fn drop(&mut self) {
		self.stop.store(true, Ordering::Relaxed);
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

struct Stream {
	api: &'static Pulse,
	raw: NonNull<c_void>,
}

impl Stream {
	fn open(api: &'static Pulse, server: Option<&CStr>) -> Result<Self, AudioError> {
		let spec = PaSampleSpec {
			format:   PA_SAMPLE_FLOAT32LE,
			rate:     AUDIO_RATE,
			channels: AUDIO_CHANNELS as u8,
		};
		let attr = PaBufferAttr {
			maxlength: u32::MAX,
			tlength:   u32::MAX,
			prebuf:    u32::MAX,
			minreq:    u32::MAX,
			fragsize:  BLOCK_BYTES as u32,
		};
		let app = CString::new(app_identity().name.as_str()).unwrap_or_default();
		let mut code = 0;
		// SAFETY: The C strings, spec, attributes and error slot live through the
		// call. Null server or channel map selects PulseAudio's default for that
		// argument.
		let raw = unsafe {
			(api.pa_simple_new)(
				server.map_or(ptr::null(), CStr::as_ptr),
				app.as_ptr(),
				PA_STREAM_RECORD,
				c"@DEFAULT_MONITOR@".as_ptr(),
				c"Screen sound".as_ptr(),
				&raw const spec,
				ptr::null(),
				&raw const attr,
				&raw mut code,
			)
		};
		NonNull::new(raw)
			.map(|raw| Self { api, raw })
			.ok_or_else(|| {
				if code == PA_ERR_NOENTITY {
					no_device()
				} else {
					start_failure(&api.error(code))
				}
			})
	}

	fn read(&mut self, out: &mut [f32; BLOCK_SAMPLES]) -> Result<(), AudioError> {
		let mut code = 0;
		// SAFETY: The recording stream is live and used only on this thread.
		// `out` is writable for exactly BLOCK_BYTES, and every bit pattern is a
		// valid f32.
		let result = unsafe {
			(self.api.pa_simple_read)(
				self.raw.as_ptr(),
				out.as_mut_ptr().cast(),
				BLOCK_BYTES,
				&raw mut code,
			)
		};
		if result < 0 {
			return Err(if code == PA_ERR_NOENTITY {
				no_device()
			} else {
				capture_stopped(&self.api.error(code))
			});
		}
		#[cfg(target_endian = "big")]
		for sample in out {
			*sample = f32::from_bits(u32::from_le(sample.to_bits()));
		}
		Ok(())
	}
}

impl Drop for Stream {
	fn drop(&mut self) {
		// SAFETY: This thread owns the live stream and frees it exactly once.
		unsafe { (self.api.pa_simple_free)(self.raw.as_ptr()) };
	}
}
