//! The camera of a plane the user pans and zooms: view metrics, world↔screen
//! transforms, fit and union boxes, zoom about a point, a pinch's rubber band
//! and the eased flight between two cameras.
//!
//! Pure math: a view owns a [`Cam`] and its [`Viewport`], writes the
//! [`translation`] and zoom to its world element, and steps a [`Flight`]
//! on its clock.
//!
//! # Example
//! ```
//! use aiden_kit::motion::plane::{Cam, Viewport, WorldBox, fit_box, w2s};
//!
//! let view = Viewport { ox: 0.0, oy: 0.0, w: 1200.0, h: 800.0 };
//! let card = WorldBox { x: -320.0, y: -290.0, w: 640.0, h: 580.0 };
//! let cam: Cam = fit_box(&view, &card, 36.0, 1.0);
//! assert_eq!(cam.k, 1.0);
//! // The card's center shows at the view's.
//! assert_eq!(w2s(&view, &cam, 0.0, 0.0).x, 600.0);
//! ```

use aiden_math::DVec2;

/// View metrics: the rect the plane shows in, in viewport CSS px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
	/// Left edge in the viewport.
	pub ox: f32,
	/// Top edge in the viewport.
	pub oy: f32,
	/// Width.
	pub w:  f32,
	/// Height.
	pub h:  f32,
}

impl Default for Viewport {
	fn default() -> Self {
		Self { ox: 0.0, oy: 0.0, w: 1.0, h: 1.0 }
	}
}

/// The camera: the world point at the view's center, and the zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Cam {
	/// World x at the view's center.
	pub x: f32,
	/// World y at the view's center.
	pub y: f32,
	/// Zoom factor.
	pub k: f32,
}

impl Default for Cam {
	fn default() -> Self {
		Self { x: -40.0, y: 0.0, k: 1.0 }
	}
}

/// The camera a [`Flight`] ends at (same shape as [`Cam`]).
pub type CamTarget = Cam;

/// A world-space box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBox {
	/// Left.
	pub x: f32,
	/// Top.
	pub y: f32,
	/// Width.
	pub w: f32,
	/// Height.
	pub h: f32,
}

/// Minimum zoom.
pub const K_MIN: f32 = 0.18;
/// Maximum zoom for [`zoom_about`].
pub const K_MAX: f32 = 1.6;
/// How far a pinch may stretch the zoom past [`K_MIN`]/[`K_MAX`] (natural
/// log of the factor the overshoot approaches, ≈ 22%).
const K_STRETCH: f32 = 0.2;

/// The world element's translation for `cam`: where the world's origin
/// shows in the view.
pub fn translation(v: &Viewport, cam: &Cam) -> DVec2 {
	let tx = v.w / 2.0 - cam.x * cam.k;
	let ty = v.h / 2.0 - cam.y * cam.k;
	DVec2::new(f64::from(tx), f64::from(ty))
}

/// World → view-local screen px.
pub fn w2s(v: &Viewport, cam: &Cam, x: f32, y: f32) -> DVec2 {
	let sx = v.w / 2.0 + (x - cam.x) * cam.k;
	let sy = v.h / 2.0 + (y - cam.y) * cam.k;
	DVec2::new(f64::from(sx), f64::from(sy))
}

/// View-local screen px → world.
pub fn s2w(v: &Viewport, cam: &Cam, x: f32, y: f32) -> DVec2 {
	let wx = cam.x + (x - v.w / 2.0) / cam.k;
	let wy = cam.y + (y - v.h / 2.0) / cam.k;
	DVec2::new(f64::from(wx), f64::from(wy))
}

/// The camera that fits `b` with `pad` px margins, zoom clamped to
/// `K_MIN..=kmax`.
pub fn fit_box(v: &Viewport, b: &WorldBox, pad: f32, kmax: f32) -> Cam {
	let k = ((v.w - pad * 2.0) / b.w)
		.min((v.h - pad * 2.0) / b.h)
		.clamp(K_MIN, kmax);
	Cam { x: b.x + b.w / 2.0, y: b.y + b.h / 2.0, k }
}

