//! `color-field()`: a smooth normalized blend of moving radial anchors, a
//! registered paint kind binning its anchors per draw.

use std::{
	borrow::Cow,
	sync::{Arc, LazyLock},
};

use aiden_color::Rgba;
use aiden_math::Vec2;
use aiden_ui::gfx;

use super::flag;

/// Anchors one color field bin lists (`color_field` in `field.wgsl`), binned
/// by each anchor's support disc.
///
/// A half device px cell still over the cap
/// keeps the anchors weighing most in it (nearest relative to their
/// radius), so only pixels inside more than this many discs lose any.
pub const MAX_FIELD_ANCHORS: u32 = 32;

/// Floats per anchor in the paint's data: position, radius, color,
/// amplitude, frequency, phase.
const ANCHOR: usize = 13;

/// A moving radial anchor, in paint-local px. Angular frequencies use seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorAnchor {
	/// Resting center relative to the primitive origin.
	pub position:  Vec2,
	/// Smooth falloff reach in local px.
	pub radius:    f32,
	/// Straight-alpha anchor color.
	pub color:     Rgba,
	/// Per-axis orbit amplitude in local px.
	pub amplitude: Vec2,
	/// Per-axis angular frequency in radians per second.
	pub frequency: Vec2,
	/// Per-axis phase in radians; x uses sine, y cosine.
	pub phase:     Vec2,
}

/// Smooth normalized blend of moving radial anchors. Coverage is multiplied
/// by the clamped total anchor weight, fading to transparency at their edges.
///
/// Each pixel weighs only the anchors whose support disc contains it, at most
/// [`MAX_FIELD_ANCHORS`]: where more overlap within half a device px, the
/// ones nearest relative to their radius count.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorField {
	/// Retained field anchors; those with a nonfinite center or a radius
	/// that is not positive and finite are ignored.
	pub anchors: Arc<[ColorAnchor]>,
	/// Animation time in seconds.
	pub time:    f32,
}

/// The registered kind.
static KIND: LazyLock<gfx::PaintKind> = LazyLock::new(|| {
	gfx::register_paint(gfx::PaintDesc {
		label:  "aiden color field",
		wgsl:   Cow::Owned(format!(
			"const MAX_FIELD_ANCHORS: u32 = {MAX_FIELD_ANCHORS}u;\n{}",
			include_str!("field.wgsl")
		)),
		encode: Some(encode),
	})
});

/// Registers the paint kind.
pub(super) fn register() {
	LazyLock::force(&KIND);
}

/// `field` as a paint: untiled and unmoved until
/// [`gfx::Paint::set_tile`] / [`gfx::Paint::translate`].
pub fn color_field(field: &ColorField) -> gfx::Paint {
	let mut data = Vec::with_capacity(1 + field.anchors.len() * ANCHOR);
	data.push(field.time);
	for a in field.anchors.iter() {
		data.extend_from_slice(&[a.position[0], a.position[1], a.radius]);
		data.extend_from_slice(&a.color.0);
		data.extend_from_slice(&[
			a.amplitude[0],
			a.amplitude[1],
			a.frequency[0],
			a.frequency[1],
			a.phase[0],
			a.phase[1],
		]);
	}
	gfx::Paint::Custom { kind: *KIND, data: data.into(), tile: None, offset: Vec2::splat(0.0) }
}

/// The record: header `[2, anchor count, bins row, tiled]`, the tile rows,
/// then each drawable anchor at the field's time (center and radius,
/// premultiplied color) and their bins.
fn encode(record: &mut gfx::PaintRecord<'_>) -> gfx::PaintFill {
	let data = record.data;
	let offset = record.offset;
	let [tile, meta] = record.tile_rows();
	let base = record.push(&[[2.0, 0.0, 0.0, flag(record.tile.is_some())], tile, meta]);
	let Some((&time, anchors)) = data.split_first() else {
		return gfx::PaintFill::Nothing;
	};
	let mut discs = Vec::with_capacity(anchors.len() / ANCHOR);
	for a in anchors.as_chunks::<ANCHOR>().0 {
		let position = [a[0] + offset[0], a[1] + offset[1]];
		// Animation is constant for the draw; the encoder resolves it once.
		let x = position[0] + a[7] * (time * a[9] + a[11]).sin();
		let y = position[1] + a[8] * (time * a[10] + a[12]).cos();
		let r = a[2];
		if !(x.is_finite() && y.is_finite() && r > 0.0 && r.is_finite()) {
			continue;
		}
		let row =
			record.push(&[[x, y, r, 0.0], Rgba([a[3], a[4], a[5], a[6]]).clamp().premultiply().0]);
		discs.push(gfx::BinDisc { center: Vec2::new(x, y), radius: r, row });
	}
	let Some(bins) = record.push_disc_bins(&discs, MAX_FIELD_ANCHORS) else {
		return gfx::PaintFill::Nothing;
	};
	let header = record.row_mut(base);
	header[1] = discs.len() as f32;
	header[2] = bins as f32;
	gfx::PaintFill::Record
}
