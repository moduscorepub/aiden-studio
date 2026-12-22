//! A grid's row height: as tall as the face's own line height
//! ([`row_height`]), adjusted by the Line height setting
//! ([`CellAdjust`]).

use aiden_kit::cell::CellAdjust;
use aiden_ui::text::{FontSystem, LineHeight, TextStyle};

/// The height (px) of a row in `face` (its size the font size) at `scale`.
///
/// `line`'s height on whole device pixels, adjusted by `adjust`:
/// [`LineHeight::Normal`] is the face's own line height, its ascent, descent
/// and line gap unrounded.
pub fn row_height(
	fonts: &mut FontSystem,
	face: &TextStyle,
	line: LineHeight,
	adjust: CellAdjust,
	scale: f32,
) -> f32 {
	let natural = match line {
		LineHeight::Normal => fonts.metrics(face).extent,
		LineHeight::Number(n) => n * face.size,
		LineHeight::Px(px) => px,
	};
	let natural = (natural * scale).round().max(1.0) / scale;
	adjust.apply(natural, scale)
}
