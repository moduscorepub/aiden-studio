//! Lap times from timer queries: stamps counted as submitted, filled in as
//! the device's thread reads their queries.

use parking_lot::Mutex;

use super::super::types::Lap;

/// What is known of one lap.
#[derive(Clone, Copy, Debug, Default)]
struct LapState {
	/// Stamps submitted whose query was not read yet.
	pending: u32,
	/// The GPU time (ns) of the last begin stamp read; `None` once lost.
	begin:   Option<u64>,
	/// The GPU time (ns) of the last end stamp read.
	end:     Option<u64>,
}

/// The laps of a stopwatch.
#[derive(Debug)]
pub struct Watch {
	laps: Mutex<Vec<LapState>>,
}

impl Watch {
	/// A watch of `laps` laps, none stamped.
	#[must_use]
	pub fn new(laps: u32) -> Self {
		Self { laps: Mutex::new(vec![LapState::default(); laps as usize]) }
	}

	/// Clears a lap with no submitted stamps still running, to reuse it
	/// independently.
	pub(super) fn clear(&self, lap: u32) {
		self.laps.lock()[lap as usize] = LapState::default();
	}

	/// A stamp of `lap` was submitted: it runs until read.
	pub fn submitted(&self, lap: u32) {
		if let Some(state) = self.laps.lock().get_mut(lap as usize) {
			state.pending += 1;
		}
	}

	/// The stamp of `lap` at its `begin` or end ran at `ns` (`None`: its
	/// time is lost).
	pub fn record(&self, lap: u32, begin: bool, ns: Option<u64>) {
		if let Some(state) = self.laps.lock().get_mut(lap as usize) {
			state.pending = state.pending.saturating_sub(1);
			if begin {
				state.begin = ns;
			} else {
				state.end = ns;
			}
		}
	}

	/// How long `lap` took.
	#[must_use]
	pub fn lap(&self, lap: u32) -> Lap {
		let Some(state) = self.laps.lock().get(lap as usize).copied() else {
			return Lap::Lost;
		};
		match state {
			LapState { pending: 1.., .. } => Lap::Running,
			LapState { begin: Some(begin), end: Some(end), .. } if end > begin => {
				Lap::Done((end - begin) as f64 / 1e6)
			},
			_ => Lap::Lost,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{Lap, Watch};

	#[test]
	fn a_lap_runs_until_every_stamp_is_read() {
		let watch = Watch::new(2);
		assert_eq!(watch.lap(0), Lap::Lost);
		watch.submitted(0);
		watch.submitted(0);
		assert_eq!(watch.lap(0), Lap::Running);
		watch.record(0, true, Some(1_000_000));
		assert_eq!(watch.lap(0), Lap::Running);
		watch.record(0, false, Some(3_500_000));
		assert_eq!(watch.lap(0), Lap::Done(2.5));
		// A later frame's stamps replace the earlier ones.
		watch.submitted(0);
		watch.record(0, false, Some(500_000));
		assert_eq!(watch.lap(0), Lap::Lost, "an end before its begin");
		assert_eq!(watch.lap(5), Lap::Lost);
		watch.submitted(1);
		watch.record(1, true, None);
		assert_eq!(watch.lap(1), Lap::Lost);
	}
}
