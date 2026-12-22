//! Farbfeld: an uncompressed 16-bit big-endian RGBA raster format with an
//! 8-byte `farbfeld` magic and 32-bit big-endian dimensions.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed, texture,
};

/// The 8-byte file magic.
const MAGIC: &[u8; 8] = b"farbfeld";
/// The fixed header size: magic plus big-endian width and height.
const HEADER: usize = 16;

/// Whether `bytes` start with a Farbfeld header.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= HEADER && bytes.starts_with(MAGIC)
}

/// The parsed header.
#[derive(Clone, Copy, Debug)]
struct Header {
	width:  u32,
	height: u32,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		if !sniff(bytes) {
			return Err(malformed(aiden_i18n::tr!("error.invalid_farbfeld_header")));
		}
		let width = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
		let height = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
		Ok(Self { width, height })
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	Ok(still(Format::Farbfeld, header.width, header.height, 16, ColorType::Rgba))
}

/// Decodes the image to straight RGBA8.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let count = (width as usize)
		.checked_mul(height as usize)
		.ok_or(Error::TooLarge)?;
	let byte_len = count.checked_mul(8).ok_or(Error::TooLarge)?;
	let data = bytes[HEADER..]
		.get(..byte_len)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_farbfeld_data")))?;
	let mut pixels = Vec::with_capacity(count);
	for &[r0, r1, g0, g1, b0, b1, a0, a1] in data.as_chunks::<8>().0 {
		pixels.push(Rgba8([
			texture::unorm16(u16::from_be_bytes([r0, r1])),
			texture::unorm16(u16::from_be_bytes([g0, g1])),
			texture::unorm16(u16::from_be_bytes([b0, b1])),
			texture::unorm16(u16::from_be_bytes([a0, a1])),
		]));
	}
	Ok(Bitmap { width, height, pixels })
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{decode, decode_frames};

	fn make_ff(width: u32, height: u32, samples: &[[u16; 4]]) -> Vec<u8> {
		let mut out = Vec::with_capacity(HEADER + samples.len() * 8);
		out.extend_from_slice(MAGIC);
		out.extend_from_slice(&width.to_be_bytes());
		out.extend_from_slice(&height.to_be_bytes());
		for &[r, g, b, a] in samples {
			for v in [r, g, b, a] {
				out.extend_from_slice(&v.to_be_bytes());
			}
		}
		out
	}

	#[test]
	fn decodes_pixels_and_info() {
		let bytes = make_ff(2, 2, &[
			[0xffff, 0x0000, 0x8080, 0xffff],
			[0x0101, 0x8000, 0xfeff, 0x0000],
			[0x1212, 0x3434, 0x5656, 0x7878],
			[0x0000, 0xffff, 0x0000, 0x8080],
		]);
		assert_eq!(Format::sniff(&bytes), Some(Format::Farbfeld));
		let meta = crate::info(&bytes).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Farbfeld, 2, 2));
		assert_eq!((meta.depth, meta.color), (16, ColorType::Rgba));

		let bitmap = decode(Format::Farbfeld, &bytes, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (2, 2));
		assert_eq!(bitmap.pixels, [
			Rgba8([255, 0, 128, 255]),
			Rgba8([1, 128, 254, 0]),
			Rgba8([0x12, 0x34, 0x56, 0x78]),
			Rgba8([0, 255, 0, 128]),
		]);

		let frames: Vec<_> = decode_frames(Format::Farbfeld, &bytes, Limits::NONE)
			.unwrap()
			.collect::<Result<_, _>>()
			.unwrap();
		assert_eq!(frames.len(), 1);
		assert_eq!(frames[0].bitmap, bitmap);
	}

	#[test]
	fn rejects_truncated_zero_wrong_magic_and_over_limits() {
		let bytes = make_ff(2, 1, &[[0xffff, 0, 0, 0xffff], [0, 0xffff, 0, 0xffff]]);
		for cut in 0..bytes.len() {
			assert!(decode(Format::Farbfeld, &bytes[..cut], Limits::NONE).is_err(), "cut {cut}");
		}

		// Wrong magic / extension mismatch.
		assert!(!sniff(b"notfarbfeld12345"));
		assert!(decode(Format::Farbfeld, b"notfarbfeld12345", Limits::NONE).is_err());

		// Zero dimensions.
		for (w, h) in [(0, 1), (1, 0), (0, 0)] {
			let empty = make_ff(w, h, &[]);
			assert!(decode(Format::Farbfeld, &empty, Limits::NONE).is_err());
			assert!(crate::read_info(Format::Farbfeld, &empty).is_err());
		}

		// Header larger than Limits (checked before allocating pixel buffer).
		let huge = make_ff(100_000, 100_000, &[]);
		assert_eq!(decode(Format::Farbfeld, &huge, Limits::EMBEDDED), Err(Error::TooLarge));
		assert_eq!(
			decode(Format::Farbfeld, &bytes, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode(Format::Farbfeld, &bytes, Limits { pixels: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
	}
}
