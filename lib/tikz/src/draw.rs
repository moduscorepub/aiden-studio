//! The picture's display list: filled and stroked paths, typeset text and
//! clipped groups in canvas points, with their bounds; arrow tips, end
//! shortening and rounded corners applied to paths.

use aiden_tex::Math;

use crate::{
	geom::{P, Seg, each_extreme},
	style::{Dash, Ink, Shading, Style, Tip, TipKind},
};

/// A path's stroke.
#[derive(Clone, Debug)]
pub(crate) struct Stroke {
	/// Its color.
	pub ink:     Ink,
	/// Its opacity.
	pub opacity: f64,
	/// Its width in points.
	pub width:   f64,
	/// On/off dash lengths in points, if dashed.
	pub dash:    Option<Vec<f64>>,
	/// Where the dashes start.
	pub phase:   f64,
	/// SVG line cap.
	pub cap:     &'static str,
	/// SVG line join.
	pub join:    &'static str,
}

impl Stroke {
	/// The stroke `style` draws with in `ink`.
	pub fn of(style: &Style, ink: Ink) -> Self {
		let width = style.line_width;
		let dash = style.dash.as_ref().map(|dash| {
			dash
				.iter()
				.map(|d| match *d {
					Dash::Pt(pt) => pt,
					Dash::LineWidth => width,
				})
				.collect()
		});
		Self {
			ink,
			opacity: style.draw_opacity,
			width,
			dash,
			phase: style.dash_phase,
			cap: style.cap,
			join: style.join,
		}
	}

	/// A solid stroke of `ink` at `width`, rounded: arrow tips drawn as
	/// lines.
	const fn solid(ink: Ink, opacity: f64, width: f64) -> Self {
		Self { ink, opacity, width, dash: None, phase: 0.0, cap: "round", join: "round" }
	}
}

/// A path's fill.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Fill {
	/// One color at an opacity.
	Ink(Ink, f64),
	/// A gradient at an opacity.
	Shade(Shading, f64),
}

/// A filled and/or stroked path.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
	/// Its geometry.
	pub segs:     Vec<Seg>,
	/// Its fill, if filled.
	pub fill:     Option<Fill>,
	/// Its stroke, if stroked.
	pub stroke:   Option<Stroke>,
	/// Even-odd filling.
	pub even_odd: bool,
}

/// A line of typeset text.
#[derive(Clone, Debug)]
pub(crate) struct Text {
	/// The left end of its baseline.
	pub at:      P,
	/// One em along the text, on the canvas.
	pub ex:      P,
	/// One em up the text, on the canvas.
	pub ey:      P,
	/// The typeset text (em units, y down).
	pub math:    Math,
	/// Its color where the TeX does not color it.
	pub ink:     Ink,
	/// Its opacity.
	pub opacity: f64,
}

/// One thing the picture draws, in drawing order.
#[derive(Clone, Debug)]
pub(crate) enum Item {
	/// A path.
	Shape(Shape),
	/// Text.
	Text(Text),
	/// Items drawn inside a clipping path.
	Clip {
		/// The clipping path.
		clip:  Vec<Seg>,
		/// What it clips.
		items: Vec<Self>,
	},
}

/// An axis-aligned box on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
	/// The lower left corner.
	pub min: P,
	/// The upper right corner.
	pub max: P,
}

impl Bounds {
	/// Nothing.
	pub const EMPTY: Self = Self {
		min: P::new(f64::INFINITY, f64::INFINITY),
		max: P::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
	};

	/// Whether it holds nothing.
	pub fn is_empty(&self) -> bool {
		self.min.x > self.max.x || self.min.y > self.max.y
	}

	/// Grows to hold `p`, `pad` around it.
	pub fn add(&mut self, p: P, pad: f64) {
		self.min = self.min.min(p - P::splat(pad));
		self.max = self.max.max(p + P::splat(pad));
	}

	/// Grows to hold `other`.
	pub fn union(&mut self, other: Self) {
		self.min = self.min.min(other.min);
		self.max = self.max.max(other.max);
	}

