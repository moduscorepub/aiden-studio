//! QOI (Quite OK Image): 14-byte header, 64-entry running pixel index,
//! `QOI_OP_RGB`, `QOI_OP_RGBA`, `QOI_OP_INDEX`, `QOI_OP_DIFF`, `QOI_OP_LUMA`
//! and `QOI_OP_RUN` chunks, and the 8-byte end marker.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The 4-byte file magic.
const MAGIC: &[u8; 4] = b"qoif";
/// The fixed header size.
const HEADER: usize = 14;
/// The 8-byte stream end marker.
const END_MARKER: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];

/// Whether `bytes` start with a plausible QOI header.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= HEADER
		&& bytes.starts_with(MAGIC)
		&& matches!(bytes[12], 3 | 4)
		&& matches!(bytes[13], 0 | 1)
}

/// The parsed QOI header.
#[derive(Clone, Copy, Debug)]
struct Header {
	width:    u32,
	height:   u32,
	channels: u8,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		if !sniff(bytes) {
			return Err(malformed(aiden_i18n::tr!("error.invalid_qoi_header")));
		}
		let width = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
		let height = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
		Ok(Self { width, height, channels: bytes[12] })
	}
}

/// Index slot for `px` in the 64-entry running array.
const fn hash(px: [u8; 4]) -> usize {
	((px[0] as usize) * 3 + (px[1] as usize) * 5 + (px[2] as usize) * 7 + (px[3] as usize) * 11) & 63
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let color = if header.channels == 4 {
		ColorType::Rgba
	} else {
		ColorType::Rgb
	};
	Ok(still(Format::Qoi, header.width, header.height, 8, color))
}

