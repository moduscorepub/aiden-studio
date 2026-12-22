//! PNG, JPEG and BMP encoding.

use std::{
	fs::File,
	io::{self, BufWriter, Write},
	path::Path,
};

use aiden_color::Rgba8;

use crate::jpeg::ZIGZAG;

/// Writes `width × height` straight-alpha `pixels` (rows top to bottom) to
/// `out` as an sRGB-tagged 8-bit RGBA PNG.
///
/// Fails when `out` fails or `pixels` has the wrong length.
pub fn encode_png(width: u32, height: u32, pixels: &[Rgba8], out: impl Write) -> io::Result<()> {
	rgba_png(width, height, pixels, None, out)
}

/// Converts pixels per typographic point to the whole pixels per metre used by
/// PNG and DIB.
pub fn pixels_per_meter(scale: f64) -> u32 {
	(scale * (72.0 / 0.0254)).round() as u32
}

/// Writes an RGBA PNG at `scale` pixels per point without resampling the
/// pixels.
///
/// # Errors
///
/// Fails when `out` fails or `pixels` has the wrong length.
pub fn encode_png_at_scale(
	width: u32,
	height: u32,
	pixels: &[Rgba8],
	scale: f64,
	out: impl Write,
) -> io::Result<()> {
	let ppm = pixels_per_meter(scale);
	let dimensions = png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter };
	rgba_png(width, height, pixels, Some(dimensions), out)
}

fn rgba_png(
	width: u32,
	height: u32,
	pixels: &[Rgba8],
	dimensions: Option<png::PixelDimensions>,
	out: impl Write,
) -> io::Result<()> {
	let _span = tracing::debug_span!("encode_png", width, height).entered();
	let mut encoder = png::Encoder::new(out, width, height);
	encoder.set_color(png::ColorType::Rgba);
	encoder.set_depth(png::BitDepth::Eight);
	encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
	encoder.set_pixel_dims(dimensions);
	let mut writer = encoder.write_header()?;
	writer.write_image_data(bytemuck::cast_slice(pixels))?;
	writer.finish()?;
	Ok(())
}

/// Creates the file at `path` and writes `pixels` to it as an [`encode_png`]
/// PNG; the one-call form screenshot, golden and gallery tools use to save a
/// rendered frame.
pub fn write_png(path: &Path, width: u32, height: u32, pixels: &[Rgba8]) -> io::Result<()> {
	encode_png(width, height, pixels, BufWriter::new(File::create(path)?))
}

