//! Stretchy glyphs: the smallest size variant that covers a target size, or
//! a glyph assembly built from the font's parts (extenders repeated, the
//! connector overlap spread evenly), and delimiters centered on the math
//! axis (Appendix G rule 19 for their size).

use aiden_color::Rgba8;

use super::{St, boxes::MathBox, node::MISSING_ADVANCE};
use crate::font::{Assembly, Part, font};

/// Width of an absent delimiter (`\nulldelimiterspace`, 1.2pt).
pub(super) const NULL_DELIMITER_SPACE: f32 = 0.12;
/// `\delimiterfactor`: delimiters cover at least 901/1000 of the content.
const DELIMITER_FACTOR: f32 = 0.901;
/// `\delimitershortfall`: … or fall short of it by at most 5pt.
const DELIMITER_SHORTFALL: f32 = 0.5;
/// Heights of the `\big`, `\Big`, `\bigg` and `\Bigg` delimiters in em.
const BIG_SIZES: [f32; 4] = [1.2, 1.8, 2.4, 3.0];
/// The largest number of extender repetitions an assembly may use.
const MAX_REPEATS: usize = 1000;

/// The direction a glyph stretches in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
	Vertical,
	Horizontal,
}

/// The size of delimiters around content `height` above and `depth` below
/// the baseline (Appendix G rule 19).
pub(super) fn enclosing_size(height: f32, depth: f32, st: St) -> f32 {
	let axis = font().constants().axis_height * st.scale();
	let half = (height - axis).max(depth + axis);
	(2.0 * half * DELIMITER_FACTOR).max(2.0 * half - DELIMITER_SHORTFALL)
}

/// `ch` grown to at least `size` in total height (as far as the font can
/// grow it) and centered on the axis; an absent delimiter is
/// `\nulldelimiterspace` wide.
pub(super) fn delimiter(ch: Option<char>, size: f32, st: St, color: Option<Rgba8>) -> MathBox {
	let scale = st.scale();
	let Some(ch) = ch else {
		return MathBox::kern(NULL_DELIMITER_SPACE * scale);
	};
	let Some(glyph) = font().glyph(ch) else {
		return MathBox::kern(MISSING_ADVANCE * scale);
	};
	let mut bx = vertical(glyph, size, scale, color);
	bx.center_on(font().constants().axis_height * scale);
	bx
}

/// A `\big`-family delimiter of size step `step` (1..=4).
pub(super) fn sized(ch: Option<char>, step: u8, st: St, color: Option<Rgba8>) -> MathBox {
	let index = usize::from(step.clamp(1, 4) - 1);
	// A hair under the nominal size so the variant drawn at exactly that
	// size qualifies.
	delimiter(ch, BIG_SIZES[index] * 0.99 * st.scale(), st, color)
}

/// `glyph` at `scale` grown vertically to at least `size`: the first size
/// variant that is large enough, else the assembly, else the largest
/// variant.
pub(super) fn vertical(glyph: u16, size: f32, scale: f32, color: Option<Rgba8>) -> MathBox {
	let font = font();
	let Some(construction) = font.vertical(glyph) else {
		return MathBox::glyph(glyph, scale, color);
	};
	let mut largest = glyph;
	for (variant, advance) in construction.variants() {
		if advance * scale >= size {
			return MathBox::glyph(variant, scale, color);
		}
		largest = variant;
	}
	match construction.assembly() {
		Some(assembly) => assemble(assembly, size, scale, color, Direction::Vertical),
		None => MathBox::glyph(largest, scale, color),
	}
}

/// `glyph` at `scale` stretched horizontally to `width`: an exact assembly
/// when the parts can be that short, else the size variant closest to
/// `width`.
pub(super) fn horizontal(glyph: u16, width: f32, scale: f32, color: Option<Rgba8>) -> MathBox {
	let font = font();
	let Some(construction) = font.horizontal(glyph) else {
		return MathBox::glyph(glyph, scale, color);
	};
	if let Some(assembly) = construction.assembly() {
		let parts = sequence(assembly, 0);
		if span(&parts, scale, max_overlap(&parts, scale)) <= width {
			return assemble(assembly, width, scale, color, Direction::Horizontal);
		}
	}
	let mut closest = (glyph, f32::INFINITY);
	for (variant, advance) in construction.variants() {
		let distance = (advance * scale - width).abs();
		if distance < closest.1 {
			closest = (variant, distance);
		}
	}
	MathBox::glyph(closest.0, scale, color)
}

/// The assembly's parts with every extender repeated `repeats` times.
fn sequence(assembly: Assembly, repeats: usize) -> Vec<Part> {
	assembly
		.parts()
		.flat_map(|part| std::iter::repeat_n(part, if part.extender { repeats } else { 1 }))
		.collect()
}

/// The largest overlap every connection of `parts` allows (at least the
/// font's minimum).
fn max_overlap(parts: &[Part], scale: f32) -> f32 {
	let minimum = font().min_overlap() * scale;
	parts
		.array_windows()
		.map(|[a, b]| a.end.min(b.start) * scale)
		.fold(f32::INFINITY, f32::min)
		.max(minimum)
}

/// Length of `parts` joined with `overlap` at every connection.
fn span(parts: &[Part], scale: f32, overlap: f32) -> f32 {
	let full: f32 = parts.iter().map(|part| part.advance * scale).sum();
	full - parts.len().saturating_sub(1) as f32 * overlap
}

/// Builds the assembly: the fewest extender repetitions whose length at the
/// minimum overlap reaches `size`, then the overlap spread evenly (within
/// what the connectors allow) to land on `size`.
fn assemble(
	assembly: Assembly,
	size: f32,
	scale: f32,
	color: Option<Rgba8>,
	direction: Direction,
) -> MathBox {
	let minimum = font().min_overlap() * scale;
	let has_extender = assembly
		.parts()
		.any(|part| part.extender && part.advance * scale > minimum);
	let mut repeats = 0;
	let mut parts = sequence(assembly, repeats);
	while has_extender && span(&parts, scale, minimum) < size && repeats < MAX_REPEATS {
		repeats += 1;
		parts = sequence(assembly, repeats);
	}
	let connections = parts.len().saturating_sub(1);
	let overlap = if connections == 0 {
		0.0
	} else {
		let full: f32 = parts.iter().map(|part| part.advance * scale).sum();
		((full - size) / connections as f32).clamp(minimum, max_overlap(&parts, scale))
	};

	// Horizontal assemblies take their height and depth from the parts' ink,
	// which may sit wholly above the baseline (accents).
	let mut out = MathBox {
		height: if direction == Direction::Horizontal {
			f32::NEG_INFINITY
		} else {
			0.0
		},
		depth: if direction == Direction::Horizontal {
			f32::NEG_INFINITY
		} else {
			0.0
		},
		..MathBox::default()
	};
	let mut position = 0.0;
	for part in &parts {
		let piece = MathBox::glyph(part.glyph, scale, color);
		match direction {
			Direction::Vertical => {
				out.width = out.width.max(piece.width);
				out.place(piece, 0.0, -position);
			},
			Direction::Horizontal => {
				out.height = out.height.max(piece.height);
				out.depth = out.depth.max(piece.depth);
				out.place(piece, position, 0.0);
			},
		}
		position += part.advance * scale - overlap;
	}
	let length = span(&parts, scale, overlap);
	match direction {
		Direction::Vertical => out.height = length,
		Direction::Horizontal => {
			out.width = length;
			if parts.is_empty() {
				out.height = 0.0;
				out.depth = 0.0;
			}
		},
	}
	out
}
