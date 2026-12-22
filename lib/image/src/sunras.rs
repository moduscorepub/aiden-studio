//! Sun Raster (`.ras`, `.sun`): 1-, 8-, 24- and 32-bit images in old,
//! standard, byte-encoded RLE (`0x80` escape) and RGB formats, with optional
//! equal-length planar RGB colormaps and 16-bit (even-byte) scanline padding.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The fixed Sun Raster header size in bytes.
const HEADER: usize = 32;
/// The Sun Raster big-endian magic number (`0x59a66a95`).
const MAGIC: u32 = 0x59a6_6a95;

/// Sun Raster image storage types.
const RT_OLD: u32 = 0;
const RT_STANDARD: u32 = 1;
const RT_BYTE_ENCODED: u32 = 2;
const RT_FORMAT_RGB: u32 = 3;

/// Sun Raster colormap types.
const RMT_NONE: u32 = 0;
const RMT_EQUAL_RGB: u32 = 1;

fn be32(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start with the Sun Raster magic number and full header.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= HEADER && be32(bytes, 0) == Some(MAGIC)
}

/// Parsed 32-byte Sun Raster header.
#[derive(Clone, Copy, Debug)]
struct Header {
	width:      usize,
	height:     usize,
	depth:      u8,
	ras_type:   u32,
	map_type:   u32,
	map_length: usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = bytes
			.get(..HEADER)
			.ok_or_else(|| malformed("truncated Sun Raster header"))?;
		if be32(head, 0) != Some(MAGIC) {
			return Err(malformed("not a Sun Raster image"));
		}
		let width = be32(head, 4).unwrap_or(0) as usize;
		let height = be32(head, 8).unwrap_or(0) as usize;
		let depth = match be32(head, 12).unwrap_or(0) {
			1 => 1,
			8 => 8,
			24 => 24,
			32 => 32,
			other => return Err(malformed(format!("unsupported Sun Raster depth {other}"))),
		};
		let ras_type = be32(head, 20).unwrap_or(0);
		if !matches!(ras_type, RT_OLD | RT_STANDARD | RT_BYTE_ENCODED | RT_FORMAT_RGB) {
			return Err(malformed(format!("unsupported Sun Raster type {ras_type}")));
		}
		let map_type = be32(head, 24).unwrap_or(0);
		let map_length = be32(head, 28).unwrap_or(0) as usize;
		match map_type {
			RMT_NONE => {},
			RMT_EQUAL_RGB => {
				if !map_length.is_multiple_of(3) {
					return Err(malformed("Sun Raster RGB colormap length is not a multiple of 3"));
				}
			},
			other => return Err(malformed(format!("unsupported Sun Raster map type {other}"))),
		}
		Ok(Self { width, height, depth, ras_type, map_type, map_length })
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let (depth, color) = match (header.depth, header.map_type) {
		(1, RMT_EQUAL_RGB) => (1, ColorType::Indexed),
		(1, _) => (1, ColorType::Gray),
		(8, RMT_EQUAL_RGB) => (8, ColorType::Indexed),
		(8, _) => (8, ColorType::Gray),
		_ => (8, ColorType::Rgb),
	};
	let width = u32::try_from(header.width).unwrap_or(u32::MAX);
	let height = u32::try_from(header.height).unwrap_or(u32::MAX);
	Ok(still(Format::SunRas, width, height, depth, color))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width, header.height, limits)?;

	let data_at = HEADER
		.checked_add(header.map_length)
		.ok_or_else(|| malformed("Sun Raster colormap overflows file"))?;
	let map_bytes = bytes
		.get(HEADER..data_at)
		.ok_or_else(|| malformed("truncated Sun Raster colormap"))?;
	let palette: Vec<Rgba8> = if header.map_type == RMT_EQUAL_RGB {
		let n = header.map_length / 3;
		let (r_map, rest) = map_bytes.split_at(n);
		let (g_map, b_map) = rest.split_at(n);
		(0..n)
			.map(|i| Rgba8([r_map[i], g_map[i], b_map[i], 255]))
			.collect()
	} else {
		Vec::new()
	};

	let data = bytes
		.get(data_at..)
		.ok_or_else(|| malformed("truncated Sun Raster pixel data"))?;
	let row_bits = header
		.width
		.checked_mul(usize::from(header.depth))
		.ok_or(Error::TooLarge)?;
	let row_bytes = row_bits.div_ceil(8);
	// Sun Raster scanlines are padded to an even number of bytes.
	let stride = row_bytes
		.checked_add(row_bytes & 1)
		.ok_or(Error::TooLarge)?;

	let count = header
		.width
		.checked_mul(header.height)
		.ok_or(Error::TooLarge)?;
	let rgb_order = header.ras_type == RT_FORMAT_RGB;
	let mut row = vec![0u8; stride];
	let mut pixels = Vec::with_capacity(count.min(1 << 20));
	let mut reader = RowReader::new(data, header.ras_type == RT_BYTE_ENCODED);

	for _ in 0..header.height {
		reader.read_row(&mut row)?;
		match header.depth {
			1 => {
				for x in 0..header.width {
					let bit = usize::from((row[x >> 3] >> (7 - (x & 7))) & 1);
					let px = if header.map_type == RMT_EQUAL_RGB {
						palette.get(bit).copied().unwrap_or(Rgba8([0, 0, 0, 255]))
					} else if bit != 0 {
						Rgba8([0, 0, 0, 255])
					} else {
						Rgba8([255, 255, 255, 255])
					};
					pixels.push(px);
				}
			},
			8 => {
				for &idx in &row[..header.width] {
					let px = if header.map_type == RMT_EQUAL_RGB {
						palette
							.get(usize::from(idx))
							.copied()
							.unwrap_or(Rgba8([0, 0, 0, 255]))
					} else {
						Rgba8([idx, idx, idx, 255])
					};
					pixels.push(px);
				}
			},
			24 => {
				for &[c0, c1, c2] in row[..header.width * 3].as_chunks::<3>().0 {
					let px = if rgb_order {
						Rgba8([c0, c1, c2, 255])
					} else {
						Rgba8([c2, c1, c0, 255])
					};
					pixels.push(px);
				}
			},
			32 => {
				for &[_pad, c0, c1, c2] in row[..header.width * 4].as_chunks::<4>().0 {
					let px = if rgb_order {
						Rgba8([c0, c1, c2, 255])
					} else {
						Rgba8([c2, c1, c0, 255])
					};
					pixels.push(px);
				}
			},
			_ => return Err(malformed("unsupported Sun Raster depth")),
		}
	}

	Ok(Bitmap { width, height, pixels })
}

