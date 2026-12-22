//! Hex (base16): every encoder and decoder the workspace uses, on the
//! `faster-hex` crate's SIMD kernels.
//!
//! Encoding runs NEON on aarch64 and AVX2 or SSE4.1 on x86_64, picked at
//! runtime. Decoding validates the digits with NEON or SSE4.1 and converts
//! them with AVX2 where the CPU has it, a lookup table elsewhere. Other
//! targets (wasm32) take the scalar path throughout.
//!
//! Encoders write lowercase unless named `upper`; decoders take digits of
//! either case and nothing else (no whitespace, no `0x`).
//!
//! ```
//! use aiden_encoding::hex;
//!
//! assert_eq!(hex::encode(b"\x00\xffT"), "00ff54");
//! assert_eq!(hex::decode(b"00FF54").as_deref(), Some(&b"\x00\xffT"[..]));
//! assert_eq!(hex::decode_array::<2>(b"cafe"), Some([0xca, 0xfe]));
//! ```

/// Lowercase hex of `bytes`.
pub fn encode(bytes: &[u8]) -> String {
	faster_hex::hex_string(bytes)
}

/// Appends the lowercase hex of `bytes` to `out`, for text that wraps it
/// (`X'…'` literals, prefixed names).
pub fn encode_into(bytes: &[u8], out: &mut String) {
	// SAFETY: the encoder overwrites the zeroed tail with ASCII digits.
	let tail = unsafe { grow(out, bytes.len()) };
	// Never fails: the tail holds exactly two digits per byte.
	let _ = faster_hex::hex_encode(bytes, tail);
}

/// Appends the uppercase hex of `bytes` to `out` (SQL blob literals).
pub fn encode_upper_into(bytes: &[u8], out: &mut String) {
	// SAFETY: the encoder overwrites the zeroed tail with ASCII digits.
	let tail = unsafe { grow(out, bytes.len()) };
	// Never fails: the tail holds exactly two digits per byte.
	let _ = faster_hex::hex_encode_upper(bytes, tail);
}

/// The bytes `text` spells in hex digits.
///
/// `None` for an odd number of digits or a byte that is not one.
pub fn decode(text: &[u8]) -> Option<Vec<u8>> {
	let mut out = vec![0; text.len() / 2];
	faster_hex::hex_decode(text, &mut out).ok()?;
	Some(out)
}

/// The `N` bytes `text` spells in exactly `2 * N` hex digits (digests,
/// keys), without allocating.
///
/// `None` for any other length or a byte that is not a digit.
pub fn decode_array<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
	if text.len() != N * 2 {
		return None;
	}
	let mut out = [0; N];
	faster_hex::hex_decode(text, &mut out).ok()?;
	Some(out)
}

/// Grows `out` by two zeros per byte of `len` and hands back those zeros.
///
/// # Safety
/// The caller must leave the tail valid UTF-8 (ASCII hex digits).
unsafe fn grow(out: &mut String, len: usize) -> &mut [u8] {
	let start = out.len();
	// SAFETY: zeros are ASCII; the caller keeps the tail UTF-8.
	let buf = unsafe { out.as_mut_vec() };
	buf.resize(start + len * 2, 0);
	&mut buf[start..]
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Lengths around every kernel's block size (16, 32, 64 bytes) and its
	/// scalar tail.
	const LENGTHS: [usize; 12] = [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 1000];

	fn bytes(len: usize) -> Vec<u8> {
		(0..len).map(|i| (i * 167 + 13) as u8).collect()
	}

	/// What the formatter spells, the reference the kernels must match.
	fn naive(bytes: &[u8]) -> String {
		use std::fmt::Write as _;
		bytes.iter().fold(String::new(), |mut out, b| {
			let _ = write!(out, "{b:02x}");
			out
		})
	}

	#[test]
	fn encoding_matches_the_formatter_at_every_kernel_boundary() {
		for len in LENGTHS {
			let data = bytes(len);
			let mut appended = String::from("X'");
			encode_upper_into(&data, &mut appended);
			assert_eq!(encode(&data), naive(&data), "len {len}");
			assert_eq!(appended, format!("X'{}", naive(&data).to_uppercase()), "len {len}");
		}
	}

	#[test]
	fn decoding_round_trips_either_case() {
		for len in LENGTHS {
			let data = bytes(len);
			let text = naive(&data);
			assert_eq!(decode(text.as_bytes()), Some(data.clone()), "len {len}");
			assert_eq!(decode(text.to_uppercase().as_bytes()), Some(data), "len {len}");
		}
	}

	#[test]
	fn decoding_rejects_odd_lengths_and_non_digits_anywhere() {
		let text = naive(&bytes(64));
		assert_eq!(decode(&text.as_bytes()[1..]), None);
		for at in [0, 15, 16, 63, 64, 127] {
			for bad in [b'g', b'G', b' ', b'+', b'/', b':', b'@', b'`', 0x80, 0xff] {
				let mut bytes = text.clone().into_bytes();
				bytes[at] = bad;
				assert_eq!(decode(&bytes), None, "{bad:#x} at {at}");
			}
		}
	}

	#[test]
	fn arrays_take_exactly_their_length() {
		let id = naive(&bytes(32));
		assert_eq!(decode_array::<32>(id.as_bytes()), Some(bytes(32).try_into().unwrap()));
		assert_eq!(decode_array::<32>(&id.as_bytes()[2..]), None);
		assert_eq!(decode_array::<31>(id.as_bytes()), None);
		assert_eq!(decode_array::<0>(b""), Some([]));
	}
}
