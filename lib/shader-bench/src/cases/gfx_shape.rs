//! Shape SDF math and `ShapeSet` decoding (`shape_math.wgsl`,
//! `shape_data.wgsl)`: smooth and hard unions of superelliptical and elliptical
//! shapes filled (prim), a layer clipped to a shape set inline (every content
//! draw's clip chain) and rastered (content clip plus the composite's shape),
//! and liquid glass over the backdrop under a shape set (`glass.wgsl`).

use aiden_color::Rgba;
use aiden_gfx::{Filter, Glass, Layer, Paint, Radii, Rect, Scene, Shape, ShapeSet, Vec2};

use crate::harness::Case;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("gfx_shape.squircle_set", [2560, 1600], |_, _| sets(5.0, 24.0)).scale(2.0),
		Case::scene("gfx_shape.ellipse_set", [2560, 1600], |_, _| sets(2.0, 24.0)).scale(2.0),
		Case::scene("gfx_shape.squircle_union", [2560, 1600], |_, _| sets(4.0, 0.0)).scale(2.0),
		Case::scene("gfx_shape.layer_clip", [2560, 1600], |_, _| layer_shape(1.0)).scale(2.0),
		Case::scene("gfx_shape.layer_raster", [2560, 1600], |_, _| layer_shape(0.9)).scale(2.0),
		Case::scene("gfx_shape.glass", [2560, 1600], |_, _| glass()).scale(2.0),
	]
}

/// A row of overlapping shapes covering one band.
fn band(y: f32, exponent: f32, count: u8) -> Vec<Shape> {
	(0..count)
		.map(|i| {
			let x = f32::from(i) * 150.0 + 10.0;
			let r = 20.0 + f32::from(i % 4) * 12.0;
			Shape {
				rect: Rect::new(x, y + f32::from(i % 3) * 10.0, 180.0, 160.0),
				radii: Radii {
					tl:       Vec2::new(r, r),
					tr:       Vec2::new(r * 1.5, r),
					br:       Vec2::new(r, r * 0.8),
					bl:       Vec2::new(r * 0.6, r * 0.6),
					exponent: 2.0,
				},
				exponent,
			}
		})
		.collect()
}

/// Eight bands of eight-shape unions, filled full width and overlapping
/// pairwise, so every pixel evaluates two sets.
fn sets(exponent: f32, smoothness: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..8u8 {
		let set = ShapeSet::new(band(f32::from(row) * 97.5 - 90.0, exponent, 8), smoothness);
		let shade = f32::from(row) / 8.0;
		scene.fill_shape(&set, &Paint::Solid(Rgba::new(shade, 0.6, 1.0 - shade, 0.7)));
	}
	scene
}

/// Full-window vertical stripes.
fn stripes(scene: &mut Scene, count: u8) {
	let width = 1280.0 / f32::from(count);
	for i in 0..count {
		let shade = f32::from(i) / f32::from(count);
		scene.fill(
			Rect::new(f32::from(i) * width, 0.0, width, 800.0),
			Radii::ZERO,
			&Paint::Solid(Rgba::new(shade, 0.3, 0.7, 1.0)),
		);
	}
}

/// Two bands of squircles (exponents 5 and 3) in one smooth set.
fn two_bands() -> ShapeSet {
	let mut shapes = band(40.0, 5.0, 8);
	shapes.extend(band(420.0, 3.0, 8));
	ShapeSet::new(shapes, 16.0)
}

/// A full-window layer clipped by a squircle shape set over striped content:
/// opacity 1 draws it inline (shape clip per content draw), below 1 rasters
/// it (content clip, then the composite's shape coverage).
fn layer_shape(opacity: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let mut layer = Layer::new(Rect::new(0.0, 0.0, 1280.0, 800.0));
	layer.opacity = opacity;
	layer.shape = Some(two_bands());
	scene.push_layer(layer);
	stripes(&mut scene, 32);
	scene.pop_layer();
	scene
}

/// A full-window glass backdrop over stripes within a two-band squircle
/// set.
fn glass() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	stripes(&mut scene, 64);
	let mut layer = Layer::new(Rect::new(0.0, 0.0, 1280.0, 800.0));
	layer.shape = Some(two_bands());
	layer.backdrop = vec![Filter::Glass(Glass::new(0.5, false))];
	scene.push_layer(layer);
	scene.pop_layer();
	scene
}
