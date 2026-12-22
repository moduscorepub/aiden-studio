//! The interpolator nodes' functions (§4.6.8): piecewise linear over
//! `key`, with each node type's own notion of "linear" — HSV for colours
//! (§6.10), the shortest arc for orientations (§6.32) and normals (§6.31),
//! per component for scalars, positions and coordinates (§6.13, §6.37,
//! §6.39).

use aiden_math::{DQuat, DVec3};

/// Which interpolator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
	/// `ColorInterpolator`: an `SFColor`, in HSV.
	Color,
	/// `CoordinateInterpolator`: an `MFVec3f`.
	Coordinate,
	/// `NormalInterpolator`: an `MFVec3f` on the unit sphere.
	Normal,
	/// `OrientationInterpolator`: an `SFRotation`, along the shortest arc.
	Orientation,
	/// `PositionInterpolator`: an `SFVec3f`.
	Position,
	/// `ScalarInterpolator`: an `SFFloat`.
	Scalar,
}

impl Kind {
	/// The interpolator node type `kind` names.
	pub(super) const fn of(kind: &[u8]) -> Option<Self> {
		Some(match kind {
			b"ColorInterpolator" => Self::Color,
			b"CoordinateInterpolator" => Self::Coordinate,
			b"NormalInterpolator" => Self::Normal,
			b"OrientationInterpolator" => Self::Orientation,
			b"PositionInterpolator" => Self::Position,
			b"ScalarInterpolator" => Self::Scalar,
			_ => return None,
		})
	}

	/// Numbers per key value of a single-value interpolator.
	const fn width(self) -> usize {
		match self {
			Self::Scalar => 1,
			Self::Orientation => 4,
			_ => 3,
		}
	}
}

/// f(`t`) for `keys` and `values` (§4.6.8): `v0` up to the first key, the
/// last value from the last key on, between keys `i` and `i + 1` the
/// interpolant of `vi` and `vi+1` (where keys repeat, the first value is
/// the limit from the left, the last the limit from the right). Single
/// values use as many keys as there are values; coordinate and normal sets
/// hold `values / keys` vectors each. None when there are no keys or
/// values (or `t` is not a number).
pub(super) fn evaluate(kind: Kind, keys: &[f64], values: &[f64], t: f64) -> Option<Vec<f64>> {
	let width = match kind {
		Kind::Coordinate | Kind::Normal => 3 * (values.len() / 3 / keys.len().max(1)),
		_ => kind.width(),
	};
	if width == 0 {
		return None;
	}
	let n = keys.len().min(values.len() / width);
	let (i, s) = locate(&keys[..n], t)?;
	let at = |k: usize| &values[k * width..(k + 1) * width];
	if s == 0.0 {
		return Some(at(i).to_vec());
	}
	let (a, b) = (at(i), at(i + 1));
	Some(match kind {
		Kind::Color => hsv_lerp(a, b, s).to_vec(),
		Kind::Orientation => slerp_rotation(a, b, s).to_vec(),
		Kind::Normal => a
			.as_chunks::<3>()
			.0
			.iter()
			.zip(b.as_chunks::<3>().0)
			.flat_map(|(p, q)| slerp_normal(p, q, s).to_array())
			.collect(),
		Kind::Coordinate | Kind::Position | Kind::Scalar => {
			a.iter().zip(b).map(|(x, y)| x + (y - x) * s).collect()
		},
	})
}

/// Where `t` falls among the non-decreasing `keys`: `(i, s)`, the value
/// `i` when `s` is 0, else `s` of the way from key `i` to key `i + 1`.
fn locate(keys: &[f64], t: f64) -> Option<(usize, f64)> {
	let (&first, &last) = (keys.first()?, keys.last()?);
	if t.is_nan() {
		return None;
	}
	if t <= first {
		return Some((0, 0.0));
	}
	if t >= last {
		return Some((keys.len() - 1, 0.0));
	}
	// The last key at or before t: keys[i] ≤ t < keys[i + 1].
	let i = keys.partition_point(|&k| k <= t) - 1;
	Some((i, (t - keys[i]) / (keys[i + 1] - keys[i])))
}

