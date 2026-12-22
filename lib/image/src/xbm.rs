//! XBM (X11 Bitmap): text-based C header format declaring `#define
//! <name>_width`, `#define <name>_height`, and `static [unsigned] char
//! <name>_bits[] = { ... };` with LSB-first packed 1-bit monochrome pixels (`1`
//! = black, `0` = white).

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// Maximum byte prefix scanned for the XBM header before `{`.
const MAX_HEADER: usize = 64 * 1024;

/// Whether `bytes` begin with a strict XBM header (`#define ..._width`,
/// `#define ..._height`, and `char ..._bits[] = {`) without unrelated C tokens.
pub fn sniff(bytes: &[u8]) -> bool {
	Header::read(bytes).is_ok_and(|h| h.width > 0 && h.height > 0)
}

/// Parsed XBM header up to the opening `{` of the pixel array.
#[derive(Clone, Copy, Debug)]
struct Header {
	width:   usize,
	height:  usize,
	data_at: usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let limit = bytes.len().min(MAX_HEADER);
		let mut at = if bytes.starts_with(b"\xef\xbb\xbf") {
			3
		} else {
			0
		};
		let mut width: Option<usize> = None;
		let mut height: Option<usize> = None;

		loop {
			skip_ws_and_comments(bytes, &mut at)?;
			if at >= limit {
				return Err(malformed("truncated XBM header"));
			}
			if bytes[at] == b'#' {
				at += 1;
				skip_hspace(bytes, &mut at);
				let dir = read_ident(bytes, &mut at)
					.ok_or_else(|| malformed("invalid preprocessor directive in XBM"))?;
				if dir != b"define" {
					return Err(malformed("unexpected preprocessor directive in XBM"));
				}
				skip_hspace(bytes, &mut at);
				let name =
					read_ident(bytes, &mut at).ok_or_else(|| malformed("missing macro name in XBM"))?;
				skip_hspace(bytes, &mut at);
				if name.ends_with(b"_width") {
					let val = read_uint(bytes, &mut at)?;
					width = Some(val);
				} else if name.ends_with(b"_height") {
					let val = read_uint(bytes, &mut at)?;
					height = Some(val);
				} else if name.ends_with(b"_x_hot") || name.ends_with(b"_y_hot") {
					if bytes.get(at) == Some(&b'-') {
						at += 1;
					}
					let _ = read_uint(bytes, &mut at)?;
				} else {
					return Err(malformed("unexpected #define in XBM header"));
				}
				skip_to_line_end(bytes, &mut at)?;
			} else {
				// Array declaration: [static] [const] [unsigned] char <name>_bits[]
				// = {
				let mut saw_char = false;
				while let Some(word) = read_ident(bytes, &mut at) {
					skip_ws_and_comments(bytes, &mut at)?;
					match word {
						b"static" | b"const" | b"unsigned" => {},
						b"char" => {
							saw_char = true;
							break;
						},
						_ => return Err(malformed("unexpected token in XBM declaration")),
					}
				}
				if !saw_char {
					return Err(malformed("missing char declaration in XBM"));
				}
				let array_name = read_ident(bytes, &mut at)
					.ok_or_else(|| malformed("missing XBM bits array name"))?;
				if !array_name.ends_with(b"_bits") {
					return Err(malformed("XBM array name does not end with _bits"));
				}
				skip_ws_and_comments(bytes, &mut at)?;
				expect_byte(bytes, &mut at, b'[')?;
				skip_ws_and_comments(bytes, &mut at)?;
				if bytes.get(at).is_some_and(u8::is_ascii_digit) {
					let _ = read_uint(bytes, &mut at)?;
					skip_ws_and_comments(bytes, &mut at)?;
				}
				expect_byte(bytes, &mut at, b']')?;
				skip_ws_and_comments(bytes, &mut at)?;
				expect_byte(bytes, &mut at, b'=')?;
				skip_ws_and_comments(bytes, &mut at)?;
				expect_byte(bytes, &mut at, b'{')?;
				break;
			}
		}