/// Bounding box of `bs`; a 1200 × 840 box about the origin when empty.
pub fn union_box(bs: &[WorldBox]) -> WorldBox {
	if bs.is_empty() {
		return WorldBox { x: -600.0, y: -420.0, w: 1200.0, h: 840.0 };
	}
	let x0 = bs.iter().map(|b| b.x).fold(f32::INFINITY, f32::min);
	let y0 = bs.iter().map(|b| b.y).fold(f32::INFINITY, f32::min);
	let x1 = bs
		.iter()
		.map(|b| b.x + b.w)
		.fold(f32::NEG_INFINITY, f32::max);
	let y1 = bs
		.iter()
		.map(|b| b.y + b.h)
		.fold(f32::NEG_INFINITY, f32::max);
	WorldBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// `cam` zoomed by `f` about view-local point (`sx`, `sy`), the zoom
/// clamped to `K_MIN..=K_MAX`.
pub fn zoom_about(v: &Viewport, cam: &Cam, f: f32, sx: f32, sy: f32) -> Cam {
	zoom_to(v, cam, (cam.k * f).clamp(K_MIN, K_MAX), sx, sy)
}

/// `cam` at zoom `k` (unclamped), keeping the world point under view-local
/// point (`sx`, `sy`) in place.
pub fn zoom_to(v: &Viewport, cam: &Cam, k: f32, sx: f32, sy: f32) -> Cam {
	let p = s2w(v, cam, sx, sy);
	Cam { x: p.x as f32 - (sx - v.w / 2.0) / k, y: p.y as f32 - (sy - v.h / 2.0) / k, k }
}

/// The zoom a pinch shows for its unclamped zoom `raw`: `raw` inside
/// `K_MIN..=K_MAX`, past either limit a rubber band whose overshoot grows
/// ever slower toward [`K_STRETCH`] (in log space, so both ends feel alike).
pub fn rubber(raw: f32) -> f32 {
	let band = |over: f32| over * K_STRETCH / (over + K_STRETCH);
	if raw > K_MAX {
		K_MAX * band((raw / K_MAX).ln()).exp()
	} else if raw < K_MIN {
		K_MIN * (-band((K_MIN / raw).ln())).exp()
	} else {
		raw
	}
}

/// An in-flight camera animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
	/// Start camera.
	pub from: Cam,
	/// Target camera.
	pub to:   Cam,
	/// Start time (app ms).
	pub t0:   f64,
	/// Duration in ms.
	pub dur:  f64,
	/// Zoom dip depth at mid-flight.
	pub dip:  f32,
}

/// Outcome of planning a flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
	/// Jump straight to the target (short hop or zero duration).
	Jump,
	/// Animate.
	Fly(Flight),
}

/// Plans the flight from `from` to `to` over `dur` ms starting at `t0`: a
/// jump for a hop too short to see or no duration, else a flight whose zoom
/// dips the farther it travels across the view.
pub fn plan(v: &Viewport, from: Cam, to: Cam, dur: f64, t0: f64) -> Plan {
	let dist = (to.x - from.x).hypot(to.y - from.y) * from.k.min(to.k);
	if dur <= 0.0 || (dist < 1.0 && (to.k - from.k).abs() < 0.002) {
		return Plan::Jump;
	}
	let dip = if dist > v.w * 0.7 {
		0.2
	} else if dist > v.w * 0.3 {
		0.08
	} else {
		0.0
	};
	Plan::Fly(Flight { from, to, t0, dur, dip })
}

impl Flight {
	/// Progress `p` in `0..=1` at app time `now`.
	pub fn progress(&self, now: f64) -> f32 {
		#[expect(clippy::cast_possible_truncation, reason = "progress fits f32")]
		let p = ((now - self.t0) / self.dur).clamp(0.0, 1.0) as f32;
		p
	}