/// Writes `width × height` straight-alpha `pixels` (rows top to bottom) to
/// `out` as an uncompressed Windows bitmap.
///
/// The file is 24-bit BGR with a `BITMAPINFOHEADER` when every pixel is
/// opaque, else 32-bit BGRA with a `BITMAPV4HEADER` whose bit fields name the
/// alpha channel. Rows are stored bottom-up, each padded to four bytes, at
/// 72 dpi.
///
/// Fails when `out` fails, `pixels` has the wrong length, a side is 0 or
/// the file would pass 4 GiB.
pub fn encode_bmp(
	width: u32,
	height: u32,
	pixels: &[Rgba8],
	mut out: impl Write,
) -> io::Result<()> {
	/// 72 dpi in px per meter.
	const PPM: i32 = 2835;
	let _span = tracing::debug_span!("encode_bmp", width, height).entered();
	let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_owned());
	let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else {
		return Err(invalid(&aiden_i18n::tr!("error.a_bmp_side_is_at_most_2147483647_px")));
	};
	if width == 0 || height == 0 {
		return Err(invalid(&aiden_i18n::tr!("error.a_bmp_has_at_least_one_pixel")));
	}
	let (wu, hu) = (width as usize, height as usize);
	if wu.checked_mul(hu) != Some(pixels.len()) {
		return Err(invalid(&aiden_i18n::tr!("error.the_pixels_do_not_fill_the_image")));
	}
	let alpha = pixels.iter().any(|p| p.0[3] != 255);
	let (bytes_pp, info): (usize, u32) = if alpha { (4, 108) } else { (3, 40) };
	let row = (wu * bytes_pp + 3) & !3;
	let offset = 14 + info;
	let Some((data, size)) = row
		.checked_mul(hu)
		.and_then(|d| u32::try_from(d).ok())
		.and_then(|d| Some((d, d.checked_add(offset)?)))
	else {
		return Err(invalid(&aiden_i18n::tr!("error.a_bmp_is_at_most_4_gib")));
	};
	let mut head = Vec::with_capacity(offset as usize);
	head.extend_from_slice(b"BM");
	head.extend_from_slice(&size.to_le_bytes());
	head.extend_from_slice(&0u32.to_le_bytes());
	head.extend_from_slice(&offset.to_le_bytes());
	head.extend_from_slice(&info.to_le_bytes());
	head.extend_from_slice(&w.to_le_bytes());
	// Positive height: rows bottom-up.
	head.extend_from_slice(&h.to_le_bytes());
	head.extend_from_slice(&1u16.to_le_bytes());
	head.extend_from_slice(&(bytes_pp as u16 * 8).to_le_bytes());
	// BI_BITFIELDS for BGRA, BI_RGB for BGR.
	head.extend_from_slice(&(if alpha { 3u32 } else { 0 }).to_le_bytes());
	head.extend_from_slice(&data.to_le_bytes());
	head.extend_from_slice(&PPM.to_le_bytes());
	head.extend_from_slice(&PPM.to_le_bytes());
	head.extend_from_slice(&0u32.to_le_bytes());
	head.extend_from_slice(&0u32.to_le_bytes());
	if alpha {
		for mask in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000] {
			head.extend_from_slice(&mask.to_le_bytes());
		}
		// LCS_sRGB; the endpoints and gammas are then unused.
		head.extend_from_slice(b"BGRs");
		head.extend_from_slice(&[0; 48]);
	}
	debug_assert_eq!(head.len(), offset as usize);
	out.write_all(&head)?;
	let mut line = vec![0u8; row];
	for y in (0..hu).rev() {
		for (px, dst) in pixels[y * wu..(y + 1) * wu]
			.iter()
			.zip(line.chunks_exact_mut(bytes_pp))
		{
			let [r, g, b, a] = px.0;
			dst[..3].copy_from_slice(&[b, g, r]);
			if alpha {
				dst[3] = a;
			}
		}
		out.write_all(&line)?;
	}
	Ok(())
}

