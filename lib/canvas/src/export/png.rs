//! The PNG export: the SVG, its text already outlined so it needs no fonts,
//! as a [`Picture`] the host draws on the GPU
//! ([`aiden_ui::Document::picture_for`]), and those pixels encoded.

use aiden_image::PremulBitmap;
use aiden_media::Svg;
use aiden_ui::picture::Picture;

use super::{ExportError, MAX_PNG_SIDE, SCALE, svg::Written};

/// `written` as a picture at `scale` px per page unit, shrunk so neither
/// side exceeds [`MAX_PNG_SIDE`].
pub(super) fn picture(written: &Written, scale: f32) -> Result<Picture, ExportError> {
	let (width, height) = size(written.view.w, written.view.h, scale);
	Ok(Picture::new(Svg::parse(written.svg.as_bytes(), None)?, [width, height]))
}

/// The drawn `pixels` of a picture of `size` px as PNG bytes.
pub(super) fn encode(size: [u32; 2], pixels: Option<PremulBitmap>) -> Result<Vec<u8>, ExportError> {
	let [width, height] = size;
	let bitmap = pixels
		.ok_or(ExportError::Raster { width, height })?
		.unpremultiply();
	let mut out = Vec::new();
	aiden_image::encode_png(bitmap.width, bitmap.height, &bitmap.pixels, &mut out)?;
	tracing::debug!(
		width = bitmap.width,
		height = bitmap.height,
		bytes = out.len(),
		"canvas png exported"
	);
	Ok(out)
}

/// The pixel size of a `w`×`h` page-unit view at `scale` px per unit,
/// the scale shrunk so neither side exceeds [`MAX_PNG_SIDE`], at least one
/// pixel each way. A scale that is not positive and finite is [`SCALE`].
fn size(w: f64, h: f64, scale: f32) -> (u32, u32) {
	let scale = if scale.is_finite() && scale > 0.0 {
		scale
	} else {
		SCALE
	};
	let max = f64::from(MAX_PNG_SIDE);
	let long = w.max(h).max(f64::EPSILON);
	let scale = f64::from(scale).min(max / long);
	let side = |v: f64| (v * scale).ceil().clamp(1.0, max) as u32;
	(side(w), side(h))
}