/// `a` to `b` (RGB) at `s`, linear in HSV (§6.10): the hue the short way
/// round its circle; a grey takes the other colour's hue.
fn hsv_lerp(a: &[f64], b: &[f64], s: f64) -> [f64; 3] {
	let (ha, sa, va) = hsv([a[0], a[1], a[2]]);
	let (hb, sb, vb) = hsv([b[0], b[1], b[2]]);
	let (ha, hb) = match (sa == 0.0, sb == 0.0) {
		(true, false) => (hb, hb),
		(false, true) => (ha, ha),
		_ => (ha, hb),
	};
	let mut dh = hb - ha;
	if dh > 0.5 {
		dh -= 1.0;
	} else if dh < -0.5 {
		dh += 1.0;
	}
	rgb((ha + dh * s).rem_euclid(1.0), sa + (sb - sa) * s, va + (vb - va) * s)
}

/// RGB to hue (turns, 0..1), saturation and value.
fn hsv([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
	let max = r.max(g).max(b);
	let min = r.min(g).min(b);
	let delta = max - min;
	if max <= 0.0 || delta <= 0.0 {
		return (0.0, 0.0, max);
	}
	let h = if max == r {
		((g - b) / delta).rem_euclid(6.0)
	} else if max == g {
		(b - r) / delta + 2.0
	} else {
		(r - g) / delta + 4.0
	};
	(h / 6.0, delta / max, max)
}

/// Hue (turns), saturation and value to RGB.
fn rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
	let h = h * 6.0;
	let sector = h.floor();
	let f = h - sector;
	let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
	match sector as i64 % 6 {
		0 => [v, t, p],
		1 => [q, v, p],
		2 => [p, v, t],
		3 => [p, q, v],
		4 => [t, p, v],
		_ => [v, p, q],
	}
}

/// The `SFRotation` `r` (axis, angle) as a quaternion; a zero axis is no
/// rotation.
pub(super) fn quat(r: &[f64]) -> DQuat {
	DVec3::new(r[0], r[1], r[2])
		.try_normalize()
		.map_or(DQuat::IDENTITY, |axis| DQuat::from_axis_angle(axis, r[3]))
}

/// The `SFRotation` (axis, angle) of `q`; no rotation keeps `axis`.
pub(super) fn rotation_of(q: DQuat, axis: DVec3) -> [f64; 4] {
	let (found, angle) = q.normalize().to_axis_angle();
	let axis = if angle.abs() < 1e-12 { axis } else { found };
	[axis.x, axis.y, axis.z, angle]
}

/// Rotation `a` to `b` at `s` (§6.32): along the shortest arc between the
/// two orientations, linear in arc length.
fn slerp_rotation(a: &[f64], b: &[f64], s: f64) -> [f64; 4] {
	let (qa, mut qb) = (quat(a), quat(b));
	if qa.dot(qb) < 0.0 {
		qb = -qb;
	}
	rotation_of(qa.slerp(qb, s), DVec3::new(a[0], a[1], a[2]))
}

/// Normal `p` to `q` at `s` (§6.31): along the shortest arc of the unit
/// sphere, equal fractions giving equal arcs; unit length.
fn slerp_normal(p: &[f64], q: &[f64], s: f64) -> DVec3 {
	let p = DVec3::new(p[0], p[1], p[2]).normalize_or_zero();
	let q = DVec3::new(q[0], q[1], q[2]).normalize_or_zero();
	let angle = p.dot(q).clamp(-1.0, 1.0).acos();
	let sin = angle.sin();
	if sin.abs() < 1e-9 {
		// The same direction (or opposite, which the spec leaves undefined).
		return p.lerp(q, s).try_normalize().unwrap_or(p);
	}
	(p * ((1.0 - s) * angle).sin() / sin + q * (s * angle).sin() / sin).normalize_or_zero()
}
