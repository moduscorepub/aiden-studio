//! Raster scale policy for composited layers (Chrome's "ideal contents
//! scale"): rasterize each layer at the device scale times its screen-space
//! scale so compositing resamples roughly 1:1, quantized while the scale is in
//! motion so zooms and parallax do not re-raster every frame.

use aiden_math::{Mat4, Vec2, Vec4};

use crate::Rect;

/// Quantization steps per octave while a layer's scale is in motion.
const STEPS_PER_OCTAVE: f32 = 8.0;
/// A moving scale keeps its previous raster while within this many octaves
/// of it (a bit over half a step, so neighboring steps do not flicker).
const HYSTERESIS: f32 = 0.09;
/// A moving scale that shrinks keeps its previous raster down to this many
/// octaves below it (about 0.8x): mild bilinear minification during motion
/// beats re-rasterizing mid-animation. Growing uses [`HYSTERESIS`], since
/// magnifying a smaller raster would blur.
const SHRINK_HOLD: f32 = 0.32;
/// Lowest raster scale relative to the device scale.
const MIN_FACTOR: f32 = 1.0 / 16.0;
/// Highest raster scale relative to the device scale.
const MAX_FACTOR: f32 = 2.0;
/// How many texels per parent texel a layer under a perspective rasters at,
/// unless its stretch asks for more. A perspective resamples its layer at a
/// sub-texel phase that changes across it: at one texel per pixel the
/// bilinear filter spreads each glyph stem over three pixels and text looks
/// soft. At two the filter is half as wide and still reads every texel, so
/// nothing aliases.
const PROJECTIVE_SUPERSAMPLE: f32 = 2.0;

/// Largest local→parent scale factor of `m` over the corners of `rect`: the
/// largest singular value of the projected map's Jacobian (perspective-aware).
/// 1 for a translation, `k` for `scale(k)`.
pub fn transform_scale(m: &Mat4, rect: &Rect) -> f32 {
	let corners;
	let points: &[Vec2] = if projective(m) {
		corners = rect.corners();
		&corners
	} else {
		&[rect.origin()]
	};
	let mut best = 0.0_f32;
	for p in points {
		let h = *m * p.extend(0.0).extend(1.0);
		if h.w <= 1e-6 {
			continue;
		}
		let hxy = h.truncate().truncate();
		let col = |c: Vec4| {
			let cxy = c.truncate().truncate();
			(cxy * h.w - hxy * c.w) / (h.w * h.w)
		};
		let x = col(m.x_axis);
		let y = col(m.y_axis);
		let a = x.length_squared();
		let b = y.length_squared();
		let c = x.dot(y);
		let largest = ((a + b + ((a - b).powi(2) + 4.0 * c * c).sqrt()) * 0.5).sqrt();
		best = best.max(largest);
	}
	if best.is_finite() && best > 0.0 {
		best
	} else {
		1.0
	}
}

/// Whether `m` maps the local plane (z = 0) with perspective: its texels
/// land on the parent's at a scale and phase that vary across it.
fn projective(m: &Mat4) -> bool {
	m.x_axis.w != 0.0 || m.y_axis.w != 0.0
}

/// Texels per local px a layer under `m` rasters at per parent texel.
///
/// [`transform_scale`] over `rect`, supersampled under a perspective up to
/// [`PROJECTIVE_SUPERSAMPLE`]: a layer the perspective shrinks rasters at
/// twice its stretch, at most that; one it magnifies past that at its
/// stretch. The UI's layer raster scales and the planner's layer densities
/// start from it. Within [`MAX_FACTOR`], so the UI's raster scale for a
/// tilted card and the planner's agree, and the UI records the fragments the
/// card draws at that density (their glyphs included).
pub fn raster_stretch(m: &Mat4, rect: &Rect) -> f32 {
	let k = transform_scale(m, rect);
	if projective(m) {
		k.max((k * PROJECTIVE_SUPERSAMPLE).min(PROJECTIVE_SUPERSAMPLE))
	} else {
		k
	}
}

