//! A screen block's canvas: the shared display's frame and its pointer,
//! drawn by a painter from what the view last received ([`Scene`]), and
//! where it goes: fitted (letterboxed), or at a zoom panned around a
//! display point ([`placement`], [`zoom_at`], [`step`]).

use std::{cell::RefCell, rc::Rc};

use aiden_math::{Size, Vec2};
use aiden_ui::{
	ImageKey, PaintCx, Painted,
	gfx::{Radii, Rect, Sampling},
};

/// The pointer's shape, uploaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
	/// Its image (premultiplied RGBA).
	pub key:     ImageKey,
	/// Its size in display px.
	pub size:    [u32; 2],
	/// The point of it at the pointer's position, in its own px.
	pub hotspot: [u32; 2],
}

/// How large a screen block shows its display.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Zoom {
	/// The largest the block holds, aspect kept (letterboxed).
	#[default]
	Fit,
	/// This many device px per display px (1: actual size), panned.
	Scale(f32),
}

/// The zoom steps the buttons and keys go through (device px per display
/// px).
const STEPS: [f32; 13] = [0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];
/// The smallest zoom (a pinch out stops there).
pub const MIN_SCALE: f32 = STEPS[0];
/// The largest zoom.
pub const MAX_SCALE: f32 = STEPS[STEPS.len() - 1];

/// What the canvas draws: kept by the view, read by its painter.
#[derive(Clone, Debug, Default)]
pub struct Scene {
	/// The frame (premultiplied RGBA), once one arrived.
	pub image:   Option<ImageKey>,
	/// The frame's size in its own px.
	pub frame:   [u32; 2],
	/// The shared display's size in px (what pointer positions speak).
	pub display: [u32; 2],
	/// How large it shows.
	pub zoom:    Zoom,
	/// The display point (px) at the canvas's middle while zoomed (kept in
	/// reach by [`placement`]); `None`: the display's middle.
	pub center:  Option<Vec2>,
	/// The pointer's shape; `None`: the frames draw it, or it is hidden.
	pub shape:   Option<Shape>,
	/// Where the host's pointer is, in display px.
	pub at:      Option<Vec2>,
	/// Where the local pointer is over the frame while it drives the host's
	/// (control on), in canvas px: the pointer draws there, without the
	/// link's delay.
	pub local:   Option<Vec2>,
}

/// `display` as floats.
#[expect(clippy::cast_precision_loss, reason = "display sizes are far below 2^24")]
const fn dims(display: [u32; 2]) -> (f32, f32) {
	(display[0] as f32, display[1] as f32)
}

/// CSS px per display px at `zoom` in a `size` (CSS px) canvas, `scale`
/// device px per CSS px; 0 without a display or a canvas.
pub fn per(size: Size, display: [u32; 2], zoom: Zoom, scale: f32) -> f32 {
	let (dw, dh) = dims(display);
	if dw <= 0.0 || dh <= 0.0 || size.w <= 0.0 || size.h <= 0.0 {
		return 0.0;
	}
	match zoom {
		Zoom::Fit => (size.w / dw).min(size.h / dh),
		Zoom::Scale(s) => s / scale.max(f32::EPSILON),
	}
}

/// The zoom (device px per display px) that fits `display` in a `size`
/// canvas.
pub fn fit_scale(size: Size, display: [u32; 2], scale: f32) -> f32 {
	per(size, display, Zoom::Fit, scale) * scale
}

/// `center` brought where the view stays on the display: on an axis the
/// display overflows, no nearer its edge than half the canvas; on one it
/// fits, its middle.
fn reach(size: Size, display: [u32; 2], k: f32, center: Vec2) -> Vec2 {
	let (dw, dh) = dims(display);
	let axis = |c: f32, d: f32, view: f32| {
		let half = view / 2.0 / k;
		if d * k <= view {
			d / 2.0
		} else {
			c.clamp(half, d - half)
		}
	};
	Vec2::new(axis(center.x, dw, size.w), axis(center.y, dh, size.h))
}

/// Where the display goes in a `size` (CSS px) canvas, `scale` device px
/// per CSS px: fitted, the largest rectangle of its aspect, centered
/// (letterboxed); zoomed, `center` (display px; `None`: its middle) at the
/// canvas's middle, kept so the display covers what it can of the canvas.
/// Empty without a display or a canvas.
pub fn placement(
	size: Size,
	display: [u32; 2],
	zoom: Zoom,
	center: Option<Vec2>,
	scale: f32,
) -> Rect {
	let k = per(size, display, zoom, scale);
	if k <= 0.0 {
		return Rect::default();
	}
	let (dw, dh) = dims(display);
	let (w, h) = (dw * k, dh * k);
	if zoom == Zoom::Fit {
		return Rect::new((size.w - w) / 2.0, (size.h - h) / 2.0, w, h);
	}
	let c = reach(size, display, k, center.unwrap_or_else(|| Vec2::new(dw / 2.0, dh / 2.0)));
	Rect::new(size.w / 2.0 - c.x * k, size.h / 2.0 - c.y * k, w, h)
}

