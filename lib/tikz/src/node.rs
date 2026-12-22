//! Nodes: their typeset text, their outline around it, and the anchors and
//! border points paths attach to.

use std::f64::consts::SQRT_2;

use aiden_tex::Math;

use crate::{
	draw::Text,
	geom::{self, P, Seg},
	scan,
	style::{Ink, ShapeKind, Style},
};

/// Points per em of node text at the normal size.
const FONT: f64 = 10.0;
/// Baseline distance of node text lines at the normal size (points).
const LEADING: f64 = 12.0;
/// Half an ex: how far `mid` sits above the baseline (points, normal size).
const HALF_EX: f64 = 2.15;

/// Text size commands and their factors.
const SIZES: [(&str, f64); 10] = [
	("tiny", 0.5),
	("scriptsize", 0.7),
	("footnotesize", 0.8),
	("small", 0.9),
	("normalsize", 1.0),
	("large", 1.2),
	("Large", 1.44),
	("LARGE", 1.728),
	("huge", 2.074),
	("Huge", 2.488),
];

/// Paragraph commands node text may hold that change nothing drawn here.
const IGNORED: [&str; 5] = ["centering", "raggedright", "raggedleft", "strut", "par"];

/// The factor of text size command `name`, if it is one.
pub(crate) fn size_factor(name: &str) -> Option<f64> {
	SIZES.iter().find(|(n, _)| *n == name).map(|&(_, f)| f)
}

/// Node text, typeset: its lines and its box.
pub(crate) struct TextBox {
	/// Each line and its left offset in points.
	pub lines:  Vec<(Math, f64)>,
	/// Points per em.
	pub size:   f64,
	/// Width in points.
	pub width:  f64,
	/// Extent above the first baseline (points).
	pub height: f64,
	/// Extent below the first baseline (points).
	pub depth:  f64,
}

/// Typesets node text `text` (TeX text mode, `$…$` math, `\\` line breaks)
/// in `style`'s font, size and alignment.
pub(crate) fn typeset(text: &str, style: &Style) -> TextBox {
	let mut scale = style.font_scale;
	let mut text = std::borrow::Cow::Borrowed(text.trim());
	for (name, factor) in SIZES {
		let without = scan::substitute(&text, name, "");
		if without.len() != text.len() {
			scale = style.font_scale * factor;
			text = std::borrow::Cow::Owned(without.into_owned());
		}
	}
	for name in IGNORED {
		let without = scan::substitute(&text, name, "");
		if without.len() != text.len() {
			text = std::borrow::Cow::Owned(without.into_owned());
		}
	}
	let size = FONT * scale;
	let lines: Vec<Math> = line_breaks(&text)
		.into_iter()
		.map(|line| typeset_line(line, style.font))
		.collect();
	let width = lines.iter().map(|m| f64::from(m.width)).fold(0.0, f64::max) * size;
	let height = lines.first().map_or(0.0, |m| f64::from(m.height) * size);
	let depth = lines
		.last()
		.map_or(0.0, |m| (lines.len() - 1) as f64 * LEADING * scale + f64::from(m.depth) * size);
	let lines = lines
		.into_iter()
		.map(|m| {
			let w = f64::from(m.width) * size;
			let x = match style.align {
				-1 => 0.0,
				1 => width - w,
				_ => (width - w) / 2.0,
			};
			(m, x)
		})
		.collect();
	TextBox { lines, size, width, height, depth }
}

/// The lines of `text` between its top-level `\\` (an optional `[length]`
/// after one dropped); none for empty text.
fn line_breaks(text: &str) -> Vec<&str> {
	if text.is_empty() {
		return Vec::new();
	}
	let b = text.as_bytes();
	let mut out = Vec::new();
	let (mut depth, mut start, mut at) = (0usize, 0, 0);
	while at < b.len() {
		match b[at] {
			b'{' => depth += 1,
			b'}' => depth = depth.saturating_sub(1),
			b'\\' if depth == 0 && b.get(at + 1) == Some(&b'\\') => {
				out.push(text[start..at].trim());
				at += 2;
				let rest = text[at..].trim_start();
				if rest.starts_with('[')
					&& let Some(close) = rest.find(']')
				{
					at = text.len() - rest.len() + close + 1;
				}
				start = at;
				continue;
			},
			b'\\' => at += 1,
			_ => {},
		}
		at += 1;
	}
	out.push(text[start..].trim());
	out
}