		let (Some(width), Some(height)) = (width, height) else {
			return Err(malformed("XBM header missing width or height"));
		};
		Ok(Self { width, height, data_at: at })
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let width = u32::try_from(header.width).unwrap_or(u32::MAX);
	let height = u32::try_from(header.height).unwrap_or(u32::MAX);
	Ok(still(Format::Xbm, width, height, 1, ColorType::Gray))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = admit(header.width, header.height, limits)?;
	let (w, h) = (header.width, header.height);
	let count = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let row_bytes = w.div_ceil(8);
	let need_bytes = row_bytes.checked_mul(h).ok_or(Error::TooLarge)?;

	let mut raw = Vec::with_capacity(need_bytes.min(bytes.len() / 2));
	let mut at = header.data_at;
	while raw.len() < need_bytes {
		skip_ws_and_comments(bytes, &mut at)?;
		let byte = read_c_byte(bytes, &mut at)?;
		raw.push(byte);
		skip_ws_and_comments(bytes, &mut at)?;
		if raw.len() < need_bytes {
			expect_byte(bytes, &mut at, b',')?;
		}
	}
	// Require a clean terminator (optional trailing comma, then `}`).
	skip_ws_and_comments(bytes, &mut at)?;
	if bytes.get(at) == Some(&b',') {
		at += 1;
		skip_ws_and_comments(bytes, &mut at)?;
	}
	expect_byte(bytes, &mut at, b'}')?;

	let mut pixels = Vec::with_capacity(count);
	for row in raw.chunks_exact(row_bytes) {
		for x in 0..w {
			let bit = (row[x >> 3] >> (x & 7)) & 1;
			let px = if bit != 0 {
				Rgba8([0, 0, 0, 255])
			} else {
				Rgba8([255, 255, 255, 255])
			};
			pixels.push(px);
		}
	}
	Ok(Bitmap { width, height, pixels })
}

fn skip_hspace(bytes: &[u8], at: &mut usize) {
	while let Some(&b) = bytes.get(*at) {
		if b == b' ' || b == b'\t' {
			*at += 1;
		} else {
			break;
		}
	}
}

fn skip_ws_and_comments(bytes: &[u8], at: &mut usize) -> Result<(), Error> {
	loop {
		while let Some(&b) = bytes.get(*at) {
			if b.is_ascii_whitespace() {
				*at += 1;
			} else {
				break;
			}
		}
		if bytes.get(*at..*at + 2) == Some(b"/*") {
			*at += 2;
			let mut closed = false;
			while *at + 1 < bytes.len() {
				if &bytes[*at..*at + 2] == b"*/" {
					*at += 2;
					closed = true;
					break;
				}
				*at += 1;
			}
			if !closed {
				return Err(malformed("unterminated comment in XBM"));
			}
		} else if bytes.get(*at..*at + 2) == Some(b"//") {
			*at += 2;
			while let Some(&b) = bytes.get(*at) {
				*at += 1;
				if b == b'\n' {
					break;
				}
			}
		} else {
			return Ok(());
		}
	}
}

fn skip_to_line_end(bytes: &[u8], at: &mut usize) -> Result<(), Error> {
	loop {
		skip_hspace(bytes, at);
		if bytes.get(*at..*at + 2) == Some(b"//") {
			while let Some(&b) = bytes.get(*at) {
				*at += 1;
				if b == b'\n' {
					return Ok(());
				}
			}
			return Ok(());
		}
		if bytes.get(*at..*at + 2) == Some(b"/*") {
			*at += 2;
			let mut closed = false;
			while *at + 1 < bytes.len() {
				if &bytes[*at..*at + 2] == b"*/" {
					*at += 2;
					closed = true;
					break;
				}
				*at += 1;
			}
			if !closed {
				return Err(malformed("unterminated comment in XBM"));
			}
			continue;
		}
		return match bytes.get(*at) {
			Some(b'\r') => {
				*at += 1;
				if bytes.get(*at) == Some(&b'\n') {
					*at += 1;
				}
				Ok(())
			},
			Some(b'\n') => {
				*at += 1;
				Ok(())
			},
			_ => Err(malformed("unexpected trailing tokens on XBM #define line")),
		};
	}
}

fn read_ident<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
	let start = *at;
	let &first = bytes.get(start)?;
	if !(first.is_ascii_alphabetic() || first == b'_') {
		return None;
	}
	*at += 1;
	while let Some(&b) = bytes.get(*at) {
		if b.is_ascii_alphanumeric() || b == b'_' {
			*at += 1;
		} else {
			break;
		}
	}
	Some(&bytes[start..*at])
}

