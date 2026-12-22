//! SGI RGB (Silicon Graphics image format: `.sgi`, `.rgb`, `.rgba`, `.bw`,
//! `.int`, `.inta`): 1- and 2-byte-per-channel grayscale, gray+alpha, RGB and
//! RGBA images, verbatim or run-length encoded, stored bottom-to-top in
//! channel-planar order.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The fixed SGI header size in bytes.
const HEADER: usize = 512;
/// The SGI magic number (`0x01da`, big-endian).
const MAGIC: u16 = 0x01da;

fn be16(b: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start with a valid 512-byte SGI RGB header.
pub fn sniff(bytes: &[u8]) -> bool {
	Header::read(bytes).is_ok_and(|h| h.width > 0 && h.height > 0)
}

/// Parsed 512-byte SGI header.
#[derive(Clone, Copy, Debug)]
struct Header {
	rle:      bool,
	bpc:      u8,
	width:    usize,
	height:   usize,
	channels: usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = bytes
			.get(..HEADER)
			.ok_or_else(|| malformed("truncated SGI header"))?;
		if be16(head, 0) != Some(MAGIC) {
			return Err(malformed("not an SGI image"));
		}
		let rle = match head[2] {
			0 => false,
			1 => true,
			other => return Err(malformed(format!("unsupported SGI storage type {other}"))),
		};
		let bpc = head[3];
		if !matches!(bpc, 1 | 2) {
			return Err(malformed(format!("unsupported SGI bytes per channel {bpc}")));
		}
		let dimension = be16(head, 4).unwrap_or(0);
		if !matches!(dimension, 1..=3) {
			return Err(malformed(format!("unsupported SGI dimension {dimension}")));
		}
		let colormap = be32(head, 104).unwrap_or(0);
		if colormap != 0 {
			return Err(malformed(format!("unsupported SGI colormap {colormap}")));
		}
		let xsize = usize::from(be16(head, 6).unwrap_or(0));
		let ysize = usize::from(be16(head, 8).unwrap_or(0));
		let zsize = usize::from(be16(head, 10).unwrap_or(0));
		let height = if dimension == 1 { 1 } else { ysize };
		let channels = if dimension < 3 { 1 } else { zsize };
		if !matches!(channels, 1..=4) {
			return Err(malformed(format!("unsupported SGI channel count {channels}")));
		}
		Ok(Self { rle, bpc, width: xsize, height, channels })
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let color = match header.channels {
		1 => ColorType::Gray,
		2 => ColorType::GrayAlpha,
		3 => ColorType::Rgb,
		_ => ColorType::Rgba,
	};
	let width = u32::try_from(header.width).unwrap_or(u32::MAX);
	let height = u32::try_from(header.height).unwrap_or(u32::MAX);
	Ok(still(Format::Sgi, width, height, header.bpc * 8, color))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width, header.height, limits)?;
	let (w, h, ch, bpc) = (header.width, header.height, header.channels, usize::from(header.bpc));
	let count = w.checked_mul(h).ok_or(Error::TooLarge)?;

	if header.rle {
		let entries = h.checked_mul(ch).ok_or(Error::TooLarge)?;
		let table_bytes = entries.checked_mul(4).ok_or(Error::TooLarge)?;
		let start_off = HEADER;
		let len_off = start_off.checked_add(table_bytes).ok_or(Error::TooLarge)?;
		let tables_end = len_off.checked_add(table_bytes).ok_or(Error::TooLarge)?;
		if bytes.len() < tables_end {
			return Err(malformed("truncated SGI RLE offset tables"));
		}
		let mut pixels = vec![Rgba8([0, 0, 0, 255]); count];
		let mut row_buf = vec![0u8; w];
		for c in 0..ch {
			for y_file in 0..h {
				let idx = c * h + y_file;
				let offset = be32(bytes, start_off + idx * 4).unwrap_or(0) as usize;
				let length = be32(bytes, len_off + idx * 4).unwrap_or(0) as usize;
				let end = offset
					.checked_add(length)
					.ok_or_else(|| malformed("SGI RLE row offset overflow"))?;
				if offset < HEADER || end > bytes.len() {
					return Err(malformed("SGI RLE row out of bounds"));
				}
				decode_rle_row(&bytes[offset..end], bpc, &mut row_buf)?;
				write_channel_row(&mut pixels, w, h - 1 - y_file, c, ch, &row_buf);
			}
		}
		return Ok(Bitmap { width, height, pixels });
	}

	let row_bytes = w.checked_mul(bpc).ok_or(Error::TooLarge)?;
	let plane_bytes = row_bytes.checked_mul(h).ok_or(Error::TooLarge)?;
	let total_bytes = plane_bytes.checked_mul(ch).ok_or(Error::TooLarge)?;
	let end = HEADER.checked_add(total_bytes).ok_or(Error::TooLarge)?;
	let data = bytes
		.get(HEADER..end)
		.ok_or_else(|| malformed("truncated SGI pixel data"))?;
	let mut pixels = vec![Rgba8([0, 0, 0, 255]); count];
	let mut row_buf = vec![0u8; w];
	for c in 0..ch {
		for y_file in 0..h {
			let off = (c * h + y_file) * row_bytes;
			let raw = &data[off..off + row_bytes];
			if bpc == 1 {
				row_buf.copy_from_slice(raw);
			} else {
				for (dst, &[hi, _lo]) in row_buf.iter_mut().zip(raw.as_chunks::<2>().0) {
					*dst = hi;
				}
			}
			write_channel_row(&mut pixels, w, h - 1 - y_file, c, ch, &row_buf);
		}
	}

	Ok(Bitmap { width, height, pixels })
}

