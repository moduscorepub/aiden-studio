//! Streaming output through the Win32 waveform audio API.

use std::{
	ptr,
	sync::atomic::{AtomicU64, Ordering},
	time::Duration,
};

use windows_sys::Win32::Media::{
	Audio::{
		CALLBACK_FUNCTION, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR,
		waveOutClose, waveOutOpen, waveOutPause, waveOutPrepareHeader, waveOutReset, waveOutRestart,
		waveOutSetVolume, waveOutUnprepareHeader, waveOutWrite,
	},
	MM_WOM_DONE, MMSYSERR_NOERROR,
};

use super::{AudioError, AudioSink};

/// Buffers queued on the device. Every write takes at least one of its own,
/// and [`LiveOutput`](super::LiveOutput) writes 10 ms periods: ten keep
/// 100 ms queued, enough to ride out its worker waking late on a busy
/// machine, where four (40 ms) ran dry and played crackling.
const BUFFER_COUNT: usize = 10;
/// Buffers a second of audio is cut into at most: a write longer than one
/// buffer (50 ms) fills several.
const BUFFERS_PER_SECOND: u32 = 20;
const HEADER_SIZE: u32 = size_of::<WAVEHDR>() as u32;

struct CallbackCtx {
	free_tx:         flume::Sender<usize>,
	played_frames:   AtomicU64,
	generation:      AtomicU64,
	buf_gen:         [AtomicU64; BUFFER_COUNT],
	bytes_per_frame: u32,
}

// SAFETY: Installed below with a context and headers that live until
// waveOutClose.
unsafe extern "system" fn wave_out_proc(
	_device: HWAVEOUT,
	message: u32,
	instance: usize,
	param1: usize,
	_param2: usize,
) {
	if message != MM_WOM_DONE {
		return;
	}
	// SAFETY: `instance` is the context passed to `waveOutOpen`, and
	// MM_WOM_DONE supplies the address of the returned header in `param1`.
	let (ctx, idx, byte_len) = unsafe {
		let ctx = &*(instance as *const CallbackCtx);
		let header = &*(param1 as *const WAVEHDR);
		(ctx, header.dwUser, header.dwBufferLength)
	};
	let generation = ctx.generation.load(Ordering::Acquire);
	if ctx.buf_gen[idx].load(Ordering::Acquire) == generation {
		let frames = u64::from(byte_len / ctx.bytes_per_frame);
		ctx.played_frames.fetch_add(frames, Ordering::Relaxed);
	}
	let _ = ctx.free_tx.try_send(idx);
}

struct BufferSlot {
	header:   Box<WAVEHDR>,
	pcm:      Box<[i16]>,
	prepared: bool,
}

#[expect(
	clippy::non_send_fields_in_send_ty,
	reason = "the device returns the owned header before reuse"
)]
// SAFETY: The slot owns its heap allocations, which stay put when the slot
// moves. The device returns each queued header and its PCM before reuse.
unsafe impl Send for BufferSlot {}

struct WaveDevice {
	handle: HWAVEOUT,
	ctx:    *mut CallbackCtx,
}

#[allow(
	clippy::non_send_fields_in_send_ty,
	reason = "the handle and synchronized context remain valid across threads"
)]
// SAFETY: Waveform output handles can be used from any thread. Moving the
// handle and context pointer does not move the synchronized callback context,
// which stays live until the device closes.
unsafe impl Send for WaveDevice {}

/// `waveOut` PCM output with a pool of converted 16-bit buffers.
pub(super) struct WaveOutSink {
	device:      WaveDevice,
	slots:       [BufferSlot; BUFFER_COUNT],
	free_rx:     flume::Receiver<usize>,
	sample_rate: u32,
	channels:    u16,
	paused:      bool,
}

impl WaveOutSink {
	/// Opens the default wave mapper for playback with the given PCM format.
	pub(super) fn try_open(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
		let block_align = channels.saturating_mul(size_of::<i16>() as u16);
		let format = WAVEFORMATEX {
			wFormatTag:      WAVE_FORMAT_PCM as u16,
			nChannels:       channels,
			nSamplesPerSec:  sample_rate,
			nAvgBytesPerSec: sample_rate.saturating_mul(u32::from(block_align)),
			nBlockAlign:     block_align,
			wBitsPerSample:  16,
			cbSize:          0,
		};
		let (free_tx, free_rx) = flume::bounded(BUFFER_COUNT);
		for idx in 0..BUFFER_COUNT {
			let _ = free_tx.send(idx);
		}
		let ctx = Box::into_raw(Box::new(CallbackCtx {
			free_tx,
			played_frames: AtomicU64::new(0),
			generation: AtomicU64::new(0),
			buf_gen: std::array::from_fn(|_| AtomicU64::new(0)),
			bytes_per_frame: u32::from(block_align),
		}));
		let mut device = ptr::null_mut();
		// SAFETY: `format` describes 16-bit PCM. The callback context remains
		// live until the device closes.
		let status = unsafe {
			waveOutOpen(
				&raw mut device,
				WAVE_MAPPER,
				&raw const format,
				wave_out_proc as *const () as usize,
				ctx as usize,
				CALLBACK_FUNCTION,
			)
		};
		if status != MMSYSERR_NOERROR || device.is_null() {
			// SAFETY: There is no device referencing the context now.
			unsafe { drop(Box::from_raw(ctx)) };
			return Err(AudioError::Failed(format!("waveOutOpen failed ({status})")));
		}

		let samples_per_buf =
			(sample_rate / BUFFERS_PER_SECOND).max(256) as usize * usize::from(channels);
		let slots = std::array::from_fn(|idx| BufferSlot {
			header:   Box::new(WAVEHDR { dwUser: idx, ..WAVEHDR::default() }),
			pcm:      vec![0; samples_per_buf].into_boxed_slice(),
			prepared: false,
		});
		Ok(Self {
			device: WaveDevice { handle: device, ctx },
			slots,
			free_rx,
			sample_rate,
			channels,
			paused: false,
		})
	}

