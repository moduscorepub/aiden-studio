//! A deterministic test tone when the synthetic source replaces the desktop.

use std::{
	f32::consts::TAU,
	sync::Arc,
	thread::JoinHandle,
	time::{Duration, Instant},
};

use aiden_thread::{Builder, Qos};

use super::{CHANNELS, PACKET_SAMPLES, Shared, thread_failure};
use crate::Failure;

const INTERVAL: Duration = Duration::from_millis(20);
/// Eleven cycles of a 440 Hz tone at 48 kHz.
const PERIOD: usize = 1200;
/// Peak amplitude of a -12 dBFS tone.
const GAIN: f32 = 0.251_188_64;

/// A running synthetic tone; dropping it stops and joins the source thread.
pub(super) struct Tone {
	stop:   flume::Sender<()>,
	thread: Option<JoinHandle<()>>,
}

impl Drop for Tone {
	fn drop(&mut self) {
		let _ = self.stop.try_send(());
		if let Some(thread) = self.thread.take()
			&& thread.join().is_err()
		{
			tracing::error!("the synthetic screen audio thread panicked");
		}
	}
}

/// Starts the tone, delivering one packet of samples every 20 ms.
pub(super) fn open(shared: Arc<Shared>) -> Result<Tone, Failure> {
	let (stop, stopped) = flume::bounded(1);
	let thread = Builder::new("aiden-screen-tone", Qos::User)
		.spawn(move || {
			let mut wave = [0.0; PERIOD];
			let step = TAU * 11.0 / 1200.0;
			for (i, value) in (0_u16..).zip(&mut wave) {
				*value = GAIN * (f32::from(i) * step).sin();
			}
			let mut phase = 0;
			let mut packet = [0.0; PACKET_SAMPLES];
			let mut next = Instant::now();
			while matches!(
				stopped.recv_timeout(next.saturating_duration_since(Instant::now())),
				Err(flume::RecvTimeoutError::Timeout)
			) {
				for frame in packet.as_chunks_mut::<CHANNELS>().0 {
					frame.fill(wave[phase]);
					phase = (phase + 1) % PERIOD;
				}
				shared.push(&packet);
				next += INTERVAL;
				let now = Instant::now();
				if next <= now {
					next = now + INTERVAL;
				}
			}
		})
		.map_err(|error| thread_failure(&error))?;
	Ok(Tone { stop, thread: Some(thread) })
}