/// The center that shows `zoom` from `center` at `to` (device px per
/// display px), keeping the display point under canvas point `at` (CSS
/// px) where it is.
pub fn zoom_at(
	size: Size,
	display: [u32; 2],
	zoom: Zoom,
	center: Option<Vec2>,
	scale: f32,
	to: f32,
	at: Vec2,
) -> Vec2 {
	let place = placement(size, display, zoom, center, scale);
	let k = per(size, display, zoom, scale);
	let (dw, dh) = dims(display);
	if k <= 0.0 {
		return Vec2::new(dw / 2.0, dh / 2.0);
	}
	let under = (at - place.origin()) / k;
	let k2 = to / scale.max(f32::EPSILON);
	let c = Vec2::new(under.x - (at.x - size.w / 2.0) / k2, under.y - (at.y - size.h / 2.0) / k2);
	reach(size, display, k2, c)
}

/// `center` moved by `by` canvas px (content following a drag or a
/// scroll the other way), kept in reach.
pub fn pan(
	size: Size,
	display: [u32; 2],
	zoom: Zoom,
	center: Option<Vec2>,
	scale: f32,
	by: Vec2,
) -> Option<Vec2> {
	let k = per(size, display, zoom, scale);
	if k <= 0.0 || zoom == Zoom::Fit {
		return center;
	}
	let (dw, dh) = dims(display);
	let c = center.unwrap_or_else(|| Vec2::new(dw / 2.0, dh / 2.0));
	Some(reach(size, display, k, c + by / k))
}

/// The zoom one step in (`inward`) or out from `zoom`, `fit` the zoom
/// that fits: the next of the steps past it; out past the fit, the fit.
pub fn step(zoom: Zoom, fit: f32, inward: bool) -> Zoom {
	let now = match zoom {
		Zoom::Fit => fit,
		Zoom::Scale(s) => s,
	};
	// A hair over or under, so a zoom on a step moves to the next.
	let next = if inward {
		STEPS.iter().copied().find(|&s| s > now * 1.001)
	} else {
		STEPS.iter().rev().copied().find(|&s| s < now / 1.001)
	};
	match next {
		Some(s) if !inward && s <= fit && zoom != Zoom::Fit => Zoom::Fit,
		Some(s) => Zoom::Scale(s),
		None => zoom,
	}
}

/// `zoom` scaled by a pinch's `factor`, within the zoom range; the fit
/// once it gets there from above.
pub fn pinched(zoom: Zoom, fit: f32, factor: f32) -> Zoom {
	let now = match zoom {
		Zoom::Fit => fit,
		Zoom::Scale(s) => s,
	};
	let to = (now * factor).clamp(MIN_SCALE.min(fit), MAX_SCALE.max(fit));
	if factor < 1.0 && now > fit && to <= fit {
		return Zoom::Fit;
	}
	if zoom == Zoom::Fit && factor < 1.0 {
		return Zoom::Fit;
	}
	Zoom::Scale(to)
}

/// A canvas showing the scene its view shares.
pub struct Canvas(pub Rc<RefCell<Scene>>);

impl Painted for Canvas {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let s = self.0.borrow();
		let Some(image) = s.image.and_then(|key| cx.image(key)) else {
			return;
		};
		let place = placement(cx.content.raw().size(), s.display, s.zoom, s.center, cx.scale);
		let rect = place.translate(cx.content.raw().x, cx.content.raw().y);
		// Display px as whole device px, or larger: crisp.
		let sampling = match s.zoom {
			Zoom::Scale(z) if z >= 1.0 => Sampling::Nearest,
			_ => Sampling::Linear,
		};
		cx.scene.image(rect, Radii::ZERO, image, 1.0, sampling);
		let Some(shape) = s.shape else {
			return;
		};
		let Some(cursor) = cx.image(shape.key) else {
			return;
		};
		if s.display[0] == 0 {
			return;
		}
		// Canvas px per display px.
		#[expect(clippy::cast_precision_loss, reason = "display sizes are far below 2^24")]
		let per = rect.w / s.display[0] as f32;
		let at = match (s.local, s.at) {
			(Some(local), _) => cx.content.raw().origin() + local,
			(None, Some(at)) => rect.origin() + at * per,
			(None, None) => return,
		};
		#[expect(clippy::cast_precision_loss, reason = "cursor images are small")]
		let [w, h, hx, hy] =
			[shape.size[0], shape.size[1], shape.hotspot[0], shape.hotspot[1]].map(|v| v as f32 * per);
		let pointer = Rect::from_origin_size(at - Vec2::new(hx, hy), Size::new(w, h));
		cx.scene
			.image(pointer, Radii::ZERO, cursor, 1.0, Sampling::Linear);
	}

	/// The pointer may hang past the canvas's edges.
	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