	/// The camera at progress `p` (cubic in-out, zoom dipping by `dip`).
	pub fn at(&self, p: f32) -> Cam {
		let e = if p < 0.5 {
			4.0 * p * p * p
		} else {
			1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
		};
		let (f, t) = (self.from, self.to);
		Cam {
			x: f.x + (t.x - f.x) * e,
			y: f.y + (t.y - f.y) * e,
			k: (f.k + (t.k - f.k) * e) * (1.0 - self.dip * (std::f32::consts::PI * p).sin()),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const V: Viewport = Viewport { ox: 240.0, oy: 48.0, w: 1200.0, h: 800.0 };

	fn close(a: impl Into<f64>, b: impl Into<f64>) {
		let (a, b) = (a.into(), b.into());
		assert!((a - b).abs() < 1e-3, "{a} != {b}");
	}

	#[test]
	fn w2s_s2w_roundtrip() {
		let cam = Cam { x: -40.0, y: 10.0, k: 0.5 };
		let s = w2s(&V, &cam, 100.0, -20.0);
		close(s.x, 600.0 + 140.0 * 0.5);
		close(s.y, 400.0 - 30.0 * 0.5);
		let w = s2w(&V, &cam, s.x as f32, s.y as f32);
		close(w.x, 100.0);
		close(w.y, -20.0);
		let t = translation(&V, &cam);
		close(t.x, 620.0);
		close(t.y, 395.0);
	}

	#[test]
	fn zoom_keeps_anchor_and_clamps() {
		let cam = Cam::default();
		let z = zoom_about(&V, &cam, 1.2, 300.0, 200.0);
		close(z.k, 1.2);
		let a = s2w(&V, &cam, 300.0, 200.0);
		let b = s2w(&V, &z, 300.0, 200.0);
		close(a.x, b.x);
		close(a.y, b.y);
		close(zoom_about(&V, &cam, 10.0, 0.0, 0.0).k, K_MAX);
		let t = zoom_to(&V, &cam, 3.0, 300.0, 200.0);
		close(t.k, 3.0);
		close(s2w(&V, &t, 300.0, 200.0).x, a.x);
		close(zoom_about(&V, &cam, 0.01, 0.0, 0.0).k, K_MIN);
	}

	#[test]
	fn rubber_band_is_identity_inside_and_bounded_outside() {
		close(rubber(1.0), 1.0);
		close(rubber(K_MAX), K_MAX);
		close(rubber(K_MIN), K_MIN);
		let (a, b) = (rubber(K_MAX * 1.5), rubber(K_MAX * 4.0));
		assert!(K_MAX < a && a < b && b < K_MAX * K_STRETCH.exp(), "{a} {b}");
		let (c, d) = (rubber(K_MIN / 1.5), rubber(K_MIN / 4.0));
		assert!(K_MIN > c && c > d && d > K_MIN / K_STRETCH.exp(), "{c} {d}");
	}

	#[test]
	fn fit_and_union() {
		let b = WorldBox { x: -732.0, y: -300.0, w: 224.0, h: 1000.0 };
		let c = fit_box(&V, &b, 36.0, 1.04);
		close(c.x, -620.0);
		close(c.y, 200.0);
		close(c.k, (800.0 - 72.0) / 1000.0);
		close(fit_box(&V, &WorldBox { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 12.0, 1.04).k, 1.04);
		let u = union_box(&[b, WorldBox { x: 0.0, y: 0.0, w: 100.0, h: 400.0 }]);
		assert_eq!(u, WorldBox { x: -732.0, y: -300.0, w: 832.0, h: 1000.0 });
		assert_eq!(union_box(&[]), WorldBox { x: -600.0, y: -420.0, w: 1200.0, h: 840.0 });
	}

	#[test]
	fn flight_easing() {
		let from = Cam { x: 0.0, y: 0.0, k: 1.0 };
		let to = Cam { x: 1000.0, y: 0.0, k: 0.5 };
		let Plan::Fly(f) = plan(&V, from, to, 860.0, 0.0) else {
			panic!("expected flight")
		};
		close(f.dip, 0.08);
		assert_eq!(f.at(0.0), from);
		let mid = f.at(0.5);
		close(mid.x, 500.0);
		close(mid.k, 0.75 * (1.0 - 0.08));
		let end = f.at(1.0);
		close(end.x, 1000.0);
		close(end.k, 0.5);
		close(f.progress(430.0), 0.5);
		assert_eq!(plan(&V, from, from, 860.0, 0.0), Plan::Jump);
		assert_eq!(plan(&V, from, to, 0.0, 0.0), Plan::Jump);
	}
}