	/// The part inside `other`.
	pub fn intersect(self, other: Self) -> Self {
		Self { min: self.min.max(other.min), max: self.max.min(other.max) }
	}

	/// The bounds of `segs`.
	pub fn of(segs: &[Seg]) -> Self {
		let mut b = Self::EMPTY;
		each_extreme(segs, |p| b.add(p, 0.0));
		b
	}
}

/// The canvas extent of `items`: paths with half their stroke around
/// them, text by its boxes, clipped groups cut to their clip.
pub(crate) fn bounds(items: &[Item]) -> Bounds {
	let mut b = Bounds::EMPTY;
	for item in items {
		match item {
			Item::Shape(shape) => {
				let pad = shape.stroke.as_ref().map_or(0.0, |s| s.width / 2.0);
				each_extreme(&shape.segs, |p| b.add(p, pad));
			},
			Item::Text(text) => {
				let m = &text.math;
				for (x, y) in
					[(0.0, m.height), (m.width, m.height), (0.0, -m.depth), (m.width, -m.depth)]
				{
					b.add(text.at + text.ex * f64::from(x) + text.ey * f64::from(y), 0.0);
				}
			},
			Item::Clip { clip, items } => {
				let inner = bounds(items);
				if !inner.is_empty() {
					b.union(inner.intersect(Bounds::of(clip)));
				}
			},
		}
	}
	b
}

/// Shortens the open ends of `segs` by `start` and `end` points: the first
/// subpath's start and the last one's end, moved back along the path.
pub(crate) fn shorten(segs: &mut [Seg], start: f64, end: f64) {
	if end > 0.0
		&& let Some(last) = segs.len().checked_sub(1)
		&& last > 0
	{
		let before = point_of(&segs[last - 1]);
		match &mut segs[last] {
			Seg::Line(p) => {
				if let Some(from) = before {
					*p = pull(*p, from, end);
				}
			},
			Seg::Cubic(_, c2, p) => {
				let d = *p - *c2;
				if let Some(d) = d.try_normalize() {
					*p -= d * end;
					*c2 -= d * end;
				}
			},
			Seg::Move(_) | Seg::Close => {},
		}
	}
	if start > 0.0 && segs.len() > 1 {
		let (head, tail) = segs.split_at_mut(1);
		if let Seg::Move(p0) = &mut head[0] {
			match &mut tail[0] {
				Seg::Line(p1) => *p0 = pull(*p0, *p1, start),
				Seg::Cubic(c1, ..) => {
					if let Some(d) = (*c1 - *p0).try_normalize() {
						*p0 += d * start;
						*c1 += d * start;
					}
				},
				Seg::Move(_) | Seg::Close => {},
			}
		}
	}
}

/// `p` moved `by` points toward `toward`, not past it.
fn pull(p: P, toward: P, by: f64) -> P {
	let d = toward - p;
	let len = d.length();
	if len <= 1e-9 {
		return p;
	}
	p + d * (by.min(len * 0.999) / len)
}

/// The end point of `seg`.
const fn point_of(seg: &Seg) -> Option<P> {
	match *seg {
		Seg::Move(p) | Seg::Line(p) | Seg::Cubic(_, _, p) => Some(p),
		Seg::Close => None,
	}
}

/// The open ends of `segs`: the first subpath's start and the direction
/// leaving it backward, the last one's end and the direction arriving;
/// `None` for a closed path.
fn ends(segs: &[Seg]) -> Option<((P, P), (P, P))> {
	if segs.iter().rev().find(|s| !matches!(s, Seg::Move(_))) == Some(&Seg::Close) {
		return None;
	}
	let Seg::Move(p0) = *segs.first()? else {
		return None;
	};
	let first = match *segs.get(1)? {
		Seg::Line(p) | Seg::Cubic(p, ..) => p,
		Seg::Move(_) | Seg::Close => return None,
	};
	let last = segs.len() - 1;
	let (end, from) = match segs[last] {
		Seg::Line(p) => (p, point_of(&segs[last - 1])?),
		Seg::Cubic(_, c2, p) => (
			p,
			if c2 == p {
				point_of(&segs[last - 1])?
			} else {
				c2
			},
		),
		Seg::Move(_) | Seg::Close => return None,
	};
	Some(((p0, (p0 - first).normalize_or(P::NEG_X)), (end, (end - from).normalize_or(P::X))))
}

