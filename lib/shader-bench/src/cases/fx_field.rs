//! Color field paint (`field.wgsl`): full-window fields at scale 2 with a
//! realistic handful of anchors and a dense set overlapping past the bin cap.

use std::sync::Arc;

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{Radii, Rect, Scene};
use aiden_math::Vec2;

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("fx_field.few", [1280, 800], |_, _| field(6, 520.0)).scale(2.0),
		Case::scene("fx_field.many", [1280, 800], |_, _| field(64, 360.0)).scale(2.0),
	]
}

/// A window-filling field of `n` anchors on a grid with radius `r`.
fn field(n: u32, r: f32) -> Scene {
	gpu::register();
	let cols = (n as f32).sqrt().ceil() as u32;
	let rows = n.div_ceil(cols);
	let anchors: Vec<gpu::ColorAnchor> = (0..n)
		.map(|i| {
			let (c, w) = (i % cols, i / cols);
			let t = i as f32 / n as f32;
			gpu::ColorAnchor {
				position:  Vec2::new(
					(c as f32 + 0.5) * 1280.0 / cols as f32,
					(w as f32 + 0.5) * 800.0 / rows as f32,
				),
				radius:    r,
				color:     Rgba::new(t, 1.0 - t, 0.5 + 0.5 * t, 0.6 + 0.4 * t),
				amplitude: Vec2::new(30.0, 20.0),
				frequency: Vec2::new(1.0, 0.7),
				phase:     Vec2::new(t * 6.0, t * 3.0),
			}
		})
		.collect();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.fill(
		Rect::new(0.0, 0.0, 1280.0, 800.0),
		Radii::ZERO,
		&gpu::color_field(&gpu::ColorField { anchors: Arc::from(anchors), time: 0.5 }),
	);
	scene
}
