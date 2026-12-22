//! lz-string's `decompressFromBase64`, the LZW variant tldraw compresses
//! its clipboard content with: variable-width codes packed least significant
//! bit first into base64 characters, decoding to UTF-16 text.

/// The base64 alphabet; each character's value is its position.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Each byte's value in [`ALPHABET`]; bytes outside it are invalid.
const VALUES: [u8; 256] = {
	let mut values = [u8::MAX; 256];
	let mut i = 0;
	while i < ALPHABET.len() {
		values[ALPHABET[i] as usize] = i as u8;
		i += 1;
	}
	values
};

/// Bound the work of decoding clipboard data; v3 keeps image assets outside
/// this limit.
const MAX_UNITS: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024 * 1024;

/// Decodes lz-string base64, rejecting malformed or oversized input.
pub(super) fn decompress_base64(input: &str) -> Option<String> {
	let mut bits = Bits { input: input.trim_end_matches('=').as_bytes(), word: 0, mask: 0 };
	let first = match bits.read(2)? {
		0 => bits.read(8)?,
		1 => bits.read(16)?,
		2 => return Some(String::new()),
		_ => return None,
	};
	// The text so far; every dictionary entry is a range of it, since each
	// is the previous entry plus the first unit of the one after it.
	let mut out: Vec<u16> = vec![first as u16];
	// Codes 0–2 are commands, so their slots never resolve.
	let mut dict: Vec<(usize, usize)> = vec![(0, 0), (0, 0), (0, 0), (0, 1)];
	let mut word = (0, 1);
	let mut enlarge_in: u64 = 4;
	let mut width: u32 = 3;
	loop {
		let start = out.len();
		let code = bits.read(width)? as usize;
		if code == 2 {
			return Some(String::from_utf16_lossy(&out));
		}
		// Each code adds up to two entries and emits at least one unit.
		if start == MAX_UNITS || dict.len() >= MAX_ENTRIES {
			return None;
		}
		match code {
			0 | 1 => {
				let unit = bits.read(if code == 0 { 8 } else { 16 })?;
				dict.push((start, 1));
				out.push(unit as u16);
				enlarge_in -= 1;
				if enlarge_in == 0 {
					enlarge_in = 1 << width;
					width += 1;
				}
			},
			_ => match dict.get(code) {
				Some(&(at, len)) if len <= MAX_UNITS - start => out.extend_from_within(at..at + len),
				None if code == dict.len() && word.1 < MAX_UNITS - start => {
					out.extend_from_within(word.0..word.0 + word.1);
					out.push(out[word.0]);
				},
				_ => return None,
			},
		}
		let entry = (start, out.len() - start);
		dict.push((word.0, word.1 + 1));
		enlarge_in -= 1;
		word = entry;
		if enlarge_in == 0 {
			enlarge_in = 1 << width;
			width += 1;
		}
	}
}

/// A reader of the bits base64 characters carry, six per character.
struct Bits<'a> {
	input: &'a [u8],
	word:  u8,
	mask:  u8,
}

impl Bits<'_> {
	/// Reads a code, least significant bit first within that code.
	fn read(&mut self, n: u32) -> Option<u32> {
		let mut value = 0;
		for bit in 0..n {
			if self.mask == 0 {
				self.word = VALUES[usize::from(*self.input.split_off_first()?)];
				if self.word == u8::MAX {
					return None;
				}
				self.mask = 32;
			}
			if self.word & self.mask != 0 {
				value |= 1 << bit;
			}
			self.mask >>= 1;
		}
		Some(value)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn decodes_what_lz_string_compresses() {
		// `LZString.compressToBase64` of each text (lz-string 1.5.0).
		for (compressed, text) in [
			("Q===", ""),
			("IZA=", "a"),
			("IY18ZXTNA===", &"a".repeat(65)),
			(
				"IYI17SIgPBPAXvJjltRlX3cz/ehuxBJRpF5VWQA=",
				&format!("{}{}", "ab".repeat(10), "xyz".repeat(50)),
			),
			(
				"C4GwJgTghg7gBIDGI4EuC2B7AVgSzoPg3AS3bigDsxi4R0SBTOQAA24BnAVwgnQHMpgag===",
				"tldraw ⌘ émoji 🦤 and a lone \u{FFFD} surrogate",
			),
		] {
			assert_eq!(decompress_base64(compressed).as_deref(), Some(text), "{compressed}");
		}
	}

	#[test]
	fn empty_truncated_or_corrupt_input_is_none() {
		assert_eq!(decompress_base64(""), None);
		assert_eq!(decompress_base64("IY18"), None, "cut before the end code");
		assert_eq!(decompress_base64("/////"), None, "an unknown first command");
	}
}
