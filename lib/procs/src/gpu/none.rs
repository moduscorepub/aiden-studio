//! No GPU accounting on this system: every value is unknown.

use super::Reading;

/// GPU reader that knows nothing.
pub struct Gpu;

impl Gpu {
	pub fn new() -> Self {
		Self
	}

	/// An empty reading.
	pub fn sample(&mut self, _procs: &[(u32, u64)]) -> Reading {
		Reading::default()
	}

	/// An empty reading.
	pub fn sample_device(&mut self) -> Reading {
		Reading::default()
	}
}
