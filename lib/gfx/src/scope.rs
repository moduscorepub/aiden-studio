//! GPU errors without panics.
//!
//! Nothing the GPU refuses stops a frame: a resource it could not make is
//! void and whatever used it is skipped, the failure logged as a fault of
//! the device ([`gpu::Faults`]). A window that ran out of GPU memory as it
//! opened should not draw nothing forever, though: an [`ErrorScope`]
//! collects the faults of a stretch of work (a window's setup), so its
//! caller can give up on that work alone.

use std::sync::Arc;

use crate::{Error, Gpu, gpu};

/// Collects the device's faults from [`Gpu::error_scope`] until
/// [`Self::end`], which returns one of them.
///
/// Scopes nest: a fault goes to the innermost that ends, and dropping one
/// without ending it drops its faults. The faults of every thread count (the
/// pipelines a renderer builds in parallel are part of a window's setup),
/// and so do those a backend finds out late (OpenGL makes resources on its
/// context's thread): ending a scope first waits for the device to run what
/// it was given.
/// The browser reports what it refuses asynchronously, so there a scope
/// catches only what gfx itself declined to ask for.
#[must_use = "an error scope reports its errors only when ended"]
#[derive(Debug)]
pub struct ErrorScope {
	#[cfg(native)]
	device: gpu::Device,
	faults: Arc<gpu::Faults>,
	/// Where the device's faults stood as the scope began.
	mark:   u64,
}

impl Gpu {
	/// Begins collecting the device's faults ([`ErrorScope`]).
	pub fn error_scope(&self) -> ErrorScope {
		let faults = Arc::clone(self.device.faults());
		let mark = faults.mark();
		ErrorScope {
			#[cfg(native)]
			device: self.device.clone(),
			faults,
			mark,
		}
	}
}

impl ErrorScope {
	/// Stops collecting and returns the fault to report: the first that ran
	/// out of memory ([`Error::OutOfMemory`]), else the first.
	///
	/// # Errors
	/// The fault.
	pub fn end(self) -> Result<(), Error> {
		#[cfg(native)]
		self.device.wait();
		self.faults.take_since(self.mark).map_or(Ok(()), Err)
	}
}

impl Drop for ErrorScope {
	/// Drops the faults it collected (none are left after [`Self::end`]), so
	/// they reach no scope around it.
	fn drop(&mut self) {
		self.faults.take_since(self.mark);
	}
}

#[cfg(test)]
mod tests {
	use crate::{
		Error, Gpu,
		gpu::{Format, TextureDesc, Uses},
	};

	/// A texture no device makes: a fault as it is asked for.
	fn impossible_texture(gpu: &Gpu) {
		let side = gpu.device.caps().max_texture_size + 1;
		let desc = TextureDesc::new("too large", Format::Rgba8, [side, 1], Uses::SAMPLED);
		assert!(gpu.device.texture(&desc).is_void());
	}

	#[test]
	fn a_scope_returns_the_errors_of_its_own_work_only() {
		let gpu = Gpu::new().unwrap();
		let outer = gpu.error_scope();
		let inner = gpu.error_scope();
		impossible_texture(&gpu);
		assert!(matches!(inner.end(), Err(Error::Gpu(_))));
		// A window opened during another's setup fails alone.
		assert!(outer.end().is_ok());
		let clean = gpu.error_scope();
		let desc = TextureDesc::new("fine", Format::Rgba8, [4, 4], Uses::SAMPLED);
		assert!(!gpu.device.texture(&desc).is_void());
		assert!(clean.end().is_ok());
	}

	#[test]
	fn a_dropped_scope_drops_its_errors() {
		let gpu = Gpu::new().unwrap();
		let outer = gpu.error_scope();
		{
			let _dropped = gpu.error_scope();
			impossible_texture(&gpu);
		}
		assert!(outer.end().is_ok());
	}
}
