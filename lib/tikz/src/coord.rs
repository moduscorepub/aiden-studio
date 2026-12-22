//! Coordinates: cartesian and polar points in the picture's units, named
//! nodes and their anchors, `|-` / `-|` corners, intersections and the
//! calc library's `($ … $)` expressions.

use crate::{
	Error,
	expr::{self, Value},
	geom::{self, P},
	interp::{Ctx, Interp},
	node::Geom,
	scan::{self, Cursor},
	style::ShapeKind,
	syntax,
};

/// A coordinate as a path reaches it: a point, and the node it names when
/// it names one bare (paths stop at that node's border).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
	/// The point (a named node's center).
	pub p:    P,
	/// The node, for a bare node name.
	pub node: Option<Geom>,
}

impl Target {
	/// A plain point.
	pub const fn at(p: P) -> Self {
		Self { p, node: None }
	}

	/// Where a path leaving toward `other` starts: the border point facing
	/// it for a node, else the point.
	pub fn toward(&self, other: P) -> P {
		self.node.map_or(self.p, |n| n.border_toward(other))
	}

	/// The point paths aim at when they head for this one.
	pub fn aim(&self) -> P {
		self.node.map_or(self.p, |n| n.center)
	}
}

/// Evaluates `text` as a number (a length counts by its points).
pub(crate) fn number(text: &str) -> Result<f64, Error> {
	expr::eval(scan::unbrace(text)).map(|v| v.value)
}

impl Interp {
	/// The canvas target of coordinate text `text` (inside its parentheses)
	/// under `ctx`.
	pub(crate) fn target(&self, text: &str, ctx: &Ctx) -> Result<Target, Error> {
		let text = text.trim();
		if let Some(calc) = text.strip_prefix('$').and_then(|t| t.strip_suffix('$')) {
			return self.calc(calc, ctx).map(Target::at);
		}
		if let Some(t) = self.named(text) {
			return Ok(t);
		}
		for (op, x_first) in [("|-", true), ("-|", false)] {
			if let Some(at) = scan::find_top(text, op) {
				let a = self.side(&text[..at], ctx)?;
				let b = self.side(&text[at + 2..], ctx)?;
				return Ok(Target::at(if x_first {
					P::new(a.x, b.y)
				} else {
					P::new(b.x, a.y)
				}));
			}
		}
		if let Some(rest) = text.strip_prefix("intersection of") {
			return self.intersection(rest, ctx).map(Target::at);
		}
		user(text, ctx).map(|u| Target::at(ctx.ctm.transform_point2(u)))
	}

	/// The canvas point of `text`, a coordinate with or without its
	/// parentheses (the sides of `|-` and of intersections).
	fn side(&self, text: &str, ctx: &Ctx) -> Result<P, Error> {
		let t = text.trim();
		let inner = t
			.strip_prefix('(')
			.and_then(|t| t.strip_suffix(')'))
			.unwrap_or(t);
		Ok(self.target(inner, ctx)?.p)
	}

	/// A named node or coordinate, bare (`a`) or at an anchor (`a.north`,
	/// `a.30`).
	fn named(&self, text: &str) -> Option<Target> {
		if let Some(&node) = self.nodes.get(text) {
			return Some(Target {
				p:    node.center,
				node: (node.kind != ShapeKind::Point).then_some(node),
			});
		}
		let (name, anchor) = text.rsplit_once('.')?;
		let node = self.nodes.get(name.trim())?;
		node.anchor(anchor).map(Target::at)
	}

	/// The canvas point of `intersection of A--B and C--D`.
	fn intersection(&self, text: &str, ctx: &Ctx) -> Result<P, Error> {
		let (first, second) = text
			.split_once(" and ")
			.ok_or_else(|| syntax("expected `and`", text))?;
		let line = |t: &str| -> Result<(P, P), Error> {
			let at = scan::find_top(t, "--").ok_or_else(|| syntax("expected `--`", t))?;
			Ok((self.side(&t[..at], ctx)?, self.side(&t[at + 2..], ctx)?))
		};
		let ((a, b), (c, d)) = (line(first)?, line(second)?);
		let (r, s) = (b - a, d - c);
		let det = r.perp_dot(s);
		if det.abs() < 1e-12 {
			return Err(syntax("parallel lines", text));
		}
		Ok(a + r * ((c - a).perp_dot(s) / det))
	}

