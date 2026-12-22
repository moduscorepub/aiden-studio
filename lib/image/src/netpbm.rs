//! Netpbm (`P1`–`P7`: PBM, PGM, PPM, PAM) and PFM (`PF`/`Pf` Portable
//! `FloatMap`).
//!
//! PBM (`P1`/`P4`) uses ink polarity (`1` is black, `0` is white), while PAM
//! (`P7`) `BLACKANDWHITE` uses sample polarity (`0` is black, `MAXVAL` is
//! white) per the Netpbm specification. PFM stores bottom-to-top rows of
//! IEEE-754 32-bit floats (negative scale = little-endian, positive =
//! big-endian) and is tone-mapped to sRGB RGBA8 by [`texture::tonemap`].

use aiden_color::{Rgba, Rgba8};

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed, texture,
};

/// The longest header scanned, in bytes.
const MAX_HEADER: usize = 1 << 16;

/// Whether `b` is Netpbm ASCII whitespace.
const fn is_ws(b: u8) -> bool {
	matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Advances `*at` past ASCII whitespace and `#` comments to end of line.
fn skip_ws_and_comments(buf: &[u8], at: &mut usize) {
	loop {
		while buf.get(*at).is_some_and(|&b| is_ws(b)) {
			*at += 1;
		}
		if buf.get(*at) == Some(&b'#') {
			*at += 1;
			while let Some(&b) = buf.get(*at) {
				*at += 1;
				if b == b'\n' || b == b'\r' {
					break;
				}
			}
		} else {
			break;
		}
	}
}

/// Reads the next whitespace- or `#`-delimited token after skipping whitespace
/// and comments.
fn next_token<'a>(buf: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
	skip_ws_and_comments(buf, at);
	let start = *at;
	while let Some(&b) = buf.get(*at) {
		if is_ws(b) || b == b'#' {
			break;
		}
		*at += 1;
	}
	(*at > start).then(|| &buf[start..*at])
}

/// Consumes the single whitespace byte (or `\r\n`, or an attached `#` comment
/// ending in a newline) that terminates a Netpbm/PFM header before raster data.
fn consume_single_ws(buf: &[u8], at: &mut usize) -> bool {
	if buf.get(*at) == Some(&b'#') {
		*at += 1;
		while let Some(&b) = buf.get(*at) {
			*at += 1;
			if b == b'\n' {
				return true;
			}
			if b == b'\r' {
				if buf.get(*at) == Some(&b'\n') {
					*at += 1;
				}
				return true;
			}
		}
		return false;
	}
	match buf.get(*at) {
		Some(&b'\r') => {
			*at += 1;
			if buf.get(*at) == Some(&b'\n') {
				*at += 1;
			}
			true
		},
		Some(&b) if is_ws(b) => {
			*at += 1;
			true
		},
		_ => false,
	}
}

/// Parses an unsigned ASCII decimal `u32`.
fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
	if bytes.is_empty() {
		return None;
	}
	let mut n = 0u32;
	for &b in bytes {
		if !b.is_ascii_digit() {
			return None;
		}
		n = n.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
	}
	Some(n)
}

/// Parses an unsigned ASCII decimal `u16`.
fn parse_u16_ascii(bytes: &[u8]) -> Option<u16> {
	u16::try_from(parse_u32_ascii(bytes)?).ok()
}

/// Scales a sample in `0..=maxval` (clamped if above) to 8 bits, rounded.
const fn scale_sample(value: u16, maxval: u16) -> u8 {
	let clamped = if value > maxval { maxval } else { value };
	if maxval == 255 {
		return clamped as u8;
	}
	let v = clamped as u32;
	let m = maxval as u32;
	((v * 255 + m / 2) / m) as u8
}

/// The Netpbm sub-format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NetpbmKind {
	PbmAscii,
	PgmAscii,
	PpmAscii,
	PbmBinary,
	PgmBinary,
	PpmBinary,
	Pam(PamTuple),
}

/// Supported PAM tuple layouts (`TUPLTYPE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PamTuple {
	Gray,
	GrayAlpha,
	Rgb,
	Rgba,
}