fn read_uint(bytes: &[u8], at: &mut usize) -> Result<usize, Error> {
	let start = *at;
	let mut val: usize = 0;
	while let Some(&b) = bytes.get(*at) {
		if b.is_ascii_digit() {
			val = val
				.checked_mul(10)
				.and_then(|v| v.checked_add(usize::from(b - b'0')))
				.ok_or(Error::TooLarge)?;
			*at += 1;
		} else {
			break;
		}
	}
	if *at == start {
		return Err(malformed("expected integer in XBM header"));
	}
	Ok(val)
}

fn expect_byte(bytes: &[u8], at: &mut usize, expected: u8) -> Result<(), Error> {
	if bytes.get(*at) == Some(&expected) {
		*at += 1;
		Ok(())
	} else {
		Err(malformed("unexpected byte in XBM"))
	}
}

fn read_c_byte(bytes: &[u8], at: &mut usize) -> Result<u8, Error> {
	let start = *at;
	while let Some(&b) = bytes.get(*at) {
		if b.is_ascii_alphanumeric() {
			*at += 1;
		} else {
			break;
		}
	}
	if *at == start {
		return Err(malformed("expected byte literal in XBM"));
	}
	let token = std::str::from_utf8(&bytes[start..*at])
		.map_err(|_| malformed("invalid byte literal in XBM"))?;
	let parsed = if let Some(hex) = token
		.strip_prefix("0x")
		.or_else(|| token.strip_prefix("0X"))
	{
		u32::from_str_radix(hex, 16)
	} else if token.len() > 1 && token.starts_with('0') {
		u32::from_str_radix(&token[1..], 8)
	} else {
		token.parse::<u32>()
	}
	.map_err(|_| malformed("invalid integer literal in XBM"))?;
	u8::try_from(parsed).map_err(|_| malformed("XBM byte literal out of range"))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	const K: Rgba8 = Rgba8([0, 0, 0, 255]);
	const W: Rgba8 = Rgba8([255, 255, 255, 255]);

	const SAMPLE: &[u8] = br"
/* simple 4x2 XBM */
#define icon_width 4
#define icon_height 2
#define icon_x_hot 1
#define icon_y_hot 0
static unsigned char icon_bits[] = {
   0x05, 0x0a
};
";

	#[test]
	fn decodes_lsb_first_pixels_and_metadata() {
		assert_eq!(Format::sniff(SAMPLE), Some(Format::Xbm));
		let bmp = decode(Format::Xbm, SAMPLE, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (4, 2));
		// 0x05 = 0b0101 -> LSB-first: [1, 0, 1, 0] -> [K, W, K, W]
		// 0x0a = 0b1010 -> LSB-first: [0, 1, 0, 1] -> [W, K, W, K]
		assert_eq!(bmp.pixels, [K, W, K, W, W, K, W, K]);
		let meta = crate::info(SAMPLE).unwrap();
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (4, 2, 1, ColorType::Gray));
	}

	#[test]
	fn does_not_falsely_sniff_c_source_files() {
		let c_src = br"
#include <stdio.h>
#define foo_width 16
#define foo_height 16
static unsigned char foo_bits[] = { 0x00 };
int main(void) { return 0; }
";
		assert_eq!(Format::sniff(c_src), None);
		let c_header = br"
#define MAX_SIZE 256
#define foo_width 8
#define foo_height 8
static char foo_bits[] = { 0xff };
";
		assert_eq!(Format::sniff(c_header), None);
	}

	#[test]
	fn rejects_truncated_zero_and_oversized() {
		let compact = b"#define a_width 2\n#define a_height 2\nstatic char a_bits[] = { 0x01, 0x02 }";
		assert!(decode(Format::Xbm, compact, Limits::NONE).is_ok());
		for cut in 0..compact.len() {
			assert!(decode(Format::Xbm, &compact[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert_eq!(
			decode(Format::Xbm, compact, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		let zero = b"#define a_width 0\n#define a_height 2\nstatic char a_bits[] = { }";
		assert!(!sniff(zero));
		assert!(decode(Format::Xbm, zero, Limits::NONE).is_err());
	}
}
