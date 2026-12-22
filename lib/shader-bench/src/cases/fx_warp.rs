//! Snapshot warp (warp.wgsl): a full-window layer collapsing into a small
//! target, as in screen transitions, at several progress values.

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{Layer, Paint, Radii, Rect, Scene};

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let mut out = Vec::new();
	for (name, progress, curvature) in [
		("fx_warp.p25", 0.25, 0.35),
		("fx_warp.p50", 0.5, 0.35),
		("fx_warp.p75", 0.75, 0.35),
		("fx_warp.p50_straight", 0.5, 0.0),
	] {
		out.push(Case::scene(name, [1280, 800], move |_, _| warp(progress, curvature)).scale(2.0));
	}
	out
}

/// A full-window grid of cards warped toward a dock-sized target.
fn warp(progress: f32, curvature: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let bounds = Rect::new(0.0, 0.0, 1280.0, 800.0);
	let target = Rect::new(600.0, 760.0, 64.0, 36.0);
	let mut layer = Layer::new(bounds);
	layer
		.filters
		.push(gpu::snapshot_warp(progress, target, curvature));
	scene.push_layer(layer);
	scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::new(0.9, 0.9, 0.95, 1.0)));
	for row in 0..16u8 {
		for col in 0..26u8 {
			let rect = Rect::new(f32::from(col) * 49.0 + 4.0, f32::from(row) * 50.0 + 4.0, 41.0, 42.0);
			let shade = f32::from(u16::from(row) * 26 + u16::from(col)) / 416.0;
			scene.fill(rect, Radii::all(6.0), &Paint::Solid(Rgba::new(shade, 0.4, 1.0 - shade, 1.0)));
		}
	}
	scene.pop_layer();
	scene
}
