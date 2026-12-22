//! Path geometry in canvas points (y up): segments, elliptic arcs, and
//! positions along the segment a path drew last.

use std::f64::consts::FRAC_PI_2;

use aiden_math::DVec2;

/// A point or vector on the canvas, in points, y up.
pub(crate) type P = DVec2;

/// One path command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
	/// Starts a subpath.
	Move(P),
	/// A straight line to a point.
	Line(P),
	/// A cubic Bézier through two control points to a point.
	Cubic(P, P, P),
	/// Closes the subpath.
	Close,
}

/// Calls `f` with the points that bound `segs`: the ends of every
/// segment and the extremes of every curve.
pub(crate) fn each_extreme(segs: &[Seg], mut f: impl FnMut(P)) {
	let (mut pen, mut start) = (P::ZERO, P::ZERO);
	for seg in segs {
		match *seg {
			Seg::Move(p) => {
				(pen, start) = (p, p);
				f(p);
			},
			Seg::Line(p) => {
				pen = p;
				f(p);
			},
			Seg::Cubic(a, b, c) => {
				let pts = [pen, a, b, c];
				for axis in 0..2 {
					let [p0, p1, p2, p3] = pts.map(|p| if axis == 0 { p.x } else { p.y });
					// B'(t) / 3 = qa t² + qb t + qc.
					let qa = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
					let qb = 2.0 * (p0 - 2.0 * p1 + p2);
					let qc = p1 - p0;
					for t in roots(qa, qb, qc).into_iter().flatten() {
						if t > 0.0 && t < 1.0 {
							f(cubic_at(&pts, t));
						}
					}
				}
				pen = c;
				f(c);
			},
			Seg::Close => pen = start,
		}
	}
}

/// The real roots of `a t² + b t + c`.
fn roots(a: f64, b: f64, c: f64) -> [Option<f64>; 2] {
	if a.abs() < 1e-12 {
		return [(b.abs() > 1e-12).then_some(-c / b), None];
	}
	let disc = b * b - 4.0 * a * c;
	if disc < 0.0 {
		return [None, None];
	}
	let s = disc.sqrt();
	[Some((-b + s) / (2.0 * a)), Some((-b - s) / (2.0 * a))]
}

/// The unit vector at `deg` degrees.
pub(crate) fn dir(deg: f64) -> P {
	let (s, c) = deg.to_radians().sin_cos();
	P::new(c, s)
}

/// The angle of `v` in degrees.
pub(crate) fn angle(v: P) -> f64 {
	v.y.atan2(v.x).to_degrees()
}

/// The cubic pieces (control, control, end) of the elliptic arc
/// `c + a cos t + b sin t` from `t0` to `t1` (radians), one per quarter
/// turn or less: exact for circles and their affine images up to the
/// usual quarter-arc approximation.
pub(crate) fn arc(c: P, a: P, b: P, t0: f64, t1: f64) -> Vec<[P; 3]> {
	let sweep = t1 - t0;
	let n = (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
	let step = sweep / n as f64;
	let k = 4.0 / 3.0 * (step / 4.0).tan();
	let at = |t: f64| c + a * t.cos() + b * t.sin();
	let tangent = |t: f64| b * t.cos() - a * t.sin();
	(0..n)
		.map(|i| {
			let s = t0 + step * i as f64;
			let e = s + step;
			[at(s) + tangent(s) * k, at(e) - tangent(e) * k, at(e)]
		})
		.collect()
}

/// The closed ellipse `c + a cos t + b sin t`.
pub(crate) fn ellipse(c: P, a: P, b: P) -> Vec<Seg> {
	let mut segs = vec![Seg::Move(c + a)];
	segs.extend(
		arc(c, a, b, 0.0, std::f64::consts::TAU)
			.into_iter()
			.map(|[c1, c2, e]| Seg::Cubic(c1, c2, e)),
	);
	segs.push(Seg::Close);
	segs
}

/// The point of cubic `p` at `t`.
pub(crate) fn cubic_at(p: &[P; 4], t: f64) -> P {
	let u = 1.0 - t;
	p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// The derivative of cubic `p` at `t`.
pub(crate) fn cubic_dir(p: &[P; 4], t: f64) -> P {
	let u = 1.0 - t;
	(p[1] - p[0]) * (3.0 * u * u) + (p[2] - p[1]) * (6.0 * u * t) + (p[3] - p[2]) * (3.0 * t * t)
}

/// The segment a path operation drew last, for the nodes placed along it.
#[derive(Clone, Debug)]
pub(crate) enum Along {
	/// A straight line.
	Line(P, P),
	/// `-|` or `|-`: two legs through a corner (`pos=0.5` is the corner).
	Corner(P, P, P),
	/// Cubic pieces in order (curves, arcs, curved `to` paths).
	Curve(Vec<[P; 4]>),
}

impl Along {
	/// The point at `t` in `0..=1`.
	pub fn at(&self, t: f64) -> P {
		match self {
			Self::Line(a, b) => a.lerp(*b, t),
			Self::Corner(a, c, b) => {
				if t <= 0.5 {
					a.lerp(*c, t * 2.0)
				} else {
					c.lerp(*b, t * 2.0 - 1.0)
				}
			},
			Self::Curve(pieces) => {
				let (piece, u) = Self::piece(pieces.len(), t);
				pieces.get(piece).map_or_default(|p| cubic_at(p, u))
			},
		}
	}

	/// The direction of travel at `t`.
	pub fn dir(&self, t: f64) -> P {
		let d = match self {
			Self::Line(a, b) => *b - *a,
			Self::Corner(a, c, b) => {
				if t <= 0.5 {
					*c - *a
				} else {
					*b - *c
				}
			},
			Self::Curve(pieces) => {
				let (piece, u) = Self::piece(pieces.len(), t);
				pieces.get(piece).map_or_default(|p| {
					let d = cubic_dir(p, u);
					if d.length_squared() > 1e-18 {
						d
					} else {
						p[3] - p[0]
					}
				})
			},
		};
		d.normalize_or(P::X)
	}

	/// The piece of `n` that `t` falls in, and the parameter in it.
	fn piece(n: usize, t: f64) -> (usize, f64) {
		let scaled = t.clamp(0.0, 1.0) * n as f64;
		let piece = (scaled.floor() as usize).min(n.saturating_sub(1));
		(piece, scaled - piece as f64)
	}
}