/// Streaming reader for uncompressed or byte-encoded (`0x80`) Sun Raster rows.
struct RowReader<'a> {
	data:      &'a [u8],
	at:        usize,
	rle:       bool,
	carry_val: u8,
	carry_rem: usize,
}

impl<'a> RowReader<'a> {
	const fn new(data: &'a [u8], rle: bool) -> Self {
		Self { data, at: 0, rle, carry_val: 0, carry_rem: 0 }
	}

	fn read_row(&mut self, dst: &mut [u8]) -> Result<(), Error> {
		if !self.rle {
			let end = self
				.at
				.checked_add(dst.len())
				.ok_or_else(|| malformed("truncated Sun Raster pixel data"))?;
			let slice = self
				.data
				.get(self.at..end)
				.ok_or_else(|| malformed("truncated Sun Raster pixel data"))?;
			dst.copy_from_slice(slice);
			self.at = end;
			return Ok(());
		}
		let mut out = 0;
		if self.carry_rem > 0 {
			let take = self.carry_rem.min(dst.len());
			dst[..take].fill(self.carry_val);
			out += take;
			self.carry_rem -= take;
		}
		while out < dst.len() {
			let &b = self
				.data
				.get(self.at)
				.ok_or_else(|| malformed("truncated Sun Raster RLE data"))?;
			self.at += 1;
			if b == 0x80 {
				let &count = self
					.data
					.get(self.at)
					.ok_or_else(|| malformed("truncated Sun Raster RLE escape"))?;
				self.at += 1;
				if count == 0 {
					dst[out] = 0x80;
					out += 1;
				} else {
					let &val = self
						.data
						.get(self.at)
						.ok_or_else(|| malformed("truncated Sun Raster RLE value"))?;
					self.at += 1;
					let run = usize::from(count) + 1;
					let take = run.min(dst.len() - out);
					dst[out..out + take].fill(val);
					out += take;
					self.carry_val = val;
					self.carry_rem = run - take;
				}
			} else {
				dst[out] = b;
				out += 1;
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	fn ras(
		(w, h): (u32, u32),
		depth: u32,
		ras_type: u32,
		map: Option<&[[u8; 3]]>,
		body: &[u8],
	) -> Vec<u8> {
		let (map_type, map_len) =
			map.map_or((RMT_NONE, 0u32), |m| (RMT_EQUAL_RGB, (m.len() * 3) as u32));
		let mut out = Vec::with_capacity(HEADER + map_len as usize + body.len());
		for field in [MAGIC, w, h, depth, body.len() as u32, ras_type, map_type, map_len] {
			out.extend_from_slice(&field.to_be_bytes());
		}
		if let Some(m) = map {
			for c in 0..3 {
				for rgb in m {
					out.push(rgb[c]);
				}
			}
		}
		out.extend_from_slice(body);
		out
	}

	const K: Rgba8 = Rgba8([0, 0, 0, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);
	const R: Rgba8 = Rgba8([255, 0, 0, 255]);
	const G: Rgba8 = Rgba8([0, 255, 0, 255]);
	const B: Rgba8 = Rgba8([0, 0, 255, 255]);

	#[test]
	fn standard_formats_and_even_row_padding() {
		// 1-bit 3×2 without map: 1 = black, 0 = white; 1 byte + 1 pad byte per
		// row.
		let mono = ras((3, 2), 1, RT_STANDARD, None, &[0xa0, 0x00, 0x40, 0x00]);
		assert_eq!(Format::sniff(&mono), Some(Format::SunRas));
		let bmp = decode(Format::SunRas, &mono, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [K, W, K, W, K, W]);

		// 8-bit 3×1 indexed: 3 bytes + 1 pad byte.
		let pal = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
		let indexed = ras((3, 1), 8, RT_STANDARD, Some(&pal), &[0, 1, 2, 0xff]);
		let bmp = decode(Format::SunRas, &indexed, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, G, B]);

		// 24-bit 1×2 standard (BGR) with even padding: 3 bytes + 1 pad per row.
		let bgr = ras((1, 2), 24, RT_STANDARD, None, &[0, 0, 255, 0, 255, 0, 0, 0]);
		let bmp = decode(Format::SunRas, &bgr, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, B]);

		// 24-bit 2×1 RT_FORMAT_RGB (RGB order, 6 bytes -> already even).
		let rgb = ras((2, 1), 24, RT_FORMAT_RGB, None, &[255, 0, 0, 0, 255, 0]);
		let bmp = decode(Format::SunRas, &rgb, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, G]);

		// 32-bit 2×1 standard (XBGR) and RT_FORMAT_RGB (XRGB).
		let xbgr = ras((2, 1), 32, RT_OLD, None, &[0, 0, 0, 255, 0, 255, 0, 0]);
		assert_eq!(decode(Format::SunRas, &xbgr, Limits::NONE).unwrap().pixels, [R, B]);
		let xrgb = ras((2, 1), 32, RT_FORMAT_RGB, None, &[0, 255, 0, 0, 0, 0, 255, 0]);
		assert_eq!(decode(Format::SunRas, &xrgb, Limits::NONE).unwrap().pixels, [R, G]);
	}

	#[test]
	fn byte_encoded_rle_with_literal_escape() {
		// 8-bit 4×1 grayscale: [0x80, 50, 50, 50]
		// RLE: 0x80 0x00 (literal 0x80), 0x80 0x02 50 (3× 50).
		let rle = ras((4, 1), 8, RT_BYTE_ENCODED, None, &[0x80, 0x00, 0x80, 0x02, 50]);
		let bmp = decode(Format::SunRas, &rle, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [
			Rgba8([0x80, 0x80, 0x80, 255]),
			Rgba8([50, 50, 50, 255]),
			Rgba8([50, 50, 50, 255]),
			Rgba8([50, 50, 50, 255]),
		]);
		let meta = crate::info(&rle).unwrap();
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (4, 1, 8, ColorType::Gray));
	}

	#[test]
	fn rejects_malformed_truncated_zero_and_oversized() {
		let valid = ras((2, 2), 24, RT_FORMAT_RGB, None, &[1; 12]);
		assert!(decode(Format::SunRas, &valid, Limits::NONE).is_ok());
		for cut in 0..valid.len() {
			assert!(decode(Format::SunRas, &valid[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert_eq!(
			decode(Format::SunRas, &valid, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		let zero = ras((0, 2), 8, RT_STANDARD, None, &[]);
		assert!(decode(Format::SunRas, &zero, Limits::NONE).is_err());
		let mut bad = valid;
		bad[0] = 0x00;
		assert!(!sniff(&bad));
		assert!(decode(Format::SunRas, &bad, Limits::NONE).is_err());
	}
}