/// One line typeset in text mode, through `font` (`textbf`, …) when set;
/// a line the TeX reader rejects is typeset as its literal characters.
fn typeset_line(line: &str, font: Option<&str>) -> Math {
	let wrap = font.unwrap_or("text");
	let render =
		|body: &str| aiden_tex::render(&format!("\\{wrap}{{{body}}}"), aiden_tex::Style::Inline);
	render(line).unwrap_or_else(|_| {
		let mut literal = String::with_capacity(line.len() * 2);
		for ch in line.chars() {
			match ch {
				'\\' => literal.push_str("\\textbackslash "),
				'{' | '}' | '$' | '&' | '#' | '_' | '%' => {
					literal.push('\\');
					literal.push(ch);
				},
				'^' | '~' => literal.push(' '),
				ch => literal.push(ch),
			}
		}
		render(&literal).unwrap_or(Math { width: 0.0, height: 0.0, depth: 0.0, shapes: Vec::new() })
	})
}

/// A placed node's outline: where paths attach to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geom {
	/// Its outline.
	pub kind:   ShapeKind,
	/// Its center on the canvas.
	pub center: P,
	/// Half its width and height (radii for round shapes), in its own
	/// axes.
	pub half:   P,
	/// Its own x and y axes on the canvas (rotation and scale).
	pub axes:   (P, P),
	/// Its baseline below the center, in its own axes.
	pub base:   f64,
	/// Where its text starts left of the center, in its own axes.
	pub left:   f64,
	/// Its text size factor (`mid` sits half an ex above the baseline).
	pub scale:  f64,
}

impl Geom {
	/// A point node (`\coordinate`) at `at`.
	pub const fn point(at: P) -> Self {
		Self {
			kind:   ShapeKind::Point,
			center: at,
			half:   P::ZERO,
			axes:   (P::X, P::Y),
			base:   0.0,
			left:   0.0,
			scale:  1.0,
		}
	}

	/// The outline of a node of `style` around text box `text`, centered
	/// at the origin of axes `axes` (placed by [`Self::place`]).
	pub fn around(text: &TextBox, style: &Style, axes: (P, P)) -> Self {
		let (isx, isy) = style.inner_sep;
		let (mw, mh) = style.min_size;
		let hw = text.width / 2.0 + isx;
		let hh = f64::midpoint(text.height, text.depth) + isy;
		let half = match style.shape {
			ShapeKind::Rectangle => P::new(hw.max(mw / 2.0), hh.max(mh / 2.0)),
			ShapeKind::Circle => P::splat(hw.hypot(hh).max(mw.max(mh) / 2.0)),
			ShapeKind::Ellipse => P::new((hw * SQRT_2).max(mw / 2.0), (hh * SQRT_2).max(mh / 2.0)),
			ShapeKind::Diamond => P::new((hw + hh).max(mw / 2.0), (hw + hh).max(mh / 2.0)),
			ShapeKind::Point => P::ZERO,
		};
		Self {
			kind: style.shape,
			center: P::ZERO,
			half,
			axes,
			base: (text.depth - text.height) / 2.0,
			left: -text.width / 2.0,
			scale: text.size / FONT,
		}
	}

	/// The canvas point of local point `l`.
	pub fn local(&self, l: P) -> P {
		self.center + self.axes.0 * l.x + self.axes.1 * l.y
	}

	/// Canvas vector `v` in the node's own axes.
	fn to_local(self, v: P) -> P {
		let (a, b) = self.axes;
		let det = a.perp_dot(b);
		if det.abs() < 1e-12 {
			return P::ZERO;
		}
		P::new(v.perp_dot(b) / det, a.perp_dot(v) / det)
	}

	/// The local border point in local direction `d`.
	fn border_local(&self, d: P) -> P {
		let (hx, hy) = (self.half.x, self.half.y);
		let (ax, ay) = (d.x.abs(), d.y.abs());
		if ax < 1e-12 && ay < 1e-12 {
			return P::ZERO;
		}
		let t = match self.kind {
			ShapeKind::Point => 0.0,
			ShapeKind::Rectangle => {
				let tx = if ax > 1e-12 { hx / ax } else { f64::INFINITY };
				let ty = if ay > 1e-12 { hy / ay } else { f64::INFINITY };
				tx.min(ty)
			},
			ShapeKind::Circle | ShapeKind::Ellipse => {
				if hx <= 0.0 || hy <= 0.0 {
					0.0
				} else {
					1.0 / ((d.x / hx).powi(2) + (d.y / hy).powi(2)).sqrt()
				}
			},
			ShapeKind::Diamond => {
				if hx <= 0.0 || hy <= 0.0 {
					0.0
				} else {
					1.0 / (ax / hx + ay / hy)
				}
			},
		};
		d * t
	}

