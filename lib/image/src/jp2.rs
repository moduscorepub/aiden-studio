//! JPEG 2000: JP2/JPX box containers and raw J2K/J2C codestreams (ISO/IEC
//! 15444-1), decoded synchronously through `hayro-jpeg2000`.
//!
//! Every decode parses the header and checks its dimensions against [`Limits`]
//! before allocating any pixel buffer. Decoded grayscale, grayscale + alpha,
//! RGB, RGBA and CMYK samples are converted to straight-alpha sRGB [`Rgba8`].

use hayro_jpeg2000::{
	ColorSpace as Jp2ColorSpace, DecodeError, DecodeSettings, DecoderContext, Image, ValidationError,
};
use aiden_color::{Rgba8, mul8};

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, icc, info::still, malformed,
};

/// JP2 / JPX box container signature (ISO/IEC 15444-1 Annex I.5.1).
const JP2_SIGNATURE: [u8; 12] =
	[0x00, 0x00, 0x00, 0x0c, 0x6a, 0x50, 0x20, 0x20, 0x0d, 0x0a, 0x87, 0x0a];

/// Raw JPEG 2000 codestream header (`SOC` + `SIZ`, ISO/IEC 15444-1 Annex A).
const CODESTREAM_MAGIC: [u8; 4] = [0xff, 0x4f, 0xff, 0x51];

/// Whether `bytes` start with a JP2/JPX container signature or a raw JPEG 2000
/// codestream (`SOC` + `SIZ`).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(&JP2_SIGNATURE) || bytes.starts_with(&CODESTREAM_MAGIC)
}

fn map_error(err: DecodeError) -> Error {
	match err {
		DecodeError::Validation(ValidationError::ImageTooLarge) => Error::TooLarge,
		other => malformed(other),
	}
}

fn parse_header(bytes: &[u8]) -> Result<Image<'_>, Error> {
	if !sniff(bytes) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")));
	}
	Image::new(bytes, &DecodeSettings::default()).map_err(map_error)
}

const fn color_type(cs: &Jp2ColorSpace, has_alpha: bool) -> ColorType {
	match (cs, has_alpha) {
		(Jp2ColorSpace::Gray, false) => ColorType::Gray,
		(Jp2ColorSpace::Gray, true) => ColorType::GrayAlpha,
		(Jp2ColorSpace::RGB, false) => ColorType::Rgb,
		(Jp2ColorSpace::RGB, true) => ColorType::Rgba,
		(Jp2ColorSpace::CMYK, _) => ColorType::Cmyk,
		(
			Jp2ColorSpace::Icc { num_channels, .. } | Jp2ColorSpace::Unknown { num_channels },
			has_alpha,
		) => match (*num_channels, has_alpha) {
			(1, false) => ColorType::Gray,
			(1, true) => ColorType::GrayAlpha,
			(3, false) => ColorType::Rgb,
			(3, true) => ColorType::Rgba,
			(4, _) => ColorType::Cmyk,
			_ => ColorType::Rgb,
		},
	}
}

const fn is_cmyk(cs: &Jp2ColorSpace) -> bool {
	matches!(
		cs,
		Jp2ColorSpace::CMYK
			| Jp2ColorSpace::Icc { num_channels: 4, .. }
			| Jp2ColorSpace::Unknown { num_channels: 4 }
	)
}

/// Reads JPEG 2000 metadata from the container and codestream headers without
/// decoding any pixels.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let image = parse_header(bytes)?;
	let color = color_type(image.color_space(), image.has_alpha());
	let mut info =
		still(Format::Jp2, image.width(), image.height(), image.original_bit_depth(), color);
	if let Jp2ColorSpace::Icc { profile, .. } = image.color_space() {
		info.icc = Some(icc::name(profile).unwrap_or_else(|| {
			tracing::debug!(bytes = profile.len(), "ICC profile without a readable name");
			String::new()
		}));
	}
	Ok(info)
}

