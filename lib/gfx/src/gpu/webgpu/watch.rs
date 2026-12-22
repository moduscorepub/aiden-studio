//! The stopwatch ([`Stopwatch`]): a `timestamp` query set, two per lap.
//!
//! Queries are resolved after the submissions that stamp them and mapped
//! back asynchronously, so [`Stopwatch::lap`] only reads what has arrived.

use std::{cell::RefCell, fmt, rc::Rc};

use js_sys::BigUint64Array;
use wasm_bindgen_futures::JsFuture;

use super::{
	Shared, gpu_error, map,
	sys::{self, Dict, GpuBuffer, GpuCommandEncoder, GpuDevice, GpuQuerySet},
};
use crate::gpu::{
	backend,
	types::{Error, Lap},
};

/// Bytes between the laps' places in the resolve buffer: where a query
/// resolves to is a multiple of 256.
const RESOLVE_STRIDE: u32 = 256;

/// Bytes of a lap's two resolved timestamps.
const LAP_BYTES: u32 = 16;

/// GPU timestamps of pass boundaries, a pair per lap. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Stopwatch(Rc<Watch>);

struct Watch {
	device:  GpuDevice,
	set:     GpuQuerySet,
	/// Where the laps' queries resolve to, [`RESOLVE_STRIDE`] apart.
	resolve: GpuBuffer,
	laps:    RefCell<Vec<LapState>>,
	/// Readback buffers no lap is mapping.
	spare:   RefCell<Vec<GpuBuffer>>,
}

impl fmt::Debug for Watch {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Watch").field("laps", &self.laps).finish()
	}
}

/// What is known of one lap.
#[derive(Clone, Copy, Debug)]
struct LapState {
	/// Readbacks of it submitted so far.
	submitted: u64,
	/// The latest of them read back (numbered from 1; 0: none).
	read:      u64,
	/// What that one read.
	value:     Lap,
}

impl Stopwatch {
	/// A stopwatch of `laps` laps on `shared`'s device.
	pub(super) fn new(shared: &Shared, laps: u32) -> Result<Self, Error> {
		let desc = Dict::new();
		desc.set_type("timestamp");
		desc.set_count(laps * 2);
		let set = shared.device.create_query_set(&desc).map_err(gpu_error)?;
		let desc = Dict::new();
		desc.set_size(f64::from(laps * RESOLVE_STRIDE));
		desc.set_usage(sys::buffer_usage::QUERY_RESOLVE | sys::buffer_usage::COPY_SRC);
		let resolve = match shared.device.create_buffer(&desc) {
			Ok(resolve) => resolve,
			Err(error) => {
				set.destroy();
				return Err(gpu_error(error));
			},
		};
		let lap = LapState { submitted: 0, read: 0, value: Lap::Lost };
		Ok(Self(Rc::new(Watch {
			device: shared.device.clone(),
			set,
			resolve,
			laps: RefCell::new(vec![lap; laps as usize]),
			spare: RefCell::default(),
		})))
	}

	/// How many laps it has.
	pub(super) fn laps(&self) -> u32 {
		self.0.laps.borrow().len() as u32
	}

	/// The query set passes write its timestamps into.
	pub(super) fn query_set(&self) -> &GpuQuerySet {
		&self.0.set
	}

	/// Whether `other` is this stopwatch.
	pub(super) fn same(&self, other: &Self) -> bool {
		Rc::ptr_eq(&self.0, &other.0)
	}

	/// A buffer to read a lap back through.
	fn readback_buffer(&self) -> Result<GpuBuffer, Error> {
		let spare = self.0.spare.borrow_mut().pop();
		if let Some(buffer) = spare {
			return Ok(buffer);
		}
		let desc = Dict::new();
		desc.set_size(f64::from(LAP_BYTES));
		desc.set_usage(sys::buffer_usage::MAP_READ | sys::buffer_usage::COPY_DST);
		self.0.device.create_buffer(&desc).map_err(gpu_error)
	}

	/// Takes what the readback numbered `number` of `lap` read, unless a
	/// later one was read first.
	fn finish(&self, lap: u32, number: u64, value: Lap) {
		let mut laps = self.0.laps.borrow_mut();
		if let Some(state) = laps.get_mut(lap as usize)
			&& number > state.read
		{
			state.read = number;
			state.value = value;
		}
	}
}

impl backend::Stopwatch for Stopwatch {
	fn lap(&self, lap: u32) -> Lap {
		let state = self.0.laps.borrow().get(lap as usize).copied();
		match state {
			Some(state) if state.read < state.submitted => Lap::Running,
			Some(state) => state.value,
			None => Lap::Lost,
		}
	}
}

impl Drop for Watch {
	fn drop(&mut self) {
		self.set.destroy();
		self.resolve.destroy();
		for buffer in self.spare.get_mut().drain(..) {
			buffer.destroy();
		}
	}
}

/// A lap's timestamps on their way back from the GPU.
pub(super) struct Readback {
	watch:  Stopwatch,
	lap:    u32,
	number: u64,
	buffer: GpuBuffer,
}

/// Records into `encoder` the resolve and copy of each of `stamps` (a lap
/// of a stopwatch, each once), to be read back once submitted.
pub(super) fn record(
	shared: &Shared,
	encoder: &GpuCommandEncoder,
	stamps: &[(Stopwatch, u32)],
) -> Vec<Readback> {
	let mut readbacks = Vec::with_capacity(stamps.len());
	for (watch, lap) in stamps {
		let buffer = match watch.readback_buffer() {
			Ok(buffer) => buffer,
			Err(error) => {
				shared.faults.raise(error);
				continue;
			},
		};
		let offset = f64::from(lap * RESOLVE_STRIDE);
		encoder.resolve_query_set(&watch.0.set, lap * 2, 2, &watch.0.resolve, offset);
		encoder.copy_buffer_to_buffer(&watch.0.resolve, offset, &buffer, 0.0, f64::from(LAP_BYTES));
		let number = {
			let mut laps = watch.0.laps.borrow_mut();
			let state = &mut laps[*lap as usize];
			state.submitted += 1;
			state.submitted
		};
		readbacks.push(Readback { watch: watch.clone(), lap: *lap, number, buffer });
	}
	readbacks
}

impl Readback {
	/// Maps the buffer once the GPU wrote it, then reads the lap.
	pub(super) fn start(self) {
		let mapped = self
			.buffer
			.map_async(sys::MAP_READ, 0.0, f64::from(LAP_BYTES));
		wasm_bindgen_futures::spawn_local(async move {
			let value = match JsFuture::from(mapped).await {
				Ok(_) => self.read(),
				// The device was lost, or the buffer destroyed with it.
				Err(_) => Lap::Lost,
			};
			self.watch.finish(self.lap, self.number, value);
		});
	}

	/// Gives the lap up: its submission failed.
	pub(super) fn fail(self) {
		self.watch.finish(self.lap, self.number, Lap::Lost);
		self.watch.0.spare.borrow_mut().push(self.buffer);
	}

	/// The lap in the mapped buffer, which goes back to the spares.
	fn read(&self) -> Lap {
		let value = match self.buffer.get_mapped_range(0.0, f64::from(LAP_BYTES)) {
			Ok(range) => {
				let mut stamps = [0; 2];
				BigUint64Array::new(&range).copy_to(&mut stamps);
				map::lap(stamps[0], stamps[1])
			},
			Err(_) => Lap::Lost,
		};
		self.buffer.unmap();
		self.watch.0.spare.borrow_mut().push(self.buffer.clone());
		value
	}
}
