//! Blocking float PCM output through `AAudio` (Android API 26 and later).

use std::{ffi::c_void, ptr, sync::LazyLock};

use super::{AudioError, AudioSink};
use crate::dl::{Library, api};

const PCM_FLOAT: i32 = 2;
const LOW_LATENCY: i32 = 12;
const STARTING: i32 = 3;
const STARTED: i32 = 4;
const PAUSING: i32 = 5;
const PAUSED: i32 = 6;
const FLUSHING: i32 = 7;
const FLUSHED: i32 = 8;
const TIMEOUT_NS: i64 = 100_000_000;

#[repr(C)]
struct Builder {
	_opaque: [u8; 0],
}

#[repr(C)]
struct Stream {
	_opaque: [u8; 0],
}

type StateRequest = unsafe extern "C" fn(*mut Stream) -> i32;

api! {
	struct AAudioApi {
		fn AAudio_createStreamBuilder(*mut *mut Builder) -> i32;
		fn AAudioStreamBuilder_delete(*mut Builder) -> i32;
		fn AAudioStreamBuilder_setFormat(*mut Builder, i32);
		fn AAudioStreamBuilder_setSampleRate(*mut Builder, i32);
		fn AAudioStreamBuilder_setChannelCount(*mut Builder, i32);
		fn AAudioStreamBuilder_setPerformanceMode(*mut Builder, i32);
		fn AAudioStreamBuilder_openStream(*mut Builder, *mut *mut Stream) -> i32;
		fn AAudioStream_requestStart(*mut Stream) -> i32;
		fn AAudioStream_requestPause(*mut Stream) -> i32;
		fn AAudioStream_requestFlush(*mut Stream) -> i32;
		fn AAudioStream_requestStop(*mut Stream) -> i32;
		fn AAudioStream_close(*mut Stream) -> i32;
		fn AAudioStream_waitForStateChange(*mut Stream, i32, *mut i32, i64) -> i32;
		fn AAudioStream_write(*mut Stream, *const c_void, i32, i64) -> i32;
		fn AAudioStream_getFramesRead(*mut Stream) -> i64;
	}
}

static AAUDIO: LazyLock<Result<AAudioApi, String>> = LazyLock::new(|| {
	let library = Library::open(&[c"libaaudio.so"])
		.ok_or_else(|| "libaaudio.so unavailable (requires Android API 26)".to_owned())?;
	AAudioApi::load(library)
});

/// An exclusively owned `AAudio` output stream, with no callbacks or input.
pub(super) struct AAudioSink {
	api:         &'static AAudioApi,
	stream:      *mut Stream,
	sample_rate: u32,
	channels:    u16,
	volume:      f32,
	running:     bool,
	base_frames: u64,
	error:       Option<AudioError>,
	scaled:      Vec<f32>,
}

// SAFETY: AAudio allows transferring a stream between threads; calls must not
// overlap. The sink owns the stream exclusively and does not implement Sync.
unsafe impl Send for AAudioSink {}

impl AAudioSink {
	/// Opens a paused float PCM stream with the requested format.
	pub(super) fn try_open(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
		let api = AAUDIO
			.as_ref()
			.map_err(|err| AudioError::Unsupported(err.clone()))?;
		let rate = i32::try_from(sample_rate).map_err(|_| {
			AudioError::Unsupported(format!("unsupported AAudio sample rate: {sample_rate}"))
		})?;
		let mut builder = ptr::null_mut();
		let mut stream = ptr::null_mut();
		// SAFETY: Both out pointers are valid. AAudio initializes the builder
		// on success, and the builder stays live until deleted after opening.
		unsafe {
			check("create stream builder", (api.AAudio_createStreamBuilder)(&raw mut builder))?;
			(api.AAudioStreamBuilder_setFormat)(builder, PCM_FLOAT);
			(api.AAudioStreamBuilder_setSampleRate)(builder, rate);
			(api.AAudioStreamBuilder_setChannelCount)(builder, i32::from(channels));
			(api.AAudioStreamBuilder_setPerformanceMode)(builder, LOW_LATENCY);
			let status = (api.AAudioStreamBuilder_openStream)(builder, &raw mut stream);
			(api.AAudioStreamBuilder_delete)(builder);
			check("open stream", status)?;
		}
		Ok(Self {
			api,
			stream,
			sample_rate,
			channels,
			volume: 1.0,
			running: false,
			base_frames: 0,
			error: None,
			scaled: Vec::new(),
		})
	}

