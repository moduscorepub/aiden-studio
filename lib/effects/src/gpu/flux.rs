//! `flux()`: a gradient with energy flowing through it, heating with its
//! level, a registered paint kind drawn by `flux.wgsl`.

use std::{borrow::Cow, sync::LazyLock};

use aiden_color::Rgba;
use aiden_math::{Size, Vec2};
use aiden_ui::gfx;

/// A flux over a tile, in paint-local px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FluxPaint {
	/// The tile's size, which the gradient and the front span.
	pub size: Size,
	/// How much moves, 0–1.
	pub heat: f32,
	/// The gradient's start (straight sRGB).
	pub from: Rgba,
	/// Its end, where the flow heads.
	pub to:   Rgba,
	/// Animation time in seconds; every motion repeats over 60.
	pub time: f32,
}

/// The registered kind.
static KIND: LazyLock<gfx::PaintKind> = LazyLock::new(|| {
	gfx::register_paint(gfx::PaintDesc {
		label:  "aiden flux",
		wgsl:   Cow::Borrowed(include_str!("flux.wgsl")),
		encode: None,
	})
});

/// Registers the paint kind.
pub(super) fn register() {
	LazyLock::force(&KIND);
}

/// `flux` as a paint, its rows as `flux.wgsl` reads them: size, heat and
/// time, then the two straight colors.
pub fn flux(flux: &FluxPaint) -> gfx::Paint {
	let mut data = Vec::with_capacity(12);
	data.extend_from_slice(&[flux.size.w, flux.size.h, flux.heat, flux.time]);
	data.extend_from_slice(&flux.from.clamp().0);
	data.extend_from_slice(&flux.to.clamp().0);
	gfx::Paint::Custom { kind: *KIND, data: data.into(), tile: None, offset: Vec2::splat(0.0) }
}
