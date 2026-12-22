//! The client-side frame of a window that draws its own decorations (the
//! compositor granted no server-side ones and its chrome is not
//! [`Chrome::None`](crate::Chrome::None)), after GTK and libadwaita.
//!
//! While the window floats (not maximized, full screen or tiled) its
//! corners are rounded by [`RADIUS`] (the app clips its content to them,
//! `Host::window_radius`) and a drop shadow surrounds it: libadwaita's
//! window shadow, lighter while the window is inactive, drawn on the CPU
//! into shared-memory buffers on eight subsurfaces placed below the window:
//! a square strip at each corner and an edge strip along each side between
//! them. The shadow is the same all along an edge, so an edge's buffer is
//! one pixel long and `wp_viewport` stretches it: resizing the window only
//! moves the strips and stretches the edges, as an interactive resize
//! reconfigures it many times a second. The buffers are redrawn when the
//! scale or activation changes, the corners also while the window is too
//! small for the full radius, and the edges on every resize without
//! `wp_viewporter` (one line across them computed, then tiled). The input
//! regions are GTK's resize handles: a [`HANDLE`]-wide band outside the
//! edges whose ends ([`CORNER`] along each edge) resize diagonally. The
//! shadow lies outside the window geometry (`xdg_surface.set_window_geometry`
//! covers the content only), so the compositor snaps and tiles the content.

use std::{
	cell::{Cell, RefCell},
	iter,
};

use aiden_color::Rgba8;
use wayland_client::{
	QueueHandle,
	protocol::{
		wl_buffer::WlBuffer, wl_region::WlRegion, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
	},
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::{Conn, dispatch::State};
use crate::{DSize, DVec2, linux::window::Edge};

/// Corner radius of a floating window in points: libadwaita's
/// `--window-radius`.
pub const RADIUS: f64 = 15.0;
/// How far the shadow reaches past the window's edges in points: the
/// spread plus the blur of libadwaita's largest window shadow.
const EXTENT: i32 = 19;
/// Width of the resize band outside the window's edges in points (GTK's
/// `RESIZE_HANDLE_SIZE`).
const HANDLE: f64 = 12.0;
/// How far a corner's diagonal resize reaches along each edge in points
/// (GTK's `RESIZE_HANDLE_CORNER_SIZE`).
const CORNER: f64 = 24.0;

/// One CSS `box-shadow` of the window (black, no offset), in points.
struct Layer {
	/// Blur radius (a Gaussian of half this deviation).
	blur:   f64,
	/// Spread.
	spread: f64,
	/// Opacity of the black.
	alpha:  f64,
}

/// libadwaita's `window.csd` shadows.
const ACTIVE: [Layer; 3] = [
	Layer { blur: 14.0, spread: 5.0, alpha: 0.15 },
	Layer { blur: 5.0, spread: 2.0, alpha: 0.10 },
	Layer { blur: 0.0, spread: 1.0, alpha: 0.05 },
];
/// libadwaita's `window.csd:backdrop` shadows (an inactive window).
const BACKDROP: [Layer; 2] = [Layer { blur: 10.0, spread: 5.0, alpha: 0.08 }, Layer {
	blur:   0.0,
	spread: 1.0,
	alpha:  0.05,
}];

/// The user data of a strip's surface: its window and which strip.
#[derive(Clone, Copy, Debug)]
pub struct StripOf {
	/// The window's id.
	pub window: u64,
	/// Index into the frame's strips.
	pub strip:  usize,
}

/// Number of strips: the corners (top left, top right, bottom left, bottom
/// right), then the edges (top, bottom, left, right).
const STRIPS: usize = 8;
/// Index of the first edge strip.
const EDGES: usize = 4;

/// What the frame shows: the strips follow it when it changes, redrawn
/// when their [`Paint`] or buffer size does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
	/// Content size in whole points.
	pub size:      (i32, i32),
	/// Device pixels per point.
	pub scale:     f64,
	/// The window is active (the compositor's `activated` state).
	pub active:    bool,
	/// The window can be resized (its resize handles take input).
	pub resizable: bool,
}

/// What the strips' pixels depend on besides their buffer size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Paint {
	/// Device pixels per point of the buffers (whole without
	/// `wp_viewporter`).
	scale:   f64,
	/// The window is active (the darker shadow).
	active:  bool,
	/// The content size while it limits the corner radius (`None`: the full
	/// [`RADIUS`], with which the corners look the same at every size).
	limited: Option<(i32, i32)>,
}

