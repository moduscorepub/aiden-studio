//! Liquid glass backdrops (`glass.wgsl`) over a busy striped background at
//! scale 2: 400x300 glass panels at each frost and appearance, full-width
//! bars, smooth unions of pills, one full-window slab and a grid of small
//! controls (one batch of many regions).

use aiden_color::Rgba;
use aiden_gfx::{Filter, Glass, Layer, Paint, Radii, Rect, Scene, Shape, ShapeSet};

use crate::harness::Case;

const SIZE: [u32; 2] = [1280, 800];

#[derive(Clone, Copy)]
enum Geometry {
	/// Six 400x300 rounded panels.
	Panels,
	/// Six full-width 80 px bars.
	Bars,
	/// Four rows of three pills merged by a smooth union.
	Pills,
	/// One slab over the whole window.
	Full,
	/// A 20x12 grid of 44 px circular controls.
	Small,
}

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let mut out = Vec::new();
	for (name, geometry, frost, dark) in [
		("panels_clear", Geometry::Panels, 0.0, false),
		("panels_regular", Geometry::Panels, 0.5, false),
		("panels_frosted", Geometry::Panels, 1.0, false),
		("panels_dark", Geometry::Panels, 0.5, true),
		("bars", Geometry::Bars, 0.5, false),
		("pills", Geometry::Pills, 0.5, false),
		("full", Geometry::Full, 0.5, false),
		("small", Geometry::Small, 0.5, false),
	] {
		out.push(
			Case::scene(&format!("gfx_glass.{name}"), SIZE, move |_, _| {
				scene(geometry, Glass::new(frost, dark))
			})
			.scale(2.0),
		);
	}
	out
}

fn scene(geometry: Geometry, glass: Glass) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.fill(
		Rect::new(0.0, 0.0, 1280.0, 800.0),
		Radii::ZERO,
		&Paint::Solid(Rgba::new(0.1, 0.1, 0.15, 1.0)),
	);
	for i in 0..160u16 {
		let x = f32::from(i) * 8.0;
		let t = f32::from(i) / 160.0;
		scene.fill(
			Rect::new(x, 0.0, 4.0, 800.0),
			Radii::ZERO,
			&Paint::Solid(Rgba::new(t, 0.6, 1.0 - t, 1.0)),
		);
	}
	for j in 0..50u16 {
		scene.fill(
			Rect::new(0.0, f32::from(j) * 16.0, 1280.0, 3.0),
			Radii::ZERO,
			&Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.5)),
		);
	}
	let rounded = |rect: Rect, radius: f32| Shape { rect, radii: Radii::all(radius), exponent: 2.0 };
	let sets: Vec<(Rect, Vec<Shape>, f32)> = match geometry {
		Geometry::Panels => {
			[(20.0, 40.0), (440.0, 40.0), (860.0, 40.0), (20.0, 400.0), (440.0, 400.0), (860.0, 400.0)]
				.into_iter()
				.map(|(x, y)| {
					let rect = Rect::new(x, y, 400.0, 300.0);
					(rect, vec![rounded(rect, 32.0)], 0.0)
				})
				.collect()
		},
		Geometry::Bars => (0..6u16)
			.map(|k| {
				let rect = Rect::new(0.0, 20.0 + f32::from(k) * 130.0, 1280.0, 80.0);
				(rect, vec![rounded(rect, 40.0)], 0.0)
			})
			.collect(),
		Geometry::Pills => (0..4u16)
			.map(|k| {
				let y = 40.0 + f32::from(k) * 190.0;
				let pills = [(40.0, 360.0), (390.0, 500.0), (880.0, 360.0)]
					.into_iter()
					.map(|(x, w)| rounded(Rect::new(x, y, w, 140.0), 70.0))
					.collect();
				(Rect::new(40.0, y, 1200.0, 140.0), pills, 16.0)
			})
			.collect(),
		Geometry::Full => {
			let rect = Rect::new(0.0, 0.0, 1280.0, 800.0);
			vec![(rect, vec![rounded(rect, 40.0)], 0.0)]
		},
		Geometry::Small => (0..240u16)
			.map(|k| {
				let rect = Rect::new(
					20.0 + f32::from(k % 20) * 63.0,
					16.0 + f32::from(k / 20) * 65.0,
					44.0,
					44.0,
				);
				(rect, vec![rounded(rect, 22.0)], 0.0)
			})
			.collect(),
	};
	for (rect, shapes, smoothness) in sets {
		let mut layer = Layer::new(rect);
		layer.shape = Some(ShapeSet::new(shapes, smoothness));
		layer.backdrop = vec![Filter::Glass(glass)];
		scene.push_layer(layer);
		scene.pop_layer();
	}
	scene
}