	/// The canvas point of calc expression `text`: a sum of (scaled)
	/// coordinates, each followed by partway (`!0.5!`), distance
	/// (`!1cm!`) or projection (`!(c)!`) modifiers.
	fn calc(&self, text: &str, ctx: &Ctx) -> Result<P, Error> {
		let mut cur = Cursor::new(text);
		let mut sum = P::ZERO;
		let mut first = true;
		while !cur.at_end() {
			let sign = if cur.eat("-") {
				-1.0
			} else if cur.eat("+") || first {
				1.0
			} else {
				return Err(syntax("expected `+` or `-`", cur.rest()));
			};
			first = false;
			let mut factor = 1.0;
			if cur.peek() != Some(b'(') {
				let rest = cur.rest();
				let star = scan::find_top(rest, "*").ok_or_else(|| syntax("expected `*`", rest))?;
				factor = number(&rest[..star])?;
				cur.pos += star + 1;
			}
			let mut p = self.target(cur.group(b'(', b')')?, ctx)?.p;
			while cur.eat("!") {
				let rest = cur.rest();
				let bang = rest.find('!').ok_or_else(|| syntax("expected `!`", rest))?;
				let modifier = rest[..bang].trim();
				cur.pos += bang + 1;
				let mut turn = 0.0;
				if cur.peek() != Some(b'(') {
					let rest = cur.rest();
					let colon = rest
						.find(':')
						.ok_or_else(|| syntax("expected a coordinate", rest))?;
					turn = number(&rest[..colon])?;
					cur.pos += colon + 1;
				}
				let q = self.target(cur.group(b'(', b')')?, ctx)?.p;
				p = if let Some(inner) = modifier.strip_prefix('(') {
					let c = self
						.target(inner.strip_suffix(')').unwrap_or(inner), ctx)?
						.p;
					let d = q - p;
					let len2 = d.length_squared();
					if len2 < 1e-18 {
						p
					} else {
						p + d * ((c - p).dot(d) / len2)
					}
				} else {
					let v = expr::eval(scan::unbrace(modifier))?;
					let d = (q - p).rotate(geom::dir(turn));
					if v.dim {
						p + d.normalize_or_zero() * v.value
					} else {
						p + d * v.value
					}
				};
			}
			sum += p * (sign * factor);
		}
		Ok(sum)
	}
}

/// Evaluates coordinate component `text`.
fn eval(text: &str) -> Result<Value, Error> {
	expr::eval(scan::unbrace(text))
}

/// The user-space point (before the transformation) of cartesian or polar
/// coordinate `text` under `ctx`'s units.
pub(crate) fn user(text: &str, ctx: &Ctx) -> Result<P, Error> {
	let parts = scan::split_top(text, b',');
	if parts.len() == 1
		&& let Some(at) = scan::find_top(text, ":")
	{
		let angle = number(&text[..at])?;
		let radius = &text[at + 1..];
		let (rx, ry) = if let Some((rx, ry)) = radius.split_once(" and ") {
			(eval(rx)?, eval(ry)?)
		} else {
			let r = eval(radius)?;
			(r, r)
		};
		let d = geom::dir(angle);
		return Ok(ctx.along(0, rx) * d.x + ctx.along(1, ry) * d.y);
	}
	match parts.as_slice() {
		[x, y] => Ok(ctx.along(0, eval(x)?) + ctx.along(1, eval(y)?)),
		[x, y, z] => Ok(ctx.along(0, eval(x)?) + ctx.along(1, eval(y)?) + ctx.along(2, eval(z)?)),
		_ => Err(syntax("expected a coordinate", text)),
	}
}