/// The JPEG standard's luminance quantization table (Annex K, natural
/// order), for quality 50.
const LUMA_Q: [u8; 64] = [
	16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
	14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
	92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// The standard's chrominance quantization table (natural order).
const CHROMA_Q: [u8; 64] = [
	17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
	47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
	99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// The standard's Huffman tables (Annex K.3): code counts per length, then
/// symbols. Luminance DC.
const DC_LUMA: ([u8; 16], &[u8]) =
	([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
/// Chrominance DC.
const DC_CHROMA: ([u8; 16], &[u8]) =
	([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
/// Luminance AC.
const AC_LUMA: ([u8; 16], &[u8]) = ([0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d], &[
	0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
	0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
	0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
	0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
	0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
	0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
	0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
	0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
	0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
	0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
	0xf9, 0xfa,
]);
/// Chrominance AC.
const AC_CHROMA: ([u8; 16], &[u8]) = ([0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77], &[
	0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
	0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
	0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
	0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
	0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
	0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
	0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
	0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
	0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
	0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
	0xf9, 0xfa,
]);

/// Writes `width × height` `pixels` (rows top to bottom; alpha ignored) to
/// `out` as a baseline JFIF JPEG at `quality` (1–100, the IJG scale).
///
/// It is YCbCr with 4:2:0 chroma and the standard's quantization and
/// Huffman tables.
///
/// Fails when `out` fails, `pixels` has the wrong length or a side is 0 or
/// over 65535.
pub fn encode_jpeg(
	width: u32,
	height: u32,
	pixels: &[Rgba8],
	quality: u8,
	mut out: impl Write,
) -> io::Result<()> {
	let _span = tracing::debug_span!("encode_jpeg", width, height, quality).entered();
	let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_owned());
	let (Ok(w16), Ok(h16)) = (u16::try_from(width), u16::try_from(height)) else {
		return Err(invalid(&aiden_i18n::tr!("error.a_jpeg_side_is_at_most_65535_px")));
	};
	if width == 0 || height == 0 {
		return Err(invalid(&aiden_i18n::tr!("error.a_jpeg_has_at_least_one_pixel")));
	}
	let (w, h) = (width as usize, height as usize);
	if pixels.len() != w * h {
		return Err(invalid(&aiden_i18n::tr!("error.the_pixels_do_not_fill_the_image")));
	}
	let luma_q = scaled_table(&LUMA_Q, quality);
	let chroma_q = scaled_table(&CHROMA_Q, quality);

	let mut head = vec![0xff, 0xd8];
	segment(&mut head, 0xe0, &[b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
	for (id, table) in [(0u8, &luma_q), (1, &chroma_q)] {
		let mut dqt = vec![id];
		dqt.extend(ZIGZAG.iter().map(|&nat| table[usize::from(nat)]));
		segment(&mut head, 0xdb, &dqt);
	}
	let mut sof = vec![8];
	sof.extend_from_slice(&h16.to_be_bytes());
	sof.extend_from_slice(&w16.to_be_bytes());
	sof.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
	segment(&mut head, 0xc0, &sof);
	for (class, (counts, symbols)) in
		[(0x00u8, DC_LUMA), (0x10, AC_LUMA), (0x01, DC_CHROMA), (0x11, AC_CHROMA)]
	{
		let mut dht = vec![class];
		dht.extend_from_slice(&counts);
		dht.extend_from_slice(symbols);
		segment(&mut head, 0xc4, &dht);
	}
	segment(&mut head, 0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
	out.write_all(&head)?;

	let luma = Coder::new(DC_LUMA, AC_LUMA);
	let chroma = Coder::new(DC_CHROMA, AC_CHROMA);
	let dct = Dct::new();
	let mut bits = Bits { out: Vec::with_capacity(w * h / 4), acc: 0, len: 0 };
	let mut preds = [0i32; 3];
	// The channels of the pixel at (x, y), edges repeated past the image.
	let ycc = |x: usize, y: usize| -> [f32; 3] {
		let [r, g, b, _] = pixels[y.min(h - 1) * w + x.min(w - 1)].0.map(f32::from);
		[
			0.299 * r + 0.587 * g + 0.114 * b,
			-0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0,
			0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0,
		]
	};
	let mut block = [[0.0f32; 64]; 6];
	for my in (0..h).step_by(16) {
		for mx in (0..w).step_by(16) {
			for b in &mut block[4..] {
				b.fill(0.0);
			}
			for dy in 0..16 {
				for dx in 0..16 {
					let [y, cb, cr] = ycc(mx + dx, my + dy);
					block[(dy / 8) * 2 + dx / 8][(dy % 8) * 8 + dx % 8] = y - 128.0;
					let at = (dy / 2) * 8 + dx / 2;
					block[4][at] += (cb - 128.0) / 4.0;
					block[5][at] += (cr - 128.0) / 4.0;
				}
			}
			for (i, samples) in block.iter().enumerate() {
				let (coder, table, pred) = match i {
					0..=3 => (&luma, &luma_q, &mut preds[0]),
					4 => (&chroma, &chroma_q, &mut preds[1]),
					_ => (&chroma, &chroma_q, &mut preds[2]),
				};
				let coefficients = dct.quantized(samples, table);
				coder.block(&mut bits, &coefficients, pred);
			}
			if bits.out.len() >= 1 << 16 {
				out.write_all(&bits.out)?;
				bits.out.clear();
			}
		}
	}
	bits.flush();
	bits.out.extend_from_slice(&[0xff, 0xd9]);
	out.write_all(&bits.out)
}

/// `base` scaled for `quality` as the IJG library does.
fn scaled_table(base: &[u8; 64], quality: u8) -> [u8; 64] {
	let quality = u32::from(quality.clamp(1, 100));
	let scale = if quality < 50 {
		5000 / quality
	} else {
		200 - 2 * quality
	};
	base.map(|q| ((u32::from(q) * scale + 50) / 100).clamp(1, 255) as u8)
}

/// Appends marker segment `marker` with `body`.
fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
	out.extend_from_slice(&[0xff, marker]);
	out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
	out.extend_from_slice(body);
}

/// The forward DCT of 8 × 8 samples, by rows then columns.
struct Dct {
	/// `C(u) / 2 · cos((2x + 1)uπ / 16)` at `[u][x]`.
	basis: [[f32; 8]; 8],
}

impl Dct {
	/// The basis table.
	fn new() -> Self {
		let basis = std::array::from_fn(|u| {
			let c = if u == 0 {
				std::f32::consts::FRAC_1_SQRT_2
			} else {
				1.0
			};
			std::array::from_fn(|x| {
				c / 2.0 * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos()
			})
		});
		Self { basis }
	}

	/// `samples` (row-major, centered on 0) transformed and divided by
	/// `table` (natural order), in zigzag order.
	fn quantized(&self, samples: &[f32; 64], table: &[u8; 64]) -> [i32; 64] {
		let mut rows = [0.0f32; 64];
		for y in 0..8 {
			for u in 0..8 {
				rows[y * 8 + u] = (0..8).map(|x| self.basis[u][x] * samples[y * 8 + x]).sum();
			}
		}
		let mut out = [0i32; 64];
		for (k, &nat) in ZIGZAG.iter().enumerate() {
			let (v, u) = (usize::from(nat / 8), usize::from(nat % 8));
			let value: f32 = (0..8).map(|y| self.basis[v][y] * rows[y * 8 + u]).sum();
			out[k] = (value / f32::from(table[usize::from(nat)])).round() as i32;
		}
		out
	}
}

/// A DC and an AC Huffman table as codes: symbol → (code, length).
struct Coder {
	/// DC codes.
	dc: [(u32, u32); 256],
	/// AC codes.
	ac: [(u32, u32); 256],
}

impl Coder {
	/// The codes of standard tables `dc` and `ac`.
	fn new(dc: ([u8; 16], &[u8]), ac: ([u8; 16], &[u8])) -> Self {
		Self { dc: codes(dc), ac: codes(ac) }
	}

	/// Codes one quantized block (zigzag order), its DC as the difference
	/// from `pred`, which becomes its DC.
	fn block(&self, bits: &mut Bits, block: &[i32; 64], pred: &mut i32) {
		let (size, value) = category(block[0] - *pred);
		*pred = block[0];
		let (code, len) = self.dc[size as usize];
		bits.put(code, len);
		bits.put(value, size);
		let mut run = 0;
		for &v in &block[1..] {
			if v == 0 {
				run += 1;
				continue;
			}
			while run >= 16 {
				let (code, len) = self.ac[0xf0];
				bits.put(code, len);
				run -= 16;
			}
			let (size, value) = category(v);
			let (code, len) = self.ac[(run << 4 | size) as usize];
			bits.put(code, len);
			bits.put(value, size);
			run = 0;
		}
		if run > 0 {
			let (code, len) = self.ac[0];
			bits.put(code, len);
		}
	}
}

/// The canonical codes of a table's code counts and symbols.
fn codes((counts, symbols): ([u8; 16], &[u8])) -> [(u32, u32); 256] {
	let mut out = [(0, 0); 256];
	let (mut code, mut k) = (0u32, 0);
	for (len, &count) in (1..=16).zip(&counts) {
		for _ in 0..count {
			out[usize::from(symbols[k])] = (code, len);
			code += 1;
			k += 1;
		}
		code <<= 1;
	}
	out
}

/// The magnitude category of `v` and its bits as coded.
const fn category(v: i32) -> (u32, u32) {
	let size = v.unsigned_abs().bit_width();
	let bits = if v < 0 {
		(v - 1) as u32 & ((1 << size) - 1)
	} else {
		v as u32
	};
	(size, bits)
}

/// Entropy-coded bits, a zero stuffed after each 0xFF byte.
struct Bits {
	/// Bytes so far.
	out: Vec<u8>,
	/// Bits not yet a byte.
	acc: u32,
	/// How many.
	len: u32,
}

impl Bits {
	/// Appends `value`'s `len` low bits.
	fn put(&mut self, value: u32, len: u32) {
		for i in (0..len).rev() {
			self.acc = self.acc << 1 | (value >> i & 1);
			self.len += 1;
			if self.len == 8 {
				let byte = self.acc as u8;
				self.out.push(byte);
				if byte == 0xff {
					self.out.push(0);
				}
				(self.acc, self.len) = (0, 0);
			}
		}
	}

	/// Pads the last byte with ones.
	fn flush(&mut self) {
		if self.len > 0 {
			self.put(0x7f, 8 - self.len);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Format, Limits, decode};

	#[test]
	fn jpegs_decode_close_to_their_pixels() {
		let (w, h) = (37, 21);
		let pixels: Vec<Rgba8> = (0..w * h)
			.map(|i| {
				let (x, y) = (i % w, i / w);
				Rgba8::new((x * 6) as u8, (y * 11) as u8, 200 - (x + y) as u8, 255)
			})
			.collect();
		let mut jpeg = Vec::new();
		encode_jpeg(w as u32, h as u32, &pixels, 90, &mut jpeg).unwrap();
		assert_eq!(Format::sniff(&jpeg), Some(Format::Jpeg));
		let back = decode(Format::Jpeg, &jpeg, Limits::NONE).unwrap();
		assert_eq!((back.width, back.height), (w as u32, h as u32));
		let worst = pixels
			.iter()
			.zip(&back.pixels)
			.flat_map(|(was, got)| (0..3).map(|c| was.0[c].abs_diff(got.0[c])))
			.max()
			.unwrap();
		assert!(worst <= 12, "a smooth image survives quality 90 (off by {worst})");
	}

	/// A little-endian `u32` of `b` at `at`.
	fn le32(b: &[u8], at: usize) -> u32 {
		u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
	}

	#[test]
	fn opaque_bmps_are_24_bit_bottom_up_with_padded_rows() {
		// 3 × 2: rows of 9 bytes padded to 12.
		let red = Rgba8::new(255, 0, 0, 255);
		let blue = Rgba8::new(0, 0, 255, 255);
		let pixels = [red, red, red, blue, blue, blue];
		let mut bmp = Vec::new();
		encode_bmp(3, 2, &pixels, &mut bmp).unwrap();
		assert_eq!(&bmp[..2], b"BM");
		assert_eq!(le32(&bmp, 2) as usize, bmp.len(), "file size");
		assert_eq!(le32(&bmp, 10), 54, "pixels after a BITMAPINFOHEADER");
		assert_eq!(le32(&bmp, 14), 40);
		assert_eq!((le32(&bmp, 18), le32(&bmp, 22)), (3, 2));
		assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 24);
		assert_eq!(le32(&bmp, 30), 0, "BI_RGB");
		assert_eq!(le32(&bmp, 34), 24, "two rows of 12 bytes");
		// The bottom row (blue) comes first, BGR, then padding.
		assert_eq!(&bmp[54..66], &[255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0, 0]);
		assert_eq!(&bmp[66..69], &[0, 0, 255]);
	}

	#[test]
	fn translucent_bmps_keep_alpha_in_32_bit_fields() {
		let pixels = [Rgba8::new(10, 20, 30, 128), Rgba8::new(40, 50, 60, 255)];
		let mut bmp = Vec::new();
		encode_bmp(2, 1, &pixels, &mut bmp).unwrap();
		assert_eq!(le32(&bmp, 10), 122, "pixels after a BITMAPV4HEADER");
		assert_eq!(le32(&bmp, 14), 108);
		assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 32);
		assert_eq!(le32(&bmp, 30), 3, "BI_BITFIELDS");
		assert_eq!(le32(&bmp, 66), 0xff00_0000, "alpha mask");
		assert_eq!(&bmp[122..], &[30, 20, 10, 128, 60, 50, 40, 255]);
		assert_eq!(bmp.len(), 130);
		assert!(encode_bmp(0, 1, &[], Vec::new()).is_err());
		assert!(encode_bmp(2, 2, &pixels, Vec::new()).is_err());
	}

	#[test]
	fn lower_quality_is_smaller_and_bad_sizes_fail() {
		let noise: Vec<Rgba8> = (0u32..64 * 64)
			.map(|i| {
				let v = i.wrapping_mul(2_654_435_761) >> 24;
				Rgba8::new(v as u8, (v * 3) as u8, (v * 7) as u8, 255)
			})
			.collect();
		let size = |quality| {
			let mut jpeg = Vec::new();
			encode_jpeg(64, 64, &noise, quality, &mut jpeg).unwrap();
			jpeg.len()
		};
		assert!(size(20) < size(95));
		assert!(encode_jpeg(0, 1, &[], 80, Vec::new()).is_err());
		assert!(encode_jpeg(2, 2, &noise[..3], 80, Vec::new()).is_err());
	}
}