	/// The border point on the way from the center toward canvas point
	/// `p` (the center when `p` is it).
	pub fn border_toward(&self, p: P) -> P {
		self.local(self.border_local(self.to_local(p - self.center)))
	}

	/// The border point at canvas angle `deg` from the center.
	pub fn border_at(&self, deg: f64) -> P {
		self.border_toward(self.center + geom::dir(deg))
	}

	/// The canvas point of anchor `name` (`north east`, `base`, `30`).
	pub fn anchor(&self, name: &str) -> Option<P> {
		Some(self.local(self.anchor_local(name)?))
	}

	/// The local point of anchor `name`.
	fn anchor_local(&self, name: &str) -> Option<P> {
		let (hx, hy) = (self.half.x, self.half.y);
		let corner =
			|sx: f64, sy: f64| self.border_local(P::new(sx * hx.max(1e-9), sy * hy.max(1e-9)));
		let mid = self.base + HALF_EX * self.scale;
		Some(match name.trim() {
			"center" => P::ZERO,
			"north" => P::new(0.0, hy),
			"south" => P::new(0.0, -hy),
			"east" => P::new(hx, 0.0),
			"west" => P::new(-hx, 0.0),
			"north east" => corner(1.0, 1.0),
			"north west" => corner(-1.0, 1.0),
			"south east" => corner(1.0, -1.0),
			"south west" => corner(-1.0, -1.0),
			"base" => P::new(0.0, self.base),
			"base east" => P::new(hx, self.base),
			"base west" => P::new(-hx, self.base),
			"mid" => P::new(0.0, mid),
			"mid east" => P::new(hx, mid),
			"mid west" => P::new(-hx, mid),
			"text" => P::new(self.left, self.base),
			angle => {
				let deg: f64 = angle.parse().ok()?;
				self.border_local(geom::dir(deg))
			},
		})
	}

	/// Moves the node so that anchor `name` (else its center) sits at
	/// canvas point `at`.
	pub fn place(&mut self, at: P, name: Option<&str>) {
		let offset = name.and_then(|n| self.anchor_local(n)).unwrap_or(P::ZERO);
		self.center = P::ZERO;
		self.center = at - self.local(offset);
	}

	/// The node's outline as a path.
	pub fn outline(&self, rounded: Option<f64>) -> Vec<Seg> {
		let (hx, hy) = (self.half.x, self.half.y);
		match self.kind {
			ShapeKind::Point => Vec::new(),
			ShapeKind::Circle | ShapeKind::Ellipse => {
				geom::ellipse(self.center, self.axes.0 * hx, self.axes.1 * hy)
			},
			ShapeKind::Rectangle | ShapeKind::Diamond => {
				let corners: &[(f64, f64)] = if self.kind == ShapeKind::Rectangle {
					&[(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
				} else {
					&[(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)]
				};
				let mut segs: Vec<Seg> = corners
					.iter()
					.enumerate()
					.map(|(i, &(sx, sy))| {
						let p = self.local(P::new(sx * hx, sy * hy));
						if i == 0 { Seg::Move(p) } else { Seg::Line(p) }
					})
					.collect();
				segs.push(Seg::Close);
				match rounded {
					Some(r) => crate::draw::round_corners(&segs, r),
					None => segs,
				}
			},
		}
	}

	/// The text items drawing `text` in this node in `ink`.
	pub fn text_items(&self, text: TextBox, ink: Ink, opacity: f64) -> Vec<Text> {
		if self.kind == ShapeKind::Point {
			return Vec::new();
		}
		let (ex, ey) = (self.axes.0 * text.size, self.axes.1 * text.size);
		let leading = LEADING * text.size / FONT;
		text
			.lines
			.into_iter()
			.enumerate()
			.map(|(i, (math, x))| Text {
				at: self.local(P::new(self.left + x, self.base - leading * i as f64)),
				ex,
				ey,
				math,
				ink,
				opacity,
			})
			.collect()
	}
}
