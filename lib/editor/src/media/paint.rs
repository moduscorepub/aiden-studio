//! The stage's painter: what shows under transparent images (the
//! checkerboard or a solid backdrop, [`Backdrop`]), the
//! image's textures (tiles, mip levels, frames) with their seams snapped
//! to device pixels, cached SVG rasters at the current camera transform,
//! nearest or linear sampling, and the pixel grid at high zoom. It reads a
//! [`Scene`] the view rewrites on change and draws in paint only: panning
//! and zooming never restyle or lay out.

use std::{cell::RefCell, hash::Hasher, rc::Rc};

use aiden_color::{PremulRgba8, Rgba};
use aiden_math::{Size, Vec2};
use aiden_media::{Backdrop, Svg};
use aiden_ui::{
	ImageKey, PaintCx, Painted, VarColor,
	gfx::{self, Radii, Rect, Sampling},
};

use super::camera::Pose;

/// Side of the checkerboard's squares (CSS px).
const CHECK: f32 = 8.0;
/// Side of the cached checkerboard texture (CSS px, a multiple of two
/// squares); the board is drawn as a grid of these.
const CHECK_TILE: f32 = 256.0;
/// Corner radius of the image (CSS px).
const RADIUS: f32 = 2.0;
/// Zoom where the pixel grid starts fading in, and where it is fully shown.
const GRID: (f32, f32) = (4.0, 8.0);

/// One texture to draw: where it lies in image px `[x, y, w, h]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
	/// Its rectangle in image px.
	pub rect: Rect,
	/// The uploaded texture.
	pub key:  ImageKey,
}

/// What the painter draws (the view writes it, then marks paint).
#[derive(Default)]
pub struct Scene {
	/// Textures bottom to top.
	pub draws:    Vec<Draw>,
	/// A retained SVG, instead of image textures.
	pub svg:      Option<Svg>,
	/// Where the image is.
	pub pose:     Option<Pose>,
	/// The image's size (image px).
	pub size:     Size,
	/// Nearest sampling (zoom ≥ 100%).
	pub nearest:  bool,
	/// The zoom (1 = 100%), for the pixel grid.
	pub zoom:     f32,
	/// Image px per grid cell (1 for rasters; 0: no grid, as for SVG).
	pub cell:     f32,
	/// What shows under its transparent pixels.
	pub backdrop: Backdrop,
}

/// The view's end of the painter.
pub type Shared = Rc<RefCell<Scene>>;

/// The stage's painted content, drawing `scene` (clipped to its content box).
pub struct StagePainted {
	/// The view's scene.
	scene:  Shared,
	/// The checkerboard's two tokens, the solid backdrop's (whichever is
	/// shown) and the pixel grid's.
	tokens: [VarColor; 4],
}

impl StagePainted {
	/// Painted content drawing `scene`.
	pub fn new(scene: &Shared) -> Self {
		Self { scene: Rc::clone(scene), tokens: Default::default() }
	}
}

impl Painted for StagePainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let scene = self.scene.borrow();
		let [a, b, solid, grid] = &mut self.tokens;
		let color = |token: &mut VarColor, name: &str| {
			token.sync(cx.style, name);
			token.get(Rgba::TRANSPARENT)
		};
		let under = match scene.backdrop {
			Backdrop::None => Under::None,
			Backdrop::Checker => Under::Check([color(a, "--ed-check-a"), color(b, "--ed-check-b")]),
			Backdrop::Dark => Under::Solid(color(solid, "--ed-backdrop-dark")),
			Backdrop::Light => Under::Solid(color(solid, "--ed-backdrop-light")),
		};
		let grid = color(grid, "--ed-grid");
		paint(&scene, under, grid, cx);
	}
}

/// What the stage paints under the image.
#[derive(Clone, Copy)]
enum Under {
	/// Nothing: the image is opaque.
	None,
	/// The checkerboard in `--ed-check-a` and `--ed-check-b`.
	Check([Rgba; 2]),
	/// One color: `--ed-backdrop-dark` or `--ed-backdrop-light`.
	Solid(Rgba),
}

/// The grid's opacity at `zoom`: none below 400%, full from 800%.
pub fn grid_alpha(zoom: f32) -> f32 {
	((zoom - GRID.0) / (GRID.1 - GRID.0)).clamp(0.0, 1.0)
}

/// `v` snapped to the device pixel grid.
fn snap(v: f32, scale: f32) -> f32 {
	(v * scale).round() / scale
}

/// Paints `scene` into the stage over `under`, its pixel grid in `lines`.
fn paint(scene: &Scene, under: Under, lines: Rgba, cx: &mut PaintCx<'_>) {
	let Some(pose) = scene.pose else {
		return;
	};
	let content = cx.content.raw();
	let scale = cx.scale.max(0.1);
	let (x, y) = (content.x + pose.origin.x, content.y + pose.origin.y);
	let (w, h) = (scene.size.w * pose.k, scene.size.h * pose.k);
	let image = if scene.svg.is_some() {
		Rect { x, y, w, h }
	} else {
		let x0 = snap(x, scale);
		let y0 = snap(y, scale);
		Rect { x: x0, y: y0, w: snap(x + w, scale) - x0, h: snap(y + h, scale) - y0 }
	};
	let shown = image.intersect(&content);
	if shown.is_empty() {
		return;
	}
	cx.scene.push_clip(content, Radii::ZERO);
	cx.scene.push_clip(image, Radii::all(RADIUS));
	match under {
		Under::None => {},
		Under::Check(colors) => checkerboard(cx, colors, image, shown),
		Under::Solid(color) => cx.scene.fill(shown, Radii::ZERO, &gfx::Paint::Solid(color)),
	}
	if let Some(svg) = &scene.svg {
		cx.zoom_svg(svg.drawing(), Rgba::BLACK, image, content);
	} else {
		let sampling = if scene.nearest {
			Sampling::Nearest
		} else {
			Sampling::Linear
		};
		for draw in &scene.draws {
			let Some(id) = cx.image(draw.key) else {
				continue;
			};
			let dr = draw.rect;
			// Both edges snapped the same way: abutting tiles share their seam.
			let l = snap(x + dr.x * pose.k, scale);
			let t = snap(y + dr.y * pose.k, scale);
			let r = snap(x + (dr.x + dr.w) * pose.k, scale);
			let b = snap(y + (dr.y + dr.h) * pose.k, scale);
			let rect = Rect { x: l, y: t, w: r - l, h: b - t };
			if rect.intersects(&shown) {
				cx.scene.image(rect, Radii::ZERO, id, 1.0, sampling);
			}
		}
	}
	let alpha = grid_alpha(scene.zoom);
	if alpha > 0.0 && scene.cell > 0.0 {
		grid(cx, scene, pose, Vec2::new(x, y), shown, alpha, lines);
	}
	cx.scene.pop_clip();
	cx.scene.pop_clip();
}

