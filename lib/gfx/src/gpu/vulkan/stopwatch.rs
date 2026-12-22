//! Stopwatches: a timestamp query pool, two queries a lap, written around
//! passes (`vkCmdWriteTimestamp`) and read without waiting.

use std::sync::{
	Arc,
	atomic::{AtomicU64, Ordering},
};

use ash::vk;

use super::device::Core;
use crate::gpu::{Lap, backend};

/// A timestamp query pool and which submission last wrote each query.
pub struct Watch {
	core:     Arc<Core>,
	/// The query pool: queries `2 * lap` (begin) and `2 * lap + 1` (end).
	pub pool: vk::QueryPool,
	/// Per query: the serial of the last submission that writes it (0:
	/// never written).
	pending:  Box<[AtomicU64]>,
}

impl std::fmt::Debug for Watch {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Watch")
			.field("queries", &self.pending.len())
			.finish_non_exhaustive()
	}
}

impl Drop for Watch {
	fn drop(&mut self) {
		// SAFETY: every submission that wrote it held it and ran.
		unsafe { self.core.raw.destroy_query_pool(self.pool, None) };
	}
}

impl Watch {
	/// Notes that submission `serial` writes `query`.
	pub fn stamped(&self, query: u32, serial: u64) {
		if let Some(pending) = self.pending.get(query as usize) {
			pending.store(serial, Ordering::Release);
		}
	}
}

/// GPU timestamps of pass boundaries.
#[derive(Clone, Debug)]
pub struct Stopwatch(pub Arc<Watch>);

/// A stopwatch of `laps` laps, where the queue writes timestamps.
pub fn stopwatch(core: &Arc<Core>, laps: u32) -> Option<Stopwatch> {
	if !core.caps.timestamps || laps == 0 || core.lost() {
		return None;
	}
	let info = vk::QueryPoolCreateInfo::default()
		.query_type(vk::QueryType::TIMESTAMP)
		.query_count(laps * 2);
	// SAFETY: `info` is complete.
	let pool = unsafe { core.raw.create_query_pool(&info, None) }.ok()?;
	let pending = (0..laps * 2).map(|_| AtomicU64::new(0)).collect();
	Some(Stopwatch(Arc::new(Watch { core: Arc::clone(core), pool, pending })))
}

/// Milliseconds from `begin` to `end` ticks of `period` nanoseconds, of
/// which the bits of `mask` count; `None` unless the end came after the
/// begin.
pub fn elapsed(begin: u64, end: u64, mask: u64, period: f64) -> Option<f64> {
	let ticks = end.wrapping_sub(begin) & mask;
	// A difference past half the counter's range is an end before its begin.
	(ticks != 0 && ticks <= mask / 2).then_some(ticks as f64 * period / 1.0e6)
}

impl backend::Stopwatch for Stopwatch {
	fn lap(&self, lap: u32) -> Lap {
		let watch = &self.0;
		let core = &watch.core;
		let first = lap as usize * 2;
		let (Some(begin), Some(end)) = (watch.pending.get(first), watch.pending.get(first + 1))
		else {
			return Lap::Lost;
		};
		let (begin, end) = (begin.load(Ordering::Acquire), end.load(Ordering::Acquire));
		if begin == 0 || end == 0 || core.lost() {
			return Lap::Lost;
		}
		core.poll();
		if begin.max(end) > core.completed() {
			return Lap::Running;
		}
		let mut results = [[0_u64; 2]; 2];
		// SAFETY: both queries were reset and written by submissions that ran.
		let read = unsafe {
			core.raw.get_query_pool_results(
				watch.pool,
				first as u32,
				&mut results,
				vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
			)
		};
		match read {
			Ok(()) if results[0][1] != 0 && results[1][1] != 0 => elapsed(
				results[0][0],
				results[1][0],
				core.limits.timestamp_mask,
				core.limits.timestamp_period,
			)
			.map_or(Lap::Lost, Lap::Done),
			Err(vk::Result::ERROR_DEVICE_LOST) => {
				core.lose();
				Lap::Lost
			},
			_ => Lap::Lost,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::elapsed;

	#[test]
	fn laps_count_ticks_through_a_wrapping_counter() {
		assert_eq!(elapsed(1_000, 3_000, u64::MAX, 1.0), Some(0.002));
		// A 32-bit counter that wrapped between the stamps.
		let mask = (1 << 32) - 1;
		assert_eq!(elapsed(mask - 999, 1_000, mask, 1_000.0), Some(2.0));
		// An end at or before the begin is no lap.
		assert_eq!(elapsed(3_000, 1_000, u64::MAX, 1.0), None);
		assert_eq!(elapsed(5, 5, u64::MAX, 1.0), None);
	}
}