/// A tip's length (how far back it reaches) and the shapes drawing it at
/// `at` pointing along unit `d`, in `ink` for a line `lw` wide.
fn tip_shapes(tip: &Tip, at: P, d: P, ink: Ink, opacity: f64, lw: f64) -> (f64, Vec<Shape>) {
	let n = d.perp();
	// Local tip coordinates: x forward from the tip point, y to its left.
	let pt = |x: f64, y: f64| at + d * x + n * y;
	let base = 3.0 + 4.5 * lw;
	let len = tip.len.unwrap_or(match tip.kind {
		TipKind::To | TipKind::Default => 1.25 + 3.75 * lw,
		TipKind::Bar => 0.0,
		TipKind::Circle => 2.5 + 3.5 * lw,
		TipKind::Square => 2.5 + 3.0 * lw,
		TipKind::Latex | TipKind::Stealth | TipKind::Diamond => base,
	}) * tip.scale;
	let width = tip.width.unwrap_or(match tip.kind {
		TipKind::To | TipKind::Default => 1.9 * len,
		TipKind::Bar => 3.0 + 4.0 * lw,
		TipKind::Circle | TipKind::Square => len,
		TipKind::Latex | TipKind::Stealth => 0.75 * len,
		TipKind::Diamond => 0.6 * len,
	}) * tip.scale;
	let h = width / 2.0;
	let filled = |segs: Vec<Seg>| {
		if tip.open {
			Shape { segs, fill: None, stroke: Some(Stroke::solid(ink, opacity, lw)), even_odd: false }
		} else {
			Shape { segs, fill: Some(Fill::Ink(ink, opacity)), stroke: None, even_odd: false }
		}
	};
	let polygon = |points: &[(f64, f64)]| {
		let mut segs: Vec<Seg> = points
			.iter()
			.enumerate()
			.map(|(i, &(x, y))| {
				if i == 0 {
					Seg::Move(pt(x, y))
				} else {
					Seg::Line(pt(x, y))
				}
			})
			.collect();
		segs.push(Seg::Close);
		segs
	};
	match tip.kind {
		TipKind::To | TipKind::Default => {
			let segs = vec![
				Seg::Move(pt(-len, h)),
				Seg::Cubic(pt(-0.6 * len, 0.4 * h), pt(-0.15 * len, 0.08 * h), pt(0.0, 0.0)),
				Seg::Cubic(pt(-0.15 * len, -0.08 * h), pt(-0.6 * len, -0.4 * h), pt(-len, -h)),
			];
			let stroke = Stroke::solid(ink, opacity, lw);
			(len * 0.6, vec![Shape { segs, fill: None, stroke: Some(stroke), even_odd: false }])
		},
		TipKind::Latex => (len * 0.8, vec![filled(polygon(&[(0.0, 0.0), (-len, h), (-len, -h)]))]),
		TipKind::Stealth => {
			let inset = 0.325 * len;
			let segs = polygon(&[(0.0, 0.0), (-len, h), (-len + inset, 0.0), (-len, -h)]);
			(len - inset, vec![filled(segs)])
		},
		TipKind::Diamond => {
			let segs = polygon(&[(0.0, 0.0), (-len / 2.0, h), (-len, 0.0), (-len / 2.0, -h)]);
			(len, vec![filled(segs)])
		},
		TipKind::Square => {
			let segs = polygon(&[(0.0, h), (-len, h), (-len, -h), (0.0, -h)]);
			(len, vec![filled(segs)])
		},
		TipKind::Circle => {
			let r = len / 2.0;
			let segs = crate::geom::ellipse(pt(-r, 0.0), d * r, n * r);
			(len, vec![filled(segs)])
		},
		TipKind::Bar => {
			let segs = vec![Seg::Move(pt(0.0, h)), Seg::Line(pt(0.0, -h))];
			let stroke = Stroke { cap: "butt", ..Stroke::solid(ink, opacity, lw) };
			(0.0, vec![Shape { segs, fill: None, stroke: Some(stroke), even_odd: false }])
		},
	}
}

