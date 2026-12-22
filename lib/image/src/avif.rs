//! AVIF: AV1 images in a HEIF container (ISO/IEC 14496-12 and 23008-12,
//! the AV1 Image File Format).
//!
//! The container ([`container`]) names the primary item: one AV1 image
//! (`av01`) or a grid of them (`grid`), with its alpha plane (an `auxl`
//! auxiliary image), premultiplication (`prem`), color signaling (`colr`),
//! clean aperture (`clap`), rotation (`irot`) and mirroring (`imir`). A file
//! with no usable primary item but a video track (`avis` image sequences)
//! shows its track's first sample ([`sequence`]). Every AV1 payload is
//! decoded by rav1d ([`av1`]) and converted to straight-alpha RGBA8
//! ([`yuv`]): 8 to 12 bits, 4:0:0 to 4:4:4, every common matrix, limited or
//! full range, with PQ and HLG images tone-mapped.
//!
//! The decoded image is the clean aperture of the stored one; its rotation
//! and mirroring come back as an [`Orientation`] for the caller to apply,
//! as the EXIF orientation of other formats does.

mod av1;
mod container;
mod sequence;
#[cfg(test)]
mod tests;
mod yuv;

use container::{Coded, Grid};
use yuv::Planes;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, Orientation, PixelRect, decode::admit, exif,
	icc, info::still, malformed,
};

/// Decodes the primary image (or a sequence's first frame): the clean
/// aperture of the stored image, and the orientation its rotation and
/// mirroring amount to.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<(Bitmap, Orientation), Error> {
	let image = container::parse(bytes)?;
	admit(image.width as usize, image.height as usize, limits)?;
	let decoder = av1::Decoder::new(limits, image.operating_point);
	let color = picture(decoder, &image.color, limits)?;
	let alpha = match &image.alpha {
		Some(alpha) => Some(picture(decoder, alpha, limits)?),
		None => None,
	};
	if let Some(alpha) = &alpha
		&& (alpha.width, alpha.height) != (color.width, color.height)
	{
		return Err(malformed(aiden_i18n::tr!("error.the_avif_alpha_image_differs_in_size_from")));
	}
	let cicp = image.nclx.map_or(color.cicp, |nclx| nclx.or(color.cicp));
	let full = PixelRect::new(0, 0, color.width, color.height);
	let rect = image
		.clap
		.and_then(|clap| clap.rect(color.width, color.height))
		.unwrap_or(full);
	let pixels = yuv::convert(&color, alpha.as_ref(), cicp, image.premultiplied, rect);
	Ok((Bitmap { width: rect.width, height: rect.height, pixels }, image.orientation))
}

/// Decodes one coded image: an AV1 payload, or every tile of a grid
/// composed onto its canvas.
fn picture(decoder: av1::Decoder, coded: &Coded<'_>, limits: Limits) -> Result<Planes, Error> {
	match coded {
		Coded::Single(location) => decoder.frame(&location.bytes()?, limits),
		Coded::Grid(grid) => composite(decoder, grid, limits),
	}
}

/// Decodes a grid's tiles in raster order onto its output canvas: every
/// tile the size of the first, the tiles together covering the canvas.
fn composite(decoder: av1::Decoder, grid: &Grid<'_>, limits: Limits) -> Result<Planes, Error> {
	admit(grid.width as usize, grid.height as usize, limits)?;
	let mut tiles = grid.tiles.iter();
	let first = tiles
		.next()
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_avif_grid_has_no_tiles")))?;
	let first = decoder.frame(&first.bytes()?, limits)?;
	let (width, height) = (first.width, first.height);
	if u64::from(width) * u64::from(grid.columns) < u64::from(grid.width)
		|| u64::from(height) * u64::from(grid.rows) < u64::from(grid.height)
	{
		return Err(malformed(aiden_i18n::tr!("error.the_avif_grid_tiles_do_not_cover_its")));
	}
	let mut canvas = Planes::blank(grid.width, grid.height, &first)?;
	canvas.paste(&first, 0, 0)?;
	drop(first);
	let columns = grid.columns as usize;
	for (tile, i) in tiles.zip(1usize..) {
		let tile = decoder.frame(&tile.bytes()?, limits)?;
		if (tile.width, tile.height) != (width, height) {
			return Err(malformed(aiden_i18n::tr!("error.the_avif_grid_tiles_differ_in_size")));
		}
		let (row, column) = ((i / columns) as u32, (i % columns) as u32);
		canvas.paste(&tile, column.saturating_mul(width), row.saturating_mul(height))?;
	}
	Ok(canvas)
}

/// The primary image's (or the sequence's) metadata, from the container
/// alone.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let image = container::parse(bytes)?;
	let (mut width, mut height) = (image.width, image.height);
	if let Some(rect) = image.clap.and_then(|clap| clap.rect(width, height)) {
		(width, height) = (rect.width, rect.height);
	}
	let identity = image.nclx.is_some_and(|nclx| nclx.matrix == 0);
	let color = match (image.monochrome, image.alpha.is_some(), identity) {
		(true, false, _) => ColorType::Gray,
		(true, true, _) => ColorType::GrayAlpha,
		(false, true, _) => ColorType::Rgba,
		(false, false, true) => ColorType::Rgb,
		(false, false, false) => ColorType::YCbCr,
	};
	let mut info = still(Format::Avif, width, height, image.depth.unwrap_or(8), color);
	info.orientation = image.orientation;
	info.icc = image
		.icc
		.map(|profile| icc::name(profile).unwrap_or_default());
	if let Some(block) = image.exif.as_ref().and_then(|exif| exif.bytes().ok()) {
		apply_exif(&mut info, &block);
	}
	Ok(info)
}

/// A HEIF still image's metadata, from the container alone.
#[cfg(target_vendor = "apple")]
pub fn heif_info(bytes: &[u8]) -> Result<Info, Error> {
	let image = container::parse_heif(bytes)?;
	let (mut width, mut height) = (image.width, image.height);
	if let Some(rect) = image.clap.and_then(|clap| clap.rect(width, height)) {
		(width, height) = (rect.width, rect.height);
	}
	let identity = image.nclx.is_some_and(|nclx| nclx.matrix == 0);
	let color = match (image.has_alpha, identity) {
		(true, _) => ColorType::Rgba,
		(false, true) => ColorType::Rgb,
		(false, false) => ColorType::YCbCr,
	};
	let mut info = still(Format::Heif, width, height, image.depth.unwrap_or(8), color);
	info.orientation = image.orientation;
	info.icc = image
		.icc
		.map(|profile| icc::name(profile).unwrap_or_default());
	if let Some(block) = image.exif.as_ref().and_then(|exif| exif.bytes().ok()) {
		apply_exif(&mut info, &block);
	}
	Ok(info)
}

/// Folds an AVIF `Exif` item into `info`: its fields and density. Its
/// orientation tag is not applied: AVIF readers follow `irot` and `imir`
/// only.
fn apply_exif(info: &mut Info, item: &[u8]) {
	// The payload opens with the offset from its end to the TIFF header.
	let Some((offset, rest)) = item.split_first_chunk::<4>() else {
		return;
	};
	let block = usize::try_from(u32::from_be_bytes(*offset))
		.ok()
		.and_then(|offset| rest.get(offset..))
		.unwrap_or(rest);
	let exif = exif::parse(block);
	info.density = exif.density;
	info.exif = exif.fields;
}
