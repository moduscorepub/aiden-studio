//! `flux()` paint (aiden-effects `flux.wgsl`): picker level bars at every
//! heat rung, and full-window fills at the drift and fire heats.

use aiden_color::Rgba;
use aiden_effects::gpu::{FluxPaint, flux, register};
use aiden_gfx::{Radii, Rect, Scene};
use aiden_math::Size;

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("fx_flux.bars", [1280, 800], |_, _| bars()).scale(2.0),
		Case::scene("fx_flux.full_still", [1280, 800], |_, _| full(0.0)).scale(2.0),
		Case::scene("fx_flux.full_drift", [1280, 800], |_, _| full(0.6)).scale(2.0),
		Case::scene("fx_flux.full_fire", [1280, 800], |_, _| full(1.0)).scale(2.0),
	]
}

fn paint(size: Size, heat: f32) -> aiden_gfx::Paint {
	register();
	flux(&FluxPaint {
		size,
		heat,
		from: Rgba::new(0.2, 0.4, 0.9, 1.0),
		to: Rgba::new(1.0, 0.5, 0.1, 0.9),
		time: 12.345,
	})
}

/// Rows of level bars cycling through the six heat rungs.
fn bars() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..30u8 {
		for col in 0..4u8 {
			let heat = f32::from((row + col) % 6) / 5.0;
			let rect =
				Rect::new(f32::from(col) * 320.0 + 10.0, f32::from(row) * 26.0 + 6.0, 300.0, 20.0);
			scene.fill(rect, Radii::all(6.0), &paint(Size::new(300.0, 20.0), heat));
		}
	}
	scene
}

/// One window-sized fill.
fn full(heat: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.fill(
		Rect::new(0.0, 0.0, 1280.0, 800.0),
		Radii::all(0.0),
		&paint(Size::new(1280.0, 800.0), heat),
	);
	scene
}