impl PamTuple {
	const fn channels(self) -> usize {
		match self {
			Self::Gray => 1,
			Self::GrayAlpha => 2,
			Self::Rgb => 3,
			Self::Rgba => 4,
		}
	}

	const fn color_type(self) -> ColorType {
		match self {
			Self::Gray => ColorType::Gray,
			Self::GrayAlpha => ColorType::GrayAlpha,
			Self::Rgb => ColorType::Rgb,
			Self::Rgba => ColorType::Rgba,
		}
	}
}

/// Parsed Netpbm (`P1`–`P7`) header.
#[derive(Clone, Copy, Debug)]
struct NetpbmHeader {
	kind:   NetpbmKind,
	width:  u32,
	height: u32,
	maxval: u16,
	data:   usize,
}

impl NetpbmHeader {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let bad = || malformed(aiden_i18n::tr!("error.invalid_netpbm_header"));
		let head = &bytes[..bytes.len().min(MAX_HEADER)];
		let Some(&[b'P', digit @ b'1'..=b'7', next]) = head.get(..3) else {
			return Err(bad());
		};
		if digit == b'7' {
			return Self::read_pam(head);
		}
		if !is_ws(next) && next != b'#' {
			return Err(bad());
		}
		let kind = match digit {
			b'1' => NetpbmKind::PbmAscii,
			b'2' => NetpbmKind::PgmAscii,
			b'3' => NetpbmKind::PpmAscii,
			b'4' => NetpbmKind::PbmBinary,
			b'5' => NetpbmKind::PgmBinary,
			_ => NetpbmKind::PpmBinary,
		};
		let mut at = 2;
		let width = next_token(head, &mut at)
			.and_then(parse_u32_ascii)
			.ok_or_else(bad)?;
		let height = next_token(head, &mut at)
			.and_then(parse_u32_ascii)
			.ok_or_else(bad)?;
		let maxval = if matches!(kind, NetpbmKind::PbmAscii | NetpbmKind::PbmBinary) {
			1
		} else {
			next_token(head, &mut at)
				.and_then(parse_u16_ascii)
				.filter(|&m| m >= 1)
				.ok_or_else(bad)?
		};
		if !consume_single_ws(head, &mut at) {
			return Err(bad());
		}
		Ok(Self { kind, width, height, maxval, data: at })
	}

	fn read_pam(head: &[u8]) -> Result<Self, Error> {
		let bad = || malformed(aiden_i18n::tr!("error.invalid_netpbm_header"));
		let first_end = head.iter().position(|&b| b == b'\n').ok_or_else(bad)?;
		let first_line = head[..first_end]
			.strip_suffix(b"\r")
			.unwrap_or(&head[..first_end]);
		if first_line.trim_ascii() != b"P7" {
			return Err(bad());
		}
		let mut at = first_end + 1;
		let mut width = None;
		let mut height = None;
		let mut depth = None;
		let mut maxval = None;
		let mut tupltype = String::new();
		let mut ended = false;
		while at < head.len() {
			let rest = &head[at..];
			let len = rest.iter().position(|&b| b == b'\n').ok_or_else(bad)?;
			let raw = &rest[..len];
			at += len + 1;
			let line = raw.strip_suffix(b"\r").unwrap_or(raw);
			if line.starts_with(b"#") || line.trim_ascii().is_empty() {
				continue;
			}
			let text = std::str::from_utf8(line).map_err(|_| bad())?;
			let trimmed = text.trim_ascii();
			if trimmed == "ENDHDR" {
				ended = true;
				break;
			}
			let split = trimmed
				.find(|c: char| c.is_ascii_whitespace())
				.ok_or_else(bad)?;
			let key = &trimmed[..split];
			let val = trimmed[split..].trim_ascii();
			match key {
				"WIDTH" => {
					if width.is_some() {
						return Err(bad());
					}
					width = Some(parse_u32_ascii(val.as_bytes()).ok_or_else(bad)?);
				},
				"HEIGHT" => {
					if height.is_some() {
						return Err(bad());
					}
					height = Some(parse_u32_ascii(val.as_bytes()).ok_or_else(bad)?);
				},
				"DEPTH" => {
					if depth.is_some() {
						return Err(bad());
					}
					depth = Some(parse_u32_ascii(val.as_bytes()).ok_or_else(bad)?);
				},
				"MAXVAL" => {
					if maxval.is_some() {
						return Err(bad());
					}
					maxval = Some(
						parse_u16_ascii(val.as_bytes())
							.filter(|&m| m >= 1)
							.ok_or_else(bad)?,
					);
				},
				"TUPLTYPE" => {
					if !val.is_empty() {
						if !tupltype.is_empty() {
							tupltype.push(' ');
						}
						tupltype.push_str(val);
					}
				},
				_ => return Err(bad()),
			}
		}
		if !ended {
			return Err(bad());
		}
		let (Some(width), Some(height), Some(depth), Some(maxval)) = (width, height, depth, maxval)
		else {
			return Err(bad());
		};
		let tuple = match (tupltype.as_str(), depth) {
			("BLACKANDWHITE" | "GRAYSCALE" | "", 1) => PamTuple::Gray,
			("BLACKANDWHITE_ALPHA" | "GRAYSCALE_ALPHA" | "", 2) => PamTuple::GrayAlpha,
			("RGB" | "", 3) => PamTuple::Rgb,
			("RGB_ALPHA" | "", 4) => PamTuple::Rgba,
			_ => return Err(malformed(aiden_i18n::tr!("error.unsupported_pam_tuple_type"))),
		};
		Ok(Self { kind: NetpbmKind::Pam(tuple), width, height, maxval, data: at })
	}
}

