//! The GPU monochrome filter keeps the silhouette's edge in full ink
//! within the stroke's square window.

use aiden_ui::{
	color::Rgba,
	gfx::{GlyphImage, GlyphKey, GlyphSource, Gpu, Layer, Paint, Radii, Rect, Renderer, Scene},
};
use aiden::view::monochrome;

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

const INK: Rgba = Rgba::new(0.0, 1.0, 0.0, 1.0);

#[test]
fn stroke_keeps_full_ink_within_its_square_window_of_the_edge() {
	let gpu = Gpu::new().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let mut layer = Layer::new(Rect::new(0.0, 0.0, 256.0, 256.0));
	layer.filters.push(monochrome::filter(INK, 1.0, 40.0));
	scene.push_layer(layer);
	// A white L from the extent's left edge, its top-right quadrant cut out
	// (a concave corner at 128, 128).
	let white = Paint::Solid(Rgba::WHITE);
	scene.fill(Rect::new(0.0, 20.0, 128.0, 216.0), Radii::ZERO, &white);
	scene.fill(Rect::new(128.0, 128.0, 108.0, 108.0), Radii::ZERO, &white);
	scene.pop_layer();
	let image =
		renderer.render_to_image(&gpu, &scene, &mut NoGlyphs, 256, 256, 1.0, Rgba::TRANSPARENT);
	let alpha = |x, y| image.pixel(x, y).0[3];
	assert_eq!(alpha(60, 59), 255, "39 px below the top edge");
	assert_eq!(alpha(60, 60), 0, "40 px below it drops out");
	assert_eq!(alpha(39, 180), 255, "past the extent's left border counts as transparent");
	assert_eq!(alpha(40, 180), 0, "40 px from that border drops out");
	assert_eq!(alpha(98, 158), 255, "diagonal to the corner: square window, not round");
	assert_eq!(alpha(87, 169), 0, "farther along the diagonal drops out");
	assert_eq!(image.pixel(98, 158).0[1], 255, "full ink");
}
