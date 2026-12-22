//! TGA (Truevision Targa): color-mapped, true-color and grayscale images,
//! uncompressed or run-length encoded (types 1, 2, 3, 9, 10, 11), at 8, 15,
//! 16, 24 and 32 bits per pixel, stored from any corner. A TGA 2.0 footer
//! (the only magic number the format has) and its extension area are read
//! for the alpha channel's meaning.
//!
//! Alpha follows what tools mean rather than the header's alpha bit count,
//! which many writers leave wrong: the extension area's attribute type
//! decides when present (none, ignored, useful or premultiplied), and
//! otherwise an alpha channel that is zero everywhere is taken as unused, as
//! viewers do.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The TGA 2.0 footer's signature, at the very end of the file.
const SIGNATURE: &[u8; 18] = b"TRUEVISION-XFILE.\0";
/// The header's size.
const HEADER: usize = 18;
/// The footer's size.
const FOOTER: usize = 26;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` end with a TGA 2.0 footer over a plausible header (TGA
/// files without the footer have no magic number:
/// [`Format::from_extension`] names them).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= HEADER + FOOTER && bytes.ends_with(SIGNATURE) && Header::read(bytes).is_ok()
}

/// How texels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
	/// Indices into the color map.
	Mapped,
	/// Direct BGR(A) color.
	True,
	/// Gray, with alpha at 16 bits.
	Gray,
}

/// The fixed header and where the parts after it lie.
#[derive(Clone, Copy, Debug)]
struct Header {
	kind:       Kind,
	rle:        bool,
	width:      usize,
	height:     usize,
	/// Bits per stored pixel.
	depth:      u8,
	/// The descriptor's alpha bit count.
	alpha_bits: u8,
	right_left: bool,
	top_down:   bool,
	/// The first color map entry's index.
	map_first:  usize,
	/// Bits per color map entry.
	map_depth:  u8,
	/// Where the color map starts.
	map_at:     usize,
	/// Where the pixel data starts.
	data_at:    usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = bytes
			.get(..HEADER)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_header")))?;
		let (id_len, map_type, image_type) = (head[0], head[1], head[2]);
		let (kind, rle) = match image_type {
			1 => (Kind::Mapped, false),
			2 => (Kind::True, false),
			3 => (Kind::Gray, false),
			9 => (Kind::Mapped, true),
			10 => (Kind::True, true),
			11 => (Kind::Gray, true),
			0 => return Err(malformed(aiden_i18n::tr!("error.the_tga_holds_no_image"))),
			other => {
				return Err(malformed(aiden_i18n::tr!(
					"error.unsupported_tga_image_type",
					other = other.to_string()
				)));
			},
		};
		if map_type > 1 || (kind == Kind::Mapped && map_type != 1) {
			return Err(malformed(aiden_i18n::tr!("error.invalid_tga_color_map_type")));
		}
		let field = |at| usize::from(u16_at(head, at).unwrap_or(0));
		let (map_first, map_len, map_depth) = (field(3), field(5), head[7]);
		let (width, height, depth, descriptor) = (field(12), field(14), head[16], head[17]);
		let depth_ok = match kind {
			Kind::Mapped => matches!(depth, 8 | 16),
			Kind::True => matches!(depth, 15 | 16 | 24 | 32),
			Kind::Gray => matches!(depth, 8 | 16),
		};
		if !depth_ok {
			return Err(malformed(aiden_i18n::tr!(
				"error.unsupported_tga_pixel_depth",
				depth = depth.to_string()
			)));
		}
		let map_bytes = if map_type == 1 {
			if !matches!(map_depth, 15 | 16 | 24 | 32) {
				return Err(malformed(aiden_i18n::tr!(
					"error.unsupported_tga_color_map_depth",
					map_depth = map_depth.to_string()
				)));
			}
			map_len * usize::from(map_depth.div_ceil(8))
		} else {
			0
		};
		let map_at = HEADER + usize::from(id_len);
		Ok(Self {
			kind,
			rle,
			width,
			height,
			depth,
			alpha_bits: descriptor & 0x0f,
			right_left: descriptor & 0x10 != 0,
			top_down: descriptor & 0x20 != 0,
			map_first,
			map_depth,
			map_at,
			data_at: map_at + map_bytes,
		})
	}

	/// Whether stored pixels carry an alpha value.
	const fn has_alpha(&self) -> bool {
		match self.kind {
			Kind::Mapped => self.map_depth == 32 || (self.map_depth == 16 && self.alpha_bits > 0),
			Kind::True => self.depth == 32 || (self.depth == 16 && self.alpha_bits > 0),
			Kind::Gray => self.depth == 16,
		}
	}
}

/// What the TGA 2.0 extension area says about alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attributes {
	/// No extension area, or it does not say.
	Unknown,
	/// Alpha is absent or meaningless (types 0–2).
	Ignore,
	/// Straight alpha (type 3).
	Straight,
	/// Premultiplied alpha (type 4).
	Premultiplied,
}

/// The extension area's attribute type, when the file has a TGA 2.0 footer
/// pointing at a complete one.
fn attributes(bytes: &[u8]) -> Attributes {
	if bytes.len() < HEADER + FOOTER || !bytes.ends_with(SIGNATURE) {
		return Attributes::Unknown;
	}
	let footer = bytes.len() - FOOTER;
	let Some(offset) = u32_at(bytes, footer)
		.map(|o| o as usize)
		.filter(|&o| o >= HEADER)
	else {
		return Attributes::Unknown;
	};
	// The area's own size field is 495 for TGA 2.0; its byte 494 is the type.
	if u16_at(bytes, offset) != Some(495) {
		return Attributes::Unknown;
	}
	match offset.checked_add(494).and_then(|at| bytes.get(at)) {
		Some(0..=2) => Attributes::Ignore,
		Some(3) => Attributes::Straight,
		Some(4) => Attributes::Premultiplied,
		_ => Attributes::Unknown,
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let alpha = header.has_alpha() && attributes(bytes) != Attributes::Ignore;
	let (depth, color) = match header.kind {
		Kind::Mapped => (header.depth, ColorType::Indexed),
		Kind::Gray if header.depth == 16 => (8, ColorType::GrayAlpha),
		Kind::Gray => (8, ColorType::Gray),
		Kind::True if header.depth <= 16 => (
			5,
			if alpha {
				ColorType::Rgba
			} else {
				ColorType::Rgb
			},
		),
		Kind::True => (
			8,
			if alpha {
				ColorType::Rgba
			} else {
				ColorType::Rgb
			},
		),
	};
	let side = |size: usize| u32::try_from(size).unwrap_or(u32::MAX);
	Ok(still(Format::Tga, side(header.width), side(header.height), depth, color))
}

/// A 15/16-bit `ARRRRRGG GGGBBBBB` texel; the top bit is alpha when `alpha`.
const fn rgb555(value: u16, alpha: bool) -> Rgba8 {
	/// The low five bits of `v` widened to eight.
	const fn five(v: u16) -> u8 {
		let v = (v & 0x1f) as u8;
		(v << 3) | (v >> 2)
	}
	let a = if !alpha || value & 0x8000 != 0 {
		255
	} else {
		0
	};
	Rgba8([five(value >> 10), five(value >> 5), five(value), a])
}

/// A color map entry or true-color texel of `depth` bits stored as `bytes`.
const fn color(bytes: &[u8], depth: u8, alpha: bool) -> Rgba8 {
	match (depth, bytes) {
		(15 | 16, &[lo, hi, ..]) => rgb555(u16::from_le_bytes([lo, hi]), depth == 16 && alpha),
		(24, &[b, g, r, ..]) => Rgba8([r, g, b, 255]),
		(32, &[b, g, r, a, ..]) => Rgba8([r, g, b, a]),
		_ => Rgba8([0, 0, 0, 255]),
	}
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width, header.height, limits)?;
	let attributes = attributes(bytes);
	let alpha_bit = header.alpha_bits > 0;
	let palette: Vec<Rgba8> = if header.kind == Kind::Mapped {
		let entry = usize::from(header.map_depth.div_ceil(8));
		let map = bytes
			.get(header.map_at..header.data_at)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_color_map")))?;
		map.chunks_exact(entry)
			.map(|e| color(e, header.map_depth, alpha_bit))
			.collect()
	} else {
		Vec::new()
	};
	let texel = |px: &[u8]| -> Rgba8 {
		match header.kind {
			Kind::Mapped => {
				let index = match *px {
					[i] => usize::from(i),
					[lo, hi] => usize::from(u16::from_le_bytes([lo, hi])),
					_ => 0,
				};
				index
					.checked_sub(header.map_first)
					.and_then(|i| palette.get(i))
					.copied()
					.unwrap_or(Rgba8([0, 0, 0, 255]))
			},
			Kind::True => color(px, header.depth, alpha_bit),
			Kind::Gray => match *px {
				[l, a] => Rgba8([l, l, l, a]),
				[l, ..] => Rgba8([l, l, l, 255]),
				_ => Rgba8([0, 0, 0, 255]),
			},
		}
	};
	let size = usize::from(header.depth.div_ceil(8));
	let count = header.width * header.height;
	let data = bytes
		.get(header.data_at..)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_image_data")))?;
	let mut pixels = Vec::with_capacity(count);
	if header.rle {
		let mut at = 0;
		while pixels.len() < count {
			let &packet = data
				.get(at)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_image_data")))?;
			at += 1;
			let run = usize::from(packet & 0x7f) + 1;
			let run = run.min(count - pixels.len());
			if packet & 0x80 != 0 {
				let px = data
					.get(at..at + size)
					.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_image_data")))?;
				at += size;
				let px = texel(px);
				pixels.extend(std::iter::repeat_n(px, run));
			} else {
				let raw = data
					.get(at..at + run * size)
					.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_image_data")))?;
				at += run * size;
				pixels.extend(raw.chunks_exact(size).map(texel));
			}
		}
	} else {
		let raw = data
			.get(..count * size)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tga_image_data")))?;
		pixels.extend(raw.chunks_exact(size).map(texel));
	}
	let has_alpha = header.has_alpha();
	match attributes {
		_ if !has_alpha => {},
		Attributes::Ignore => opaque(&mut pixels),
		Attributes::Premultiplied => {
			for px in &mut pixels {
				*px = aiden_color::PremulRgba8(px.0).unpremultiply();
			}
		},
		Attributes::Straight => {},
		Attributes::Unknown => {
			if pixels.iter().all(|px| px.0[3] == 0) {
				opaque(&mut pixels);
			}
		},
	}
	let w = header.width;
	if header.right_left {
		for row in pixels.chunks_exact_mut(w) {
			row.reverse();
		}
	}
	if !header.top_down {
		let half = header.height / 2;
		let (top, bottom) = pixels.split_at_mut(half * w);
		let bottom_rows = bottom.len() / w;
		for (y, row) in top.chunks_exact_mut(w).enumerate() {
			let mirror = bottom_rows - 1 - y;
			row.swap_with_slice(&mut bottom[mirror * w..(mirror + 1) * w]);
		}
	}
	Ok(Bitmap { width, height, pixels })
}

/// Makes every pixel opaque.
fn opaque(pixels: &mut [Rgba8]) {
	for px in pixels {
		px.0[3] = 255;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	/// A TGA file: header fields, color map, pixel data, optional footer
	/// with an extension area of attribute type `extension`.
	struct Tga {
		image_type: u8,
		width:      u16,
		height:     u16,
		depth:      u8,
		descriptor: u8,
		map:        Option<(u16, u8, Vec<u8>)>,
		data:       Vec<u8>,
		extension:  Option<u8>,
	}

	impl Tga {
		fn new(image_type: u8, (width, height): (u16, u16), depth: u8, data: &[u8]) -> Self {
			Self {
				image_type,
				width,
				height,
				depth,
				descriptor: 0,
				map: None,
				data: data.to_vec(),
				extension: None,
			}
		}

		fn bytes(&self) -> Vec<u8> {
			let id = b"id";
			let mut out = vec![id.len() as u8, u8::from(self.map.is_some()), self.image_type];
			let (first, map_depth, map) = self.map.clone().unwrap_or((0, 0, Vec::new()));
			let entries = if map_depth == 0 {
				0
			} else {
				map.len() / usize::from(map_depth.div_ceil(8))
			};
			out.extend(first.to_le_bytes());
			out.extend((entries as u16).to_le_bytes());
			out.push(map_depth);
			out.extend([0; 4]);
			out.extend(self.width.to_le_bytes());
			out.extend(self.height.to_le_bytes());
			out.extend([self.depth, self.descriptor]);
			out.extend(id);
			out.extend(&map);
			out.extend(&self.data);
			if let Some(kind) = self.extension {
				let offset = out.len() as u32;
				let mut area = vec![0; 495];
				area[..2].copy_from_slice(&495u16.to_le_bytes());
				area[494] = kind;
				out.extend(area);
				out.extend(offset.to_le_bytes());
				out.extend([0; 4]);
				out.extend(SIGNATURE);
			}
			out
		}
	}

	fn pixels(file: &Tga) -> Vec<Rgba8> {
		decode(Format::Tga, &file.bytes(), Limits::NONE)
			.unwrap()
			.pixels
	}

	const R: Rgba8 = Rgba8([255, 0, 0, 255]);
	const G: Rgba8 = Rgba8([0, 255, 0, 255]);
	const B: Rgba8 = Rgba8([0, 0, 255, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);

	#[test]
	fn true_color_depths_and_origins() {
		// Bottom-up by default: the first stored row is the bottom one.
		let bgr = [0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255];
		assert_eq!(pixels(&Tga::new(2, (2, 2), 24, &bgr)), [B, W, R, G]);
		let mut top = Tga::new(2, (2, 2), 24, &bgr);
		top.descriptor = 0x20;
		assert_eq!(pixels(&top), [R, G, B, W]);
		top.descriptor = 0x30;
		assert_eq!(pixels(&top), [G, R, W, B]);
		let mut right = Tga::new(2, (2, 2), 24, &bgr);
		right.descriptor = 0x10;
		assert_eq!(pixels(&right), [W, B, G, R]);
		// 32-bit with straight alpha; 16-bit with and without the alpha bit.
		let mut bgra = Tga::new(2, (1, 1), 32, &[10, 20, 30, 40]);
		bgra.descriptor = 8;
		assert_eq!(pixels(&bgra), [Rgba8([30, 20, 10, 40])]);
		let red16 = 0x7c00u16.to_le_bytes();
		let mut alpha16 = Tga::new(2, (2, 1), 16, &[red16, 0xfc00u16.to_le_bytes()].concat());
		alpha16.descriptor = 1;
		assert_eq!(pixels(&alpha16), [Rgba8([255, 0, 0, 0]), R]);
		assert_eq!(pixels(&Tga::new(2, (1, 1), 15, &red16)), [R]);
		assert_eq!(pixels(&Tga::new(2, (1, 1), 16, &red16)), [R]);
	}

	#[test]
	fn mapped_and_gray() {
		let mut mapped = Tga::new(1, (3, 1), 8, &[5, 6, 9]);
		mapped.descriptor = 0x20;
		mapped.map = Some((5, 24, vec![0, 0, 255, 255, 0, 0]));
		// Index 9 lies past the map: black.
		assert_eq!(pixels(&mapped), [R, B, Rgba8([0, 0, 0, 255])]);
		let mut wide = Tga::new(1, (1, 1), 16, &[1, 0]);
		wide.map = Some((
			0,
			16,
			[0u16, 0x03e0]
				.iter()
				.flat_map(|v| v.to_le_bytes())
				.collect(),
		));
		assert_eq!(pixels(&wide), [G]);
		let mut gray = Tga::new(3, (2, 1), 8, &[0, 200]);
		gray.descriptor = 0x20;
		assert_eq!(pixels(&gray), [Rgba8([0, 0, 0, 255]), Rgba8([200, 200, 200, 255])]);
		let gray_alpha = Tga::new(3, (1, 1), 16, &[90, 30]);
		assert_eq!(pixels(&gray_alpha), [Rgba8([90, 90, 90, 30])]);
	}

	#[test]
	fn run_length_types() {
		// A run of 3 red crossing the row end, then 1 raw green.
		let rle = [0x82, 0, 0, 255, 0x00, 0, 255, 0];
		let mut file = Tga::new(10, (2, 2), 24, &rle);
		file.descriptor = 0x20;
		assert_eq!(pixels(&file), [R, R, R, G]);
		let mut mapped = Tga::new(9, (2, 1), 8, &[0x81, 1]);
		mapped.map = Some((0, 24, vec![0, 0, 0, 255, 0, 0]));
		assert_eq!(pixels(&mapped), [B, B]);
		let mut gray = Tga::new(11, (3, 1), 8, &[0x01, 7, 8, 0x80, 9]);
		gray.descriptor = 0x20;
		let px = |v| Rgba8([v, v, v, 255]);
		assert_eq!(pixels(&gray), [px(7), px(8), px(9)]);
	}

	#[test]
	fn alpha_follows_the_extension_area() {
		let texel = [10, 20, 30, 0];
		// No footer and zero alpha everywhere: opaque.
		assert_eq!(pixels(&Tga::new(2, (1, 1), 32, &texel)), [Rgba8([30, 20, 10, 255])]);
		let mut useful = Tga::new(2, (1, 1), 32, &texel);
		useful.extension = Some(3);
		assert_eq!(pixels(&useful), [Rgba8([30, 20, 10, 0])]);
		let mut ignored = Tga::new(2, (1, 1), 32, &[10, 20, 30, 7]);
		ignored.extension = Some(0);
		assert_eq!(pixels(&ignored), [Rgba8([30, 20, 10, 255])]);
		let mut premul = Tga::new(2, (1, 1), 32, &[0, 0, 64, 128]);
		premul.extension = Some(4);
		assert_eq!(pixels(&premul), [Rgba8([128, 0, 0, 128])]);
		assert!(sniff(&premul.bytes()));
		assert!(!sniff(&Tga::new(2, (1, 1), 32, &texel).bytes()));
		let meta = crate::info::read(Format::Tga, &useful.bytes()).unwrap();
		assert_eq!((meta.width, meta.height, meta.color), (1, 1, ColorType::Rgba));
	}

	#[test]
	fn malformed_input_errors() {
		let mut file = Tga::new(10, (4, 4), 24, &[0x8f, 1, 2, 3]);
		file.extension = Some(3);
		let bytes = file.bytes();
		assert!(decode(Format::Tga, &bytes, Limits::NONE).is_ok());
		for cut in 0..bytes.len() - FOOTER - 495 {
			assert!(decode(Format::Tga, &bytes[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert!(decode(Format::Tga, &Tga::new(2, (1, 1), 8, &[0]).bytes(), Limits::NONE).is_err());
		assert!(decode(Format::Tga, &Tga::new(2, (0, 1), 24, &[]).bytes(), Limits::NONE).is_err());
		assert!(
			decode(Format::Tga, &Tga::new(32, (1, 1), 24, &[0; 3]).bytes(), Limits::NONE).is_err()
		);
		assert_eq!(
			decode(Format::Tga, &bytes, Limits { side: 3, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
	}
}
