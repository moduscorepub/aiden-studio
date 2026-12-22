//! The final box to [`Math`]: box backgrounds first (consecutive ones of a
//! color merged), then every glyph outline and rule of a color merged into
//! one filled path, then frames per color and stroke width. Coordinates are
//! em with three decimals at most.

use std::fmt::Write;

use skrifa::outline::pen::PathElement;
use aiden_color::Rgba8;

use super::boxes::{Item, MathBox, Rect};
use crate::{Math, Paint, Shape, font::font};

/// Paints `formula`.
pub(super) fn paint(formula: &MathBox) -> Math {
	let mut backgrounds: Vec<Shape> = Vec::new();
	let mut fills: Vec<Shape> = Vec::new();
	let mut frames: Vec<Shape> = Vec::new();
	for item in &formula.items {
		match item {
			Item::Background { rect, color } => {
				let shape = match backgrounds.last_mut() {
					Some(last) if last.color == Some(*color) => last,
					_ => push_shape(&mut backgrounds, Some(*color), Paint::Fill),
				};
				rect_path(&mut shape.d, rect);
			},
			Item::Glyph { glyph, x, y, scale, color } => {
				let d = &mut shape_for(&mut fills, *color, Paint::Fill).d;
				glyph_path(d, &font().outline(*glyph).path, *x, *y, font().unit() * scale);
			},
			Item::Fallback { outline, x, y, scale, color } => {
				let d = &mut shape_for(&mut fills, *color, Paint::Fill).d;
				glyph_path(d, &outline.path, *x, *y, *scale);
			},
			Item::Rule { rect, color } => {
				rect_path(&mut shape_for(&mut fills, *color, Paint::Fill).d, rect);
			},
			Item::Frame { rect, stroke, color } => {
				rect_path(&mut shape_for(&mut frames, *color, Paint::Stroke(*stroke)).d, rect);
			},
			Item::Line { from, to, stroke, color } => {
				let d = &mut shape_for(&mut frames, *color, Paint::Stroke(*stroke)).d;
				command(d, 'M', &[from.x, from.y]);
				command(d, 'L', &[to.x, to.y]);
			},
		}
	}
	let mut shapes = backgrounds;
	shapes.extend(fills.into_iter().filter(|shape| !shape.d.is_empty()));
	shapes.extend(frames);
	Math { width: formula.width, height: formula.height, depth: formula.depth, shapes }
}

fn push_shape(shapes: &mut Vec<Shape>, color: Option<Rgba8>, paint: Paint) -> &mut Shape {
	shapes.push_mut(Shape { d: String::new(), color, paint })
}

/// The shape painting with `color` and `paint`, created on first use.
fn shape_for(shapes: &mut Vec<Shape>, color: Option<Rgba8>, paint: Paint) -> &mut Shape {
	match shapes
		.iter()
		.position(|shape| shape.color == color && shape.paint == paint)
	{
		Some(index) => &mut shapes[index],
		None => push_shape(shapes, color, paint),
	}
}

/// Appends a rectangle wound like the font's outer contours (after the y
/// flip), so rules touching glyphs unite with them instead of canceling.
fn rect_path(d: &mut String, rect: &Rect) {
	let (right, bottom) = (rect.x + rect.w, rect.y + rect.h);
	command(d, 'M', &[rect.x, rect.y]);
	if font().counterclockwise() {
		command(d, 'V', &[bottom]);
		command(d, 'H', &[right]);
		command(d, 'V', &[rect.y]);
	} else {
		command(d, 'H', &[right]);
		command(d, 'V', &[bottom]);
		command(d, 'H', &[rect.x]);
	}
	d.push('Z');
}

/// Appends the outline at (`x`, `y`), flipping font units into y-down em.
fn glyph_path(d: &mut String, path: &[PathElement], x: f32, y: f32, factor: f32) {
	let px = |value: f32| x + value * factor;
	let py = |value: f32| y - value * factor;
	for element in path {
		match *element {
			PathElement::MoveTo { x, y } => command(d, 'M', &[px(x), py(y)]),
			PathElement::LineTo { x, y } => command(d, 'L', &[px(x), py(y)]),
			PathElement::QuadTo { cx0, cy0, x, y } => {
				command(d, 'Q', &[px(cx0), py(cy0), px(x), py(y)]);
			},
			PathElement::CurveTo { cx0, cy0, cx1, cy1, x, y } => {
				command(d, 'C', &[px(cx0), py(cy0), px(cx1), py(cy1), px(x), py(y)]);
			},
			PathElement::Close => d.push('Z'),
		}
	}
}

/// Writes a path command with its coordinates: at most three decimals, no
/// trailing zeros, no leading zero, a minus sign doubling as separator.
pub(super) fn command(d: &mut String, letter: char, coordinates: &[f32]) {
	d.push(letter);
	for (i, &value) in coordinates.iter().enumerate() {
		let thousandths = (value * 1000.0).round() as i64;
		if thousandths < 0 {
			d.push('-');
		} else if i > 0 {
			d.push(' ');
		}
		let magnitude = thousandths.unsigned_abs();
		let (whole, fraction) = (magnitude / 1000, magnitude % 1000);
		if whole != 0 || fraction == 0 {
			let _ = write!(d, "{whole}");
		}
		if fraction != 0 {
			d.push('.');
			let mut rest = fraction;
			let mut unit = 100;
			while rest != 0 {
				d.push(char::from(b'0' + (rest / unit) as u8));
				rest %= unit;
				unit /= 10;
			}
		}
	}
}
