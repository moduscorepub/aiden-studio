//! `ZSoft` PCX (PC Paintbrush): 1-, 2-, 4- and 8-bit indexed/monochrome and
//! 24-bit RGB / 32-bit RGBA planar images, uncompressed or PCX run-length
//! encoded, with header 16-color EGA palettes and trailing 256-color VGA
//! palettes.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The fixed PCX header's size in bytes.
const HEADER: usize = 128;
/// The 256-color VGA trailer marker (`0x0c`) plus 768 palette bytes.
const VGA_TRAILER: usize = 1 + 256 * 3;
/// The 256-color VGA palette marker byte.
const VGA_MARKER: u8 = 0x0c;

/// Standard 16-color EGA palette used when a version 3 (or zero-palette
/// version 0) header omits palette colors.
const DEFAULT_EGA_PALETTE: [[u8; 3]; 16] = [
	[0x00, 0x00, 0x00],
	[0x00, 0x00, 0xaa],
	[0x00, 0xaa, 0x00],
	[0x00, 0xaa, 0xaa],
	[0xaa, 0x00, 0x00],
	[0xaa, 0x00, 0xaa],
	[0xaa, 0x55, 0x00],
	[0xaa, 0xaa, 0xaa],
	[0x55, 0x55, 0x55],
	[0x55, 0x55, 0xff],
	[0x55, 0xff, 0x55],
	[0x55, 0xff, 0xff],
	[0xff, 0x55, 0x55],
	[0xff, 0x55, 0xff],
	[0xff, 0xff, 0x55],
	[0xff, 0xff, 0xff],
];

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start with a valid 128-byte `ZSoft` PCX header.
pub fn sniff(bytes: &[u8]) -> bool {
	Header::read(bytes).is_ok()
}