/// Whether `bytes` start with a valid Netpbm (`P1`–`P7`) header.
pub fn sniff_netpbm(bytes: &[u8]) -> bool {
	let Ok(header) = NetpbmHeader::read(bytes) else {
		return false;
	};
	if header.width == 0 || header.height == 0 {
		return false;
	}
	let raster = &bytes[header.data..];
	let mut at = 0;
	match header.kind {
		NetpbmKind::PbmAscii => {
			skip_ws_and_comments(raster, &mut at);
			raster.get(at).is_none_or(|&b| matches!(b, b'0' | b'1'))
		},
		NetpbmKind::PgmAscii | NetpbmKind::PpmAscii => {
			skip_ws_and_comments(raster, &mut at);
			raster.get(at).is_none_or(u8::is_ascii_digit)
		},
		_ => true,
	}
}

/// The Netpbm header's metadata.
pub fn info_netpbm(bytes: &[u8]) -> Result<Info, Error> {
	let header = NetpbmHeader::read(bytes)?;
	let sample_depth = if header.maxval < 256 { 8 } else { 16 };
	let (depth, color) = match header.kind {
		NetpbmKind::PbmAscii | NetpbmKind::PbmBinary => (1, ColorType::Gray),
		NetpbmKind::PgmAscii | NetpbmKind::PgmBinary => (sample_depth, ColorType::Gray),
		NetpbmKind::PpmAscii | NetpbmKind::PpmBinary => (sample_depth, ColorType::Rgb),
		NetpbmKind::Pam(tuple) => {
			(if header.maxval == 1 { 1 } else { sample_depth }, tuple.color_type())
		},
	};
	Ok(still(Format::Netpbm, header.width, header.height, depth, color))
}

