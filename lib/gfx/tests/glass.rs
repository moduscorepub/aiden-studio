//! Pixel regressions for liquid glass ([`Glass`]): the measured tone of its
//! face, regions batched into one atlas keeping their own shapes, the lens
//! along the edge reading inward, and unformed glass changing nothing.

use aiden_color::Rgba;
use aiden_gfx::*;

use super::test_gpu;

struct NoGlyphs;
impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

/// A capsule over `rect`.
fn capsule(rect: Rect) -> ShapeSet {
	let radius = rect.w.min(rect.h) * 0.5;
	ShapeSet::new(vec![Shape { rect, radii: Radii::all(radius), exponent: 2.0 }], 0.0)
}

/// `glass` over each of `rects` (capsules), on `backdrop`.
fn scene(backdrop: impl FnOnce(&mut Scene), glass: Glass, rects: &[Rect]) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	backdrop(&mut scene);
	for &rect in rects {
		let mut layer = Layer::new(rect);
		layer.shape = Some(capsule(rect));
		layer.backdrop = vec![Filter::Glass(glass)];
		scene.push_layer(layer);
		scene.pop_layer();
	}
	scene
}

fn draw(scene: &Scene, width: u32, height: u32) -> Image {
	let gpu = test_gpu::device().unwrap();
	let mut renderer = Renderer::new(&gpu);
	renderer.render_to_image(&gpu, scene, &mut NoGlyphs, width, height, 1.0, Rgba::TRANSPARENT)
}

fn flat(color: Rgba) -> impl FnOnce(&mut Scene) {
	move |scene: &mut Scene| {
		scene.fill(Rect::new(0.0, 0.0, 400.0, 120.0), Radii::ZERO, &Paint::Solid(color));
	}
}

fn near(actual: u8, expected: f32) {
	assert!((f32::from(actual) - expected).abs() <= 3.0, "{actual} != {expected}");
}

/// Regular glass tones a flat backdrop as iOS's measured in-app glass does:
/// light 132.5 + 0.502 x, dark 31.72 + 254.40 x - 101.01 x² (x = input / 255)
/// up to small dark glass's cap of .6 (153).
#[cfg_attr(not(target_os = "macos"), test)]
fn regular_glass_tones_flat_backdrops_as_measured() {
	let rect = Rect::new(40.0, 30.0, 80.0, 48.0);
	for (dark, black, white) in [(false, 132.5, 255.0), (true, 31.72, 153.0)] {
		let glass = Glass::new(0.5, dark);
		let over_black = draw(&scene(flat(Rgba::BLACK), glass, &[rect]), 160, 110);
		let over_white = draw(&scene(flat(Rgba::WHITE), glass, &[rect]), 160, 110);
		near(over_black.pixel(80, 54).0[0], black);
		near(over_white.pixel(80, 54).0[0], white);
		assert_eq!(over_black.pixel(10, 10).0[0], 0, "outside the glass is the backdrop");
	}
}

/// Glass regions far apart share one atlas and its blur, each toned from
/// its own backdrop through its own shape.
#[cfg_attr(not(target_os = "macos"), test)]
fn batched_glass_keeps_each_region() {
	let halves = |scene: &mut Scene| {
		scene.fill(Rect::new(0.0, 0.0, 200.0, 120.0), Radii::ZERO, &Paint::Solid(Rgba::BLACK));
		scene.fill(Rect::new(200.0, 0.0, 200.0, 120.0), Radii::ZERO, &Paint::Solid(Rgba::WHITE));
	};
	let rects = [Rect::new(60.0, 36.0, 80.0, 48.0), Rect::new(260.0, 36.0, 80.0, 48.0)];
	let image = draw(&scene(halves, Glass::new(0.5, true), &rects), 400, 120);
	near(image.pixel(100, 60).0[0], 31.72);
	near(image.pixel(300, 60).0[0], 153.0);
	assert_eq!(image.pixel(150, 60).0[0], 0, "between them the backdrop is untouched");
}

/// Along the edge the glass shows the backdrop from further in: a stripe
/// 0.55 of the band inside a capsule's end shows at the rim, where without
/// the lens the black under the rim would.
#[cfg_attr(not(target_os = "macos"), test)]
fn lens_shows_the_backdrop_from_further_in() {
	// Height 40: corner radius 20, band 12, the stripe at depth 6.6.
	let rect = Rect::new(40.0, 40.0, 120.0, 40.0);
	let stripe = |scene: &mut Scene| {
		flat(Rgba::BLACK)(scene);
		scene.fill(Rect::new(45.6, 0.0, 2.0, 120.0), Radii::ZERO, &Paint::Solid(Rgba::WHITE));
	};
	let image = draw(&scene(stripe, Glass::new(0.0, false), &[rect]), 200, 120);
	let rim = image.pixel(43, 60).0[0];
	let inside = image.pixel(52, 60).0[0];
	assert!(rim > inside.saturating_add(30), "rim {rim} shows the stripe; inside {inside}");
}

/// Unformed glass leaves the backdrop as it is.
#[cfg_attr(not(target_os = "macos"), test)]
fn unformed_glass_changes_nothing() {
	let glass = Glass { amount: 0.0, ..Glass::new(0.5, false) };
	let image =
		draw(&scene(flat(Rgba::BLACK), glass, &[Rect::new(40.0, 30.0, 80.0, 48.0)]), 160, 110);
	assert_eq!(image.pixel(80, 54).0, [0, 0, 0, 255]);
}

test_gpu::batch!(shared_device_regressions:
	regular_glass_tones_flat_backdrops_as_measured,
	batched_glass_keeps_each_region,
	lens_shows_the_backdrop_from_further_in,
	unformed_glass_changes_nothing,
);
