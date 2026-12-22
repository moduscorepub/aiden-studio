//! Writes the display list as an SVG document sized in CSS px.

use std::fmt::Write;

use aiden_color::Rgba8;
use aiden_tex::Paint;

use crate::{
	draw::{Bounds, Fill, Item, Shape, Stroke, Text},
	geom::{P, Seg},
	style::{Ink, Shading},
};

/// CSS px per point: ten-point text comes out at 15 px, the size of body
/// text around a figure.
pub(crate) const PX: f64 = 1.5;

/// Room kept around the drawing (px) so strokes on its edge stay whole.
const PAD: f64 = 2.0;

/// The document being written.
struct Writer {
	out:   String,
	defs:  String,
	/// The canvas point at the drawing's upper left.
	min_x: f64,
	max_y: f64,
	ids:   usize,
}

/// Writes `items`, framed by `bounds` (canvas points), as an SVG document.
pub(crate) fn write(items: &[Item], bounds: Bounds) -> String {
	let size = (bounds.max - bounds.min) * PX + P::splat(2.0 * PAD);
	let mut w = Writer {
		out:   String::new(),
		defs:  String::new(),
		min_x: bounds.min.x,
		max_y: bounds.max.y,
		ids:   0,
	};
	w.items(items);
	let mut doc = String::with_capacity(w.out.len() + w.defs.len() + 160);
	doc.push_str(r#"<svg xmlns="http://www.w3.org/2000/svg" width=""#);
	num(&mut doc, size.x);
	doc.push_str(r#"" height=""#);
	num(&mut doc, size.y);
	doc.push_str(r#"" viewBox="0 0 "#);
	num(&mut doc, size.x);
	doc.push(' ');
	num(&mut doc, size.y);
	doc.push_str("\">");
	if !w.defs.is_empty() {
		doc.push_str("<defs>");
		doc.push_str(&w.defs);
		doc.push_str("</defs>");
	}
	doc.push_str(&w.out);
	doc.push_str("</svg>");
	doc
}

/// Writes `v` rounded to hundredths, without trailing zeros.
fn num(out: &mut String, v: f64) {
	let r = (v * 100.0).round() / 100.0;
	let r = if r == 0.0 { 0.0 } else { r };
	if r.fract() == 0.0 && r.abs() < 1e15 {
		let _ = write!(out, "{}", r as i64);
	} else {
		let _ = write!(out, "{r:.2}");
		while out.ends_with('0') {
			out.pop();
		}
	}
}

/// The SVG color and opacity of `ink`.
fn color(out: &mut String, ink: Ink) -> f64 {
	match ink {
		Ink::Fg(alpha) => {
			out.push_str("currentColor");
			f64::from(alpha)
		},
		Ink::Rgba(c) => {
			let [r, g, b, a] = c.0;
			let _ = write!(out, "#{r:02x}{g:02x}{b:02x}");
			f64::from(a) / 255.0
		},
	}
}

/// Writes ` name="color" name-opacity="…"` for `ink` at `opacity`.
fn paint(out: &mut String, name: &str, ink: Ink, opacity: f64) {
	let _ = write!(out, r#" {name}=""#);
	let alpha = color(out, ink) * opacity;
	out.push('"');
	if alpha < 1.0 {
		let _ = write!(out, r#" {name}-opacity=""#);
		num_fine(out, alpha);
		out.push('"');
	}
}

/// `c` moved `t` of the way to the gray level `to` (white 255, black 0).
fn mix(c: Rgba8, to: u8, t: f64) -> Rgba8 {
	let [r, g, b, a] = c.0;
	let ch = |v: u8| (f64::from(v) + (f64::from(to) - f64::from(v)) * t).round() as u8;
	Rgba8([ch(r), ch(g), ch(b), a])
}

/// Writes the attributes of stroke `s`.
fn stroke_attrs(out: &mut String, s: &Stroke) {
	paint(out, "stroke", s.ink, s.opacity);
	out.push_str(r#" stroke-width=""#);
	num_fine(out, s.width * PX);
	out.push('"');
	if let Some(dash) = &s.dash {
		out.push_str(r#" stroke-dasharray=""#);
		for (i, d) in dash.iter().enumerate() {
			if i > 0 {
				out.push(' ');
			}
			num_fine(out, d * PX);
		}
		out.push('"');
		if s.phase != 0.0 {
			out.push_str(r#" stroke-dashoffset=""#);
			num_fine(out, s.phase * PX);
			out.push('"');
		}
	}
	if s.cap != "butt" {
		let _ = write!(out, r#" stroke-linecap="{}""#, s.cap);
	}
	if s.join != "miter" {
		let _ = write!(out, r#" stroke-linejoin="{}""#, s.join);
	}
}

/// Writes `v` to thousandths, without trailing zeros.
fn num_fine(out: &mut String, v: f64) {
	let _ = write!(out, "{:.3}", (v * 1000.0).round() / 1000.0);
	while out.ends_with('0') {
		out.pop();
	}
	if out.ends_with('.') {
		out.pop();
	}
}

impl Writer {
	/// The SVG position of canvas point `p`.
	fn at(&self, p: P) -> (f64, f64) {
		((p.x - self.min_x) * PX + PAD, (self.max_y - p.y) * PX + PAD)
	}

	fn point(&self, out: &mut String, p: P) {
		let (x, y) = self.at(p);
		num(out, x);
		out.push(' ');
		num(out, y);
	}

	/// Path data for `segs`.
	fn data(&self, out: &mut String, segs: &[Seg]) {
		for seg in segs {
			match *seg {
				Seg::Move(p) => {
					out.push('M');
					self.point(out, p);
				},
				Seg::Line(p) => {
					out.push('L');
					self.point(out, p);
				},
				Seg::Cubic(a, b, c) => {
					out.push('C');
					self.point(out, a);
					out.push(' ');
					self.point(out, b);
					out.push(' ');
					self.point(out, c);
				},
				Seg::Close => out.push('Z'),
			}
		}
	}

	fn items(&mut self, items: &[Item]) {
		for item in items {
			match item {
				Item::Shape(shape) => self.shape(shape),
				Item::Text(text) => self.text(text),
				Item::Clip { clip, items } => {
					let id = self.ids;
					self.ids += 1;
					let mut defs = std::mem::take(&mut self.defs);
					let _ = write!(defs, r#"<clipPath id="c{id}"><path d=""#);
					self.data(&mut defs, clip);
					defs.push_str("\"/></clipPath>");
					self.defs = defs;
					let _ = write!(self.out, r#"<g clip-path="url(#c{id})">"#);
					self.items(items);
					self.out.push_str("</g>");
				},
			}
		}
	}

	fn shape(&mut self, shape: &Shape) {
		let mut out = std::mem::take(&mut self.out);
		out.push_str("<path d=\"");
		self.data(&mut out, &shape.segs);
		out.push('"');
		match shape.fill {
			None => out.push_str(r#" fill="none""#),
			Some(Fill::Ink(ink, opacity)) => paint(&mut out, "fill", ink, opacity),
			Some(Fill::Shade(shading, opacity)) => {
				let id = self.gradient(shading);
				let _ = write!(out, r#" fill="url(#g{id})""#);
				if opacity < 1.0 {
					out.push_str(r#" fill-opacity=""#);
					num_fine(&mut out, opacity);
					out.push('"');
				}
			},
		}
		if shape.even_odd {
			out.push_str(r#" fill-rule="evenodd""#);
		}
		if let Some(stroke) = &shape.stroke {
			stroke_attrs(&mut out, stroke);
		}
		out.push_str("/>");
		self.out = out;
	}

	/// Defines a gradient for `shading`; returns its id.
	fn gradient(&mut self, shading: Shading) -> usize {
		let id = self.ids;
		self.ids += 1;
		let mut defs = std::mem::take(&mut self.defs);
		let stop = |defs: &mut String, offset: &str, ink: Ink| {
			let _ = write!(defs, r#"<stop offset="{offset}""#);
			paint(defs, "stop-color", ink, 1.0);
			defs.push_str("/>");
		};
		match shading {
			Shading::Axis { from, mid, to, horizontal } => {
				let (x2, y1) = if horizontal { ("1", "0") } else { ("0", "1") };
				// SVG runs y down: a vertical shading goes bottom (from) to top.
				let _ =
					write!(defs, r#"<linearGradient id="g{id}" x1="0" y1="{y1}" x2="{x2}" y2="0">"#);
				stop(&mut defs, "0", from);
				if let Some(mid) = mid {
					stop(&mut defs, "0.5", mid);
				}
				stop(&mut defs, "1", to);
				defs.push_str("</linearGradient>");
			},
			Shading::Radial { inner, outer } => {
				let _ = write!(defs, r#"<radialGradient id="g{id}">"#);
				stop(&mut defs, "0", inner);
				stop(&mut defs, "1", outer);
				defs.push_str("</radialGradient>");
			},
			Shading::Ball(ink) => {
				let _ = write!(
					defs,
					r#"<radialGradient id="g{id}" cx="0.5" cy="0.5" r="0.6" fx="0.35" fy="0.3">"#
				);
				let (light, dark) = match ink {
					Ink::Rgba(c) => (Ink::Rgba(mix(c, 255, 0.75)), Ink::Rgba(mix(c, 0, 0.5))),
					Ink::Fg(a) => (Ink::Fg(a * 0.25), Ink::Fg(a)),
				};
				stop(&mut defs, "0", light);
				stop(&mut defs, "0.5", ink);
				stop(&mut defs, "1", dark);
				defs.push_str("</radialGradient>");
			},
		}
		self.defs = defs;
		id
	}

	fn text(&mut self, text: &Text) {
		let mut out = std::mem::take(&mut self.out);
		let (x, y) = self.at(text.at);
		// One em along and down the text, in SVG px (y down).
		let (ax, ay) = (text.ex.x * PX, -text.ex.y * PX);
		let (dx, dy) = (-text.ey.x * PX, text.ey.y * PX);
		out.push_str(r#"<g transform="matrix("#);
		for (i, v) in [ax, ay, dx, dy, x, y].into_iter().enumerate() {
			if i > 0 {
				out.push(' ');
			}
			num_fine(&mut out, v);
		}
		out.push_str(")\"");
		paint(&mut out, "fill", text.ink, text.opacity);
		out.push('>');
		for shape in &text.math.shapes {
			let _ = write!(out, r#"<path d="{}""#, shape.d);
			let ink = shape.color.map(Ink::Rgba);
			match shape.paint {
				Paint::Fill => {
					if let Some(ink) = ink {
						paint(&mut out, "fill", ink, 1.0);
					}
				},
				Paint::Stroke(width) => {
					out.push_str(r#" fill="none""#);
					paint(&mut out, "stroke", ink.unwrap_or(text.ink), text.opacity);
					let _ = write!(out, r#" stroke-width="{width}""#);
				},
			}
			out.push_str("/>");
		}
		out.push_str("</g>");
		self.out = out;
	}
}
