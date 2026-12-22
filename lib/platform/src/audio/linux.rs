//! Float PCM playback through `PulseAudio` (including `PipeWire`'s Pulse
//! server).

use std::{
	cell::Cell,
	ffi::{CStr, c_char, c_int, c_void},
	ptr,
	sync::LazyLock,
};

use super::{AudioError, AudioSink};
use crate::dl::{Library, api};

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_FLOAT32NE: c_int = if cfg!(target_endian = "big") { 6 } else { 5 };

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
	struct PulseApi {
		fn pa_simple_new(
			*const c_char, *const c_char, c_int, *const c_char, *const c_char,
			*const PaSampleSpec, *const c_void, *const PaBufferAttr, *mut c_int,
		) -> *mut c_void;
		fn pa_simple_write(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
		fn pa_simple_get_latency(*mut c_void, *mut c_int) -> u64;
		fn pa_simple_flush(*mut c_void, *mut c_int) -> c_int;
		fn pa_simple_free(*mut c_void);
		fn pa_strerror(c_int) -> *const c_char;
	}
}

static PULSE: LazyLock<Result<PulseApi, String>> = LazyLock::new(|| {
	let library = Library::open(&[c"libpulse-simple.so.0"])
		.ok_or_else(|| "libpulse-simple.so.0 unavailable".to_owned())?;
	PulseApi::load(library)
});

/// A `PulseAudio` playback stream that accepts interleaved float PCM.
pub(super) struct PulseSink {
	api:            &'static PulseApi,
	stream:         *mut c_void,
	sample_rate:    u32,
	channels:       u16,
	volume:         f32,
	paused:         bool,
	written_frames: u64,
	played_frames:  Cell<u64>,
	scaled_buf:     Vec<f32>,
}

// SAFETY: The sink exclusively owns the stream, and each call uses the
// handle synchronously. The sink is not Sync.
unsafe impl Send for PulseSink {}

impl PulseSink {
	/// Opens a float PCM stream on the default output of the current session.
	pub(super) fn try_open(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
		let api = PULSE
			.as_ref()
			.map_err(|err| AudioError::Unsupported(err.clone()))?;
		let ch_u8 = u8::try_from(channels)
			.map_err(|_| AudioError::Unsupported(format!("unsupported channel count {channels}")))?;
		let spec =
			PaSampleSpec { format: PA_SAMPLE_FLOAT32NE, rate: sample_rate, channels: ch_u8 };
		let frame_bytes = u32::from(channels) * size_of::<f32>() as u32;
		let attr = PaBufferAttr {
			maxlength: u32::MAX,
			tlength:   (sample_rate / 25).max(256).saturating_mul(frame_bytes),
			// Start on the first write even for sounds shorter than the target
			// queue.
			prebuf:    frame_bytes,
			minreq:    u32::MAX,
			fragsize:  u32::MAX,
		};
		let mut err = 0;
		// SAFETY: The names are NUL-terminated, `spec` and `attr` are valid
		// for the call, and null server, device and map select defaults.
		let stream = unsafe {
			(api.pa_simple_new)(
				ptr::null(),
				c"Aiden".as_ptr(),
				PA_STREAM_PLAYBACK,
				ptr::null(),
				c"Audio Playback".as_ptr(),
				&raw const spec,
				ptr::null(),
				&raw const attr,
				&raw mut err,
			)
		};
		if stream.is_null() {
			return Err(error(api, "pa_simple_new", err));
		}
		Ok(Self {
			api,
			stream,
			sample_rate,
			channels,
			volume: 1.0,
			paused: false,
			written_frames: 0,
			played_frames: Cell::new(0),
			scaled_buf: Vec::new(),
		})
	}

	fn discard_pending(&mut self) {
		// SAFETY: The handle is live and PulseAudio permits a null error pointer.
		unsafe { (self.api.pa_simple_flush)(self.stream, ptr::null_mut()) };
	}
}

impl AudioSink for PulseSink {
	fn sample_rate(&self) -> u32 {
		self.sample_rate
	}

	fn channels(&self) -> u16 {
		self.channels
	}

	fn write_f32(&mut self, interleaved: &[f32]) -> Result<(), AudioError> {
		if interleaved.is_empty() || self.paused {
			return Ok(());
		}
		let samples: &[f32] = if (self.volume - 1.0).abs() < 1e-4 {
			interleaved
		} else {
			self.scaled_buf.clear();
			self
				.scaled_buf
				.extend(interleaved.iter().map(|&s| s * self.volume));
			&self.scaled_buf
		};
		let mut err = 0;
		// SAFETY: The handle is live and `samples` holds all the bytes read.
		let status = unsafe {
			(self.api.pa_simple_write)(
				self.stream,
				samples.as_ptr().cast(),
				size_of_val(samples),
				&raw mut err,
			)
		};
		if status < 0 {
			return Err(error(self.api, "pa_simple_write", err));
		}
		let frames = (interleaved.len() / usize::from(self.channels)) as u64;
		self.written_frames = self.written_frames.saturating_add(frames);
		Ok(())
	}

	fn set_volume(&mut self, volume: f32) {
		self.volume = volume.clamp(0.0, 1.0);
	}

	fn pause(&mut self) {
		self.written_frames = self.played_frames();
		self.paused = true;
		self.discard_pending();
	}

	fn resume(&mut self) {
		self.paused = false;
	}

	fn flush(&mut self) {
		self.discard_pending();
		self.written_frames = 0;
		self.played_frames.set(0);
	}

	fn played_frames(&self) -> u64 {
		let played = self.played_frames.get();
		if played == self.written_frames {
			return played;
		}

		// Successful writes enqueue frames; they do not wait for those frames
		// to play. Use the server's estimate of queued latency to detect EOF.
		// SAFETY: The handle is live and a null error pointer is permitted.
		let micros = unsafe { (self.api.pa_simple_get_latency)(self.stream, ptr::null_mut()) };
		if micros == u64::MAX {
			return played;
		}
		let queued = micros
			.saturating_mul(u64::from(self.sample_rate))
			.div_ceil(1_000_000);
		let played = self.written_frames.saturating_sub(queued).max(played);
		self.played_frames.set(played);
		played
	}
}

impl Drop for PulseSink {
	fn drop(&mut self) {
		// Closing the stream discards anything queued; no extra flush is needed.
		// SAFETY: The sink owns this live handle and frees it exactly once.
		unsafe { (self.api.pa_simple_free)(self.stream) };
	}
}

fn error(api: &PulseApi, action: &str, code: c_int) -> AudioError {
	// SAFETY: PulseAudio returns a static NUL-terminated error string.
	let text = unsafe { CStr::from_ptr((api.pa_strerror)(code)) }.to_string_lossy();
	AudioError::Failed(format!("{action} failed: {text}"))
}
