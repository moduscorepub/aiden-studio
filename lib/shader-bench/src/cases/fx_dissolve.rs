//! Full-window dissolves (2560x1600 device px) of a filled layer at several
//! progress values.

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{Layer, Paint, Radii, Rect, Scene};

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	[("p05", 0.05), ("p25", 0.25), ("p50", 0.5), ("p90", 0.9)]
		.into_iter()
		.map(|(name, progress)| {
			Case::scene(&format!("fx_dissolve.{name}"), [2560, 1600], move |_, _| dissolved(progress))
				.scale(2.0)
		})
		.collect()
}

/// Eight stacked full-window layers, each dissolved, so the pass dominates.
fn dissolved(progress: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let bounds = Rect::new(0.0, 0.0, 1280.0, 800.0);
	for i in 0..8u8 {
		let mut layer = Layer::new(bounds);
		layer
			.filters
			.push(gpu::dissolve(progress, 7 + u32::from(i)));
		scene.push_layer(layer);
		let shade = f32::from(i) / 8.0;
		scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::new(shade, 0.5, 1.0 - shade, 1.0)));
		scene.pop_layer();
	}
	scene
}