/// Writes one decoded channel row into `pixels` at top-down row `y`.
fn write_channel_row(
	pixels: &mut [Rgba8],
	width: usize,
	y: usize,
	channel: usize,
	channels: usize,
	samples: &[u8],
) {
	let row = &mut pixels[y * width..(y + 1) * width];
	match channels {
		1 => {
			for (px, &g) in row.iter_mut().zip(samples) {
				*px = Rgba8([g, g, g, 255]);
			}
		},
		2 => {
			if channel == 0 {
				for (px, &g) in row.iter_mut().zip(samples) {
					px.0[0] = g;
					px.0[1] = g;
					px.0[2] = g;
				}
			} else {
				for (px, &a) in row.iter_mut().zip(samples) {
					px.0[3] = a;
				}
			}
		},
		_ => {
			for (px, &v) in row.iter_mut().zip(samples) {
				px.0[channel] = v;
			}
		},
	}
}

/// Decodes one SGI RLE scanline (`bpc` == 1 or 2) into 8-bit `out`.
fn decode_rle_row(src: &[u8], bpc: usize, out: &mut [u8]) -> Result<(), Error> {
	let mut at = 0usize;
	let mut x = 0usize;
	while at < src.len() {
		let token = if bpc == 1 {
			let v = u16::from(src[at]);
			at += 1;
			v
		} else {
			let v = be16(src, at).ok_or_else(|| malformed("truncated SGI RLE token"))?;
			at += 2;
			v
		};
		let count = usize::from(token & 0x7f);
		if count == 0 {
			break;
		}
		let next_x = x
			.checked_add(count)
			.filter(|&end| end <= out.len())
			.ok_or_else(|| malformed("SGI RLE run overflows scanline"))?;
		if token & 0x80 != 0 {
			let byte_len = count
				.checked_mul(bpc)
				.ok_or_else(|| malformed("SGI RLE run overflow"))?;
			let end = at
				.checked_add(byte_len)
				.ok_or_else(|| malformed("truncated SGI RLE literals"))?;
			let raw = src
				.get(at..end)
				.ok_or_else(|| malformed("truncated SGI RLE literals"))?;
			at = end;
			if bpc == 1 {
				out[x..next_x].copy_from_slice(raw);
			} else {
				for (dst, &[hi, _lo]) in out[x..next_x].iter_mut().zip(raw.as_chunks::<2>().0) {
					*dst = hi;
				}
			}
		} else {
			let val = if bpc == 1 {
				let &v = src
					.get(at)
					.ok_or_else(|| malformed("truncated SGI RLE repeat"))?;
				at += 1;
				v
			} else {
				let v = be16(src, at).ok_or_else(|| malformed("truncated SGI RLE repeat"))?;
				at += 2;
				(v >> 8) as u8
			};
			out[x..next_x].fill(val);
		}
		x = next_x;
	}
	if x != out.len() {
		return Err(malformed("incomplete SGI RLE scanline"));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	fn header(storage: u8, bpc: u8, dim: u16, w: u16, h: u16, ch: u16) -> Vec<u8> {
		let mut out = vec![0u8; HEADER];
		out[0..2].copy_from_slice(&MAGIC.to_be_bytes());
		out[2] = storage;
		out[3] = bpc;
		out[4..6].copy_from_slice(&dim.to_be_bytes());
		out[6..8].copy_from_slice(&w.to_be_bytes());
		out[8..10].copy_from_slice(&h.to_be_bytes());
		out[10..12].copy_from_slice(&ch.to_be_bytes());
		out
	}

	fn sgi_rle(bpc: u8, dim: u16, w: u16, h: u16, ch: u16, rows: &[Vec<u8>]) -> Vec<u8> {
		let mut out = header(1, bpc, dim, w, h, ch);
		let tables_bytes = rows.len() * 4 * 2;
		let mut cursor = HEADER + tables_bytes;
		let mut starts = Vec::with_capacity(rows.len());
		let mut lengths = Vec::with_capacity(rows.len());
		for row in rows {
			starts.push(cursor as u32);
			lengths.push(row.len() as u32);
			cursor += row.len();
		}
		for s in starts {
			out.extend_from_slice(&s.to_be_bytes());
		}
		for l in lengths {
			out.extend_from_slice(&l.to_be_bytes());
		}
		for row in rows {
			out.extend_from_slice(row);
		}
		out
	}

	#[test]
	fn verbatim_1_3_and_4_channels_bottom_to_top() {
		// 2×2 grayscale (1-channel): bottom row [10, 20], top row [30, 40].
		let mut gray = header(0, 1, 2, 2, 2, 1);
		gray.extend_from_slice(&[10, 20, 30, 40]);
		assert_eq!(Format::sniff(&gray), Some(Format::Sgi));
		let bmp = decode(Format::Sgi, &gray, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [
			Rgba8([30, 30, 30, 255]),
			Rgba8([40, 40, 40, 255]),
			Rgba8([10, 10, 10, 255]),
			Rgba8([20, 20, 20, 255]),
		]);

		// 2×1 RGB (3-channel): pixel0=(255, 0, 10), pixel1=(0, 255, 20).
		let mut rgb = header(0, 1, 3, 2, 1, 3);
		rgb.extend_from_slice(&[255, 0, 0, 255, 10, 20]);
		let bmp = decode(Format::Sgi, &rgb, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([255, 0, 10, 255]), Rgba8([0, 255, 20, 255])]);

		// 1×1 RGBA 16-bit (bpc=2).
		let mut rgba16 = header(0, 2, 3, 1, 1, 4);
		for v in [0xff00u16, 0x8000, 0x10ff, 0x4000] {
			rgba16.extend_from_slice(&v.to_be_bytes());
		}
		let bmp = decode(Format::Sgi, &rgba16, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([0xff, 0x80, 0x10, 0x40])]);
		let meta = crate::info(&rgba16).unwrap();
		assert_eq!((meta.depth, meta.color), (16, ColorType::Rgba));
	}

	#[test]
	fn rle_1_3_and_4_channels_and_16bit() {
		// 3×1 1-channel RLE: 2 repeats of 50, 1 literal 200, terminator 0.
		let row = vec![2, 50, 0x81, 200, 0];
		let gray = sgi_rle(1, 2, 3, 1, 1, &[row]);
		let bmp = decode(Format::Sgi, &gray, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [
			Rgba8([50, 50, 50, 255]),
			Rgba8([50, 50, 50, 255]),
			Rgba8([200, 200, 200, 255]),
		]);

		// 2×1 4-channel 1-byte RLE: R=[10,20], G=[30,30], B=[40,50], A=[128,128].
		let rgba = sgi_rle(1, 3, 2, 1, 4, &[
			vec![0x82, 10, 20, 0],
			vec![2, 30, 0],
			vec![0x82, 40, 50, 0],
			vec![2, 128, 0],
		]);
		let bmp = decode(Format::Sgi, &rgba, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([10, 30, 40, 128]), Rgba8([20, 30, 50, 128])]);

		// 2×1 3-channel 2-byte RLE.
		let be = |vals: &[u16]| {
			vals
				.iter()
				.flat_map(|v| v.to_be_bytes())
				.collect::<Vec<_>>()
		};
		let rgb16 = sgi_rle(2, 3, 2, 1, 3, &[
			be(&[2, 0xaa00, 0]),
			be(&[0x82, 0x1100, 0x2200, 0]),
			be(&[2, 0x3300, 0]),
		]);
		let bmp = decode(Format::Sgi, &rgb16, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([0xaa, 0x11, 0x33, 255]), Rgba8([0xaa, 0x22, 0x33, 255])]);
	}

	#[test]
	fn rejects_malformed_truncated_zero_and_oversized() {
		let mut valid = header(0, 1, 3, 2, 2, 3);
		valid.extend_from_slice(&[7; 2 * 2 * 3]);
		assert!(decode(Format::Sgi, &valid, Limits::NONE).is_ok());
		for cut in [0, 10, 511, 512, valid.len() - 1] {
			assert!(decode(Format::Sgi, &valid[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert_eq!(
			decode(Format::Sgi, &valid, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		// Zero dimensions.
		let zero = header(0, 1, 2, 0, 2, 1);
		assert!(!sniff(&zero));
		assert!(decode(Format::Sgi, &zero, Limits::NONE).is_err());
		// Wrong magic.
		let mut bad = valid;
		bad[0] = 0x00;
		assert!(!sniff(&bad));
		assert!(decode(Format::Sgi, &bad, Limits::NONE).is_err());
	}
}
