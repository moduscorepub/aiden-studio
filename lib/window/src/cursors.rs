//! Custom cursors drawn on the GPU: the rasterizer aiden-platform's hosts
//! draw a [`CursorImage`](aiden_ui::CursorImage)'s document with
//! ([`aiden_platform::set_cursor_rasterizer`]), through the svg-gfx
//! drawing the screen shows, read back once per cursor, angle and scale
//! (hosts keep what they made).

use std::rc::Rc;

use aiden_ui::{
	gfx::{AtlasGeometry, GlyphImage, GlyphKey, GlyphSource, Gpu, Renderer},
	picture::{Picture, PremulBitmap, render},
};

/// The glyph atlas of a cursor's renderer: the smallest, as cursors draw no
/// text.
const ATLAS: AtlasGeometry = AtlasGeometry { page: 16, mono_pages: 1, color_pages: 1 };

/// Installs the rasterizer drawing custom cursors on `gpu` on the calling
/// thread, the windows' one; it draws nothing once `gpu` is gone.
pub fn install(gpu: &Rc<Gpu>) {
	let gpu = Rc::downgrade(gpu);
	aiden_platform::set_cursor_rasterizer(move |svg, size| {
		gpu.upgrade().and_then(|gpu| draw(&gpu, svg, size))
	});
}

/// The SVG document `svg` stretched over `size` pixels on `gpu`.
fn draw(gpu: &Gpu, svg: &str, size: [u32; 2]) -> Option<PremulBitmap> {
	let svg = aiden_media::Svg::parse(svg.as_bytes(), None)
		.inspect_err(|err| tracing::warn!(%err, "cannot parse a custom cursor"))
		.ok()?;
	let mut renderer = Renderer::with_atlas_geometry(gpu, ATLAS);
	let drawn = render(gpu, &mut renderer, &mut NoGlyphs, &Picture::new(svg, size));
	if drawn.is_none() {
		tracing::warn!(?size, "cannot draw a custom cursor");
	}
	drawn
}

/// The glyphs of a cursor: none.
struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

#[cfg(test)]
mod tests {
	use aiden_platform::{Cursor, CursorImage, Vec2, cursor_image};

	use super::*;

	#[test]
	fn turns_about_the_hotspot() {
		let gpu = Rc::new(Gpu::new().expect("GPU"));
		install(&gpu);
		// A black square at the top-right corner of a 32-point cursor.
		let look = CursorImage {
			svg:      "<rect x='22' y='2' width='8' height='8' fill='black'/>",
			hotspot:  Vec2::new(16.0, 16.0),
			size:     32,
			shadow:   true,
			fallback: Cursor::Grab,
		};
		let alpha = |angle, (x, y): (usize, usize)| {
			let drawn = cursor_image(&look, angle, 2.0).expect("drawn");
			assert_eq!((drawn.width, drawn.height, drawn.scale), (64, 64, 2.0));
			drawn.pixels[y * 64 + x].0
		};
		let (corner, opposite) = ((52, 12), (63 - 52, 63 - 12));
		assert_eq!(alpha(0, corner), [0, 0, 0, 255]);
		assert_eq!(alpha(0, opposite)[3], 0, "nothing opposite");
		assert_eq!(alpha(180, opposite), [0, 0, 0, 255], "half a turn carries it across");
		assert_eq!(alpha(180, corner)[3], 0);
		// The shadow falls below and right of the square on screen at either
		// angle: (44, 4)–(60, 20) px unturned, (4, 44)–(20, 60) turned.
		for (angle, below, above) in [(0, (61, 21), (43, 3)), (180, (21, 61), (3, 43))] {
			let [r, g, b, a] = alpha(angle, below);
			assert!([r, g, b] == [0; 3] && a > 0 && a < 255, "shadow at {angle}°: {a}");
			assert!(alpha(angle, above)[3] < a, "the shadow leans below and right at {angle}°");
		}
	}
}