#[cfg(test)]
mod tests {
	use aiden_math::{Size, Vec2};

	use super::{Zoom, pan, pinched, placement, step, zoom_at};

	#[test]
	fn a_fitted_display_is_letterboxed_and_an_actual_one_keeps_device_pixels() {
		// A 16:10 display in a wide canvas: full height, centered.
		let fit = placement(Size::new(1000.0, 400.0), [1280, 800], Zoom::Fit, None, 2.0);
		assert_eq!((fit.x, fit.y, fit.w, fit.h), (180.0, 0.0, 640.0, 400.0));
		// …and in a tall one: full width, centered, scaled up when smaller.
		let tall = placement(Size::new(640.0, 1000.0), [320, 200], Zoom::Fit, None, 1.0);
		assert_eq!((tall.x, tall.y, tall.w, tall.h), (0.0, 300.0, 640.0, 400.0));
		// At actual size one display px is one device px; smaller than the
		// canvas, it centers whatever the pan.
		let small = Some(Vec2::new(0.0, 0.0));
		let actual = placement(Size::new(1000.0, 1000.0), [1280, 800], Zoom::Scale(1.0), small, 2.0);
		assert_eq!((actual.x, actual.y, actual.w, actual.h), (180.0, 300.0, 640.0, 400.0));
		let none = placement(Size::new(0.0, 100.0), [1280, 800], Zoom::Fit, None, 1.0);
		assert_eq!(none.w, 0.0, "no canvas yet");
	}

	#[test]
	fn a_zoomed_display_pans_but_never_past_its_edges() {
		let canvas = Size::new(400.0, 300.0);
		let zoom = Zoom::Scale(2.0);
		// The middle by default: 1600 × 1200 around (400, 300).
		let mid = placement(canvas, [800, 600], zoom, None, 1.0);
		assert_eq!((mid.x, mid.y, mid.w, mid.h), (-600.0, -450.0, 1600.0, 1200.0));
		// A center past the corner shows the corner, flush.
		let corner = placement(canvas, [800, 600], zoom, Some(Vec2::new(0.0, 9e9)), 1.0);
		assert_eq!((corner.x, corner.y), (0.0, -900.0));
		// Panning moves the content against the drag, kept in reach.
		let moved = pan(canvas, [800, 600], zoom, None, 1.0, Vec2::new(100.0, 0.0));
		assert_eq!(moved, Some(Vec2::new(450.0, 300.0)));
		let far = pan(canvas, [800, 600], zoom, None, 1.0, Vec2::new(-5000.0, 0.0));
		assert_eq!(far, Some(Vec2::new(100.0, 300.0)));
		// Fitted, there is nothing to pan.
		assert_eq!(pan(canvas, [800, 600], Zoom::Fit, None, 1.0, Vec2::new(9.0, 9.0)), None);
	}

	#[test]
	fn zooming_keeps_the_point_under_the_pointer() {
		let canvas = Size::new(400.0, 300.0);
		let display = [800, 600];
		// Fitted at ½, the point under canvas (300, 150) is display (600, 300).
		let at = Vec2::new(300.0, 150.0);
		let center = zoom_at(canvas, display, Zoom::Fit, None, 1.0, 2.0, at);
		let place = placement(canvas, display, Zoom::Scale(2.0), Some(center), 1.0);
		let under = (at - place.origin()) / 2.0;
		assert!((under.x - 600.0).abs() < 1e-3 && (under.y - 300.0).abs() < 1e-3, "{under:?}");
	}

	#[test]
	fn steps_go_through_the_fit() {
		// The fit at 0.4: in goes to the next step past it, out from ½ to
		// the fit, and out from the fit to the next step under it.
		assert_eq!(step(Zoom::Fit, 0.4, true), Zoom::Scale(0.5));
		assert_eq!(step(Zoom::Scale(0.5), 0.4, false), Zoom::Fit);
		assert_eq!(step(Zoom::Scale(1.0), 0.4, true), Zoom::Scale(1.25));
		assert_eq!(step(Zoom::Fit, 0.4, false), Zoom::Scale(0.33));
		// Nothing past the ends.
		assert_eq!(step(Zoom::Scale(8.0), 0.4, true), Zoom::Scale(8.0));
		// A pinch in from the fit zooms; one out past it fits again.
		assert_eq!(pinched(Zoom::Fit, 0.5, 1.5), Zoom::Scale(0.75));
		assert_eq!(pinched(Zoom::Scale(0.6), 0.5, 0.5), Zoom::Fit);
		assert_eq!(pinched(Zoom::Scale(7.0), 0.5, 4.0), Zoom::Scale(8.0));
	}
}
