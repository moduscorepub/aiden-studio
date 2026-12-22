//! Sounds the app plays from audio compiled into it
//! (`Host::play_sound`, `Host::stop_sound`).
//!
//! Every host plays these 16-bit PCM WAV files through [`crate::audio`].

use std::{cell::RefCell, fmt};

use aiden_hash::HashMap;
use aiden_i18n::tr;

use crate::{
	Host, HostError,
	audio::{AudioError, LiveOutput},
	wav::Pcm,
};

thread_local! {
	/// The main thread's app sounds, keyed by their name.
	static PLAYING: RefCell<HashMap<&'static str, LiveOutput>> =
		RefCell::new(HashMap::default());
}

/// A sound to play: encoded audio and how to play it.
#[derive(Clone, Copy)]
pub struct Sound {
	/// A 16-bit PCM WAV file's bytes, usually `include_bytes!`.
	pub data:   &'static [u8],
	/// Volume, `0.0..=1.0` (clamped; NaN is silent).
	pub volume: f32,
	/// Plays over and over until stopped.
	pub looped: bool,
}

impl Sound {
	/// The volume clamped to `0.0..=1.0`, NaN as `0.0`.
	pub const fn clamped_volume(&self) -> f32 {
		if self.volume.is_nan() {
			0.0
		} else {
			self.volume.clamp(0.0, 1.0)
		}
	}
}

impl fmt::Debug for Sound {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Sound")
			.field("bytes", &self.data.len())
			.field("volume", &self.volume)
			.field("looped", &self.looped)
			.finish()
	}
}

impl Host {
	/// Plays `sound`, replacing anything under `key`. Looped sounds play until
	/// [`Self::stop_sound`] or the window closes.
	///
	/// # Errors
	/// [`HostError::Failed`] if the WAV is invalid or playback cannot start,
	/// [`HostError::Unsupported`] if audio output is unavailable on this
	/// platform.
	pub fn play_sound(&mut self, key: &'static str, sound: Sound) -> Result<(), HostError> {
		self.stop_sound(key);
		let pcm = Pcm::parse(sound.data).map_err(|error| {
			HostError::Failed(tr!("sound_error.invalid_sound", key = key, reason = error.to_string()))
		})?;
		let (samples, _) = pcm.data.as_chunks::<2>();
		let channels = usize::from(pcm.channels);
		let samples = &samples[..samples.len() - samples.len() % channels];
		if samples.is_empty() {
			return Ok(());
		}
		let mut remaining = samples;
		let scale = sound.clamped_volume() / 32768.0;
		let output = LiveOutput::start(
			pcm.sample_rate,
			pcm.channels,
			false,
			Box::new(move |out| fill_pcm(samples, &mut remaining, out, scale, sound.looped)),
		)
		.map_err(|error| match error {
			AudioError::Unsupported(_) => HostError::Unsupported,
			_ => HostError::Failed(tr!(
				"sound_error.cannot_play_reason",
				key = key,
				reason = error.to_string()
			)),
		})?;
		PLAYING.with_borrow_mut(|playing| {
			playing.insert(key, output);
		});
		Ok(())
	}

	/// Stops what plays under `key`.
	pub fn stop_sound(&mut self, key: &'static str) {
		PLAYING.with_borrow_mut(|playing| {
			playing.retain(|&name, output| name != key && !output.finished());
		});
	}
}

/// Stops app sounds on the main thread when the host closes.
pub fn stop_all() {
	PLAYING.with_borrow_mut(HashMap::clear);
}

/// Writes scaled PCM, wrapping if looped and padding a final period with
/// silence.
fn fill_pcm<'a>(
	samples: &'a [[u8; 2]],
	remaining: &mut &'a [[u8; 2]],
	mut out: &mut [f32],
	scale: f32,
	looped: bool,
) -> bool {
	while !out.is_empty() && !remaining.is_empty() {
		let n = out.len().min(remaining.len());
		for (dst, sample) in out[..n].iter_mut().zip(&remaining[..n]) {
			*dst = f32::from(i16::from_le_bytes(*sample)) * scale;
		}
		out = &mut out[n..];
		*remaining = &remaining[n..];
		if looped && remaining.is_empty() {
			*remaining = samples;
		}
	}
	out.fill(0.0);
	!remaining.is_empty()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fills_periods_with_scaled_samples_and_wraps_only_when_looped() {
		let samples = [i16::MIN.to_le_bytes(), 16384_i16.to_le_bytes()];
		let scale = 0.5 / 32768.0;
		let mut remaining = samples.as_slice();
		let mut period = [f32::NAN; 3];
		assert!(fill_pcm(&samples, &mut remaining, &mut period, scale, true));
		assert_eq!(period, [-0.5, 0.25, -0.5]);
		assert!(fill_pcm(&samples, &mut remaining, &mut period, scale, true));
		assert_eq!(period, [0.25, -0.5, 0.25]);

		let mut remaining = samples.as_slice();
		assert!(!fill_pcm(&samples, &mut remaining, &mut period, scale, false));
		assert_eq!(period, [-0.5, 0.25, 0.0]);

		let mut remaining = samples.as_slice();
		assert!(!fill_pcm(&samples, &mut remaining, &mut period[..2], scale, false));
	}
}
