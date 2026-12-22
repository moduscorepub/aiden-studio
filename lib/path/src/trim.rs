use aiden_math::DVec2;

use crate::{Seg, segments};

/// Returns the complete segments and optional partial segment of the prefix.
pub fn prefix(segs: &[Seg], part: f64) -> (&[Seg], Option<Seg>) {
	let mut left = part * pieces(segs).map(Piece::length).sum::<f64>();
	for (i, piece) in pieces(segs).enumerate() {
		if left <= 0.0 {
			return (&segs[..i], None);
		}
		let length = piece.length();
		if length > left {
			let tail = piece.head(piece.parameter_at(left, length)).to_seg();
			return (&segs[..i], Some(tail));
		}
		left -= length;
	}
	(segs, None)
}

#[derive(Clone, Copy)]
enum Piece {
	Move(DVec2),
	Line(DVec2, DVec2),
	Quad(DVec2, DVec2, DVec2),
	Cubic(DVec2, DVec2, DVec2, DVec2),
}

fn pieces(segs: &[Seg]) -> impl Iterator<Item = Piece> + '_ {
	let (mut start, mut at) = (DVec2::ZERO, DVec2::ZERO);
	segs.iter().map(move |seg| {
		let piece = match *seg {
			Seg::Move(p) => {
				start = p.as_dvec2();
				Piece::Move(start)
			},
			Seg::Line(p) => Piece::Line(at, p.as_dvec2()),
			Seg::Quad(c, p) => Piece::Quad(at, c.as_dvec2(), p.as_dvec2()),
			Seg::Cubic(a, b, p) => Piece::Cubic(at, a.as_dvec2(), b.as_dvec2(), p.as_dvec2()),
			Seg::Close => Piece::Line(at, start),
		};
		at = piece.end();
		piece
	})
}

impl Piece {
	const fn start(self) -> DVec2 {
		match self {
			Self::Move(p) | Self::Line(p, _) | Self::Quad(p, ..) | Self::Cubic(p, ..) => p,
		}
	}

	const fn end(self) -> DVec2 {
		match self {
			Self::Move(p) | Self::Line(_, p) | Self::Quad(.., p) | Self::Cubic(.., p) => p,
		}
	}

	/// Splits off the Bézier prefix at `t` by de Casteljau subdivision.
	fn head(self, t: f64) -> Self {
		match self {
			Self::Move(_) => self,
			Self::Line(a, b) => Self::Line(a, a.lerp(b, t)),
			Self::Quad(a, c, b) => {
				let (ac, cb) = (a.lerp(c, t), c.lerp(b, t));
				Self::Quad(a, ac, ac.lerp(cb, t))
			},
			Self::Cubic(a, c1, c2, b) => {
				let (p, q, r) = (a.lerp(c1, t), c1.lerp(c2, t), c2.lerp(b, t));
				let (pq, qr) = (p.lerp(q, t), q.lerp(r, t));
				Self::Cubic(a, p, pq, pq.lerp(qr, t))
			},
		}
	}

	fn curve_steps(self) -> u32 {
		// Estimate the chord error as in flattening, with a 0.005-unit
		// tolerance and enough samples to cut short curves accurately too.
		const TOLERANCE: f64 = 0.005;
		let deviation = match self {
			Self::Quad(a, c, b) => 0.25 * (a - 2.0 * c + b).length(),
			Self::Cubic(a, c1, c2, b) => {
				0.75
					* (a - 2.0 * c1 + c2)
						.length()
						.max((c1 - 2.0 * c2 + b).length())
			},
			_ => return 1,
		};
		segments((deviation / TOLERANCE).sqrt() as f32).max(16)
	}

	fn length(self) -> f64 {
		match self {
			Self::Move(_) => 0.0,
			Self::Line(a, b) => a.distance(b),
			Self::Quad(..) | Self::Cubic(..) => self.chords(self.curve_steps()).sum(),
		}
	}

	fn parameter_at(self, length: f64, total: f64) -> f64 {
		if matches!(self, Self::Line(..)) {
			return length / total;
		}
		let count = self.curve_steps();
		let mut walked = 0.0;
		for (i, chord) in (0..count).zip(self.chords(count)) {
			if chord > 0.0 && walked + chord >= length {
				return (f64::from(i) + (length - walked) / chord) / f64::from(count);
			}
			walked += chord;
		}
		1.0
	}

	fn chords(self, count: u32) -> impl Iterator<Item = f64> {
		let dt = f64::from(count).recip();
		let mut from = self.start();
		(1..=count).map(move |i| {
			let to = if i == count {
				self.end()
			} else {
				self.head(f64::from(i) * dt).end()
			};
			let chord = from.distance(to);
			from = to;
			chord
		})
	}

	fn to_seg(self) -> Seg {
		match self {
			Self::Move(p) => Seg::Move(p.as_vec2()),
			Self::Line(_, p) => Seg::Line(p.as_vec2()),
			Self::Quad(_, c, p) => Seg::Quad(c.as_vec2(), p.as_vec2()),
			Self::Cubic(_, a, b, p) => Seg::Cubic(a.as_vec2(), b.as_vec2(), p.as_vec2()),
		}
	}
}