/// The raster scale for a layer whose ideal scale (texels per local px) is
/// `ideal`.
///
/// `previous` is the scale it was rasterized at last time. A `settled` layer
/// (ideal unchanged since the previous build) gets its exact ideal scale; a
/// moving one keeps `previous` while it shrinks by at most [`SHRINK_HOLD`]
/// or grows by at most [`HYSTERESIS`] octaves, else snaps to 1/8-octave
/// steps. Always clamped to `[device/16, 2·device]`.
pub fn raster_scale(ideal: f32, device: f32, previous: Option<f32>, settled: bool) -> f32 {
	let device = if device.is_finite() && device > 0.0 {
		device
	} else {
		1.0
	};
	let ideal = if ideal.is_finite() && ideal > 0.0 {
		ideal
	} else {
		device
	};
	let clamped = ideal.clamp(device * MIN_FACTOR, device * MAX_FACTOR);
	if settled {
		// Subpixel matrix noise must not turn a settled raster into a new
		// glyph/cache key. Preserve its bits when it already fits.
		return previous
			.filter(|&p| (p - clamped).abs() <= clamped * 1e-4)
			.unwrap_or(clamped);
	}
	if let Some(p) = previous
		&& p > 0.0
		&& (-SHRINK_HOLD..=HYSTERESIS).contains(&(clamped / p).log2())
	{
		return p;
	}
	let steps = ((clamped / device).log2() * STEPS_PER_OCTAVE).round();
	(device * (steps / STEPS_PER_OCTAVE).exp2()).clamp(device * MIN_FACTOR, device * MAX_FACTOR)
}

/// Whether `m` is affine (no perspective) and rotates or skews: the
/// transforms a layer draws its content through instead of rastering it
/// when it can ([`crate::plan`]'s affine folding).
pub(crate) fn turns(m: &Mat4) -> bool {
	m.x_axis.w == 0.0
		&& m.y_axis.w == 0.0
		&& (m.w_axis.w - 1.0).abs() <= 1e-6
		&& axis_aligned(m).is_none()
}

/// If `m` maps local px to parent px as `x·sx + tx, y·sy + ty` (no rotation,
/// skew or varying perspective), returns `(sx, sy, tx, ty)`.
pub fn axis_aligned(m: &Mat4) -> Option<(f32, f32, f32, f32)> {
	let w = m.w_axis.w;
	let aligned =
		m.x_axis.w == 0.0 && m.y_axis.w == 0.0 && m.x_axis.y == 0.0 && m.y_axis.x == 0.0 && w > 1e-6;
	aligned.then_some((m.x_axis.x / w, m.y_axis.y / w, m.w_axis.x / w, m.w_axis.y / w))
}

#[cfg(test)]
mod tests {
	use aiden_math::Vec3;

	use super::*;

	#[test]
	fn scale_of_plain_and_perspective_transforms() {
		let r = Rect::new(0.0, 0.0, 100.0, 100.0);
		assert!(
			(transform_scale(&Mat4::from_translation(Vec3::new(5.0, 7.0, 0.0)), &r) - 1.0).abs()
				< 1e-6
		);
		assert!(
			(transform_scale(&Mat4::from_scale(Vec3::new(0.6, 0.6, 1.0)), &r) - 0.6).abs() < 1e-6
		);
		// perspective(1000) translateZ(500): everything doubles.
		let mut p = Mat4::IDENTITY;
		p.z_axis.w = -1.0 / 1000.0;
		let m = p * Mat4::from_translation(Vec3::new(0.0, 0.0, 500.0));
		assert!((transform_scale(&m, &r) - 2.0).abs() < 1e-4);
		// rotateX tilts: the near edge is magnified.
		let m = p * Mat4::from_rotation_x(0.35);
		assert!(transform_scale(&m, &r) > 1.0);
	}

	#[test]
	fn moving_scales_hold_asymmetrically_and_settle_exactly() {
		// On a 1/8-octave step of the 2.0 device scale.
		let on_step = |s: f32| {
			let steps = (s / 2.0).log2() * 8.0;
			(steps - steps.round()).abs() < 1e-4
		};
		assert_eq!(raster_scale(1.2, 2.0, None, true), 1.2);
		let q = raster_scale(1.2, 2.0, None, false);
		assert!(on_step(q), "{q}");
		assert_eq!(raster_scale(1.21, 2.0, Some(q), false), q, "within hysteresis keeps the raster");
		// Shrinking keeps the raster down to SHRINK_HOLD octaves, then re-steps.
		let below = |octaves: f32| 2.0 * (-octaves).exp2();
		assert_eq!(raster_scale(below(0.3), 2.0, Some(2.0), false), 2.0);
		let shrunk = raster_scale(below(0.34), 2.0, Some(2.0), false);
		assert!(shrunk < 2.0 && on_step(shrunk), "{shrunk}");
		// Growing re-steps past HYSTERESIS octaves.
		assert_eq!(raster_scale(0.08f32.exp2(), 2.0, Some(1.0), false), 1.0);
		let grown = raster_scale(0.1f32.exp2(), 2.0, Some(1.0), false);
		assert!(grown > 1.0 && on_step(grown), "{grown}");
		// A settled layer always gets its exact scale.
		assert_eq!(raster_scale(below(0.3), 2.0, Some(2.0), true), below(0.3));
		assert_eq!(raster_scale(100.0, 2.0, None, true), 4.0);
		assert_eq!(raster_scale(0.001, 2.0, None, true), 0.125);
	}
}
