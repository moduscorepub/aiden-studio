//! The GPU retro filter draws a grid of square pixels in a few levels per
//! channel, the last row of each dimmed like a scanline; the CRT filter
//! curves the picture onto a tube with black glass in its corners and splits
//! its columns into an aperture grille.

use std::collections::BTreeSet;

use aiden_ui::{
	color::Rgba,
	gfx::{
		Filter, GlyphImage, GlyphKey, GlyphSource, Gpu, Image, Layer, Paint, Radii, Rect, Renderer,
		Scene,
	},
};
use aiden::view::retro;

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

/// `width` × `height` px of 1 px wide gray columns, darkest at the left,
/// under `filter`.
fn gray_ramp(filter: Filter, width: u16, height: u16) -> Image {
	let gpu = Gpu::new().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let mut layer = Layer::new(Rect::new(0.0, 0.0, f32::from(width), f32::from(height)));
	layer.filters.push(filter);
	scene.push_layer(layer);
	for x in 0..width {
		let v = f32::from(x) / f32::from(width - 1);
		let column = Paint::Solid(Rgba::new(v, v, v, 1.0));
		scene.fill(Rect::new(f32::from(x), 0.0, 1.0, f32::from(height)), Radii::ZERO, &column);
	}
	scene.pop_layer();
	renderer.render_to_image(
		&gpu,
		&scene,
		&mut NoGlyphs,
		u32::from(width),
		u32::from(height),
		1.0,
		Rgba::TRANSPARENT,
	)
}

#[test]
fn grid_pixels_are_uniform_and_take_few_levels() {
	let image = gray_ramp(retro::retro(4.0, 2.0, 0.0), 64, 16);
	let mut levels = BTreeSet::new();
	for y in 0..16 {
		for x in 0..64 {
			let px = image.pixel(x, y).0;
			assert_eq!(
				px,
				image.pixel(x / 4 * 4, y / 4 * 4).0,
				"({x}, {y}) differs from its grid pixel"
			);
			assert_eq!(px[3], 255, "opaque stays opaque");
			levels.insert(px[0]);
		}
	}
	assert_eq!(levels.len(), 2, "two levels per channel: {levels:?}");
	// The ramp's ends keep their extremes; between them the dither mixes both.
	assert_eq!(image.pixel(0, 0).0[0], *levels.first().expect("a level"));
	assert_eq!(image.pixel(63, 0).0[0], *levels.last().expect("a level"));
	let middle: BTreeSet<_> = (0..4).map(|y| image.pixel(32, y * 4).0[0]).collect();
	assert_eq!(middle.len(), 2, "a mid gray dithers between both levels");
}

#[test]
fn scanlines_dim_the_last_row_of_each_grid_pixel() {
	let lit = gray_ramp(retro::retro(4.0, 256.0, 0.0), 64, 16);
	let lined = gray_ramp(retro::retro(4.0, 256.0, 0.5), 64, 16);
	let x = 60;
	for y in 0..16 {
		let (plain, line) = (lit.pixel(x, y).0[0], lined.pixel(x, y).0[0]);
		if y % 4 == 3 {
			assert!(line < plain, "row {y}: {line} ≥ {plain}");
		} else {
			assert_eq!(line, plain, "row {y} keeps its color");
		}
	}
}

#[test]
fn a_flat_tube_without_mask_or_glow_keeps_the_picture() {
	let plain = gray_ramp(retro::retro(0.0, 256.0, 0.0), 96, 64);
	let tube = gray_ramp(retro::crt(0.0, 0.0, 0.0), 96, 64);
	for (x, y) in [(48, 32), (10, 10), (90, 60)] {
		let (a, b) = (plain.pixel(x, y).0, tube.pixel(x, y).0);
		assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1), "({x}, {y}): {a:?} vs {b:?}");
	}
}

#[test]
fn a_curved_tube_has_black_glass_in_its_corners() {
	let flat = gray_ramp(retro::crt(0.0, 0.0, 0.0), 96, 64);
	let tube = gray_ramp(retro::crt(1.0, 0.0, 0.0), 96, 64);
	assert_eq!(tube.pixel(95, 0).0, [0, 0, 0, 255], "the corner is opaque black");
	assert!(flat.pixel(95, 0).0[0] > 200, "the flat corner shows the ramp's light end");
	let (center, curved) = (flat.pixel(48, 32).0[0], tube.pixel(48, 32).0[0]);
	assert!(center.abs_diff(curved) <= 2, "the center stays put: {center} vs {curved}");
}

#[test]
fn the_mask_splits_device_columns_into_red_green_and_blue() {
	let open = gray_ramp(retro::crt(0.0, 0.0, 0.0), 96, 64);
	let grille = gray_ramp(retro::crt(0.0, 1.0, 0.0), 96, 64);
	let y = 32;
	// Light columns, each the brightest of its beam within the triad.
	for x in 60..63 {
		let px = grille.pixel(x, y).0;
		let beam = x as usize % 3;
		let others = (0..3).filter(|&c| c != beam).map(|c| px[c]);
		assert!(others.clone().all(|o| o < px[beam]), "column {x}: {px:?}");
	}
	let px = open.pixel(61, y).0;
	assert!(px[0] == px[1] && px[1] == px[2], "no mask keeps gray: {px:?}");
}