/// Draws `style`'s arrow tips on the open ends of `segs` in stroke `ink`,
/// shortening the path so it stops inside them (and by `shorten <`/`>`).
/// Returns the tips' shapes.
pub(crate) fn tips(segs: &mut [Seg], style: &Style, ink: Ink) -> Vec<Shape> {
	let Some(((p0, d0), (p1, d1))) = ends(segs) else {
		return Vec::new();
	};
	let mut out = Vec::new();
	let mut place = |tips: &[Tip], at: P, d: P, shorten: f64| {
		let mut back = shorten;
		let mut cut = shorten;
		for tip in tips {
			let tip = if tip.kind == TipKind::Default {
				&style.tip
			} else {
				tip
			};
			let (len, shapes) =
				tip_shapes(tip, at - d * back, d, ink, style.draw_opacity, style.line_width);
			out.extend(shapes);
			cut = back + len;
			back += len.max(style.line_width * 2.0);
		}
		cut
	};
	let start = place(&style.start_tips, p0 + d0 * style.shorten.0, d0, 0.0) + style.shorten.0;
	let end = place(&style.end_tips, p1 - d1 * style.shorten.1, d1, 0.0) + style.shorten.1;
	shorten(segs, start, end);
	out
}

/// `segs` with the corners between straight lines rounded at radius `r`
/// (subpaths with curves keep theirs).
pub(crate) fn round_corners(segs: &[Seg], r: f64) -> Vec<Seg> {
	const K: f64 = 0.552_284_75;
	let mut out = Vec::with_capacity(segs.len() * 2);
	let mut at = 0;
	while at < segs.len() {
		let Seg::Move(start) = segs[at] else {
			out.push(segs[at]);
			at += 1;
			continue;
		};
		let end = segs[at + 1..]
			.iter()
			.position(|s| matches!(s, Seg::Move(_)))
			.map_or(segs.len(), |i| at + 1 + i);
		let sub = &segs[at..end];
		at = end;
		let closed = sub.last() == Some(&Seg::Close);
		let mut pts = vec![start];
		let lines = sub[1..].iter().all(|s| match *s {
			Seg::Line(p) => {
				pts.push(p);
				true
			},
			Seg::Close => true,
			Seg::Move(_) | Seg::Cubic(..) => false,
		});
		if !lines || pts.len() < 3 {
			out.extend_from_slice(sub);
			continue;
		}
		if closed && pts.len() > 1 && pts[0].distance(pts[pts.len() - 1]) < 1e-9 {
			pts.pop();
		}
		let n = pts.len();
		// The corner at vertex i: where the curve leaves the incoming line
		// and joins the outgoing one.
		let corner = |i: usize| {
			let v = pts[i];
			let a = pts[(i + n - 1) % n];
			let b = pts[(i + 1) % n];
			let (da, db) = (v.distance(a), v.distance(b));
			if da < 1e-9 || db < 1e-9 {
				return (v, v, v);
			}
			let cut = r.min(da / 2.0).min(db / 2.0);
			(v + (a - v) * (cut / da), v, v + (b - v) * (cut / db))
		};
		let rounded = |i: usize| closed || (i > 0 && i + 1 < n);
		let first = if closed { corner(0).2 } else { pts[0] };
		out.push(Seg::Move(first));
		let order = if closed { 1..=n } else { 1..=n - 1 };
		for i in order {
			let i = i % n;
			if rounded(i) {
				let (p_in, v, p_out) = corner(i);
				out.push(Seg::Line(p_in));
				out.push(Seg::Cubic(p_in + (v - p_in) * K, p_out + (v - p_out) * K, p_out));
			} else {
				out.push(Seg::Line(pts[i]));
			}
		}
		if closed {
			out.push(Seg::Close);
		}
	}
	out
}
