//! ICNS (Apple icon image): an `icns` container of typed chunks (`ic07`–`ic14`,
//! `icp4`–`icp6`, `ic04`/`ic05` ARGB RLE, legacy 24-bit RLE RGB with 8-bit
//! masks `is32`/`il32`/`ih32`/`it32`, and legacy 1-, 4- and 8-bit bitmaps).
//! The largest decodable entry (PNG, JPEG 2000, ARGB RLE, legacy RLE/raw or
//! indexed) is shown.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// The PNG file signature.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
/// The JP2 box container signature.
const JP2_MAGIC: &[u8; 12] = b"\x00\x00\x00\x0cjP  \r\n\x87\n";
/// The raw JPEG 2000 codestream signature (`SOC` + `SIZ`).
const J2K_MAGIC: &[u8; 4] = b"\xff\x4f\xff\x51";

/// The classic Macintosh 4-bit system palette.
const MAC_PALETTE_4: [[u8; 3]; 16] = [
	[0xff, 0xff, 0xff],
	[0xfc, 0xf3, 0x05],
	[0xff, 0x64, 0x02],
	[0xdd, 0x08, 0x06],
	[0xf2, 0x08, 0x84],
	[0x46, 0x00, 0xa5],
	[0x00, 0x00, 0xd4],
	[0x02, 0xab, 0xea],
	[0x1f, 0xb7, 0x14],
	[0x00, 0x64, 0x11],
	[0x56, 0x2c, 0x05],
	[0x90, 0x71, 0x3a],
	[0xc0, 0xc0, 0xc0],
	[0x80, 0x80, 0x80],
	[0x40, 0x40, 0x40],
	[0x00, 0x00, 0x00],
];

