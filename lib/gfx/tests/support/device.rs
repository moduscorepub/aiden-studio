//! Share a default GPU and its pipelines within an audited serial test batch.
//! Each case still owns its renderer, scene, textures, and assertions.

#[cfg(target_os = "macos")]
use std::{cell::RefCell, panic::catch_unwind};

use super::gfx::{Error, Gpu};

#[cfg(target_os = "macos")]
#[derive(Default)]
struct Batch {
	device: Option<Gpu>,
}

#[cfg(target_os = "macos")]
thread_local! {
	static ACTIVE: RefCell<Option<Batch>> = const { RefCell::new(None) };
}

/// Opens a default device unless the current batch already opened one.
pub(crate) fn device() -> Result<Gpu, Error> {
	#[cfg(target_os = "macos")]
	if let Some(gpu) = ACTIVE.with_borrow(|batch| batch.as_ref()?.device.clone()) {
		return Ok(gpu);
	}
	#[cfg(windows)]
	let gpu = if std::env::var("AIDEN_GPU_API").as_deref() == Ok("d3d11") {
		use super::gfx::{GpuChoice, GpuOptions, set_shader_cache};
		static CACHE: std::sync::Once = std::sync::Once::new();
		CACHE.call_once(|| {
			if let Some(dir) = std::env::var_os("AIDEN_GFX_TEST_SHADER_CACHE") {
				set_shader_cache(dir.into());
			}
		});
		let gpu = Gpu::with_options(GpuOptions { choice: GpuChoice::Cpu, ..GpuOptions::default() })?;
		assert!(gpu.info.cpu && gpu.info.backend == "Direct3D 11", "expected WARP, got {}", gpu.info);
		gpu
	} else {
		Gpu::new()?
	};
	#[cfg(not(windows))]
	let gpu = Gpu::new()?;
	#[cfg(target_os = "macos")]
	ACTIVE.with_borrow_mut(|batch| {
		if let Some(batch) = batch {
			batch.device = Some(gpu.clone());
		}
	});
	Ok(gpu)
}

#[cfg(target_os = "macos")]
type Case = (&'static str, fn());

/// Runs every case, preserving the failing names even if one case panics.
#[cfg(target_os = "macos")]
pub(crate) fn run(cases: &[Case]) {
	ACTIVE.set(Some(Batch::default()));
	let failed: Vec<_> = cases
		.iter()
		.filter_map(|&(name, test)| catch_unwind(test).is_err().then_some(name))
		.collect();
	ACTIVE.set(None);
	assert!(failed.is_empty(), "shared GPU cases failed: {failed:?}");
}

/// Registers the batch on macOS; other targets keep the individual cases.
macro_rules! batch {
	($name:ident: $($case:ident),+ $(,)?) => {
		#[cfg(target_os = "macos")]
		#[test]
		fn $name() {
			test_gpu::run(&[$((stringify!($case), $case)),+]);
		}
	};
}
pub(crate) use batch;
