//! Apple platforms: reduced JPEG decodes through `ImageIO`, whose subsampled
//! decode (`kCGImageSourceSubsampleFactor`) runs on the hardware JPEG
//! decoder where there is one: a 24 MP photo at ¼ in about 5 ms of CPU,
//! several times faster than any software decode, and unaffected by a busy
//! CPU. And the formats only the system reads ([`decode_system`]): a
//! camera's HEIC, which no codec here decodes.

use objc2_core_foundation::{
	CFBoolean, CFData, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
	CGBitmapContextCreate, CGColorSpace, CGColorSpaceModel, CGContext, CGImage, CGImageAlphaInfo,
	CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_image_io::{
	CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
	kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCacheImmediately,
	kCGImageSourceSubsampleFactor,
};
use aiden_color::{PremulRgba8, Rgba8};

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The JPEG `bytes` decoded by `ImageIO` at `1 / factor` (2 or 4), as stored
/// (EXIF orientation not applied), samples unconverted (drawn in the
/// image's own RGB color space, as the software decoders leave them).
/// `None` when `ImageIO` fails or the color model is not RGB.
pub fn subsampled(bytes: &[u8], factor: i32) -> Option<Bitmap> {
	let data = CFData::from_bytes(bytes);
	let factor = CFNumber::new_i32(factor);
	// SAFETY: immutable ImageIO key constants.
	let keys: [&CFString; 2] =
		unsafe { [kCGImageSourceSubsampleFactor, kCGImageSourceShouldCacheImmediately] };
	let values: [&CFType; 2] = [factor.as_ref(), CFBoolean::new(true).as_ref()];
	let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
	// SAFETY: no options for the source; the image options map ImageIO's
	// keys to a number and a boolean, the types they document.
	let image = unsafe {
		CGImageSource::with_data(&data, None)?.image_at_index(0, Some(options.as_opaque()))
	}?;
	let space = CGImage::color_space(Some(&image))?;
	if CGColorSpace::model(Some(&space)) != CGColorSpaceModel::RGB {
		return None;
	}
	rasterize(&image, &space, Limits::NONE).ok()
}

/// Decodes `bytes` in a format only `ImageIO` reads.
///
/// Those are HEIC and HEIF, JPEG 2000 and a camera's raw. It returns the
/// first image upright (its orientation applied, as `decode` applies EXIF's),
/// in sRGB with straight alpha. `None` when `ImageIO` can't read it or it
/// exceeds `limits`.
pub fn decode_system(bytes: &[u8], limits: Limits) -> Option<Bitmap> {
	decode_heif(bytes, limits).ok()
}

/// Decodes `bytes` through `ImageIO` (upright, sRGB, straight alpha),
/// preserving [`Error::TooLarge`] vs [`Error::Malformed`].
pub fn decode_heif(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	if let Ok(info) = crate::avif::heif_info(bytes) {
		let (w, h) = info.orientation.display_size(info.width, info.height);
		admit(w as usize, h as usize, limits)?;
	}
	let data = CFData::from_bytes(bytes);
	// SAFETY: immutable ImageIO key constants.
	let keys: [&CFString; 2] = unsafe {
		[kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform]
	};
	let yes = CFBoolean::new(true);
	let values: [&CFType; 2] = [yes.as_ref(), yes.as_ref()];
	let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
	let image = (|| {
		// SAFETY: no options for the source; the image options map ImageIO's
		// keys to booleans, the type they document. A thumbnail made from the
		// image with no size limit is the image itself, which only this call
		// turns as its orientation says.
		unsafe {
			CGImageSource::with_data(&data, None)?.thumbnail_at_index(0, Some(options.as_opaque()))
		}
	})()
	.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")))?;
	// SAFETY: an immutable Core Graphics name constant.
	let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")))?;
	let mut bitmap = rasterize(&image, &space, limits)?;
	// The context's samples are premultiplied.
	for px in &mut bitmap.pixels {
		if px.0[3] != u8::MAX {
			*px = PremulRgba8(px.0).unpremultiply();
		}
	}
	Ok(bitmap)
}

/// Reads a HEIC/HEIF file's metadata: from the HEIF container headers when
/// present, falling back to `ImageIO`'s rendered dimensions.
pub fn info_heif(bytes: &[u8]) -> Result<Info, Error> {
	if let Ok(info) = crate::avif::heif_info(bytes) {
		return Ok(info);
	}
	let bitmap = decode_heif(bytes, Limits::NONE)?;
	Ok(still(Format::Heif, bitmap.width, bitmap.height, 8, ColorType::Rgba))
}

/// `image` drawn into `space` (RGB) as RGBA8 rows, alpha premultiplied.
fn rasterize(image: &CGImage, space: &CGColorSpace, limits: Limits) -> Result<Bitmap, Error> {
	let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
	let (w, h) = admit(width, height, limits)?;
	let len = width.checked_mul(height).ok_or(Error::TooLarge)?;
	let mut pixels = vec![Rgba8::TRANSPARENT; len];
	let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
	// SAFETY: `pixels` holds `height` rows of `width × 4` bytes and outlives
	// the context, which is dropped before `pixels` is read.
	let context = unsafe {
		CGBitmapContextCreate(
			pixels.as_mut_ptr().cast(),
			width,
			height,
			8,
			width * 4,
			Some(space),
			info,
		)
	}
	.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")))?;
	#[expect(clippy::cast_precision_loss, reason = "image sides are far below 2^52")]
	let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
	CGContext::draw_image(Some(&context), bounds, Some(image));
	drop(context);
	Ok(Bitmap { width: w, height: h, pixels })
}

#[cfg(test)]
mod tests {
	use super::decode_system;
	use crate::{Error, Format, Limits, Orientation, decode, info};

	/// 32×16 as stored, its left half red and its right half blue, to be
	/// shown turned 90° clockwise (orientation 6): 16×32, red on top.
	const TURNED: &[u8] = include_bytes!("turned.heic");

	#[test]
	fn heic_sniffs_reads_info_and_decodes_upright_through_the_system() {
		assert_eq!(Format::sniff(TURNED), Some(Format::Heif));
		let meta = info(TURNED).expect("HEIF metadata");
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.orientation),
			(Format::Heif, 16, 32, Orientation::Rotate90)
		);
		let bitmap = decode(Format::Heif, TURNED, Limits::NONE).expect("ImageIO reads HEIC");
		assert_eq!((bitmap.width, bitmap.height), (16, 32));
		let [r, g, b, a] = bitmap.pixel(8, 4).0;
		assert!(r > 200 && g < 60 && b < 60 && a == 255, "red on top: {:?}", bitmap.pixel(8, 4));
		let [r, g, b, a] = bitmap.pixel(8, 27).0;
		assert!(r < 60 && g < 60 && b > 200 && a == 255, "blue below: {:?}", bitmap.pixel(8, 27));
		assert_eq!(decode_system(TURNED, Limits::NONE), Some(bitmap));
	}

	#[test]
	fn the_system_decode_keeps_to_the_limits_and_refuses_what_is_no_image() {
		let small = Limits { side: 8, pixels: u64::MAX };
		assert_eq!(decode_system(TURNED, small), None);
		assert_eq!(decode(Format::Heif, TURNED, small), Err(Error::TooLarge));
		assert_eq!(decode_system(b"not a picture", Limits::NONE), None);
	}
}
