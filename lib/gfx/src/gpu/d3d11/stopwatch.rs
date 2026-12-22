//! Pass timestamps ([`Stopwatch`]): `D3D11_QUERY_TIMESTAMP` queries inside a
//! `D3D11_QUERY_TIMESTAMP_DISJOINT` query per submission that stamps
//! ([`Stamps`]), read back without blocking at the next submission or
//! [`wait`](crate::gpu::backend::Device::wait), so a lap never takes the
//! immediate context's lock.

use std::{collections::VecDeque, ffi::c_void, sync::Arc};

use parking_lot::Mutex;
use windows::{
	Win32::{
		Foundation::S_FALSE,
		Graphics::Direct3D11::{
			D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT,
			D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Device,
			ID3D11DeviceContext, ID3D11Query,
		},
	},
	core::Interface,
};

use crate::gpu::{backend, types::Lap};

/// Where one end of a lap stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mark {
	/// Never stamped.
	#[default]
	None,
	/// Stamp number `n` was submitted and has not been read.
	Pending(u64),
	/// The GPU ran it at `ticks` of a `frequency` Hz clock, which may have
	/// jumped meanwhile (`disjoint`).
	Ran {
		/// The timestamp.
		ticks:     u64,
		/// Ticks per second.
		frequency: u64,
		/// The clock was unreliable over the submission.
		disjoint:  bool,
	},
	/// Its result never came (the device was lost).
	Failed,
}

/// Both ends of a lap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Ends {
	begin: Mark,
	end:   Mark,
}

impl Ends {
	/// The lap these ends make.
	fn lap(self) -> Lap {
		match (self.begin, self.end) {
			(Mark::Pending(_), _) | (_, Mark::Pending(_)) => Lap::Running,
			(
				Mark::Ran { ticks: begin, disjoint: false, .. },
				Mark::Ran { ticks: end, frequency, disjoint: false },
			) if end > begin && frequency > 0 => Lap::Done((end - begin) as f64 * 1000.0 / frequency as f64),
			_ => Lap::Lost,
		}
	}
}

/// GPU timestamps of pass boundaries, a pair per lap. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Stopwatch(Arc<Mutex<Vec<Ends>>>);

impl Stopwatch {
	/// A stopwatch of `laps` laps, none stamped.
	pub(super) fn new(laps: u32) -> Self {
		Self(Arc::new(Mutex::new(vec![Ends::default(); laps as usize])))
	}

	/// Sets the begin (`end` false) or end mark of `lap`; `only_if` keeps
	/// a mark another stamp replaced since.
	fn mark(&self, lap: u32, end: bool, mark: Mark, only_if: Option<Mark>) {
		let mut laps = self.0.lock();
		let Some(ends) = laps.get_mut(lap as usize) else {
			return;
		};
		let slot = if end { &mut ends.end } else { &mut ends.begin };
		if only_if.is_none_or(|expected| *slot == expected) {
			*slot = mark;
		}
	}
}

impl backend::Stopwatch for Stopwatch {
	fn lap(&self, lap: u32) -> Lap {
		self
			.0
			.lock()
			.get(lap as usize)
			.map_or(Lap::Lost, |ends| ends.lap())
	}
}

/// A stamp submitted and not read yet.
#[derive(Debug)]
struct Pending {
	query:  ID3D11Query,
	watch:  Stopwatch,
	lap:    u32,
	end:    bool,
	serial: u64,
}

/// The stamps of one submission, inside its disjoint query.
#[derive(Debug)]
struct Batch {
	disjoint: ID3D11Query,
	stamps:   Vec<Pending>,
}

/// The device's timestamp queries: those in flight, in submission order,
/// and those free for reuse.
#[derive(Debug, Default)]
pub(super) struct Stamps {
	serial:        u64,
	/// The submission being replayed, once it stamped.
	open:          Option<Batch>,
	submitted:     VecDeque<Batch>,
	free:          Vec<ID3D11Query>,
	free_disjoint: Vec<ID3D11Query>,
}

/// A query's result: `Ok(None)` while the GPU has not reached it.
pub(super) fn result<T: Default>(
	context: &ID3D11DeviceContext,
	query: &ID3D11Query,
) -> windows::core::Result<Option<T>> {
	let mut data = T::default();
	// SAFETY: `GetData` writes at most `size_of::<T>()` bytes into `data`,
	// the size of the query's result (`u64` for timestamps, the disjoint
	// struct for disjoint queries). It is called through the vtable
	// because `S_FALSE` (not ready) is a success the wrapper hides.
	let code = unsafe {
		(Interface::vtable(context).GetData)(
			Interface::as_raw(context),
			Interface::as_raw(query),
			(&raw mut data).cast::<c_void>(),
			size_of::<T>() as u32,
			D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
		)
	};
	if code == S_FALSE {
		return Ok(None);
	}
	code.ok().map(|()| Some(data))
}

/// A new query of `kind`.
pub(super) fn query(
	device: &ID3D11Device,
	kind: D3D11_QUERY,
) -> windows::core::Result<ID3D11Query> {
	let mut query = None;
	// SAFETY: a plain query description and a valid out slot.
	unsafe {
		device.CreateQuery(&D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 }, Some(&mut query))
	}?;
	query.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
}

