//! WBMP (Wireless Bitmap, Type 0): `TypeField` 0, `FixHeaderField` 0,
//! multi-byte `uintvar` width and height, and packed 1-bit MSB-first
//! monochrome pixels (`1` = white, `0` = black).
//!
//! Because Type 0 files start with `0x00 0x00`, WBMP is not magic-sniffed
//! (`Format::Wbmp.extension_only() == true`) and is selected via `.wbmp`.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// Parsed WBMP Type 0 header.
#[derive(Clone, Copy, Debug)]
struct Header {
	width:   u32,
	height:  u32,
	data_at: usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = bytes
			.get(..2)
			.ok_or_else(|| malformed("truncated WBMP header"))?;
		if head[0] != 0 || head[1] != 0 {
			return Err(malformed("unsupported WBMP header type or flags"));
		}
		let mut at = 2;
		let width = read_uintvar(bytes, &mut at)?;
		let height = read_uintvar(bytes, &mut at)?;
		Ok(Self { width, height, data_at: at })
	}
}

/// Reads a WAP multi-byte unsigned integer (`uintvar`, MSB continuation bit).
fn read_uintvar(bytes: &[u8], at: &mut usize) -> Result<u32, Error> {
	let mut value: u32 = 0;
	for i in 0..5 {
		let &byte = bytes
			.get(*at)
			.ok_or_else(|| malformed("truncated WBMP dimension"))?;
		*at += 1;
		if value > (u32::MAX >> 7) {
			return Err(malformed("WBMP dimension overflow"));
		}
		value = (value << 7) | u32::from(byte & 0x7f);
		if byte & 0x80 == 0 {
			return Ok(value);
		}
		if i == 4 {
			return Err(malformed("WBMP dimension exceeds 32 bits"));
		}
	}
	Err(malformed("WBMP dimension exceeds 32 bits"))
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	Ok(still(Format::Wbmp, header.width, header.height, 1, ColorType::Gray))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let (w, h) = (width as usize, height as usize);
	let row_bytes = w.div_ceil(8);
	let data_len = row_bytes.checked_mul(h).ok_or(Error::TooLarge)?;
	let end = header
		.data_at
		.checked_add(data_len)
		.ok_or_else(|| malformed("truncated WBMP pixel data"))?;
	let data = bytes
		.get(header.data_at..end)
		.ok_or_else(|| malformed("truncated WBMP pixel data"))?;

	let count = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let mut pixels = Vec::with_capacity(count);
	for row in data.chunks_exact(row_bytes) {
		for x in 0..w {
			let bit = (row[x >> 3] >> (7 - (x & 7))) & 1;
			let v = if bit != 0 { 255 } else { 0 };
			pixels.push(Rgba8([v, v, v, 255]));
		}
	}
	Ok(Bitmap { width, height, pixels })
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	const K: Rgba8 = Rgba8([0, 0, 0, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);

	#[test]
	fn decodes_packed_msb_first_and_multibyte_dimensions() {
		// 4×2: row 0 = 1010_0000 (0xa0), row 1 = 0101_0000 (0x50).
		let wbmp = [0x00, 0x00, 0x04, 0x02, 0xa0, 0x50];
		// WBMP must NOT sniff by magic (extension-only).
		assert!(Format::Wbmp.extension_only());
		assert_eq!(Format::sniff(&wbmp), None);
		assert_eq!(Format::from_extension("wbmp"), Some(Format::Wbmp));

		let bmp = decode(Format::Wbmp, &wbmp, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (4, 2));
		assert_eq!(bmp.pixels, [W, K, W, K, K, W, K, W]);
		let meta = crate::info::read(Format::Wbmp, &wbmp).unwrap();
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (4, 2, 1, ColorType::Gray));

		// Multi-byte uintvar: width = 128 (0x81, 0x00), height = 1 (0x01).
		let mut wide = vec![0x00, 0x00, 0x81, 0x00, 0x01];
		wide.extend([0x80; 16]);
		let bmp = decode(Format::Wbmp, &wide, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (128, 1));
		assert_eq!(bmp.pixels[0], W);
		assert_eq!(bmp.pixels[1], K);
		assert_eq!(bmp.pixels[8], W);
	}

	#[test]
	fn rejects_truncated_zero_oversized_and_bad_header() {
		let valid = [0x00, 0x00, 0x03, 0x02, 0xe0, 0x20];
		assert!(decode(Format::Wbmp, &valid, Limits::NONE).is_ok());
		for cut in 0..valid.len() {
			assert!(decode(Format::Wbmp, &valid[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert_eq!(
			decode(Format::Wbmp, &valid, Limits { side: 2, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		// Zero dimension.
		assert!(decode(Format::Wbmp, &[0x00, 0x00, 0x00, 0x02], Limits::NONE).is_err());
		// Non-zero TypeField / FixHeaderField.
		assert!(decode(Format::Wbmp, &[0x01, 0x00, 0x01, 0x01, 0x80], Limits::NONE).is_err());
		assert!(decode(Format::Wbmp, &[0x00, 0x80, 0x01, 0x01, 0x80], Limits::NONE).is_err());
		// Overflowing uintvar.
		assert!(
			decode(Format::Wbmp, &[0x00, 0x00, 0x90, 0x80, 0x80, 0x80, 0x00, 0x01], Limits::NONE)
				.is_err()
		);
	}
}