/// The parsed 128-byte PCX header.
#[derive(Clone, Copy, Debug)]
struct Header {
	version:        u8,
	rle:            bool,
	bpp:            u8,
	planes:         u8,
	width:          usize,
	height:         usize,
	bytes_per_line: usize,
	palette_info:   u16,
	ega_palette:    [u8; 48],
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = bytes
			.get(..HEADER)
			.ok_or_else(|| malformed("truncated PCX header"))?;
		if head[0] != 0x0a {
			return Err(malformed("not a PCX image"));
		}
		let version = head[1];
		if !matches!(version, 0 | 2 | 3 | 4 | 5) {
			return Err(malformed(format!("unsupported PCX version {version}")));
		}
		let rle = match head[2] {
			0 => false,
			1 => true,
			other => return Err(malformed(format!("unsupported PCX encoding {other}"))),
		};
		let bpp = head[3];
		let planes = head[65];
		let valid_layout = matches!((bpp, planes), (1, 1 | 3 | 4) | (2 | 4 | 8, 1) | (8, 3 | 4));
		if !valid_layout {
			return Err(malformed(format!(
				"unsupported PCX pixel layout ({bpp} bpp, {planes} planes)"
			)));
		}
		let xmin = u16_at(head, 4).unwrap_or(0);
		let ymin = u16_at(head, 6).unwrap_or(0);
		let xmax = u16_at(head, 8).unwrap_or(0);
		let ymax = u16_at(head, 10).unwrap_or(0);
		if xmax < xmin || ymax < ymin {
			return Err(malformed("invalid PCX window bounds"));
		}
		let width = usize::from(xmax - xmin) + 1;
		let height = usize::from(ymax - ymin) + 1;
		let bytes_per_line = usize::from(u16_at(head, 66).unwrap_or(0));
		let min_row_bytes = width
			.checked_mul(usize::from(bpp))
			.map_or(usize::MAX, |bits| bits.div_ceil(8));
		if bytes_per_line == 0 || bytes_per_line < min_row_bytes {
			return Err(malformed("invalid PCX bytes_per_line"));
		}
		let palette_info = u16_at(head, 68).unwrap_or(0);
		let mut ega_palette = [0u8; 48];
		ega_palette.copy_from_slice(&head[16..64]);
		Ok(Self {
			version,
			rle,
			bpp,
			planes,
			width,
			height,
			bytes_per_line,
			palette_info,
			ega_palette,
		})
	}

	/// Whether `bytes` carry a 256-color VGA palette trailer for this header.
	const fn has_vga_palette(&self, bytes: &[u8]) -> bool {
		self.version == 5
			&& self.bpp == 8
			&& self.planes == 1
			&& bytes.len() >= HEADER + VGA_TRAILER
			&& bytes[bytes.len() - VGA_TRAILER] == VGA_MARKER
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let (depth, color) = match (header.bpp, header.planes) {
		(1, 1) => (1, ColorType::Gray),
		(1, p) => (p, ColorType::Indexed),
		(2 | 4, 1) => (header.bpp, ColorType::Indexed),
		(8, 1) => {
			if header.has_vga_palette(bytes) || header.palette_info != 2 {
				(8, ColorType::Indexed)
			} else {
				(8, ColorType::Gray)
			}
		},
		(8, 3) => (8, ColorType::Rgb),
		_ => (8, ColorType::Rgba),
	};
	let width = u32::try_from(header.width).unwrap_or(u32::MAX);
	let height = u32::try_from(header.height).unwrap_or(u32::MAX);
	Ok(still(Format::Pcx, width, height, depth, color))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width, header.height, limits)?;
	let has_vga = header.has_vga_palette(bytes);
	let data_end = if has_vga {
		bytes.len() - VGA_TRAILER
	} else {
		bytes.len()
	};
	let data = bytes
		.get(HEADER..data_end)
		.ok_or_else(|| malformed("truncated PCX image data"))?;
	let planes = usize::from(header.planes);
	let bpl = header.bytes_per_line;
	let scanline_len = bpl.checked_mul(planes).ok_or(Error::TooLarge)?;
	let count = header
		.width
		.checked_mul(header.height)
		.ok_or(Error::TooLarge)?;
	let mut scanline = vec![0u8; scanline_len];
	let mut pixels = Vec::with_capacity(count.min(1 << 20));

	let ega = ega_palette(&header);
	let vga = if has_vga {
		Some(&bytes[bytes.len() - 256 * 3..])
	} else {
		None
	};

	let mut reader = DataReader::new(data, header.rle);
	for _ in 0..header.height {
		reader.read_scanline(&mut scanline)?;
		match (header.bpp, header.planes) {
			(1, 1) => {
				for x in 0..header.width {
					let bit = (scanline[x >> 3] >> (7 - (x & 7))) & 1;
					let v = if bit != 0 { 255 } else { 0 };
					pixels.push(Rgba8([v, v, v, 255]));
				}
			},
			(1, 3 | 4) => {
				for x in 0..header.width {
					let byte_idx = x >> 3;
					let shift = 7 - (x & 7);
					let mut idx = 0usize;
					for p in 0..planes {
						let bit = usize::from((scanline[p * bpl + byte_idx] >> shift) & 1);
						idx |= bit << p;
					}
					pixels.push(ega[idx]);
				}
			},
			(2, 1) => {
				for x in 0..header.width {
					let idx = usize::from((scanline[x >> 2] >> (6 - 2 * (x & 3))) & 0x03);
					pixels.push(ega[idx]);
				}
			},
			(4, 1) => {
				for x in 0..header.width {
					let idx = usize::from((scanline[x >> 1] >> (4 - 4 * (x & 1))) & 0x0f);
					pixels.push(ega[idx]);
				}
			},
			(8, 1) => {
				if let Some(pal) = vga {
					for &idx in &scanline[..header.width] {
						let at = usize::from(idx) * 3;
						pixels.push(Rgba8([pal[at], pal[at + 1], pal[at + 2], 255]));
					}
				} else {
					for &v in &scanline[..header.width] {
						pixels.push(Rgba8([v, v, v, 255]));
					}
				}
			},
			(8, 3) => {
				let r_plane = &scanline[..header.width];
				let g_plane = &scanline[bpl..bpl + header.width];
				let b_plane = &scanline[2 * bpl..2 * bpl + header.width];
				for x in 0..header.width {
					pixels.push(Rgba8([r_plane[x], g_plane[x], b_plane[x], 255]));
				}
			},
			(8, 4) => {
				let r_plane = &scanline[..header.width];
				let g_plane = &scanline[bpl..bpl + header.width];
				let b_plane = &scanline[2 * bpl..2 * bpl + header.width];
				let a_plane = &scanline[3 * bpl..3 * bpl + header.width];
				for x in 0..header.width {
					pixels.push(Rgba8([r_plane[x], g_plane[x], b_plane[x], a_plane[x]]));
				}
			},
			_ => return Err(malformed("unsupported PCX pixel layout")),
		}
	}
	Ok(Bitmap { width, height, pixels })
}