/// Decodes the image to straight RGBA8.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let count = (width as usize)
		.checked_mul(height as usize)
		.ok_or(Error::TooLarge)?;
	let truncated = || malformed(aiden_i18n::tr!("error.truncated_qoi_data"));
	let data = &bytes[HEADER..];
	// Each chunk byte produces at most 62 pixels (`QOI_OP_RUN` max run).
	let min_bytes = count
		.div_ceil(62)
		.checked_add(END_MARKER.len())
		.ok_or(Error::TooLarge)?;
	if data.len() < min_bytes {
		return Err(truncated());
	}
	let mut index = [[0u8; 4]; 64];
	let mut px = [0u8, 0, 0, 255];
	let mut pixels = Vec::with_capacity(count);
	let mut at = 0;
	while pixels.len() < count {
		let &tag = data.get(at).ok_or_else(truncated)?;
		at += 1;
		match tag {
			0xfe => {
				let &[r, g, b] = data
					.get(at..)
					.and_then(<[u8]>::first_chunk::<3>)
					.ok_or_else(truncated)?;
				at += 3;
				px = [r, g, b, px[3]];
				index[hash(px)] = px;
				pixels.push(Rgba8(px));
			},
			0xff => {
				let &rgba = data
					.get(at..)
					.and_then(<[u8]>::first_chunk::<4>)
					.ok_or_else(truncated)?;
				at += 4;
				px = rgba;
				index[hash(px)] = px;
				pixels.push(Rgba8(px));
			},
			_ => match tag & 0xc0 {
				0x00 => {
					px = index[usize::from(tag)];
					index[hash(px)] = px;
					pixels.push(Rgba8(px));
				},
				0x40 => {
					let dr = ((tag >> 4) & 0x03).wrapping_sub(2);
					let dg = ((tag >> 2) & 0x03).wrapping_sub(2);
					let db = (tag & 0x03).wrapping_sub(2);
					px[0] = px[0].wrapping_add(dr);
					px[1] = px[1].wrapping_add(dg);
					px[2] = px[2].wrapping_add(db);
					index[hash(px)] = px;
					pixels.push(Rgba8(px));
				},
				0x80 => {
					let &b2 = data.get(at).ok_or_else(truncated)?;
					at += 1;
					let vg = (tag & 0x3f).wrapping_sub(32);
					let dr_dg = ((b2 >> 4) & 0x0f).wrapping_sub(8);
					let db_dg = (b2 & 0x0f).wrapping_sub(8);
					px[0] = px[0].wrapping_add(vg).wrapping_add(dr_dg);
					px[1] = px[1].wrapping_add(vg);
					px[2] = px[2].wrapping_add(vg).wrapping_add(db_dg);
					index[hash(px)] = px;
					pixels.push(Rgba8(px));
				},
				_ => {
					let run = usize::from(tag & 0x3f) + 1;
					if run > count - pixels.len() {
						return Err(malformed(aiden_i18n::tr!("error.invalid_qoi_data")));
					}
					index[hash(px)] = px;
					pixels.extend(std::iter::repeat_n(Rgba8(px), run));
				},
			},
		}
	}
	if data.get(at..).and_then(<[u8]>::first_chunk::<8>) != Some(&END_MARKER) {
		return Err(truncated());
	}
	Ok(Bitmap { width, height, pixels })
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{decode, decode_frames};

	fn make_qoi(width: u32, height: u32, channels: u8, colorspace: u8, body: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(HEADER + body.len() + END_MARKER.len());
		out.extend_from_slice(MAGIC);
		out.extend_from_slice(&width.to_be_bytes());
		out.extend_from_slice(&height.to_be_bytes());
		out.push(channels);
		out.push(colorspace);
		out.extend_from_slice(body);
		out.extend_from_slice(&END_MARKER);
		out
	}

	#[test]
	fn decodes_all_opcodes_and_info() {
		let body = [
			// 0, 1: QOI_OP_RUN (2) of initial [0, 0, 0, 255] -> stores at
			// index[53]
			0xc1, // 2: QOI_OP_DIFF (dr=-2, dg=+1, db=0) -> [254, 1, 0, 255]
			0x4e, // 3: QOI_OP_RGB -> [100, 150, 200, 255] -> stores at index[7]
			0xfe, 100, 150, 200,
			// 4: QOI_OP_LUMA (dg=-10, dr-dg=+5, db-dg=-4) -> [95, 140, 186, 255]
			0x96, 0xd4, // 5: QOI_OP_RGBA -> [10, 20, 30, 40]
			0xff, 10, 20, 30, 40, // 6: QOI_OP_INDEX(7) -> [100, 150, 200, 255]
			7,  // 7: QOI_OP_INDEX(53) -> [0, 0, 0, 255]
			53, // 8: QOI_OP_INDEX(0) -> [0, 0, 0, 0]
			0,
		];
		let bytes = make_qoi(9, 1, 4, 0, &body);
		assert_eq!(Format::sniff(&bytes), Some(Format::Qoi));
		let meta = crate::info(&bytes).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Qoi, 9, 1));
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgba));

		let bitmap = decode(Format::Qoi, &bytes, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (9, 1));
		assert_eq!(bitmap.pixels, [
			Rgba8([0, 0, 0, 255]),
			Rgba8([0, 0, 0, 255]),
			Rgba8([254, 1, 0, 255]),
			Rgba8([100, 150, 200, 255]),
			Rgba8([95, 140, 186, 255]),
			Rgba8([10, 20, 30, 40]),
			Rgba8([100, 150, 200, 255]),
			Rgba8([0, 0, 0, 255]),
			Rgba8([0, 0, 0, 0]),
		]);

		let rgb = make_qoi(1, 1, 3, 1, &[0xfe, 12, 34, 56]);
		let rgb_meta = crate::info(&rgb).unwrap();
		assert_eq!((rgb_meta.depth, rgb_meta.color), (8, ColorType::Rgb));
		assert_eq!(decode(Format::Qoi, &rgb, Limits::NONE).unwrap().pixels, [Rgba8([
			12, 34, 56, 255
		])]);

		let frames: Vec<_> = decode_frames(Format::Qoi, &rgb, Limits::NONE)
			.unwrap()
			.collect::<Result<_, _>>()
			.unwrap();
		assert_eq!(frames.len(), 1);
		assert_eq!(frames[0].bitmap.pixels, [Rgba8([12, 34, 56, 255])]);
	}

	#[test]
	fn rejects_truncated_corrupt_zero_wrong_magic_and_over_limits() {
		let bytes = make_qoi(2, 1, 3, 0, &[0xfe, 1, 2, 3, 0xc0]);
		for cut in 0..bytes.len() {
			assert!(decode(Format::Qoi, &bytes[..cut], Limits::NONE).is_err(), "cut {cut}");
		}

		// Bad end marker.
		let mut bad_end = bytes.clone();
		*bad_end.last_mut().unwrap() = 0;
		assert!(decode(Format::Qoi, &bad_end, Limits::NONE).is_err());

		// Run overflows pixel count.
		let overflow = make_qoi(1, 1, 3, 0, &[0xc1]);
		assert!(decode(Format::Qoi, &overflow, Limits::NONE).is_err());

		// Invalid channels / colorspace / magic.
		assert!(!sniff(&make_qoi(1, 1, 2, 0, &[0xc0])));
		assert!(!sniff(&make_qoi(1, 1, 5, 0, &[0xc0])));
		assert!(!sniff(&make_qoi(1, 1, 3, 2, &[0xc0])));
		assert!(!sniff(b"notqoi_000000000"));
		assert!(decode(Format::Qoi, b"notqoi_000000000", Limits::NONE).is_err());

		// Zero dimensions.
		for (w, h) in [(0, 1), (1, 0), (0, 0)] {
			let empty = make_qoi(w, h, 4, 0, &[]);
			assert!(decode(Format::Qoi, &empty, Limits::NONE).is_err());
			assert!(crate::read_info(Format::Qoi, &empty).is_err());
		}

		// Header larger than Limits (checked before allocating pixel buffer).
		let huge = make_qoi(100_000, 100_000, 4, 0, &[]);
		assert_eq!(decode(Format::Qoi, &huge, Limits::EMBEDDED), Err(Error::TooLarge));
		assert_eq!(
			decode(Format::Qoi, &bytes, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode(Format::Qoi, &bytes, Limits { pixels: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
	}
}
