//! `perimeter-gradient()`: a clockwise gradient along a rounded rectangle, a
//! registered paint kind.

use std::{borrow::Cow, sync::LazyLock};

use aiden_color::Rgba;
use aiden_math::Vec2;
use aiden_ui::gfx;

use super::flag;

/// Floats before the stops in the paint's data: rect, radii, phase.
const HEAD: usize = 13;
/// Floats per stop in the paint's data: offset, color.
const STOP: usize = 5;

/// Clockwise gradient along a rounded rectangle; phase is measured in turns.
#[derive(Clone, Debug, PartialEq)]
pub struct Perimeter {
	/// Perimeter rectangle relative to the primitive origin.
	pub rect:  gfx::Rect,
	/// Rounded perimeter corner radii.
	pub radii: gfx::Radii,
	/// Clockwise color stops, offsets from 0 to 1.
	pub stops: Vec<gfx::Stop>,
	/// Phase offset in turns.
	pub phase: f32,
}

/// The registered kind.
static KIND: LazyLock<gfx::PaintKind> = LazyLock::new(|| {
	gfx::register_paint(gfx::PaintDesc {
		label:  "aiden perimeter",
		wgsl:   Cow::Borrowed(include_str!("perimeter.wgsl")),
		encode: Some(encode),
	})
});

/// Registers the paint kind.
pub(super) fn register() {
	LazyLock::force(&KIND);
}

/// `perimeter` as a paint: untiled and unmoved until
/// [`gfx::Paint::set_tile`] / [`gfx::Paint::translate`].
pub fn perimeter(perimeter: &Perimeter) -> gfx::Paint {
	let r = &perimeter.radii;
	let mut data = Vec::with_capacity(HEAD + perimeter.stops.len() * STOP);
	data.extend_from_slice(&perimeter.rect.to_array());
	data
		.extend_from_slice(&[r.tl[0], r.tl[1], r.tr[0], r.tr[1], r.br[0], r.br[1], r.bl[0], r.bl[1]]);
	data.push(perimeter.phase);
	for stop in &perimeter.stops {
		data.push(stop.offset);
		data.extend_from_slice(&stop.color.0);
	}
	gfx::Paint::Custom { kind: *KIND, data: data.into(), tile: None, offset: Vec2::splat(0.0) }
}

/// The record: header `[4, stop count, phase, tiled]`, the rect (on the
/// primitive's origin unless tiled), its clamped radii (two rows), the
/// tile rows, then the ordered stops (offset row, premultiplied color row).
/// No stop draws nothing; a lone stop over the whole plane is a solid.
fn encode(record: &mut gfx::PaintRecord<'_>) -> gfx::PaintFill {
	let data = record.data;
	let Some((head, stops)) = data.split_at_checked(HEAD) else {
		return gfx::PaintFill::Nothing;
	};
	let stops = stops.as_chunks::<STOP>().0;
	let color = |s: &[f32]| Rgba([s[1], s[2], s[3], s[4]]);
	match stops.len() {
		0 => return gfx::PaintFill::Nothing,
		1 if record.covers_plane() => return gfx::PaintFill::Solid(color(&data[HEAD..])),
		_ => {},
	}
	let tiled = record.tile.is_some();
	let o = if tiled {
		gfx::Vec2::ZERO
	} else {
		record.origin
	};
	let rect = gfx::Rect::new(head[0], head[1], head[2], head[3])
		.translate(record.offset.x, record.offset.y)
		.translate(o.x, o.y);
	let radii = gfx::Radii {
		tl:       gfx::Vec2::new(head[4], head[5]),
		tr:       gfx::Vec2::new(head[6], head[7]),
		br:       gfx::Vec2::new(head[8], head[9]),
		bl:       gfx::Vec2::new(head[10], head[11]),
		exponent: 2.0,
	}
	.clamped(&rect);
	let [tile, meta] = record.tile_rows();
	record.push(&[
		[4.0, stops.len() as f32, head[12], flag(tiled)],
		rect.to_array(),
		[radii.tl[0], radii.tl[1], radii.tr[0], radii.tr[1]],
		[radii.br[0], radii.br[1], radii.bl[0], radii.bl[1]],
		tile,
		meta,
	]);
	let mut previous = 0.0_f32;
	for stop in stops {
		previous = stop[0].max(previous);
		record.push(&[[previous, 0.0, 0.0, 0.0], color(stop).clamp().premultiply().0]);
	}
	gfx::PaintFill::Record
}