impl Paint {
	/// The paint of `look`, its scale whole unless `stretch` (buffers are
	/// scaled by `wp_viewport`).
	fn of(look: Look, stretch: bool) -> Self {
		let (width, height) = look.size;
		Self {
			scale:   if stretch {
				look.scale
			} else {
				look.scale.round().max(1.0)
			},
			active:  look.active,
			limited: (corner_radius(width, height) < RADIUS).then_some(look.size),
		}
	}
}

/// A strip's attached buffer: the compositor may read it until replaced.
struct Attached {
	/// The buffer.
	buffer: WlBuffer,
	/// Its size in pixels.
	pixels: (u32, u32),
}

/// One subsurface of the frame.
struct Strip {
	/// Its surface.
	surface:    WlSurface,
	/// Its role, below the window.
	subsurface: WlSubsurface,
	/// Buffer-to-surface scaling: fractional scales and stretched edges.
	viewport:   Option<WpViewport>,
	/// The buffer attached (`None`: hidden).
	attached:   RefCell<Option<Attached>>,
}

impl Strip {
	/// Hides the strip (with the window's next commit) and frees its buffer.
	fn detach(&self) {
		if let Some(old) = self.attached.borrow_mut().take() {
			self.surface.attach(None, 0, 0);
			self.surface.commit();
			old.buffer.destroy();
		}
	}
}

/// The shadow and resize handles around a client-decorated window.
pub struct Frame {
	/// The corners, then the edges (see [`STRIPS`]).
	strips: [Strip; STRIPS],
	/// What the strips show (`None`: hidden).
	drawn:  Cell<Option<Look>>,
}

impl Frame {
	/// The frame of window `window` (`parent` its surface); `None` without
	/// `wl_subcompositor` or `wl_shm`.
	pub fn new(wl: &Conn, parent: &WlSurface, window: u64) -> Option<Self> {
		let globals = &wl.globals;
		let subcompositor = globals.subcompositor.as_ref()?;
		globals.shm.as_ref()?;
		let qh: &QueueHandle<State> = &wl.qh;
		let strips = std::array::from_fn(|strip| {
			let surface = globals
				.compositor
				.create_surface(qh, StripOf { window, strip });
			let subsurface = subcompositor.get_subsurface(&surface, parent, qh, ());
			subsurface.place_below(parent);
			let viewport = globals
				.viewporter
				.as_ref()
				.map(|viewporter| viewporter.get_viewport(&surface, qh, ()));
			Strip { surface, subsurface, viewport, attached: RefCell::new(None) }
		});
		Some(Self { strips, drawn: Cell::new(None) })
	}

	/// Shows the frame as `look`, or hides it (`None`). Returns whether
	/// anything changed; the change applies with the window's next commit
	/// (the strips are synchronized subsurfaces). A resize moves the strips
	/// and stretches the edges; buffers are drawn only for a new [`Paint`]
	/// or buffer size.
	pub fn sync(&self, wl: &Conn, look: Option<Look>) -> bool {
		let old = self.drawn.replace(look);
		if old == look {
			return false;
		}
		let Some(look) = look else {
			for strip in &self.strips {
				strip.detach();
			}
			return true;
		};
		let stretch = wl.globals.viewporter.is_some();
		let paint = Paint::of(look, stretch);
		let repaint = old.is_none_or(|old| Paint::of(old, stretch) != paint);
		let handles_changed = old.is_none_or(|old| old.resizable != look.resizable);
		let (width, height) = look.size;
		let was = old.map(|old| strips(old.size.0, old.size.1));
		for (index, (strip, rect)) in self.strips.iter().zip(strips(width, height)).enumerate() {
			let [x, y, w, h] = rect;
			if w <= 0 || h <= 0 {
				strip.detach();
				continue;
			}
			let shown = strip.attached.borrow().as_ref().map(|a| a.pixels);
			// Where the strip was, if it showed.
			let before = was.filter(|_| shown.is_some()).map(|was| was[index]);
			let full = (pixels(w, paint.scale), pixels(h, paint.scale));
			// The pixels whose shadow is computed: an edge's is the same all
			// along it, so one line across it.
			let line = if index < EDGES {
				full
			} else if index < EDGES + 2 {
				(1, full.1)
			} else {
				(full.0, 1)
			};
			let size = if stretch { line } else { full };
			let moved = before.is_none_or(|[bx, by, ..]| (bx, by) != (x, y));
			let reshaped = before.is_none_or(|[.., bw, bh]| (bw, bh) != (w, h));
			let redraw = repaint || shown != Some(size);
			if moved {
				strip.subsurface.set_position(x, y);
			}
			if redraw {
				let Some(buffer) = draw(wl, look.size, paint, rect, line, size) else {
					strip.detach();
					continue;
				};
				if strip.viewport.is_none() {
					strip.surface.set_buffer_scale(paint.scale as i32);
				}
				strip.surface.attach(Some(&buffer), 0, 0);
				strip
					.surface
					.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
				let new = Attached { buffer, pixels: size };
				if let Some(old) = strip.attached.borrow_mut().replace(new) {
					old.buffer.destroy();
				}
			}
			if reshaped && let Some(viewport) = &strip.viewport {
				viewport.set_destination(w, h);
			}
			let rehandled = redraw || moved || reshaped || handles_changed;
			if rehandled {
				let region = wl.globals.compositor.create_region(&wl.qh, ());
				if look.resizable {
					handles(&region, rect, width, height);
				}
				strip.surface.set_input_region(Some(&region));
				region.destroy();
			}
			if redraw || rehandled {
				strip.surface.commit();
			}
		}
		true
	}