	fn ctx(&self) -> &CallbackCtx {
		// SAFETY: The context remains live until Drop closes the device.
		unsafe { &*self.device.ctx }
	}
}

impl AudioSink for WaveOutSink {
	fn sample_rate(&self) -> u32 {
		self.sample_rate
	}

	fn channels(&self) -> u16 {
		self.channels
	}

	fn write_f32(&mut self, interleaved: &[f32]) -> Result<(), AudioError> {
		if self.paused {
			return Ok(());
		}
		for chunk in interleaved.chunks(self.slots[0].pcm.len()) {
			let Ok(idx) = self.free_rx.recv_timeout(Duration::from_millis(250)) else {
				return Ok(());
			};
			let generation = self.ctx().generation.load(Ordering::Acquire);
			self.ctx().buf_gen[idx].store(generation, Ordering::Release);

			let slot = &mut self.slots[idx];
			if slot.prepared {
				// SAFETY: MM_WOM_DONE returned the buffer, so it is not queued.
				unsafe {
					waveOutUnprepareHeader(self.device.handle, &raw mut *slot.header, HEADER_SIZE)
				};
				slot.prepared = false;
			}
			for (dst, &src) in slot.pcm.iter_mut().zip(chunk) {
				*dst = (src.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
			}
			slot.header.lpData = slot.pcm.as_mut_ptr().cast();
			slot.header.dwBufferLength = (chunk.len() * size_of::<i16>()) as u32;
			slot.header.dwFlags = 0;

			// SAFETY: The header and PCM are heap allocated and stay untouched
			// until MM_WOM_DONE or waveOutReset returns the slot.
			let prep =
				unsafe { waveOutPrepareHeader(self.device.handle, &raw mut *slot.header, HEADER_SIZE) };
			if prep != MMSYSERR_NOERROR {
				let _ = self.ctx().free_tx.try_send(idx);
				return Err(AudioError::Failed(format!("waveOutPrepareHeader failed ({prep})")));
			}
			slot.prepared = true;
			// SAFETY: The header is now prepared on this device.
			let wrote =
				unsafe { waveOutWrite(self.device.handle, &raw mut *slot.header, HEADER_SIZE) };
			if wrote != MMSYSERR_NOERROR {
				let _ = self.ctx().free_tx.try_send(idx);
				return Err(AudioError::Failed(format!("waveOutWrite failed ({wrote})")));
			}
		}
		Ok(())
	}

	fn set_volume(&mut self, volume: f32) {
		let gain = (volume.clamp(0.0, 1.0) * 65_535.0).round() as u32;
		// SAFETY: The device is live, with one 16-bit gain per channel.
		unsafe { waveOutSetVolume(self.device.handle, gain | (gain << 16)) };
	}

	fn pause(&mut self) {
		self.paused = true;
		// SAFETY: The device is live.
		unsafe { waveOutPause(self.device.handle) };
	}

	fn resume(&mut self) {
		self.paused = false;
		// SAFETY: The device is live.
		unsafe { waveOutRestart(self.device.handle) };
	}

	fn flush(&mut self) {
		self.ctx().generation.fetch_add(1, Ordering::AcqRel);
		// SAFETY: The device is live; waveOutReset returns its queued buffers.
		unsafe { waveOutReset(self.device.handle) };
		self.ctx().played_frames.store(0, Ordering::Release);
	}

	fn played_frames(&self) -> u64 {
		self.ctx().played_frames.load(Ordering::Relaxed)
	}
}

impl Drop for WaveOutSink {
	fn drop(&mut self) {
		// SAFETY: Reset returns the buffers, so they can be unprepared and the
		// device closed before freeing the callback context and the buffers.
		unsafe {
			waveOutReset(self.device.handle);
			for slot in &mut self.slots {
				if slot.prepared {
					waveOutUnprepareHeader(self.device.handle, &raw mut *slot.header, HEADER_SIZE);
				}
			}
			waveOutClose(self.device.handle);
			drop(Box::from_raw(self.device.ctx));
		}
	}
}