/// A single entry of the classic Macintosh 8-bit system palette.
const fn mac_palette_8(index: u8) -> [u8; 3] {
	const CUBE: [u8; 6] = [0xff, 0xcc, 0x99, 0x66, 0x33, 0x00];
	const RAMP: [u8; 10] = [0xee, 0xdd, 0xbb, 0xaa, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
	match index {
		0..=214 => {
			let i = index as usize;
			[CUBE[i / 36], CUBE[(i / 6) % 6], CUBE[i % 6]]
		},
		215..=224 => [RAMP[(index - 215) as usize], 0, 0],
		225..=234 => [0, RAMP[(index - 225) as usize], 0],
		235..=244 => [0, 0, RAMP[(index - 235) as usize]],
		245..=254 => {
			let v = RAMP[(index - 245) as usize];
			[v, v, v]
		},
		255 => [0, 0, 0],
	}
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start like an ICNS container (`icns` magic and a
/// header-sized total length).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= 8 && bytes.starts_with(b"icns") && u32_be(bytes, 4).is_some_and(|n| n >= 8)
}

/// Whether `data` starts with a JPEG 2000 container or codestream signature.
fn is_jp2(data: &[u8]) -> bool {
	data.starts_with(JP2_MAGIC) || data.starts_with(J2K_MAGIC)
}

/// An iterator over complete `(ostype, payload)` chunks of an ICNS file.
struct Chunks<'a> {
	bytes: &'a [u8],
	at:    usize,
}

impl<'a> Chunks<'a> {
	fn new(bytes: &'a [u8]) -> Result<Self, Error> {
		if !sniff(bytes) {
			return Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")));
		}
		let declared = u32_be(bytes, 4).unwrap_or(0) as usize;
		Ok(Self { bytes: &bytes[..declared.min(bytes.len())], at: 8 })
	}
}

impl<'a> Iterator for Chunks<'a> {
	type Item = ([u8; 4], &'a [u8]);

	fn next(&mut self) -> Option<Self::Item> {
		let head = self.bytes.get(self.at..self.at.checked_add(8)?)?;
		let ostype = *head.first_chunk::<4>()?;
		let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
		if len < 8 {
			self.at = self.bytes.len();
			return None;
		}
		let next = self.at.checked_add(len)?;
		let payload = self.bytes.get(self.at + 8..next)?;
		self.at = next;
		Some((ostype, payload))
	}
}

/// Alpha masks discovered in the container, keyed by their icon size.
#[derive(Default)]
struct Masks<'a> {
	/// 16×16 8-bit alpha (`s8mk`).
	s8mk: Option<&'a [u8]>,
	/// 32×32 8-bit alpha (`l8mk`).
	l8mk: Option<&'a [u8]>,
	/// 48×48 8-bit alpha (`h8mk`).
	h8mk: Option<&'a [u8]>,
	/// 128×128 8-bit alpha (`t8mk`).
	t8mk: Option<&'a [u8]>,
	/// 16×12 1-bit alpha (`icm#` second half).
	icm1: Option<&'a [u8]>,
	/// 16×16 1-bit alpha (`ics#` second half).
	ics1: Option<&'a [u8]>,
	/// 32×32 1-bit alpha (`ICN#` second half).
	icn1: Option<&'a [u8]>,
	/// 48×48 1-bit alpha (`ich#` second half).
	ich1: Option<&'a [u8]>,
}

/// How a chosen ICNS entry stores its pixels.
enum Kind<'a> {
	/// Embedded PNG chunk.
	Png(&'a [u8]),
	/// Embedded JPEG 2000 chunk.
	Jp2(&'a [u8]),
	/// `ic04`/`ic05` 4-plane ARGB RLE (after the `b"ARGB"` header).
	ArgbRle(&'a [u8]),
	/// Legacy 24-bit RLE RGB (or uncompressed 32-bit `xRGB`) with optional mask.
	Rgb24 {
		data:            &'a [u8],
		has_zero_header: bool,
		mask8:           Option<&'a [u8]>,
		mask1:           Option<&'a [u8]>,
	},
	/// Legacy 8-bit indexed pixels with optional mask.
	Indexed8 { data: &'a [u8], mask8: Option<&'a [u8]>, mask1: Option<&'a [u8]> },
	/// Legacy 4-bit indexed pixels with optional 1-bit mask.
	Indexed4 { data: &'a [u8], mask1: Option<&'a [u8]> },
	/// Legacy 1-bit monochrome pixels with optional 1-bit mask.
	Mono1 { data: &'a [u8], mask1: Option<&'a [u8]> },
}

/// One decodable ICNS entry selected by size, then encoding quality.
struct Entry<'a> {
	width:   u32,
	height:  u32,
	quality: u8,
	kind:    Kind<'a>,
}

/// Picks the largest decodable entry in `bytes`.
fn pick(bytes: &[u8]) -> Result<Entry<'_>, Error> {
	let mut masks = Masks::default();
	for (ostype, payload) in Chunks::new(bytes)? {
		match &ostype {
			b"s8mk" if payload.len() == 16 * 16 => masks.s8mk = Some(payload),
			b"l8mk" if payload.len() == 32 * 32 => masks.l8mk = Some(payload),
			b"h8mk" if payload.len() == 48 * 48 => masks.h8mk = Some(payload),
			b"t8mk" if payload.len() == 128 * 128 => masks.t8mk = Some(payload),
			b"icm#" if payload.len() == 48 => masks.icm1 = Some(&payload[24..48]),
			b"ics#" if payload.len() == 64 => masks.ics1 = Some(&payload[32..64]),
			b"ICN#" if payload.len() == 256 => masks.icn1 = Some(&payload[128..256]),
			b"ich#" if payload.len() == 576 => masks.ich1 = Some(&payload[288..576]),
			_ => {},
		}
	}

	let mut best: Option<Entry<'_>> = None;
	for (ostype, payload) in Chunks::new(bytes)? {
		// Ignore container metadata and nested-variant chunks.
		if matches!(
			&ostype,
			b"TOC "
				| b"icnV"
				| b"name"
				| b"info"
				| b"sbtp"
				| b"slct"
				| b"tile"
				| b"over"
				| b"open"
				| b"drop"
				| b"odrp"
				| b"s8mk"
				| b"l8mk"
				| b"h8mk"
				| b"t8mk"
		) {
			continue;
		}
		if payload.is_empty() {
			continue;
		}
		let candidate = if payload.starts_with(PNG_MAGIC) {
			let Ok(png) = crate::info::read(Format::Png, payload) else {
				continue;
			};
			Some(Entry {
				width:   png.width,
				height:  png.height,
				quality: 5,
				kind:    Kind::Png(payload),
			})
		} else if is_jp2(payload) {
			let Ok(jp2) = crate::info::read(Format::Jp2, payload) else {
				continue;
			};
			Some(Entry {
				width:   jp2.width,
				height:  jp2.height,
				quality: 5,
				kind:    Kind::Jp2(payload),
			})
		} else {
			match &ostype {
				b"ic04" => payload.strip_prefix(b"ARGB").map(|data| Entry {
					width:   16,
					height:  16,
					quality: 4,
					kind:    Kind::ArgbRle(data),
				}),
				b"ic05" => payload.strip_prefix(b"ARGB").map(|data| Entry {
					width:   32,
					height:  32,
					quality: 4,
					kind:    Kind::ArgbRle(data),
				}),
				b"is32" | b"icp4" => Some(Entry {
					width:   16,
					height:  16,
					quality: 3,
					kind:    Kind::Rgb24 {
						data:            payload,
						has_zero_header: false,
						mask8:           masks.s8mk,
						mask1:           masks.ics1,
					},
				}),
				b"il32" | b"icp5" => Some(Entry {
					width:   32,
					height:  32,
					quality: 3,
					kind:    Kind::Rgb24 {
						data:            payload,
						has_zero_header: false,
						mask8:           masks.l8mk,
						mask1:           masks.icn1,
					},
				}),
				b"ih32" => Some(Entry {
					width:   48,
					height:  48,
					quality: 3,
					kind:    Kind::Rgb24 {
						data:            payload,
						has_zero_header: false,
						mask8:           masks.h8mk,
						mask1:           masks.ich1,
					},
				}),
				b"it32" => Some(Entry {
					width:   128,
					height:  128,
					quality: 3,
					kind:    Kind::Rgb24 {
						data:            payload,
						has_zero_header: true,
						mask8:           masks.t8mk,
						mask1:           None,
					},
				}),
				b"icm8" if payload.len() == 16 * 12 => Some(Entry {
					width:   16,
					height:  12,
					quality: 2,
					kind:    Kind::Indexed8 { data: payload, mask8: None, mask1: masks.icm1 },
				}),
				b"ics8" if payload.len() == 16 * 16 => Some(Entry {
					width:   16,
					height:  16,
					quality: 2,
					kind:    Kind::Indexed8 { data: payload, mask8: masks.s8mk, mask1: masks.ics1 },
				}),
				b"icl8" if payload.len() == 32 * 32 => Some(Entry {
					width:   32,
					height:  32,
					quality: 2,
					kind:    Kind::Indexed8 { data: payload, mask8: masks.l8mk, mask1: masks.icn1 },
				}),
				b"ich8" if payload.len() == 48 * 48 => Some(Entry {
					width:   48,
					height:  48,
					quality: 2,
					kind:    Kind::Indexed8 { data: payload, mask8: masks.h8mk, mask1: masks.ich1 },
				}),
				b"icm4" if payload.len() == 16 * 12 / 2 => Some(Entry {
					width:   16,
					height:  12,
					quality: 1,
					kind:    Kind::Indexed4 { data: payload, mask1: masks.icm1 },
				}),
				b"ics4" if payload.len() == 16 * 16 / 2 => Some(Entry {
					width:   16,
					height:  16,
					quality: 1,
					kind:    Kind::Indexed4 { data: payload, mask1: masks.ics1 },
				}),
				b"icl4" if payload.len() == 32 * 32 / 2 => Some(Entry {
					width:   32,
					height:  32,
					quality: 1,
					kind:    Kind::Indexed4 { data: payload, mask1: masks.icn1 },
				}),
				b"ich4" if payload.len() == 48 * 48 / 2 => Some(Entry {
					width:   48,
					height:  48,
					quality: 1,
					kind:    Kind::Indexed4 { data: payload, mask1: masks.ich1 },
				}),
				b"icm#" if payload.len() == 48 => Some(Entry {
					width:   16,
					height:  12,
					quality: 0,
					kind:    Kind::Mono1 { data: &payload[..24], mask1: Some(&payload[24..48]) },
				}),
				b"ics#" if payload.len() == 64 => Some(Entry {
					width:   16,
					height:  16,
					quality: 0,
					kind:    Kind::Mono1 { data: &payload[..32], mask1: Some(&payload[32..64]) },
				}),
				b"ICN#" if payload.len() == 256 => Some(Entry {
					width:   32,
					height:  32,
					quality: 0,
					kind:    Kind::Mono1 { data: &payload[..128], mask1: Some(&payload[128..256]) },
				}),
				b"ich#" if payload.len() == 576 => Some(Entry {
					width:   48,
					height:  48,
					quality: 0,
					kind:    Kind::Mono1 { data: &payload[..288], mask1: Some(&payload[288..576]) },
				}),
				b"ICON" if payload.len() == 128 => Some(Entry {
					width:   32,
					height:  32,
					quality: 0,
					kind:    Kind::Mono1 { data: payload, mask1: None },
				}),
				_ => None,
			}
		};
		let Some(entry) = candidate else {
			continue;
		};
		let better = best.as_ref().is_none_or(|b| {
			let area = |e: &Entry<'_>| u64::from(e.width) * u64::from(e.height);
			(area(&entry), entry.quality) > (area(b), b.quality)
		});
		if better {
			best = Some(entry);
		}
	}
	best.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_icon_has_no_images")))
}

/// Decodes an ICNS `PackBits`-like run-length stream into `expected` bytes:
/// flag `< 128` copies `flag + 1` literals, flag `>= 128` repeats the next
/// byte `flag - 125` times.
fn decode_rle(src: &[u8], expected: usize) -> Result<Vec<u8>, Error> {
	let mut out = Vec::with_capacity(expected);
	let mut at = 0;
	while out.len() < expected {
		let Some(&flag) = src.get(at) else {
			return Err(malformed(aiden_i18n::tr!("error.the_pixels_do_not_fill_the_image")));
		};
		at += 1;
		if flag < 128 {
			let count = usize::from(flag) + 1;
			let Some(lit) = src.get(at..at.saturating_add(count)) else {
				return Err(malformed(aiden_i18n::tr!("error.the_pixels_do_not_fill_the_image")));
			};
			if out.len() + count > expected {
				return Err(malformed(aiden_i18n::tr!(
					"error.decoded_pixels_do_not_match_the_image_size"
				)));
			}
			out.extend_from_slice(lit);
			at += count;
		} else {
			let count = usize::from(flag) - 125;
			let Some(&val) = src.get(at) else {
				return Err(malformed(aiden_i18n::tr!("error.the_pixels_do_not_fill_the_image")));
			};
			at += 1;
			if out.len() + count > expected {
				return Err(malformed(aiden_i18n::tr!(
					"error.decoded_pixels_do_not_match_the_image_size"
				)));
			}
			out.resize(out.len() + count, val);
		}
	}
	Ok(out)
}

/// Reads the alpha value for pixel `i` from an 8-bit mask, 1-bit mask, or
/// opaque fallback.
const fn alpha_at(i: usize, mask8: Option<&[u8]>, mask1: Option<&[u8]>) -> u8 {
	if let Some(m8) = mask8 {
		m8[i]
	} else if let Some(m1) = mask1 {
		if (m1[i / 8] >> (7 - (i % 8))) & 1 != 0 {
			255
		} else {
			0
		}
	} else {
		255
	}
}

/// An ICNS container's metadata: its largest decodable entry's.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let entry = pick(bytes)?;
	match entry.kind {
		Kind::Png(data) => Ok(Info { format: Format::Icns, ..crate::info::read(Format::Png, data)? }),
		Kind::Jp2(data) => Ok(Info { format: Format::Icns, ..crate::info::read(Format::Jp2, data)? }),
		Kind::ArgbRle(_) => Ok(still(Format::Icns, entry.width, entry.height, 8, ColorType::Rgba)),
		Kind::Rgb24 { mask8, mask1, .. } => {
			let color = if mask8.is_some() || mask1.is_some() {
				ColorType::Rgba
			} else {
				ColorType::Rgb
			};
			Ok(still(Format::Icns, entry.width, entry.height, 8, color))
		},
		Kind::Indexed8 { .. } => {
			Ok(still(Format::Icns, entry.width, entry.height, 8, ColorType::Indexed))
		},
		Kind::Indexed4 { .. } => {
			Ok(still(Format::Icns, entry.width, entry.height, 4, ColorType::Indexed))
		},
		Kind::Mono1 { .. } => {
			Ok(still(Format::Icns, entry.width, entry.height, 1, ColorType::Indexed))
		},
	}
}

/// Decodes the largest decodable entry of an ICNS container.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let entry = pick(bytes)?;
	let (width, height) = admit(entry.width as usize, entry.height as usize, limits)?;
	tracing::trace!(width, height, quality = entry.quality, "icns entry");
	match entry.kind {
		Kind::Png(data) => crate::decode(Format::Png, data, limits),
		Kind::Jp2(data) => crate::decode(Format::Jp2, data, limits),
		Kind::ArgbRle(data) => {
			let n = width as usize * height as usize;
			let planes = decode_rle(data, 4 * n)?;
			let (a, rest) = planes.split_at(n);
			let (r, rest) = rest.split_at(n);
			let (g, b) = rest.split_at(n);
			let pixels = (0..n).map(|i| Rgba8::new(r[i], g[i], b[i], a[i])).collect();
			Ok(Bitmap { width, height, pixels })
		},
		Kind::Rgb24 { data, has_zero_header, mask8, mask1 } => {
			let n = width as usize * height as usize;
			let pixels = if has_zero_header {
				if let Some(rle) = data.strip_prefix(&[0, 0, 0, 0]) {
					match decode_rle(rle, 3 * n) {
						Ok(planes) => rgb_planes_to_rgba(&planes, n, mask8, mask1),
						Err(_) if data.len() == 4 * n => xrgb_to_rgba(data, n, mask8, mask1),
						Err(err) => return Err(err),
					}
				} else if data.len() == 4 * n {
					xrgb_to_rgba(data, n, mask8, mask1)
				} else {
					let planes = decode_rle(data, 3 * n)?;
					rgb_planes_to_rgba(&planes, n, mask8, mask1)
				}
			} else if data.len() == 4 * n {
				xrgb_to_rgba(data, n, mask8, mask1)
			} else {
				let planes = decode_rle(data, 3 * n)?;
				rgb_planes_to_rgba(&planes, n, mask8, mask1)
			};
			Ok(Bitmap { width, height, pixels })
		},
		Kind::Indexed8 { data, mask8, mask1 } => {
			let pixels = data
				.iter()
				.enumerate()
				.map(|(i, &idx)| {
					let [r, g, b] = mac_palette_8(idx);
					Rgba8::new(r, g, b, alpha_at(i, mask8, mask1))
				})
				.collect();
			Ok(Bitmap { width, height, pixels })
		},
		Kind::Indexed4 { data, mask1 } => {
			let n = width as usize * height as usize;
			let mut pixels = Vec::with_capacity(n);
			for (j, &byte) in data.iter().enumerate() {
				let hi = MAC_PALETTE_4[usize::from(byte >> 4)];
				let lo = MAC_PALETTE_4[usize::from(byte & 0x0f)];
				pixels.push(Rgba8::new(hi[0], hi[1], hi[2], alpha_at(j * 2, None, mask1)));
				pixels.push(Rgba8::new(lo[0], lo[1], lo[2], alpha_at(j * 2 + 1, None, mask1)));
			}
			Ok(Bitmap { width, height, pixels })
		},
		Kind::Mono1 { data, mask1 } => {
			let n = width as usize * height as usize;
			let pixels = (0..n)
				.map(|i| {
					let c = if (data[i / 8] >> (7 - (i % 8))) & 1 != 0 {
						0
					} else {
						255
					};
					Rgba8::new(c, c, c, alpha_at(i, None, mask1))
				})
				.collect();
			Ok(Bitmap { width, height, pixels })
		},
	}
}