	/// Where strip `index` sits relative to the window's content (points),
	/// for the pointer over it.
	pub fn origin(&self, index: usize) -> Option<DVec2> {
		let look = self.drawn.get()?;
		let [x, y, ..] = strips(look.size.0, look.size.1).get(index).copied()?;
		Some(DVec2 { x: f64::from(x), y: f64::from(y) })
	}

	/// Destroys the strips (before the window's surface).
	pub fn destroy(&self) {
		for strip in &self.strips {
			if let Some(old) = strip.attached.borrow_mut().take() {
				old.buffer.destroy();
			}
			if let Some(viewport) = &strip.viewport {
				viewport.destroy();
			}
			strip.subsurface.destroy();
			strip.surface.destroy();
		}
	}
}

/// The strips' rects `[x, y, width, height]` around a `width` × `height`
/// window (points, relative to its content), in [`STRIPS`] order: the
/// corners reach into the window by the corner radius (the rounding shows
/// the shadow), the edges lie outside between them.
fn strips(width: i32, height: i32) -> [[i32; 4]; STRIPS] {
	let r = corner_radius(width, height).ceil() as i32;
	// Where the right and bottom corners start: past the left and top ones
	// on a window narrower than two radii, so the corners never overlap.
	let (right, bottom) = ((width - r).max(r), (height - r).max(r));
	let (far_w, far_h) = (width + EXTENT - right, height + EXTENT - bottom);
	let near = EXTENT + r;
	[
		[-EXTENT, -EXTENT, near, near],
		[right, -EXTENT, far_w, near],
		[-EXTENT, bottom, near, far_h],
		[right, bottom, far_w, far_h],
		[r, -EXTENT, right - r, EXTENT],
		[r, height, right - r, EXTENT],
		[-EXTENT, r, EXTENT, bottom - r],
		[width, r, EXTENT, bottom - r],
	]
}

/// Device pixels across `points` at `scale`.
fn pixels(points: i32, scale: f64) -> u32 {
	(f64::from(points) * scale).ceil() as u32
}

/// [`RADIUS`], limited to half the window's smaller side.
fn corner_radius(width: i32, height: i32) -> f64 {
	RADIUS.min(f64::from(width.min(height).max(0)) / 2.0)
}

/// Adds the share of the resize handles of the strip at `rect` to
/// `region`: the band [`HANDLE`] wide around the `width` × `height`
/// window, less the window, in the strip's coordinates.
fn handles(region: &WlRegion, [x, y, w, h]: [i32; 4], width: i32, height: i32) {
	let band = HANDLE as i32;
	let (left, top) = ((-band).max(x), (-band).max(y));
	let (right, bottom) = ((width + band).min(x + w), (height + band).min(y + h));
	if right <= left || bottom <= top {
		return;
	}
	region.add(left - x, top - y, right - left, bottom - top);
	region.subtract(-x, -y, width, height);
}