/// Resolves the 16-entry EGA palette for 2/4-bit and multi-plane 1-bit PCX.
fn ega_palette(header: &Header) -> [Rgba8; 16] {
	let use_default =
		header.version == 3 || (header.version == 0 && header.ega_palette.iter().all(|&b| b == 0));
	let mut out = [Rgba8([0, 0, 0, 255]); 16];
	if use_default {
		for (dst, &[r, g, b]) in out.iter_mut().zip(&DEFAULT_EGA_PALETTE) {
			*dst = Rgba8([r, g, b, 255]);
		}
	} else {
		for (dst, rgb) in out.iter_mut().zip(header.ega_palette.as_chunks::<3>().0) {
			*dst = Rgba8([rgb[0], rgb[1], rgb[2], 255]);
		}
	}
	out
}

/// Streaming reader for uncompressed or RLE-compressed PCX scanlines.
struct DataReader<'a> {
	data:      &'a [u8],
	at:        usize,
	rle:       bool,
	carry_val: u8,
	carry_rem: usize,
}

impl<'a> DataReader<'a> {
	const fn new(data: &'a [u8], rle: bool) -> Self {
		Self { data, at: 0, rle, carry_val: 0, carry_rem: 0 }
	}

	fn read_scanline(&mut self, dst: &mut [u8]) -> Result<(), Error> {
		if !self.rle {
			let end = self
				.at
				.checked_add(dst.len())
				.ok_or_else(|| malformed("truncated PCX image data"))?;
			let slice = self
				.data
				.get(self.at..end)
				.ok_or_else(|| malformed("truncated PCX image data"))?;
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
				.ok_or_else(|| malformed("truncated PCX RLE data"))?;
			self.at += 1;
			if b & 0xc0 == 0xc0 {
				let count = usize::from(b & 0x3f);
				let &val = self
					.data
					.get(self.at)
					.ok_or_else(|| malformed("truncated PCX RLE run"))?;
				self.at += 1;
				let take = count.min(dst.len() - out);
				dst[out..out + take].fill(val);
				out += take;
				self.carry_val = val;
				self.carry_rem = count - take;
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

	/// Builds a minimal PCX file with the given header fields and body.
	fn pcx(
		version: u8,
		encoding: u8,
		bpp: u8,
		planes: u8,
		(width, height): (u16, u16),
		bytes_per_line: u16,
		ega: &[[u8; 3]],
		body: &[u8],
		vga: Option<&[[u8; 3]]>,
	) -> Vec<u8> {
		let mut out = vec![0u8; HEADER];
		out[0] = 0x0a;
		out[1] = version;
		out[2] = encoding;
		out[3] = bpp;
		// xmin = 0, ymin = 0, xmax = width - 1, ymax = height - 1
		out[8..10].copy_from_slice(&(width - 1).to_le_bytes());
		out[10..12].copy_from_slice(&(height - 1).to_le_bytes());
		for (i, &[r, g, b]) in ega.iter().take(16).enumerate() {
			out[16 + i * 3] = r;
			out[16 + i * 3 + 1] = g;
			out[16 + i * 3 + 2] = b;
		}
		out[65] = planes;
		out[66..68].copy_from_slice(&bytes_per_line.to_le_bytes());
		out[68..70].copy_from_slice(&1u16.to_le_bytes());
		out.extend_from_slice(body);
		if let Some(pal) = vga {
			out.push(VGA_MARKER);
			for i in 0..256 {
				let rgb = pal.get(i).copied().unwrap_or([0, 0, 0]);
				out.extend_from_slice(&rgb);
			}
		}
		out
	}

	const K: Rgba8 = Rgba8([0, 0, 0, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);
	const R: Rgba8 = Rgba8([255, 0, 0, 255]);
	const G: Rgba8 = Rgba8([0, 255, 0, 255]);
	const B: Rgba8 = Rgba8([0, 0, 255, 255]);

	#[test]
	fn decodes_1bit_monochrome_rle() {
		// 4×2 monochrome: row 0 = 1010_0000 (0xa0), row 1 = 0101_0000 (0x50).
		// 0xa0 has top bits 10 (not 0xc0), so literal; 0x50 is literal.
		let data = pcx(5, 1, 1, 1, (4, 2), 1, &[], &[0xa0, 0x50], None);
		assert_eq!(Format::sniff(&data), Some(Format::Pcx));
		let bmp = decode(Format::Pcx, &data, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (4, 2));
		assert_eq!(bmp.pixels, [W, K, W, K, K, W, K, W]);
		let meta = crate::info(&data).unwrap();
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (4, 2, 1, ColorType::Gray));
	}

	#[test]
	fn decodes_4bit_chunky_and_planar_ega() {
		let pal = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]];
		// 4-bit chunky 1-plane: 3×1 pixels [1, 2, 3] -> bytes [0x12, 0x30].
		let chunky = pcx(5, 0, 4, 1, (3, 1), 2, &pal, &[0x12, 0x30], None);
		let bmp = decode(Format::Pcx, &chunky, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, G, B]);

		// 1-bit 4-plane EGA: 3×1 pixels [1, 2, 3] (bits: p0=101, p1=011, p2=000,
		// p3=000). MSB-first: p0 = 0xa0, p1 = 0x60, p2 = 0x00, p3 = 0x00.
		let planar = pcx(5, 1, 1, 4, (3, 1), 1, &pal, &[0xa0, 0x60, 0x00, 0x00], None);
		let bmp = decode(Format::Pcx, &planar, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, G, B]);
	}

	#[test]
	fn decodes_8bit_vga_palette_with_rle() {
		let vga = [[10, 20, 30], [255, 0, 0], [0, 255, 0]];
		// 4×1 pixels: [1, 1, 1, 2] -> RLE: 0xc3, 0x01, 0x02.
		let data = pcx(5, 1, 8, 1, (4, 1), 4, &[], &[0xc3, 0x01, 0x02], Some(&vga));
		let bmp = decode(Format::Pcx, &data, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, R, R, G]);
		let meta = crate::info(&data).unwrap();
		assert_eq!((meta.depth, meta.color), (8, ColorType::Indexed));
	}

	#[test]
	fn decodes_24bit_rgb_and_32bit_rgba_planar() {
		// 2×1 RGB with bpl=2: R=[255, 0], G=[0, 255], B=[0, 0].
		let rgb_body = [0xc1, 255, 0, 0, 0xc1, 255, 0xc2, 0];
		let rgb = pcx(5, 1, 8, 3, (2, 1), 2, &[], &rgb_body, None);
		let bmp = decode(Format::Pcx, &rgb, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [R, G]);
		assert_eq!(crate::info(&rgb).unwrap().color, ColorType::Rgb);

		// 2×1 RGBA uncompressed: R=[10,20], G=[30,40], B=[50,60], A=[128,255].
		let rgba = pcx(5, 0, 8, 4, (2, 1), 2, &[], &[10, 20, 30, 40, 50, 60, 128, 255], None);
		let bmp = decode(Format::Pcx, &rgba, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([10, 30, 50, 128]), Rgba8([20, 40, 60, 255])]);
		assert_eq!(crate::info(&rgba).unwrap().color, ColorType::Rgba);
	}

	#[test]
	fn rejects_malformed_truncated_and_oversized() {
		let valid = pcx(5, 1, 8, 3, (2, 2), 2, &[], &[0xc6, 42, 0xc6, 99], None);
		assert!(decode(Format::Pcx, &valid, Limits::NONE).is_ok());
		for cut in 0..valid.len() {
			assert!(decode(Format::Pcx, &valid[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		// Oversized exceeds Limits before allocating.
		assert_eq!(
			decode(Format::Pcx, &valid, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		// Wrong magic.
		let mut bad = valid.clone();
		bad[0] = 0x0b;
		assert!(!sniff(&bad));
		assert!(decode(Format::Pcx, &bad, Limits::NONE).is_err());
		// Inverted bounds (xmax < xmin).
		let mut inverted = valid.clone();
		inverted[4..6].copy_from_slice(&10u16.to_le_bytes());
		inverted[8..10].copy_from_slice(&5u16.to_le_bytes());
		assert!(!sniff(&inverted));
		assert!(decode(Format::Pcx, &inverted, Limits::NONE).is_err());
		// Zero bytes_per_line.
		let mut zero_bpl = valid;
		zero_bpl[66..68].copy_from_slice(&0u16.to_le_bytes());
		assert!(!sniff(&zero_bpl));
		assert!(decode(Format::Pcx, &zero_bpl, Limits::NONE).is_err());
	}
}