fn rgb_planes_to_rgba(
	planes: &[u8],
	n: usize,
	mask8: Option<&[u8]>,
	mask1: Option<&[u8]>,
) -> Vec<Rgba8> {
	let (r, rest) = planes.split_at(n);
	let (g, b) = rest.split_at(n);
	(0..n)
		.map(|i| Rgba8::new(r[i], g[i], b[i], alpha_at(i, mask8, mask1)))
		.collect()
}

fn xrgb_to_rgba(data: &[u8], n: usize, mask8: Option<&[u8]>, mask1: Option<&[u8]>) -> Vec<Rgba8> {
	data
		.as_chunks::<4>()
		.0
		.iter()
		.take(n)
		.enumerate()
		.map(|(i, &[_, r, g, b])| Rgba8::new(r, g, b, alpha_at(i, mask8, mask1)))
		.collect()
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use crate::{ColorType, Error, Format, Limits, decode, encode_png, info};

	fn icns(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
		let total: usize = 8 + chunks.iter().map(|(_, d)| 8 + d.len()).sum::<usize>();
		let mut out = Vec::with_capacity(total);
		out.extend_from_slice(b"icns");
		out.extend_from_slice(&(total as u32).to_be_bytes());
		for (ostype, data) in chunks {
			out.extend_from_slice(*ostype);
			out.extend_from_slice(&((8 + data.len()) as u32).to_be_bytes());
			out.extend_from_slice(data);
		}
		out
	}

	/// Encodes `src` with ICNS run-length encoding (repeat runs of 3..=130,
	/// literals of 1..=128).
	fn rle_encode(src: &[u8]) -> Vec<u8> {
		let mut out = Vec::new();
		let mut i = 0;
		while i < src.len() {
			let mut run = 1;
			while i + run < src.len() && run < 130 && src[i + run] == src[i] {
				run += 1;
			}
			if run >= 3 {
				out.push((run + 125) as u8);
				out.push(src[i]);
				i += run;
			} else {
				let start = i;
				while i < src.len() && i - start < 128 {
					if i + 2 < src.len() && src[i] == src[i + 1] && src[i] == src[i + 2] {
						break;
					}
					i += 1;
				}
				out.push((i - start - 1) as u8);
				out.extend_from_slice(&src[start..i]);
			}
		}
		out
	}

	#[test]
	fn picks_largest_png_and_skips_jp2() {
		let mut small = Vec::new();
		encode_png(16, 16, &[Rgba8::new(10, 20, 30, 255); 256], &mut small).unwrap();
		let mut big = Vec::new();
		encode_png(32, 32, &[Rgba8::new(200, 100, 50, 128); 1024], &mut big).unwrap();
		let jp2 = b"\x00\x00\x00\x0cjP  \r\n\x87\n\0\0\0\0";
		let file = icns(&[(b"icp4", &small), (b"ic09", jp2), (b"ic11", &big)]);
		assert_eq!(Format::sniff(&file), Some(Format::Icns));
		let meta = info(&file).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Icns, 32, 32));
		let bitmap = decode(Format::Icns, &file, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (32, 32));
		assert_eq!(bitmap.pixels[0], Rgba8::new(200, 100, 50, 128));
		assert_eq!(bitmap.pixels[1023], Rgba8::new(200, 100, 50, 128));
	}

	#[test]
	fn legacy_rle_it32_and_is32_with_8bit_masks() {
		// is32 (16×16) with s8mk
		let n = 16 * 16;
		let r: Vec<u8> = (0..n).map(|i| (i % 256) as u8).collect();
		let g = vec![0x42u8; n];
		let b: Vec<u8> = (0..n).map(|i| (255 - i) as u8).collect();
		let mask: Vec<u8> = (0..n).map(|i| if i % 2 == 0 { 255 } else { 64 }).collect();
		let mut is32_rle = rle_encode(&r);
		is32_rle.extend(rle_encode(&g));
		is32_rle.extend(rle_encode(&b));
		let file = icns(&[(b"is32", &is32_rle), (b"s8mk", &mask)]);
		let meta = info(&file).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.color),
			(Format::Icns, 16, 16, ColorType::Rgba)
		);
		let bitmap = decode(Format::Icns, &file, Limits::NONE).unwrap();
		for i in 0..n {
			assert_eq!(bitmap.pixels[i], Rgba8::new(r[i], g[i], b[i], mask[i]), "px {i}");
		}

		// it32 (128×128) has a leading 4-byte zero header before the RLE planes.
		let tn = 128 * 128;
		let mut it32_data = vec![0, 0, 0, 0];
		it32_data.extend(rle_encode(&vec![11; tn]));
		it32_data.extend(rle_encode(&vec![22; tn]));
		it32_data.extend(rle_encode(&vec![33; tn]));
		let t8mk = vec![199u8; tn];
		let big_file = icns(&[(b"it32", &it32_data), (b"t8mk", &t8mk)]);
		let big = decode(Format::Icns, &big_file, Limits::NONE).unwrap();
		assert_eq!((big.width, big.height), (128, 128));
		assert_eq!(big.pixels[0], Rgba8::new(11, 22, 33, 199));
		assert_eq!(big.pixels[tn - 1], Rgba8::new(11, 22, 33, 199));
	}

	#[test]
	fn argb_rle_ic04_decodes_all_four_planes() {
		let n = 16 * 16;
		let mut payload = b"ARGB".to_vec();
		payload.extend(rle_encode(&vec![128; n])); // A
		payload.extend(rle_encode(&vec![240; n])); // R
		payload.extend(rle_encode(&vec![15; n])); // G
		payload.extend(rle_encode(&vec![99; n])); // B
		let file = icns(&[(b"ic04", &payload)]);
		let meta = info(&file).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.color),
			(Format::Icns, 16, 16, ColorType::Rgba)
		);
		let bitmap = decode(Format::Icns, &file, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, vec![Rgba8::new(240, 15, 99, 128); n]);
	}

	#[test]
	fn legacy_uncompressed_and_indexed_fallbacks() {
		// Uncompressed 32-bit xRGB in is32 without a mask (opaque).
		let mut raw = Vec::with_capacity(16 * 16 * 4);
		for _ in 0..256 {
			raw.extend_from_slice(&[0, 12, 34, 56]);
		}
		let raw_file = icns(&[(b"is32", &raw)]);
		let bitmap = decode(Format::Icns, &raw_file, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels[0], Rgba8::new(12, 34, 56, 255));

		// 1-bit monochrome with 1-bit mask (ics#): top-left pixel black+opaque,
		// second pixel white+transparent.
		let mut mono = vec![0u8; 64];
		mono[0] = 0b1000_0000; // image: pixel 0 black, rest white
		mono[32] = 0b1000_0000; // mask: pixel 0 opaque, rest transparent
		let mono_file = icns(&[(b"ics#", &mono)]);
		let bitmap = decode(Format::Icns, &mono_file, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (16, 16));
		assert_eq!(bitmap.pixels[0], Rgba8::new(0, 0, 0, 255));
		assert_eq!(bitmap.pixels[1], Rgba8::new(255, 255, 255, 0));

		// 4-bit indexed (ics4): index 0 = white, index 15 = black.
		let mut idx4 = vec![0x0fu8; 128];
		idx4[0] = 0x0f;
		let idx4_file = icns(&[(b"ics4", &idx4)]);
		let bitmap = decode(Format::Icns, &idx4_file, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels[0], Rgba8::new(255, 255, 255, 255));
		assert_eq!(bitmap.pixels[1], Rgba8::new(0, 0, 0, 255));

		// 8-bit indexed (ics8): index 0 = white, index 255 = black.
		let mut idx8 = vec![0u8; 256];
		idx8[1] = 255;
		let idx8_file = icns(&[(b"ics8", &idx8)]);
		let bitmap = decode(Format::Icns, &idx8_file, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels[0], Rgba8::new(255, 255, 255, 255));
		assert_eq!(bitmap.pixels[1], Rgba8::new(0, 0, 0, 255));
	}

	#[test]
	fn rejects_limits_truncation_zero_dimensions_and_wrong_magic() {
		let mut png = Vec::new();
		encode_png(32, 32, &[Rgba8::new(1, 2, 3, 255); 1024], &mut png).unwrap();
		let file = icns(&[(b"ic11", &png)]);

		// Limits checked before decoding.
		assert_eq!(
			decode(Format::Icns, &file, Limits { side: 16, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode(Format::Icns, &file, Limits { pixels: 500, ..Limits::NONE }),
			Err(Error::TooLarge)
		);

		// Truncated at every byte boundary fails safely without panicking.
		for cut in 0..file.len() {
			assert!(decode(Format::Icns, &file[..cut], Limits::NONE).is_err(), "cut {cut}");
		}

		// Wrong magic and empty container.
		assert_eq!(Format::sniff(b"not-icns"), None);
		assert!(decode(Format::Icns, b"not-icns", Limits::NONE).is_err());
		assert!(decode(Format::Icns, &icns(&[]), Limits::NONE).is_err());

		// Embedded PNG with zero width in IHDR is rejected.
		let mut zero_png = png.clone();
		zero_png[16..20].copy_from_slice(&0u32.to_be_bytes());
		let zero_file = icns(&[(b"ic11", &zero_png)]);
		assert!(decode(Format::Icns, &zero_file, Limits::NONE).is_err());
	}
}
