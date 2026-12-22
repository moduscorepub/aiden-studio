//! Base32 (RFC 4648, the `A–Z2–7` alphabet): the encoder and fixed-size
//! decoder the workspace uses for keys in links and QR codes, where it is
//! shorter than hex.
//!
//! Encoders write lowercase without padding, as iroh writes endpoint ids;
//! decoders take letters of either case, no padding, and nothing else, and
//! refuse text whose spare low bits are not zero (so every value has one
//! spelling).
//!
//! ```
//! use aiden_encoding::base32;
//!
//! assert_eq!(base32::encode(b"\x00\xffT"), "ad7vi");
//! assert_eq!(base32::decode_array::<3>(b"AD7VI"), Some([0x00, 0xff, b'T']));
//! assert_eq!(base32::decode_array::<3>(b"ad7vj"), None);
//! ```

/// The RFC 4648 base32 alphabet in lowercase.
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Lowercase base32 of `bytes`, without padding.
pub fn encode(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
	let (mut acc, mut bits) = (0u32, 0u32);
	for &byte in bytes {
		acc = acc << 8 | u32::from(byte);
		bits += 8;
		while bits >= 5 {
			bits -= 5;
			out.push(char::from(ALPHABET[(acc >> bits & 31) as usize]));
		}
		acc &= (1 << bits) - 1;
	}
	if bits > 0 {
		out.push(char::from(ALPHABET[(acc << (5 - bits) & 31) as usize]));
	}
	out
}

/// The `N` bytes `text` spells in exactly as many base32 characters as
/// [`encode`] writes for them (keys, ids), without allocating.
///
/// `None` for any other length, a character outside the alphabet (either
/// case; no padding), or spare low bits that are not zero.
pub fn decode_array<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
	if text.len() != (N * 8).div_ceil(5) {
		return None;
	}
	let mut out = [0; N];
	let (mut acc, mut bits, mut at) = (0u32, 0u32, 0);
	for &c in text {
		let value = match c.to_ascii_lowercase() {
			c @ b'a'..=b'z' => c - b'a',
			c @ b'2'..=b'7' => c - b'2' + 26,
			_ => return None,
		};
		acc = acc << 5 | u32::from(value);
		bits += 5;
		if bits >= 8 {
			bits -= 8;
			*out.get_mut(at)? = (acc >> bits & 0xff) as u8;
			at += 1;
			acc &= (1 << bits) - 1;
		}
	}
	(at == N && acc == 0).then_some(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The Ed25519 base point, an iroh endpoint id, and its base32 form.
	const ID: &str = "lbtgmztgmztgmztgmztgmztgmztgmztgmztgmztgmztgmztgmzta";

	fn id() -> [u8; 32] {
		let mut bytes = [0x66; 32];
		bytes[0] = 0x58;
		bytes
	}

	#[test]
	fn encoding_matches_rfc_4648_without_padding() {
		// RFC 4648 §10, lowercase and unpadded.
		for (plain, coded) in [
			("", ""),
			("f", "my"),
			("fo", "mzxq"),
			("foo", "mzxw6"),
			("foob", "mzxw6yq"),
			("fooba", "mzxw6ytb"),
			("foobar", "mzxw6ytboi"),
		] {
			assert_eq!(encode(plain.as_bytes()), coded, "{plain:?}");
		}
		assert_eq!(encode(&id()), ID);
	}

	#[test]
	fn arrays_round_trip_in_either_case() {
		assert_eq!(decode_array::<32>(ID.as_bytes()), Some(id()));
		assert_eq!(decode_array::<32>(ID.to_uppercase().as_bytes()), Some(id()));
		assert_eq!(decode_array::<6>(b"mzxw6ytboi"), Some(*b"foobar"));
		assert_eq!(decode_array::<0>(b""), Some([]));
	}

	#[test]
	fn arrays_take_exactly_their_length_alphabet_and_zero_spare_bits() {
		assert_eq!(decode_array::<32>(&ID.as_bytes()[1..]), None);
		assert_eq!(decode_array::<31>(ID.as_bytes()), None);
		assert_eq!(decode_array::<32>(format!("{ID}a").as_bytes()), None);
		assert_eq!(decode_array::<32>(("a".repeat(51) + "1").as_bytes()), None);
		assert_eq!(decode_array::<32>(("a".repeat(51) + "=").as_bytes()), None);
		// The last character's spare bit set.
		assert_eq!(decode_array::<32>(b"lbtgmztgmztgmztgmztgmztgmztgmztgmztgmztgmztgmztgmztb"), None);
	}
}