impl Stamps {
	/// Stamps `lap` of `watch` (its end when `end`) where the context
	/// stands, opening the submission's disjoint query with the first.
	pub(super) fn stamp(
		&mut self,
		device: &ID3D11Device,
		context: &ID3D11DeviceContext,
		watch: &Stopwatch,
		lap: u32,
		end: bool,
	) -> windows::core::Result<()> {
		if self.open.is_none() {
			let disjoint = match self.free_disjoint.pop() {
				Some(disjoint) => disjoint,
				None => query(device, D3D11_QUERY_TIMESTAMP_DISJOINT)?,
			};
			// SAFETY: a disjoint query not in flight, on the context's thread.
			unsafe { context.Begin(&disjoint) };
			self.open = Some(Batch { disjoint, stamps: Vec::new() });
		}
		let stamp = match self.free.pop() {
			Some(stamp) => stamp,
			None => query(device, D3D11_QUERY_TIMESTAMP)?,
		};
		// SAFETY: a timestamp query not in flight.
		unsafe { context.End(&stamp) };
		self.serial += 1;
		let serial = self.serial;
		watch.mark(lap, end, Mark::Pending(serial), None);
		if let Some(open) = &mut self.open {
			open
				.stamps
				.push(Pending { query: stamp, watch: watch.clone(), lap, end, serial });
		}
		Ok(())
	}

	/// Ends the submission's disjoint query, if it stamped.
	pub(super) fn close(&mut self, context: &ID3D11DeviceContext) {
		if let Some(batch) = self.open.take() {
			// SAFETY: the disjoint query `stamp` began.
			unsafe { context.End(&batch.disjoint) };
			self.submitted.push_back(batch);
		}
	}

	/// Reads the submissions the GPU finished, oldest first, into their
	/// laps, without flushing. A failed read gives up every stamp in flight.
	pub(super) fn poll(&mut self, context: &ID3D11DeviceContext) {
		while let Some(batch) = self.submitted.front() {
			match Self::read(context, batch) {
				Ok(true) => {},
				Ok(false) => return,
				Err(_) => {
					self.fail();
					return;
				},
			}
			if let Some(batch) = self.submitted.pop_front() {
				self.free_disjoint.push(batch.disjoint);
				self
					.free
					.extend(batch.stamps.into_iter().map(|stamp| stamp.query));
			}
		}
	}

	/// A device that can no longer prove completion will never resolve
	/// its submitted timestamp queries.
	pub(super) fn fail(&mut self) {
		for batch in self.submitted.drain(..) {
			for stamp in batch.stamps {
				stamp
					.watch
					.mark(stamp.lap, stamp.end, Mark::Failed, Some(Mark::Pending(stamp.serial)));
			}
		}
	}

	/// Reads `batch` into its laps once all of it is ready: whether it was.
	fn read(context: &ID3D11DeviceContext, batch: &Batch) -> windows::core::Result<bool> {
		let clock = result::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(context, &batch.disjoint)?;
		let Some(clock) = clock else {
			return Ok(false);
		};
		let mut ticks = Vec::with_capacity(batch.stamps.len());
		for stamp in &batch.stamps {
			match result::<u64>(context, &stamp.query)? {
				Some(at) => ticks.push(at),
				None => return Ok(false),
			}
		}
		for (stamp, ticks) in batch.stamps.iter().zip(ticks) {
			let ran =
				Mark::Ran { ticks, frequency: clock.Frequency, disjoint: clock.Disjoint.as_bool() };
			stamp
				.watch
				.mark(stamp.lap, stamp.end, ran, Some(Mark::Pending(stamp.serial)));
		}
		Ok(true)
	}
}

#[cfg(test)]
mod tests {
	use super::{Ends, Mark};
	use crate::gpu::types::Lap;

	const fn ran(ticks: u64) -> Mark {
		Mark::Ran { ticks, frequency: 1_000_000, disjoint: false }
	}

	#[test]
	fn a_lap_runs_until_both_ends_are_read_and_times_their_distance() {
		let lap = |begin, end| Ends { begin, end }.lap();
		assert_eq!(lap(Mark::Pending(1), ran(10)), Lap::Running);
		assert_eq!(lap(ran(10), Mark::Pending(2)), Lap::Running);
		assert_eq!(lap(ran(1_000), ran(3_000)), Lap::Done(2.0));
		// Never stamped at both ends, backwards, an unreliable clock or a
		// lost device: unknown.
		assert_eq!(lap(Mark::None, ran(3)), Lap::Lost);
		assert_eq!(lap(ran(5), ran(3)), Lap::Lost);
		let jumped = Mark::Ran { ticks: 9, frequency: 1, disjoint: true };
		assert_eq!(lap(ran(1), jumped), Lap::Lost);
		assert_eq!(lap(ran(1), Mark::Failed), Lap::Lost);
	}

	#[test]
	fn a_newer_stamp_keeps_its_mark_when_an_older_one_is_read() {
		let watch = super::Stopwatch::new(1);
		watch.mark(0, true, Mark::Pending(1), None);
		watch.mark(0, true, Mark::Pending(2), None);
		watch.mark(0, true, ran(7), Some(Mark::Pending(1)));
		assert_eq!(watch.0.lock()[0].end, Mark::Pending(2));
		watch.mark(0, true, ran(9), Some(Mark::Pending(2)));
		assert_eq!(watch.0.lock()[0].end, ran(9));
	}
}
