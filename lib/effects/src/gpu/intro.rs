//! `omp-intro()`: omp's welcome intro in cells, a registered paint kind
//! drawn by `intro.wgsl`.

use std::{borrow::Cow, sync::LazyLock};

use aiden_color::Rgba;
use aiden_math::{Size, Vec2};
use aiden_ui::gfx;

use crate::intro::{Layer, Pattern};

/// When a burst has nothing left to draw (`-aiden-time`, seconds).
const BURST_END: f32 = 1.7;

/// The intro over a tile, in paint-local px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntroPaint {
	/// The tile's size.
	pub size:    Size,
	/// The medium.
	pub pattern: Pattern,
	/// The layer drawn.
	pub layer:   Layer,
	/// The intro's clock (`-aiden-time`, seconds).
	pub time:    f32,
	/// The lockup mark's middle from the horizon (x right, y up).
	pub mark:    Vec2,
	/// The width of the lockup's logo image (44 viewBox units).
	pub logo:    f32,
	/// The room from the horizon up to the composer's top.
	pub clear:   f32,
	/// The room from the horizon up to the pane's top.
	pub sky:     f32,
	/// The cells' color (straight sRGB).
	pub ink:     Rgba,
	/// omp's colors: pink, violet, cyan, blue (straight sRGB).
	pub colors:  [Rgba; 4],
}

/// Floats in the paint's data: size, pattern, layer; time, clear, sky;
/// mark, logo; the ink; the four colors.
const DATA: usize = 30;

/// The registered kind.
static KIND: LazyLock<gfx::PaintKind> = LazyLock::new(|| {
	gfx::register_paint(gfx::PaintDesc {
		label:  "aiden omp intro",
		wgsl:   Cow::Borrowed(include_str!("intro.wgsl")),
		encode: Some(encode),
	})
});

/// Registers the paint kind.
pub(super) fn register() {
	LazyLock::force(&KIND);
}

/// `paint` as a paint, untiled: geometry is relative to the filled
/// primitive.
pub fn omp_intro(paint: &IntroPaint) -> gfx::Paint {
	let mut data = Vec::with_capacity(DATA);
	data.extend_from_slice(&[
		paint.size.w,
		paint.size.h,
		paint.pattern.index(),
		paint.layer.index(),
		paint.time,
		paint.clear,
		paint.sky,
		paint.mark.x,
		paint.mark.y,
		paint.logo,
	]);
	data.extend_from_slice(&paint.ink.clamp().0);
	for color in paint.colors {
		data.extend_from_slice(&color.clamp().0);
	}
	gfx::Paint::Custom { kind: *KIND, data: data.into(), tile: None, offset: Vec2::splat(0.0) }
}

/// The record `intro.wgsl` reads: `[size, pattern, layer]`, `[time, clear,
/// sky, device px per px]`, `[mark, logo, 0]`, then the ink and the four
/// colors (straight). A burst past [`BURST_END`] draws nothing.
fn encode(record: &mut gfx::PaintRecord<'_>) -> gfx::PaintFill {
	let Some(d) = record.data.first_chunk::<DATA>() else {
		return gfx::PaintFill::Nothing;
	};
	if d[3] == Layer::Burst.index() && d[4] >= BURST_END {
		return gfx::PaintFill::Nothing;
	}
	let scale = record.scale;
	record.push(&[
		[d[0], d[1], d[2], d[3]],
		[d[4], d[5], d[6], scale],
		[d[7], d[8], d[9], 0.0],
		[d[10], d[11], d[12], d[13]],
		[d[14], d[15], d[16], d[17]],
		[d[18], d[19], d[20], d[21]],
		[d[22], d[23], d[24], d[25]],
		[d[26], d[27], d[28], d[29]],
	]);
	gfx::PaintFill::Record
}
