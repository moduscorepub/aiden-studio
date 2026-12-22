use std::{ops::Range, str::FromStr};

use aiden_math::{Affine2, Rect, Vec2};

use super::{PathSink, Seg, ellipse_contour, rect_contour};

/// Which text-decoration line to paint. Callers place it using their own font
/// metrics and baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorationLine {
	/// Along the bottom of the glyphs.
	Underline,
	/// Along the top of the glyphs.
	Overline,
	/// Across the glyphs.
	LineThrough,
}

impl DecorationLine {
	/// Text decoration paint order, with strikeout drawn over glyph ink.
	pub const ALL: [Self; 3] = [Self::Underline, Self::Overline, Self::LineThrough];

	/// Whether the line is drawn under glyph ink.
	pub const fn before_glyphs(self) -> bool {
		!matches!(self, Self::LineThrough)
	}
}

/// The shape of a text-decoration line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DecorationStyle {
	/// A single unbroken rule.
	#[default]
	Solid,
	/// Two parallel rules.
	Double,
	/// A row of round dots.
	Dotted,
	/// A row of rectangular dashes.
	Dashed,
	/// A continuous wave.
	Wavy,
}

impl FromStr for DecorationStyle {
	type Err = ();

	fn from_str(style: &str) -> Result<Self, Self::Err> {
		match style {
			"solid" => Ok(Self::Solid),
			"double" => Ok(Self::Double),
			"dotted" => Ok(Self::Dotted),
			"dashed" => Ok(Self::Dashed),
			"wavy" => Ok(Self::Wavy),
			_ => Err(()),
		}
	}
}

/// A line in baseline coordinates, with inline advance along x and offset
/// along y. The geometry is filled, so it can also carry a separate stroke.
#[derive(Clone, Copy, Debug)]
pub struct DecorationGeometry {
	style:     DecorationStyle,
	left:      f32,
	right:     f32,
	center:    f32,
	thickness: f32,
}

impl DecorationGeometry {
	/// Places a rule from x=0 to the signed `width`, centered at `offset`.
	pub fn new(style: DecorationStyle, width: f32, offset: f32, thickness: f32) -> Option<Self> {
		if width == 0.0 || !width.is_finite() || !(thickness > 0.0) {
			return None;
		}
		let line =
			Self { style, left: width.min(0.0), right: width.max(0.0), center: offset, thickness };
		let band = line.band();
		(band.y.is_finite() && band.bottom().is_finite()).then_some(line)
	}

	/// The band occupied by the uncut line, in baseline coordinates.
	pub fn band(self) -> Rect {
		let h = match self.style {
			DecorationStyle::Solid | DecorationStyle::Dotted | DecorationStyle::Dashed => {
				self.thickness
			},
			DecorationStyle::Double | DecorationStyle::Wavy => 3.0 * self.thickness,
		};
		Rect::new(self.left, self.center - h * 0.5, self.right - self.left, h)
	}

	/// Fast path for a solid rule clipped to a visible inline interval.
	pub fn solid_rect(self, visible: Range<f32>) -> Option<Rect> {
		let x = visible.start.max(self.left);
		let right = visible.end.min(self.right);
		(self.style == DecorationStyle::Solid && right > x)
			.then(|| Rect::new(x, self.band().y, right - x, self.thickness))
	}

	/// Appends closed contours transformed from baseline to destination space.
	pub fn append_to(self, frame: Affine2, sink: &mut dyn PathSink) {
		self.append_slice(self.left..self.right, frame, sink);
	}