/// Decodes a Netpbm (`P1`–`P7`) image to straight RGBA8.
pub fn decode_netpbm(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = NetpbmHeader::read(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let (w, h) = (width as usize, height as usize);
	let count = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let raster = &bytes[header.data..];
	let truncated = || malformed(aiden_i18n::tr!("error.truncated_netpbm_data"));
	let invalid = || malformed(aiden_i18n::tr!("error.invalid_netpbm_data"));

	let pixels = match header.kind {
		NetpbmKind::PbmAscii => {
			if raster.len() < count {
				return Err(truncated());
			}
			let mut at = 0;
			let mut pixels = Vec::with_capacity(count);
			while pixels.len() < count {
				skip_ws_and_comments(raster, &mut at);
				let &b = raster.get(at).ok_or_else(truncated)?;
				at += 1;
				let v = match b {
					b'0' => 255,
					b'1' => 0,
					_ => return Err(invalid()),
				};
				pixels.push(Rgba8([v, v, v, 255]));
			}
			pixels
		},
		NetpbmKind::PgmAscii => {
			if raster.len() < count {
				return Err(truncated());
			}
			let mut at = 0;
			let mut pixels = Vec::with_capacity(count);
			for _ in 0..count {
				let g = next_ascii_sample(raster, &mut at, header.maxval)?;
				pixels.push(Rgba8([g, g, g, 255]));
			}
			pixels
		},
		NetpbmKind::PpmAscii => {
			if raster.len() < count.saturating_mul(3) {
				return Err(truncated());
			}
			let mut at = 0;
			let mut pixels = Vec::with_capacity(count);
			for _ in 0..count {
				let r = next_ascii_sample(raster, &mut at, header.maxval)?;
				let g = next_ascii_sample(raster, &mut at, header.maxval)?;
				let b = next_ascii_sample(raster, &mut at, header.maxval)?;
				pixels.push(Rgba8([r, g, b, 255]));
			}
			pixels
		},
		NetpbmKind::PbmBinary => {
			let row_bytes = w.div_ceil(8);
			let needed = row_bytes.checked_mul(h).ok_or(Error::TooLarge)?;
			let data = raster.get(..needed).ok_or_else(truncated)?;
			let mut pixels = Vec::with_capacity(count);
			for row in data.chunks_exact(row_bytes) {
				for x in 0..w {
					let bit = (row[x >> 3] >> (7 - (x & 7))) & 1;
					let v = if bit != 0 { 0 } else { 255 };
					pixels.push(Rgba8([v, v, v, 255]));
				}
			}
			pixels
		},
		NetpbmKind::PgmBinary => decode_binary_samples(raster, count, 1, header.maxval)?,
		NetpbmKind::PpmBinary => decode_binary_samples(raster, count, 3, header.maxval)?,
		NetpbmKind::Pam(tuple) => {
			decode_binary_samples(raster, count, tuple.channels(), header.maxval)?
		},
	};
	Ok(Bitmap { width, height, pixels })
}

/// Reads and scales one ASCII decimal sample in `0..=maxval`.
fn next_ascii_sample(raster: &[u8], at: &mut usize, maxval: u16) -> Result<u8, Error> {
	let token = next_token(raster, at)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_netpbm_data")))?;
	let value = parse_u16_ascii(token)
		.filter(|&v| v <= maxval)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.invalid_netpbm_data")))?;
	Ok(scale_sample(value, maxval))
}

/// Decodes 8- or 16-bit big-endian binary samples of `channels` (1–4) per
/// pixel into straight RGBA8.
fn decode_binary_samples(
	raster: &[u8],
	count: usize,
	channels: usize,
	maxval: u16,
) -> Result<Vec<Rgba8>, Error> {
	let bps: usize = if maxval < 256 { 1 } else { 2 };
	let stride = channels * bps;
	let needed = count.checked_mul(stride).ok_or(Error::TooLarge)?;
	let data = raster
		.get(..needed)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_netpbm_data")))?;
	let mut pixels = Vec::with_capacity(count);
	if bps == 1 {
		let s = |v: u8| scale_sample(u16::from(v), maxval);
		match channels {
			1 => {
				for &g in data {
					let g = s(g);
					pixels.push(Rgba8([g, g, g, 255]));
				}
			},
			2 => {
				for &[g, a] in data.as_chunks::<2>().0 {
					let g = s(g);
					pixels.push(Rgba8([g, g, g, s(a)]));
				}
			},
			3 => {
				for &[r, g, b] in data.as_chunks::<3>().0 {
					pixels.push(Rgba8([s(r), s(g), s(b), 255]));
				}
			},
			_ => {
				for &[r, g, b, a] in data.as_chunks::<4>().0 {
					pixels.push(Rgba8([s(r), s(g), s(b), s(a)]));
				}
			},
		}
	} else {
		let s = |hi: u8, lo: u8| scale_sample(u16::from_be_bytes([hi, lo]), maxval);
		match channels {
			1 => {
				for &[g0, g1] in data.as_chunks::<2>().0 {
					let g = s(g0, g1);
					pixels.push(Rgba8([g, g, g, 255]));
				}
			},
			2 => {
				for &[g0, g1, a0, a1] in data.as_chunks::<4>().0 {
					let g = s(g0, g1);
					pixels.push(Rgba8([g, g, g, s(a0, a1)]));
				}
			},
			3 => {
				for &[r0, r1, g0, g1, b0, b1] in data.as_chunks::<6>().0 {
					pixels.push(Rgba8([s(r0, r1), s(g0, g1), s(b0, b1), 255]));
				}
			},
			_ => {
				for &[r0, r1, g0, g1, b0, b1, a0, a1] in data.as_chunks::<8>().0 {
					pixels.push(Rgba8([s(r0, r1), s(g0, g1), s(b0, b1), s(a0, a1)]));
				}
			},
		}
	}
	Ok(pixels)
}

/// Parsed PFM (`PF`/`Pf`) header.
#[derive(Clone, Copy, Debug)]
struct PfmHeader {
	rgb:           bool,
	width:         u32,
	height:        u32,
	little_endian: bool,
	data:          usize,
}

impl PfmHeader {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let bad = || malformed(aiden_i18n::tr!("error.invalid_pfm_header"));
		let head = &bytes[..bytes.len().min(MAX_HEADER)];
		let rgb = match head.get(..3) {
			Some(&[b'P', b'F', ws]) if is_ws(ws) => true,
			Some(&[b'P', b'f', ws]) if is_ws(ws) => false,
			_ => return Err(bad()),
		};
		let mut at = 2;
		let width = next_token(head, &mut at)
			.and_then(parse_u32_ascii)
			.ok_or_else(bad)?;
		let height = next_token(head, &mut at)
			.and_then(parse_u32_ascii)
			.ok_or_else(bad)?;
		let scale_tok = next_token(head, &mut at).ok_or_else(bad)?;
		let scale: f32 = std::str::from_utf8(scale_tok)
			.ok()
			.and_then(|s| s.parse().ok())
			.ok_or_else(bad)?;
		if !scale.is_finite() || scale == 0.0 {
			return Err(bad());
		}
		if !consume_single_ws(head, &mut at) {
			return Err(bad());
		}
		Ok(Self { rgb, width, height, little_endian: scale < 0.0, data: at })
	}
}

