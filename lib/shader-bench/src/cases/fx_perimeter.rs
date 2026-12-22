//! `perimeter-gradient()` paint: dense rings of varied radii/widths, large
//! rings, and full-area fills sampling the gradient everywhere.

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{Paint, Radii, Rect, Scene, Stop, Vec2};

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("fx_perimeter.rings", [1600, 1000], |_, _| rings()).scale(2.0),
		Case::scene("fx_perimeter.large", [1280, 800], |_, _| large()).scale(2.0),
		Case::scene("fx_perimeter.fills", [1280, 800], |_, _| fills()).scale(2.0),
	]
}

fn paint(rect: Rect, radii: Radii, phase: f32, n: usize) -> Paint {
	let colors = [
		Rgba::new(1.0, 0.2, 0.1, 1.0),
		Rgba::new(0.1, 0.4, 1.0, 1.0),
		Rgba::new(0.2, 1.0, 0.3, 0.8),
		Rgba::new(1.0, 0.9, 0.1, 1.0),
		Rgba::new(0.8, 0.1, 0.9, 0.6),
	];
	let stops = (0..=n)
		.map(|i| Stop { offset: i as f32 / n as f32, color: colors[i % n] })
		.collect();
	gpu::perimeter(&gpu::Perimeter { rect, radii, stops, phase })
}

fn radii_for(i: u32, base: f32) -> Radii {
	match i % 4 {
		0 => Radii::all(base),
		1 => Radii::ZERO,
		2 => Radii {
			tl:       Vec2::new(base, base * 0.5),
			tr:       Vec2::new(base * 0.3, base),
			br:       Vec2::ZERO,
			bl:       Vec2::new(base, base),
			exponent: 2.0,
		},
		_ => Radii::all(base * 3.0),
	}
}

/// 20x12 grid of nested rings, varied radii, widths and stop counts.
fn rings() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..12u32 {
		for col in 0..20u32 {
			let i = row * 20 + col;
			for k in 0..3u32 {
				let inset = k as f32 * 9.0;
				let rect = Rect::new(
					col as f32 * 80.0 + 4.0 + inset,
					row as f32 * 80.0 + 4.0 + inset,
					72.0 - 2.0 * inset,
					72.0 - 2.0 * inset,
				);
				let radii = radii_for(i + k, 6.0 + (i % 5) as f32);
				let width = 1.0 + ((i + k) % 6) as f32;
				scene.ring(
					rect,
					radii,
					width,
					&paint(rect, radii, (i as f32) * 0.037, 2 + (i % 4) as usize),
				);
			}
		}
	}
	scene
}

/// A few window-sized thick rings.
fn large() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for k in 0..6u32 {
		let inset = k as f32 * 60.0;
		let rect = Rect::new(inset, inset, 1280.0 - 2.0 * inset, 800.0 - 2.0 * inset);
		let radii = radii_for(k, 40.0);
		scene.ring(rect, radii, 48.0, &paint(rect, radii, k as f32 * 0.13, 4));
	}
	scene
}

/// Full-window fills painted with the gradient (every pixel evaluates it).
fn fills() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for k in 0..3u32 {
		let rect = Rect::new(0.0, 0.0, 1280.0, 800.0);
		let pr = Rect::new(100.0 + k as f32 * 50.0, 80.0, 1000.0, 600.0);
		let radii = radii_for(k, 120.0);
		scene.fill(rect, Radii::ZERO, &paint(pr, radii, k as f32 * 0.21, 3 + k as usize));
	}
	scene
}