/// Decodes a JP2/JPX container or raw JPEG 2000 codestream into a straight
/// sRGB [`Bitmap`], checking header dimensions against `limits` before
/// allocating pixels.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let image = parse_header(bytes)?;
	let (width, height) = admit(image.width() as usize, image.height() as usize, limits)?;
	let has_alpha = image.has_alpha();
	let cmyk = is_cmyk(image.color_space());
	let mut ctx = DecoderContext::default();
	let decoded = image.decode(&mut ctx).map_err(map_error)?;
	let n_comp = decoded.components().len();
	if n_comp == 0 {
		return Err(malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")));
	}
	let pixel_count = (width as usize)
		.checked_mul(height as usize)
		.ok_or(Error::TooLarge)?;
	let expected_bytes = pixel_count.checked_mul(n_comp).ok_or(Error::TooLarge)?;
	if decoded.components()[0].samples().len() != pixel_count {
		return Err(malformed(aiden_i18n::tr!("error.decoded_pixels_do_not_match_the_image_size")));
	}
	let samples = decoded.data_u8().map_err(malformed)?;
	if samples.len() != expected_bytes {
		return Err(malformed(aiden_i18n::tr!("error.decoded_pixels_do_not_match_the_image_size")));
	}
	let pixels = if cmyk && n_comp >= 4 {
		samples
			.chunks_exact(n_comp)
			.map(|px| {
				let k = 255 - px[3];
				let a = if has_alpha && n_comp >= 5 { px[4] } else { 255 };
				Rgba8::new(mul8(255 - px[0], k), mul8(255 - px[1], k), mul8(255 - px[2], k), a)
			})
			.collect()
	} else {
		match n_comp {
			1 => samples.iter().map(|&g| Rgba8::new(g, g, g, 255)).collect(),
			2 => samples
				.as_chunks::<2>()
				.0
				.iter()
				.map(|&[g, a]| Rgba8::new(g, g, g, a))
				.collect(),
			3 => samples
				.as_chunks::<3>()
				.0
				.iter()
				.map(|&[r, g, b]| Rgba8::new(r, g, b, 255))
				.collect(),
			4 => Rgba8::vec_from_bytes(samples),
			_ => samples
				.chunks_exact(n_comp)
				.map(|px| {
					let a = if has_alpha { px[n_comp - 1] } else { 255 };
					Rgba8::new(px[0], px[1], px[2], a)
				})
				.collect(),
		}
	};
	Ok(Bitmap { width, height, pixels })
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 4×4 lossless 8-bit RGB JPEG 2000 codestream filled with `rgb(200, 40,
	/// 60)`.
	const RGB_J2K: &[u8] = &[
		0xff, 0x4f, 0xff, 0x51, 0x00, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
		0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
		0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x07, 0x01, 0x01,
		0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0xff, 0x52, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x01, 0x01,
		0x05, 0x04, 0x04, 0x00, 0x01, 0xff, 0x5c, 0x00, 0x13, 0x20, 0x50, 0x58, 0x58, 0x60, 0x58,
		0x58, 0x60, 0x58, 0x58, 0x60, 0x58, 0x58, 0x58, 0x50, 0x50, 0x58, 0xff, 0x64, 0x00, 0x11,
		0x00, 0x01, 0x4b, 0x61, 0x6b, 0x61, 0x64, 0x75, 0x2d, 0x76, 0x35, 0x2e, 0x32, 0x2e, 0x31,
		0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x01, 0xff, 0x93, 0xc3,
		0xea, 0x02, 0x05, 0xa0, 0xc1, 0xf3, 0x82, 0x02, 0xb0, 0xcf, 0xc0, 0x08, 0x02, 0xd4, 0x80,
		0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0xff,
		0xd9,
	];

	/// 4×4 lossless 8-bit grayscale JPEG 2000 codestream filled with luma `100`.
	const GRAY_J2K: &[u8] = &[
		0xff, 0x4f, 0xff, 0x51, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
		0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
		0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x01,
		0xff, 0x52, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x05, 0x04, 0x04, 0x00, 0x01, 0xff,
		0x5c, 0x00, 0x13, 0x20, 0x48, 0x50, 0x50, 0x58, 0x50, 0x50, 0x58, 0x50, 0x50, 0x58, 0x50,
		0x50, 0x50, 0x48, 0x48, 0x50, 0xff, 0x64, 0x00, 0x11, 0x00, 0x01, 0x4b, 0x61, 0x6b, 0x61,
		0x64, 0x75, 0x2d, 0x76, 0x35, 0x2e, 0x32, 0x2e, 0x31, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x18, 0x00, 0x01, 0xff, 0x93, 0xc3, 0xe7, 0x04, 0x09, 0x68, 0x80, 0x80,
		0x80, 0x80, 0x80, 0xff, 0xd9,
	];

	/// 4×4 lossless 8-bit 4-component JPEG 2000 codestream filled with
	/// `(200, 40, 60, 128)`.
	const RGBA_J2K: &[u8] = &[
		0xff, 0x4f, 0xff, 0x51, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
		0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
		0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x07, 0x01, 0x01,
		0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0xff, 0x52, 0x00, 0x0c, 0x00, 0x00,
		0x00, 0x01, 0x01, 0x05, 0x04, 0x04, 0x00, 0x01, 0xff, 0x5c, 0x00, 0x13, 0x20, 0x50, 0x58,
		0x58, 0x60, 0x58, 0x58, 0x60, 0x58, 0x58, 0x60, 0x58, 0x58, 0x58, 0x50, 0x50, 0x58, 0xff,
		0x64, 0x00, 0x11, 0x00, 0x01, 0x4b, 0x61, 0x6b, 0x61, 0x64, 0x75, 0x2d, 0x76, 0x35, 0x2e,
		0x32, 0x2e, 0x31, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x32, 0x00, 0x01,
		0xff, 0x93, 0xc3, 0xea, 0x02, 0x05, 0xa0, 0xc1, 0xf3, 0x82, 0x02, 0xb0, 0xcf, 0xc0, 0x08,
		0x02, 0xd4, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80,
		0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0xff, 0xd9,
	];

	fn jp2_box(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(8 + payload.len());
		out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
		out.extend_from_slice(&tag);
		out.extend_from_slice(payload);
		out
	}

	fn wrap_jp2(
		width: u32,
		height: u32,
		components: u16,
		enum_cs: u32,
		cdef: Option<&[(u16, u16, u16)]>,
		codestream: &[u8],
	) -> Vec<u8> {
		let mut ihdr = Vec::with_capacity(14);
		ihdr.extend_from_slice(&height.to_be_bytes());
		ihdr.extend_from_slice(&width.to_be_bytes());
		ihdr.extend_from_slice(&components.to_be_bytes());
		ihdr.extend_from_slice(&[7, 7, 0, 0]);

		let mut colr = vec![1, 0, 0];
		colr.extend_from_slice(&enum_cs.to_be_bytes());

		let mut jp2h_body = Vec::new();
		jp2h_body.extend_from_slice(&jp2_box(*b"ihdr", &ihdr));
		jp2h_body.extend_from_slice(&jp2_box(*b"colr", &colr));
		if let Some(entries) = cdef {
			let mut body = Vec::with_capacity(2 + entries.len() * 6);
			body.extend_from_slice(&(entries.len() as u16).to_be_bytes());
			for &(cn, typ, asoc) in entries {
				body.extend_from_slice(&cn.to_be_bytes());
				body.extend_from_slice(&typ.to_be_bytes());
				body.extend_from_slice(&asoc.to_be_bytes());
			}
			jp2h_body.extend_from_slice(&jp2_box(*b"cdef", &body));
		}

		let mut out = Vec::new();
		out.extend_from_slice(&JP2_SIGNATURE);
		out.extend_from_slice(&jp2_box(*b"ftyp", b"jp2 \x00\x00\x00\x00jp2 "));
		out.extend_from_slice(&jp2_box(*b"jp2h", &jp2h_body));
		out.extend_from_slice(&jp2_box(*b"jp2c", codestream));
		out
	}

	#[test]
	fn raw_j2k_codestream_decodes_exact_pixels() {
		assert_eq!(Format::sniff(RGB_J2K), Some(Format::Jp2));
		let meta = crate::info(RGB_J2K).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Jp2, 4, 4));
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgb));

		let bitmap = crate::decode(Format::Jp2, RGB_J2K, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (4, 4));
		assert_eq!(bitmap.pixels, vec![Rgba8::new(200, 40, 60, 255); 16]);
	}

	#[test]
	fn jp2_container_decodes_rgb_gray_rgba_and_cmyk() {
		// RGB JP2 container
		let rgb_jp2 = wrap_jp2(4, 4, 3, 16, None, RGB_J2K);
		assert_eq!(Format::sniff(&rgb_jp2), Some(Format::Jp2));
		let meta = crate::info(&rgb_jp2).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.color),
			(Format::Jp2, 4, 4, ColorType::Rgb)
		);
		let bitmap = crate::decode(Format::Jp2, &rgb_jp2, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, vec![Rgba8::new(200, 40, 60, 255); 16]);

		// Grayscale JP2 container
		let gray_jp2 = wrap_jp2(4, 4, 1, 17, None, GRAY_J2K);
		let meta = crate::info(&gray_jp2).unwrap();
		assert_eq!((meta.width, meta.height, meta.color), (4, 4, ColorType::Gray));
		let bitmap = crate::decode(Format::Jp2, &gray_jp2, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, vec![Rgba8::new(100, 100, 100, 255); 16]);

		// RGBA JP2 container with cdef opacity channel (straight alpha)
		let rgba_jp2 =
			wrap_jp2(4, 4, 4, 16, Some(&[(0, 0, 1), (1, 0, 2), (2, 0, 3), (3, 1, 0)]), RGBA_J2K);
		let meta = crate::info(&rgba_jp2).unwrap();
		assert_eq!((meta.width, meta.height, meta.color), (4, 4, ColorType::Rgba));
		let bitmap = crate::decode(Format::Jp2, &rgba_jp2, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, vec![Rgba8::new(200, 40, 60, 128); 16]);

		// CMYK JP2 container (enumerated CMYK = 12)
		let cmyk_jp2 = wrap_jp2(4, 4, 4, 12, None, RGBA_J2K);
		let meta = crate::info(&cmyk_jp2).unwrap();
		assert_eq!((meta.width, meta.height, meta.color), (4, 4, ColorType::Cmyk));
		let bitmap = crate::decode(Format::Jp2, &cmyk_jp2, Limits::NONE).unwrap();
		let k = 255 - 128;
		let expected = Rgba8::new(mul8(255 - 200, k), mul8(255 - 40, k), mul8(255 - 60, k), 255);
		assert_eq!(bitmap.pixels, vec![expected; 16]);
	}

	#[test]
	fn limits_reject_header_before_decoding() {
		assert_eq!(
			crate::decode(Format::Jp2, RGB_J2K, Limits { side: 3, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			crate::decode(Format::Jp2, RGB_J2K, Limits { pixels: 15, ..Limits::NONE }),
			Err(Error::TooLarge)
		);

		// Patch SIZ header to 100_000 × 100_000 (1 tile) and verify Limits
		// reject before allocating pixels.
		let mut huge = RGB_J2K.to_vec();
		let big = 100_000u32.to_be_bytes();
		huge[8..12].copy_from_slice(&big);
		huge[12..16].copy_from_slice(&big);
		huge[24..28].copy_from_slice(&big);
		huge[28..32].copy_from_slice(&big);
		assert_eq!(crate::decode(Format::Jp2, &huge, Limits::EMBEDDED), Err(Error::TooLarge));
	}

	#[test]
	fn rejects_zero_dimensions_wrong_magic_and_truncation() {
		// Wrong magic
		assert!(!sniff(b"not a jp2"));
		assert!(!sniff(b"\xff\xd8\xff\xe0"));
		assert!(matches!(decode(b"not a jp2", Limits::NONE), Err(Error::Malformed(_))));
		assert!(matches!(info(b"\xff\xd8\xff\xe0"), Err(Error::Malformed(_))));

		// Zero width and zero height in SIZ marker
		let mut zero_w = RGB_J2K.to_vec();
		zero_w[8..12].copy_from_slice(&0u32.to_be_bytes());
		assert!(matches!(info(&zero_w), Err(Error::Malformed(_))));
		assert!(matches!(decode(&zero_w, Limits::NONE), Err(Error::Malformed(_))));

		let mut zero_h = RGB_J2K.to_vec();
		zero_h[12..16].copy_from_slice(&0u32.to_be_bytes());
		assert!(matches!(info(&zero_h), Err(Error::Malformed(_))));
		assert!(matches!(decode(&zero_h, Limits::NONE), Err(Error::Malformed(_))));

		// Truncated headers return Malformed
		let rgb_jp2 = wrap_jp2(4, 4, 3, 16, None, RGB_J2K);
		for truncated in [
			&[][..],
			&CODESTREAM_MAGIC[..],
			&RGB_J2K[..20],
			&RGB_J2K[..60],
			&JP2_SIGNATURE[..],
			&rgb_jp2[..40],
		] {
			assert!(matches!(info(truncated), Err(Error::Malformed(_))));
			assert!(matches!(decode(truncated, Limits::NONE), Err(Error::Malformed(_))));
		}

		// Every prefix of both J2K and JP2 never panics.
		for seed in [RGB_J2K, rgb_jp2.as_slice()] {
			for cut in 0..seed.len() {
				let _ = info(&seed[..cut]);
				let _ = decode(&seed[..cut], Limits::NONE);
			}
		}
	}
}