/// The strip at `rect` around a window of `content` size drawn for `paint`
/// into a new buffer of `size` pixels: the shadow computed at the centers
/// of `line` pixels across the rect, `size` itself or one line of an edge
/// tiled along it. `None` when the buffer cannot be made.
fn draw(
	wl: &Conn,
	content: (i32, i32),
	paint: Paint,
	rect: [i32; 4],
	line: (u32, u32),
	size: (u32, u32),
) -> Option<WlBuffer> {
	let pixels = shade(content, paint, rect, line);
	if line == size {
		wl.shm_buffer(size.0, size.1, &pixels)
	} else {
		wl.shm_buffer(size.0, size.1, &tile(&pixels, line, size))
	}
}

/// The shadow around a window of `content` size drawn for `paint` at the
/// centers of `pw` × `ph` pixels spread over `rect` (points).
fn shade(content: (i32, i32), paint: Paint, rect: [i32; 4], (pw, ph): (u32, u32)) -> Vec<Rgba8> {
	let [x, y, w, h] = rect;
	let (sx, sy) = (f64::from(w) / f64::from(pw), f64::from(h) / f64::from(ph));
	let (width, height) = (f64::from(content.0), f64::from(content.1));
	let radius = corner_radius(content.0, content.1);
	let layers: &[Layer] = if paint.active { &ACTIVE } else { &BACKDROP };
	let pixel = paint.scale.recip();
	let mut pixels = Vec::with_capacity(pw as usize * ph as usize);
	for row in 0..ph {
		let py = f64::from(y) + (f64::from(row) + 0.5) * sy;
		for col in 0..pw {
			let px = f64::from(x) + (f64::from(col) + 0.5) * sx;
			let d = rounded_distance(DVec2 { x: px, y: py }, width, height, radius);
			let alpha = shadow(layers, d, pixel);
			pixels.push(Rgba8([0, 0, 0, (alpha * 255.0).round() as u8]));
		}
	}
	pixels
}

/// `line` (one row or column of `lw` × `lh` pixels) repeated to fill
/// `width` × `height`: a row down, a column's pixels across.
fn tile(line: &[Rgba8], (lw, lh): (u32, u32), (width, height): (u32, u32)) -> Vec<Rgba8> {
	let mut pixels = Vec::with_capacity(width as usize * height as usize);
	if lw == width && lh == 1 {
		for _ in 0..height {
			pixels.extend_from_slice(line);
		}
	} else {
		for &pixel in line {
			pixels.extend(iter::repeat_n(pixel, width as usize));
		}
	}
	pixels
}

/// Signed distance from `p` to the `width` × `height` rect at the origin
/// with corners rounded by `radius` (negative inside).
fn rounded_distance(p: DVec2, width: f64, height: f64, radius: f64) -> f64 {
	let (hw, hh) = (width / 2.0, height / 2.0);
	let qx = (p.x - hw).abs() - (hw - radius);
	let qy = (p.y - hh).abs() - (hh - radius);
	let outside = qx.max(0.0).hypot(qy.max(0.0));
	outside + qx.max(qy).min(0.0) - radius
}

/// Opacity of the shadow `layers` at distance `d` (points) outside the
/// window, where a device pixel spans `pixel` points: the window covers
/// what lies inside (anti-aliased over one pixel), as CSS clips an outer
/// `box-shadow` to outside the border box.
fn shadow(layers: &[Layer], d: f64, pixel: f64) -> f64 {
	let outside = (d / pixel + 0.5).clamp(0.0, 1.0);
	if outside == 0.0 {
		return 0.0;
	}
	let clear = layers.iter().fold(1.0, |clear, layer| {
		let coverage = if layer.blur > 0.0 {
			let sigma = layer.blur / 2.0;
			0.5 * erfc((d - layer.spread) / (sigma * std::f64::consts::SQRT_2))
		} else {
			((layer.spread - d) / pixel + 0.5).clamp(0.0, 1.0)
		};
		clear * layer.alpha.mul_add(-coverage, 1.0)
	});
	outside * (1.0 - clear)
}