/// Whether `bytes` start with a valid PFM (`PF`/`Pf`) header.
pub fn sniff_pfm(bytes: &[u8]) -> bool {
	PfmHeader::read(bytes).is_ok_and(|h| h.width > 0 && h.height > 0)
}

/// The PFM header's metadata.
pub fn info_pfm(bytes: &[u8]) -> Result<Info, Error> {
	let header = PfmHeader::read(bytes)?;
	let color = if header.rgb {
		ColorType::Rgb
	} else {
		ColorType::Gray
	};
	Ok(still(Format::Pfm, header.width, header.height, 32, color))
}

/// Decodes and tone-maps a PFM (`PF`/`Pf`) image to sRGB RGBA8.
pub fn decode_pfm(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = PfmHeader::read(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let (w, h) = (width as usize, height as usize);
	let count = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let channels: usize = if header.rgb { 3 } else { 1 };
	let row_bytes = w
		.checked_mul(channels)
		.and_then(|n| n.checked_mul(4))
		.ok_or(Error::TooLarge)?;
	let needed = row_bytes.checked_mul(h).ok_or(Error::TooLarge)?;
	let data = bytes[header.data..]
		.get(..needed)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_pfm_data")))?;
	let read_f32 = if header.little_endian {
		f32::from_le_bytes
	} else {
		f32::from_be_bytes
	};
	let mut linear = vec![Rgba::default(); count];
	for (file_row, row) in data.chunks_exact(row_bytes).enumerate() {
		let dst_row = h - 1 - file_row;
		let dst = &mut linear[dst_row * w..(dst_row + 1) * w];
		if header.rgb {
			for (px, sample) in dst.iter_mut().zip(row.as_chunks::<12>().0) {
				let r = read_f32([sample[0], sample[1], sample[2], sample[3]]);
				let g = read_f32([sample[4], sample[5], sample[6], sample[7]]);
				let b = read_f32([sample[8], sample[9], sample[10], sample[11]]);
				*px = Rgba([r, g, b, 1.0]);
			}
		} else {
			for (px, &sample) in dst.iter_mut().zip(row.as_chunks::<4>().0) {
				let v = read_f32(sample);
				*px = Rgba([v, v, v, 1.0]);
			}
		}
	}
	let pixels = texture::tonemap(&linear);
	Ok(Bitmap { width, height, pixels })
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	const B: Rgba8 = Rgba8([0, 0, 0, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);

	fn gray(v: u8) -> Rgba8 {
		Rgba8([v, v, v, 255])
	}

	#[test]
	fn pbm_ascii_and_binary() {
		let p1 = b"P1\n# header comment\n3 2\n# raster comment\n101\n0 1 0\n";
		assert_eq!(Format::sniff(p1), Some(Format::Netpbm));
		let meta = crate::info(p1).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.depth, meta.color),
			(Format::Netpbm, 3, 2, 1, ColorType::Gray,)
		);
		assert_eq!(decode(Format::Netpbm, p1, Limits::NONE).unwrap().pixels, [B, W, B, W, B, W]);

		let p4 = b"P4\n# packed bits\n3 2\n\xa0\x40";
		assert_eq!(Format::sniff(p4), Some(Format::Netpbm));
		assert_eq!(decode(Format::Netpbm, p4, Limits::NONE).unwrap().pixels, [B, W, B, W, B, W]);

		// Leading 0x23 ('#') in binary raster must not be eaten as a comment.
		let p4_hash = b"P4 8 1\n\x23";
		assert_eq!(
			decode(Format::Netpbm, p4_hash, Limits::NONE)
				.unwrap()
				.pixels,
			[W, W, B, W, W, W, B, B,]
		);
	}

	#[test]
	fn pgm_ascii_and_binary_8_and_16_bit() {
		let p2 = b"P2\n# gray\n3 1\n15\n0 8 15\n";
		assert_eq!(Format::sniff(p2), Some(Format::Netpbm));
		let meta = crate::info(p2).unwrap();
		assert_eq!((meta.depth, meta.color), (8, ColorType::Gray));
		assert_eq!(decode(Format::Netpbm, p2, Limits::NONE).unwrap().pixels, [
			gray(0),
			gray(136),
			gray(255),
		]);

		let p5_8 = b"P5 2 1 255\n\x23\xc8";
		assert_eq!(decode(Format::Netpbm, p5_8, Limits::NONE).unwrap().pixels, [
			gray(0x23),
			gray(0xc8),
		]);

		let p5_16 = b"P5\n2 1\n65535\n\x00\x00\x80\x80";
		assert_eq!(crate::info(p5_16).unwrap().depth, 16);
		assert_eq!(
			decode(Format::Netpbm, p5_16, Limits::NONE).unwrap().pixels,
			[gray(0), gray(128),]
		);

		let p5_1000 = b"P5\n2 1\n1000\n\x01\xf4\x03\xe8";
		assert_eq!(
			decode(Format::Netpbm, p5_1000, Limits::NONE)
				.unwrap()
				.pixels,
			[gray(128), gray(255),]
		);
	}

	#[test]
	fn ppm_ascii_and_binary_8_and_16_bit() {
		let p3 = b"P3\n# rgb\n2 1\n255\n255 0 128\n10 20 30\n";
		assert_eq!(Format::sniff(p3), Some(Format::Netpbm));
		let meta = crate::info(p3).unwrap();
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgb));
		assert_eq!(decode(Format::Netpbm, p3, Limits::NONE).unwrap().pixels, [
			Rgba8([255, 0, 128, 255]),
			Rgba8([10, 20, 30, 255]),
		]);

		let p6_8 = b"P6\n1 2\n255\n\x23\x45\x67\xff\x00\x80";
		assert_eq!(decode(Format::Netpbm, p6_8, Limits::NONE).unwrap().pixels, [
			Rgba8([0x23, 0x45, 0x67, 255]),
			Rgba8([255, 0, 128, 255]),
		]);

		let p6_16 = b"P6\n1 1\n65535\n\xff\xff\x80\x80\x00\x00";
		assert_eq!(crate::info(p6_16).unwrap().depth, 16);
		assert_eq!(decode(Format::Netpbm, p6_16, Limits::NONE).unwrap().pixels, [Rgba8([
			255, 128, 0, 255,
		])]);
	}

	#[test]
	fn pam_tuple_types_8_and_16_bit() {
		let bw = b"P7\n# pam comment\nWIDTH 2\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\n\
			TUPLTYPE BLACKANDWHITE\nENDHDR\n\x00\x01";
		assert_eq!(Format::sniff(bw), Some(Format::Netpbm));
		let bw_meta = crate::info(bw).unwrap();
		assert_eq!((bw_meta.depth, bw_meta.color), (1, ColorType::Gray));
		assert_eq!(decode(Format::Netpbm, bw, Limits::NONE).unwrap().pixels, [B, W]);

		let gs = b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nTUPLTYPE GRAYSCALE\nENDHDR\n\x2a";
		assert_eq!(decode(Format::Netpbm, gs, Limits::NONE).unwrap().pixels, [gray(42)]);

		let ga =
			b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 2\nMAXVAL 255\nTUPLTYPE GRAYSCALE_ALPHA\nENDHDR\n\x64\x80";
		assert_eq!(crate::info(ga).unwrap().color, ColorType::GrayAlpha);
		assert_eq!(decode(Format::Netpbm, ga, Limits::NONE).unwrap().pixels, [Rgba8([
			100, 100, 100, 128,
		])]);

		let rgb = b"P7\r\nWIDTH 1\r\nHEIGHT 1\r\nDEPTH 3\r\nMAXVAL 255\r\n\
			TUPLTYPE RGB\r\nENDHDR\r\n\x0a\x14\x1e";
		assert_eq!(crate::info(rgb).unwrap().color, ColorType::Rgb);
		assert_eq!(decode(Format::Netpbm, rgb, Limits::NONE).unwrap().pixels, [Rgba8([
			10, 20, 30, 255,
		])]);

		let rgba8 =
			b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n\x01\x02\x03\x04";
		assert_eq!(crate::info(rgba8).unwrap().color, ColorType::Rgba);
		assert_eq!(decode(Format::Netpbm, rgba8, Limits::NONE).unwrap().pixels, [Rgba8([
			1, 2, 3, 4,
		])]);

		let rgba16 = [
			b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 65535\nTUPLTYPE RGB_ALPHA\nENDHDR\n".as_slice(),
			b"\xff\xff\x80\x80\x00\x00\x40\x40",
		]
		.concat();
		let meta16 = crate::info(&rgba16).unwrap();
		assert_eq!((meta16.depth, meta16.color), (16, ColorType::Rgba));
		assert_eq!(
			decode(Format::Netpbm, &rgba16, Limits::NONE)
				.unwrap()
				.pixels,
			[Rgba8([255, 128, 0, 64,])]
		);

		let bad_tuple =
			b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE CMYK\nENDHDR\n\0\0\0\0";
		assert!(decode(Format::Netpbm, bad_tuple, Limits::NONE).is_err());
	}

	#[test]
	fn pfm_rgb_gray_endianness_and_tonemap() {
		// 2x2 RGB little-endian, stored bottom-to-top.
		let mut pf = b"PF\n2 2\n-1.0\n".to_vec();
		for f in [1.0f32, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0] {
			pf.extend_from_slice(&f.to_le_bytes());
		}
		assert_eq!(Format::sniff(&pf), Some(Format::Pfm));
		let meta = crate::info(&pf).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.depth, meta.color),
			(Format::Pfm, 2, 2, 32, ColorType::Rgb,)
		);
		let bitmap = decode(Format::Pfm, &pf, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, [
			Rgba8([0, 0, 255, 255]),
			Rgba8([255, 255, 255, 255]),
			Rgba8([255, 0, 0, 255]),
			Rgba8([0, 188, 0, 255]),
		]);

		// 2x1 grayscale big-endian.
		let mut pg = b"Pf\n2 1\n1.0\n".to_vec();
		for f in [0.5f32, 0.0] {
			pg.extend_from_slice(&f.to_be_bytes());
		}
		assert_eq!(Format::sniff(&pg), Some(Format::Pfm));
		assert_eq!(crate::info(&pg).unwrap().color, ColorType::Gray);
		assert_eq!(decode(Format::Pfm, &pg, Limits::NONE).unwrap().pixels, [gray(188), gray(0)]);

		// HDR roll-off through `texture::tonemap`.
		let mut hdr = b"Pf\n2 1\n-1.0\n".to_vec();
		for f in [4.0f32, 0.25] {
			hdr.extend_from_slice(&f.to_le_bytes());
		}
		let px = decode(Format::Pfm, &hdr, Limits::NONE).unwrap().pixels;
		assert_eq!(px[0], W);
		assert!(px[1].0[0] > 60 && px[1].0[0] < 137, "{:?}", px[1]);
	}

	#[test]
	fn sniff_rejects_random_text_and_invalid_headers() {
		for text in [
			&b"P1 is priority one\n"[..],
			b"P1 2 3 hello world\n",
			b"P2 10 20 30 items\n",
			b"P5.js documentation\n",
			b"P7 is not a PAM\n",
			b"PF is a packet filter\n",
			b"Pf 2 2 0.0\n",
			b"PF 2 2 nan\n",
			b"PF 2 2 inf\n",
			b"PF 2 2 -1.0",
		] {
			assert_eq!(Format::sniff(text), None, "{text:?}");
		}
	}

	#[test]
	fn rejects_truncated_zero_wrong_magic_and_over_limits() {
		let samples: &[(Format, Vec<u8>)] = &[
			(Format::Netpbm, b"P4\n3 2\n\xa0\x40".to_vec()),
			(Format::Netpbm, b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06".to_vec()),
			(
				Format::Netpbm,
				b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\n\x01\x02\x03"
					.to_vec(),
			),
			(
				Format::Pfm,
				[b"Pf\n2 1\n-1.0\n".as_slice(), &0.5f32.to_le_bytes(), &0.0f32.to_le_bytes()].concat(),
			),
		];
		for (format, bytes) in samples {
			assert!(decode(*format, bytes, Limits::NONE).is_ok());
			for cut in 0..bytes.len() {
				assert!(decode(*format, &bytes[..cut], Limits::NONE).is_err(), "{format:?} cut {cut}");
			}
		}

		// Zero dimensions.
		for (format, bytes) in [
			(Format::Netpbm, b"P6\n0 1\n255\n".as_slice()),
			(Format::Netpbm, b"P6\n1 0\n255\n".as_slice()),
			(Format::Netpbm, b"P7\nWIDTH 0\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nENDHDR\n".as_slice()),
			(Format::Pfm, b"PF\n0 1\n-1.0\n".as_slice()),
			(Format::Pfm, b"Pf\n1 0\n1.0\n".as_slice()),
		] {
			assert!(decode(format, bytes, Limits::NONE).is_err());
			assert!(crate::read_info(format, bytes).is_err());
		}

		// Invalid ASCII pixels, zero maxval, missing ENDHDR.
		assert!(decode(Format::Netpbm, b"P1 1 1\n2", Limits::NONE).is_err());
		assert!(decode(Format::Netpbm, b"P2 1 1 15\n16", Limits::NONE).is_err());
		assert!(decode(Format::Netpbm, b"P5 1 1 0\n\0", Limits::NONE).is_err());
		assert!(
			decode(Format::Netpbm, b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\n", Limits::NONE)
				.is_err()
		);

		// Wrong magic / format mismatch.
		assert!(decode(Format::Netpbm, b"not a pnm", Limits::NONE).is_err());
		assert!(decode(Format::Pfm, b"P6\n1 1\n255\n\0\0\0", Limits::NONE).is_err());

		// Over Limits checked before allocating.
		let huge_pnm = b"P6\n100000 100000\n255\n";
		assert_eq!(decode(Format::Netpbm, huge_pnm, Limits::EMBEDDED), Err(Error::TooLarge));
		let huge_pfm = b"PF\n100000 100000\n-1.0\n";
		assert_eq!(decode(Format::Pfm, huge_pfm, Limits::EMBEDDED), Err(Error::TooLarge));
		let p6 = b"P6\n2 2\n255\n\0\0\0\0\0\0\0\0\0\0\0\0";
		assert_eq!(
			decode(Format::Netpbm, p6, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode(Format::Netpbm, p6, Limits { pixels: 3, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
	}
}