	fn transition(&mut self, action: &str, request: StateRequest, pending: i32, done: i32) {
		if self.error.is_some() {
			return;
		}
		let mut state = pending;
		// SAFETY: The sink exclusively owns a live stream, and `state` is a
		// valid out pointer. The wait is bounded even if the device disconnects.
		let result = unsafe {
			check(action, request(self.stream)).and_then(|()| {
				check(
					action,
					(self.api.AAudioStream_waitForStateChange)(
						self.stream,
						pending,
						&raw mut state,
						TIMEOUT_NS,
					),
				)
			})
		};
		self.error = result
			.and_then(|()| {
				if state == done {
					Ok(())
				} else {
					Err(AudioError::Failed(format!("AAudio {action} left stream in state {state}")))
				}
			})
			.err();
	}

	fn frames_read(&self) -> u64 {
		// SAFETY: The stream stays live until Drop, and the sink is not Sync.
		u64::try_from(unsafe { (self.api.AAudioStream_getFramesRead)(self.stream) }).unwrap_or(0)
	}
}

impl AudioSink for AAudioSink {
	fn sample_rate(&self) -> u32 {
		self.sample_rate
	}

	fn channels(&self) -> u16 {
		self.channels
	}

	fn write_f32(&mut self, interleaved: &[f32]) -> Result<(), AudioError> {
		if let Some(err) = self.error.take() {
			return Err(err);
		}
		let frames = interleaved.len() / usize::from(self.channels);
		if frames == 0 || !self.running {
			return Ok(());
		}
		let frames = i32::try_from(frames)
			.map_err(|_| AudioError::Failed("too many frames for AAudio write".into()))?;
		let samples = if self.volume < 1.0 {
			self.scaled.clear();
			self
				.scaled
				.extend(interleaved.iter().map(|sample| sample * self.volume));
			&self.scaled
		} else {
			interleaved
		};
		// SAFETY: The stream is live and started. `samples` holds at least
		// `frames` complete frames of its interleaved float PCM format.
		let written = unsafe {
			(self.api.AAudioStream_write)(self.stream, samples.as_ptr().cast(), frames, TIMEOUT_NS)
		};
		check("write", written)?;
		if written != frames {
			return Err(AudioError::Failed(format!(
				"AAudio write timed out ({written}/{frames} frames)"
			)));
		}
		Ok(())
	}

	fn set_volume(&mut self, volume: f32) {
		self.volume = volume.clamp(0.0, 1.0);
	}

	fn pause(&mut self) {
		if self.running {
			self.transition("pause", self.api.AAudioStream_requestPause, PAUSING, PAUSED);
			self.running = false;
		}
	}

	fn resume(&mut self) {
		if !self.running {
			self.transition("start", self.api.AAudioStream_requestStart, STARTING, STARTED);
			self.running = self.error.is_none();
		}
	}

	fn flush(&mut self) {
		let was_running = self.running;
		self.pause();
		self.transition("flush", self.api.AAudioStream_requestFlush, FLUSHING, FLUSHED);
		self.base_frames = self.frames_read();
		if was_running {
			self.resume();
		}
	}

	fn played_frames(&self) -> u64 {
		self.frames_read().saturating_sub(self.base_frames)
	}
}

fn check(action: &str, status: i32) -> Result<(), AudioError> {
	if status < 0 {
		return Err(AudioError::Failed(format!("AAudio {action} failed ({status})")));
	}
	Ok(())
}

impl Drop for AAudioSink {
	fn drop(&mut self) {
		// SAFETY: The sink owns the live stream, which is closed exactly once
		// after all writes and state changes have finished.
		unsafe {
			(self.api.AAudioStream_requestStop)(self.stream);
			(self.api.AAudioStream_close)(self.stream);
		}
	}
}