/// The complementary error function (Abramowitz and Stegun 7.1.26,
/// absolute error below 1.5e-7).
fn erfc(x: f64) -> f64 {
	let z = x.abs();
	let t = 1.0 / 0.327_591_1f64.mul_add(z, 1.0);
	let poly = t
		* (0.254_829_592
			+ t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
	let value = poly * (-z * z).exp();
	if x >= 0.0 { value } else { 2.0 - value }
}

/// The resize edge at `pos` (points relative to the content) of a framed
/// window of `size`: in the band outside its edges, where the ends near
/// the corners resize diagonally, and in the corners the rounding cuts off
/// the content.
pub fn edge(pos: DVec2, size: DSize) -> Option<Edge> {
	let (x, y, w, h) = (pos.x, pos.y, size.w, size.h);
	if x < -HANDLE || y < -HANDLE || x > w + HANDLE || y > h + HANDLE {
		return None;
	}
	let corner = CORNER.max(RADIUS);
	let (near_left, near_right) = (x < corner, x > w - corner);
	let (near_top, near_bottom) = (y < corner, y > h - corner);
	let side = |low: bool, high: bool, before: Edge, after: Edge, plain: Edge| {
		if low {
			before
		} else if high {
			after
		} else {
			plain
		}
	};
	let edge = if x < 0.0 {
		side(near_top, near_bottom, Edge::TopLeft, Edge::BottomLeft, Edge::Left)
	} else if x > w {
		side(near_top, near_bottom, Edge::TopRight, Edge::BottomRight, Edge::Right)
	} else if y < 0.0 {
		side(near_left, near_right, Edge::TopLeft, Edge::TopRight, Edge::Top)
	} else if y > h {
		side(near_left, near_right, Edge::BottomLeft, Edge::BottomRight, Edge::Bottom)
	} else {
		let radius = RADIUS.min(w.min(h) / 2.0);
		if rounded_distance(pos, w, h, radius) <= 0.0 {
			return None;
		}
		match (x < w / 2.0, y < h / 2.0) {
			(true, true) => Edge::TopLeft,
			(false, true) => Edge::TopRight,
			(true, false) => Edge::BottomLeft,
			(false, false) => Edge::BottomRight,
		}
	};
	Some(edge)
}

/// A `width` × `height` rect at the origin with corners rounded by
/// `radius`, as rects `[x, y, width, height]`: the middle band, then one
/// row of 1-px slices per corner row, each inset to the circle (so blur
/// does not bleed out of the rounded corners).
/// The radius is limited to half the smaller side; an empty size gives no
/// rects, a zero radius the one rect.
pub fn rounded_slices(width: i32, height: i32, radius: i32) -> Vec<[i32; 4]> {
	if width <= 0 || height <= 0 {
		return Vec::new();
	}
	let radius = radius.clamp(0, width.min(height) / 2);
	let mut slices = Vec::with_capacity(1 + 2 * radius as usize);
	if height > 2 * radius {
		slices.push([0, radius, width, height - 2 * radius]);
	}
	let r = f64::from(radius);
	for row in 0..radius {
		let dy = f64::from(radius - row) - 0.5;
		let dx = dy.mul_add(-dy, r * r).max(0.0).sqrt();
		let inset = (r - (dx + 0.5).round()).max(0.0) as i32;
		let span = width - 2 * inset;
		if span <= 0 {
			continue;
		}
		slices.push([inset, row, span, 1]);
		slices.push([inset, height - 1 - row, span, 1]);
	}
	slices
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The area the slices cover (they must not overlap).
	fn area(slices: &[[i32; 4]]) -> i32 {
		slices.iter().map(|[_, _, w, h]| w * h).sum()
	}

	#[test]
	fn square_corners_are_one_rect() {
		assert_eq!(rounded_slices(300, 200, 0), vec![[0, 0, 300, 200]]);
		assert!(rounded_slices(0, 200, 15).is_empty());
		assert!(rounded_slices(300, -1, 15).is_empty());
	}

	#[test]
	fn rounded_corners_are_carved_row_by_row() {
		let slices = rounded_slices(300, 200, 15);
		assert_eq!(slices[0], [0, 15, 300, 170], "the middle band spans the width");
		assert_eq!(slices.len(), 1 + 2 * 15);
		let top = slices[1];
		assert_eq!((top[1], top[3]), (0, 1), "the first corner row is one pixel high");
		assert!(top[0] > 0 && top[0] + top[2] == 300 - top[0], "each row is inset symmetrically");
		let last = slices[slices.len() - 2];
		assert_eq!(last[0], 0, "the row next to the band reaches the edge");
		assert!(area(&slices) < 300 * 200, "the corners are carved out");
		let bottom = slices[2];
		assert_eq!(bottom[1], 199, "bottom rows mirror the top ones");
		assert_eq!(bottom[0], top[0]);
	}

	#[test]
	fn a_radius_past_half_the_size_is_limited() {
		let slices = rounded_slices(40, 20, 50);
		assert!(
			slices
				.iter()
				.all(|&[x, y, w, h]| { x >= 0 && y >= 0 && w > 0 && h == 1 && x + w <= 40 && y < 20 })
		);
		assert_eq!(slices.len(), 20, "one slice per row: the corners meet in the middle");
		assert!(slices.iter().any(|&[_, y, ..]| y == 9) && slices.iter().any(|&[_, y, ..]| y == 10));
	}

	#[test]
	fn the_shadow_fades_out_and_stays_outside_the_window() {
		assert_eq!(shadow(&ACTIVE, -3.0, 1.0), 0.0, "nothing under the window");
		let near = shadow(&ACTIVE, 1.0, 1.0);
		let far = shadow(&ACTIVE, f64::from(EXTENT), 1.0);
		assert!(near > 0.1 && near < 0.35, "{near}");
		assert!(far < 0.01, "{far}");
		assert!(shadow(&BACKDROP, 4.0, 1.0) < shadow(&ACTIVE, 4.0, 1.0), "inactive is lighter");
	}

	#[test]
	fn strips_cover_the_shadow_once() {
		for (width, height) in [(800, 600), (31, 29), (20, 40), (29, 29), (1, 1)] {
			let rects = strips(width, height);
			let r = corner_radius(width, height).ceil() as i32;
			for y in -EXTENT..height + EXTENT {
				for x in -EXTENT..width + EXTENT {
					let covering = rects
						.iter()
						.filter(|&&[rx, ry, rw, rh]| x >= rx && x < rx + rw && y >= ry && y < ry + rh)
						.count();
					let inside = x >= 0 && y >= 0 && x < width && y < height;
					let in_corner = (x < r || x >= width - r) && (y < r || y >= height - r);
					let wanted = usize::from(!inside || in_corner);
					assert_eq!(covering, wanted, "({x}, {y}) of {width}x{height}");
				}
			}
		}
	}

	#[test]
	fn a_stretched_edge_shows_the_full_shadow() {
		let size = (800, 600);
		for scale in [1.0, 1.25, 2.0] {
			let paint = Paint { scale, active: true, limited: None };
			for (index, rect) in strips(size.0, size.1).into_iter().enumerate().skip(EDGES) {
				let full = (pixels(rect[2], scale), pixels(rect[3], scale));
				let line = if index < EDGES + 2 {
					(1, full.1)
				} else {
					(full.0, 1)
				};
				let tiled = tile(&shade(size, paint, rect, line), line, full);
				assert!(tiled == shade(size, paint, rect, full), "edge {index} at {scale}");
			}
		}
	}

	#[test]
	fn corners_look_the_same_at_every_size() {
		let paint = Paint { scale: 1.5, active: false, limited: None };
		let (small, large) = (strips(400, 300), strips(1280, 900));
		for corner in 0..EDGES {
			let dims = (pixels(small[corner][2], 1.5), pixels(small[corner][3], 1.5));
			let a = shade((400, 300), paint, small[corner], dims);
			let b = shade((1280, 900), paint, large[corner], dims);
			let off = a.iter().zip(&b).map(|(a, b)| a.0[3].abs_diff(b.0[3])).max();
			assert!(off <= Some(1), "corner {corner} differs by {off:?}");
		}
	}

	#[test]
	fn handles_resize_outside_the_edges_and_in_cut_corners() {
		let size = DSize { w: 800.0, h: 600.0 };
		let at = |x, y| edge(DVec2 { x, y }, size);
		assert_eq!(at(-5.0, 300.0), Some(Edge::Left));
		assert_eq!(at(-5.0, 10.0), Some(Edge::TopLeft));
		assert_eq!(at(20.0, -5.0), Some(Edge::TopLeft), "corners reach along the edges");
		assert_eq!(at(400.0, 605.0), Some(Edge::Bottom));
		assert_eq!(at(1.0, 1.0), Some(Edge::TopLeft), "cut off by the rounding");
		assert_eq!(at(10.0, 10.0), None, "inside the rounded corner");
		assert_eq!(at(400.0, 300.0), None);
		assert_eq!(at(-13.0, 300.0), None, "past the band");
	}
}