/// The checkerboard behind the image: 8 px squares of `colors`
/// (`--ed-check-a`, `--ed-check-b`) anchored at the image's corner, drawn
/// from one cached texture.
fn checkerboard(cx: &mut PaintCx<'_>, colors: [Rgba; 2], image: Rect, shown: Rect) {
	let [a, b] = colors.map(|c| c.to_rgba8().premultiply());
	let scale = cx.scale.max(0.1);
	let side = (CHECK_TILE * scale).round() as u32;
	let square = (CHECK * scale).round().max(1.0) as u32;
	let mut hash = aiden_hash::hasher();
	hash.write(b"ed-img-check");
	hash.write(&a.0);
	hash.write(&b.0);
	hash.write_u32(square);
	let key = hash.finish();
	let Some(id) = cx
		.raster_image(key, [side, side], &|pixmap| fill_check(pixmap.data_mut(), side, square, a, b))
	else {
		return;
	};
	let step = side as f32 / scale;
	let first = |from: f32, at: f32| from + ((at - from) / step).floor().max(0.0) * step;
	let count = |from: f32, to: f32| ((to - from) / step).ceil().max(0.0) as u32;
	let (x0, y0) = (first(image.x, shown.x), first(image.y, shown.y));
	for j in 0..count(y0, shown.bottom()) {
		let ty = y0 + j as f32 * step;
		for i in 0..count(x0, shown.right()) {
			let tx = x0 + i as f32 * step;
			cx.scene.image(
				Rect { x: tx, y: ty, w: step, h: step },
				Radii::ZERO,
				id,
				1.0,
				Sampling::Nearest,
			);
		}
	}
}

/// Fills a `side`² RGBA8 premultiplied buffer with `square`-px squares of
/// `a` (even) and `b` (odd).
fn fill_check(data: &mut [u8], side: u32, square: u32, a: PremulRgba8, b: PremulRgba8) {
	for (row, line) in data.chunks_exact_mut(side as usize * 4).enumerate() {
		let odd_row = (row as u32 / square) & 1;
		for (col, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
			let odd = ((col as u32 / square) & 1) ^ odd_row;
			px.copy_from_slice(if odd == 0 { &a.0 } else { &b.0 });
		}
	}
}

/// The pixel grid over the shown part: one device px lines in `--ed-grid`
/// (`color`) at every image pixel boundary.
fn grid(
	cx: &mut PaintCx<'_>,
	scene: &Scene,
	pose: Pose,
	at: Vec2,
	shown: Rect,
	alpha: f32,
	color: Rgba,
) {
	let paint = gfx::Paint::Solid(color.with_alpha(color.a() * alpha));
	let scale = cx.scale.max(0.1);
	let line = 1.0 / scale;
	let step = scene.cell * pose.k;
	let first = |from: f32, lo: f32| ((lo - from) / step).ceil().max(1.0);
	let mut i = first(at.x, shown.x);
	loop {
		let gx = snap(at.x + i * step, scale);
		if gx >= shown.right() || i * scene.cell >= scene.size.w {
			break;
		}
		cx.scene
			.fill(Rect { x: gx, y: shown.y, w: line, h: shown.h }, Radii::ZERO, &paint);
		i += 1.0;
	}
	let mut j = first(at.y, shown.y);
	loop {
		let gy = snap(at.y + j * step, scale);
		if gy >= shown.bottom() || j * scene.cell >= scene.size.h {
			break;
		}
		cx.scene
			.fill(Rect { x: shown.x, y: gy, w: shown.w, h: line }, Radii::ZERO, &paint);
		j += 1.0;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn grid_fades_in_between_400_and_800_percent() {
		assert_eq!(grid_alpha(3.0), 0.0);
		assert_eq!(grid_alpha(4.0), 0.0);
		assert!((grid_alpha(6.0) - 0.5).abs() < 1e-6);
		assert_eq!(grid_alpha(8.0), 1.0);
		assert_eq!(grid_alpha(32.0), 1.0);
	}

	#[test]
	fn checkerboard_alternates_squares() {
		let (a, b) = (PremulRgba8([1, 1, 1, 1]), PremulRgba8([2, 2, 2, 2]));
		let mut data = vec![0; 4 * 4 * 4];
		fill_check(&mut data, 4, 2, a, b);
		let at = |x: usize, y: usize| data[(y * 4 + x) * 4];
		assert_eq!([at(0, 0), at(1, 1), at(2, 0), at(0, 2), at(2, 2), at(3, 3)], [1, 1, 2, 2, 1, 1]);
	}
}