	/// Appends the visible inline interval without restarting the pattern at
	/// skip-ink gaps. A dot intersecting a gap is omitted rather than squared
	/// off.
	pub fn append_slice(self, visible: Range<f32>, frame: Affine2, sink: &mut dyn PathSink) {
		let start = visible.start.max(self.left);
		let end = visible.end.min(self.right);
		if end <= start {
			return;
		}
		let t = self.thickness;
		let top = self.center - t * 0.5;
		let width = self.right - self.left;
		// Keep extremely long rules with tiny pen widths bounded in segment
		// count. Only the inline repeat distance grows, not the pen.
		let unit = t.max(width / 16_384.0);
		match self.style {
			DecorationStyle::Solid => {
				emit(rect_contour(start, top, end - start, t), frame, sink);
			},
			DecorationStyle::Double => {
				emit(rect_contour(start, top - t, end - start, t), frame, sink);
				emit(rect_contour(start, top + t, end - start, t), frame, sink);
			},
			DecorationStyle::Dotted => {
				let diameter = t.min(width);
				let step = (2.0 * unit).min(width);
				let mut x = self.left + ((start - self.left) / step).ceil() * step;
				while x + diameter <= end {
					let r = diameter * 0.5;
					emit(ellipse_contour(Vec2::new(x + r, self.center), r, r), frame, sink);
					let next = x + step;
					if next <= x {
						break;
					}
					x = next;
				}
			},
			DecorationStyle::Dashed => {
				let step = (5.0 * unit).min(width);
				let mut x = self.left + ((start - self.left) / step).floor() * step;
				while x < end {
					let a = x.max(start);
					let b = (x + 3.0 * t).min(end);
					if b > a {
						emit(rect_contour(a, top, b - a, t), frame, sink);
					}
					let next = x + step;
					if next <= x {
						break;
					}
					x = next;
				}
			},
			DecorationStyle::Wavy => self.wave(start..end, 2.0 * unit, frame, sink),
		}
	}

	fn wave(self, visible: Range<f32>, half: f32, frame: Affine2, sink: &mut dyn PathSink) {
		let first = ((visible.start - self.left) / half).floor() as u32;
		let last = ((visible.end - self.left) / half).ceil() as u32;
		let point = |x, y| frame.transform_point2(Vec2::new(x, y));
		let curve = |i, side| {
			let x = self.left + i as f32 * half;
			let a = x.max(visible.start);
			let b = (self.left + (i + 1) as f32 * half).min(visible.end);
			let (u, v) = ((a - x) / half, (b - x) / half);
			let amplitude = if i % 2 == 0 {
				self.thickness
			} else {
				-self.thickness
			};
			let y = |t| self.center + side * self.thickness * 0.5 + 4.0 * amplitude * t * (1.0 - t);
			let control_y = y(u) + (v - u) * 2.0 * amplitude * (1.0 - 2.0 * u);
			(point(a, y(u)), point(a.midpoint(b), control_y), point(b, y(v)))
		};
		if first >= last {
			return;
		}
		sink.move_to(curve(first, -1.0).0);
		for i in first..last {
			let (_, control, end) = curve(i, -1.0);
			sink.quad_to(control, end);
		}
		sink.line_to(curve(last - 1, 1.0).2);
		for i in (first..last).rev() {
			let (start, control, _) = curve(i, 1.0);
			sink.quad_to(control, start);
		}
		sink.close();
	}
}

fn emit<const N: usize>(contour: [Seg; N], frame: Affine2, sink: &mut dyn PathSink) {
	let point = |p| frame.transform_point2(p);
	for seg in contour {
		match seg {
			Seg::Move(p) => sink.move_to(point(p)),
			Seg::Line(p) => sink.line_to(point(p)),
			Seg::Quad(c, p) => sink.quad_to(point(c), point(p)),
			Seg::Cubic(a, b, p) => sink.cubic_to(point(a), point(b), point(p)),
			Seg::Close => sink.close(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::PathBuilder;

	#[test]
	fn skip_ink_cuts_dashes_without_restarting_the_pattern() {
		let line = DecorationGeometry::new(DecorationStyle::Dashed, 20.0, 0.0, 1.0).unwrap();
		let mut path = PathBuilder::new();
		line.append_slice(7.0..14.0, Affine2::IDENTITY, &mut path);
		let bounds: Vec<_> = path
			.segs
			.as_chunks::<5>()
			.0
			.iter()
			.map(|contour| {
				let [Seg::Move(start), Seg::Line(end), ..] = contour else {
					panic!("expected a closed dash");
				};
				start.x..end.x
			})
			.collect();
		assert_eq!(bounds, [7.0..8.0, 10.0..13.0]);
	}

	#[test]
	fn skip_ink_cuts_a_wave_at_its_original_phase() {
		let line = DecorationGeometry::new(DecorationStyle::Wavy, 10.0, 4.0, 1.0).unwrap();
		let mut path = PathBuilder::new();
		line.append_slice(1.0..3.0, Affine2::IDENTITY, &mut path);
		let [Seg::Move(start), Seg::Quad(_, zero), Seg::Quad(_, end), ..] = path.segs.as_slice()
		else {
			panic!("expected two clipped half-waves");
		};
		assert_eq!(
			(*start, *zero, *end),
			(Vec2::new(1.0, 4.5), Vec2::new(2.0, 3.5), Vec2::new(3.0, 2.5)),
		);
	}
}
