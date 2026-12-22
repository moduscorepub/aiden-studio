//! Text sealed between a host and the one phone that holds a grant's key:
//! the push gateway and the push services carry it without reading it.
//!
//! `sealed = base64url(nonce[12] || AES-256-GCM(key, nonce, plaintext, aad))`
//! with the 16-byte tag appended, and
//! `aad = "aiden-push v1\0" || grant || "\0" || id || "\0" || kind`, so a
//! payload opens only as what it was sealed for: the `id` of grant `grant`
//! and its `kind`. A host seals its notifications (`daemon::push`) and its
//! activity's text ([`crate::activity`]), a phone the answers it sends back.

use aes_gcm::{Aes256Gcm, KeyInit, aead::AeadInOut};
use aiden_encoding::base64::{Engine as _, URL_SAFE_NO_PAD};

/// A nonce's length in bytes.
pub(crate) const NONCE_LEN: usize = 12;

/// The authentication tag's length in bytes.
const TAG_LEN: usize = 16;

/// How many bytes sealing adds to a plaintext, before the base64url: a
/// plaintext of `max - OVERHEAD` bytes is the longest [`seal`] takes.
pub(crate) const OVERHEAD: usize = NONCE_LEN + TAG_LEN;

/// Sealing failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
	/// The system gave no random bytes for the nonce.
	#[error("{}", aiden_i18n::tr!("cli.sealed.error_random"))]
	Random,
	/// The sealed text would be longer than its carrier takes.
	#[error("{}", aiden_i18n::tr!("cli.sealed.error_too_long"))]
	TooLong,
}

/// What authenticates a payload with its text: the `id` of grant `grant` it
/// is for and its `kind`.
pub(crate) fn aad(grant: &str, id: &str, kind: &str) -> Vec<u8> {
	[&b"aiden-push v1\0"[..], grant.as_bytes(), b"\0", id.as_bytes(), b"\0", kind.as_bytes()].concat()
}

/// Seals `plain` for grant `grant`, bound to `id` and `kind`, under a fresh
/// random nonce (one per message, never used twice under a key): base64url,
/// no padding, of nonce ‖ ciphertext ‖ tag.
///
/// # Errors
/// [`SealError::TooLong`] when the result would decode to more than `max`
/// bytes, [`SealError::Random`] when the system gives no random bytes.
pub fn seal(
	key: &[u8; 32],
	grant: &str,
	id: &str,
	kind: &str,
	plain: &[u8],
	max: usize,
) -> Result<String, SealError> {
	let mut nonce = [0; NONCE_LEN];
	getrandom::fill(&mut nonce).map_err(|_| SealError::Random)?;
	seal_with(key, nonce, &aad(grant, id, kind), plain, max)
}

/// [`seal`] with the nonce and the authenticated data given: what a
/// known-answer test compares byte for byte.
///
/// # Errors
/// [`SealError::TooLong`] when the result would decode to more than `max`
/// bytes.
pub(crate) fn seal_with(
	key: &[u8; 32],
	nonce: [u8; NONCE_LEN],
	aad: &[u8],
	plain: &[u8],
	max: usize,
) -> Result<String, SealError> {
	if plain.len() + OVERHEAD > max {
		return Err(SealError::TooLong);
	}
	let mut sealed = Vec::with_capacity(plain.len() + OVERHEAD);
	sealed.extend_from_slice(&nonce);
	sealed.extend_from_slice(plain);
	let tag = Aes256Gcm::new(&(*key).into())
		.encrypt_inout_detached(&nonce.into(), aad, (&mut sealed[NONCE_LEN..]).into())
		.map_err(|_| SealError::TooLong)?;
	sealed.extend_from_slice(&tag);
	Ok(URL_SAFE_NO_PAD.encode(sealed))
}

/// What [`seal`] sealed; `None` when `sealed` does not open as the `id` and
/// `kind` of grant `grant` under `key` (another key, id or kind, damaged
/// text).
#[must_use]
pub fn open(key: &[u8; 32], grant: &str, id: &str, kind: &str, sealed: &str) -> Option<Vec<u8>> {
	use aes_gcm::aead::inout::InOutBuf;

	let bytes = URL_SAFE_NO_PAD.decode(sealed).ok()?;
	let (&nonce, rest) = bytes.split_first_chunk::<NONCE_LEN>()?;
	let (body, &tag) = rest.split_last_chunk::<TAG_LEN>()?;
	let mut plain = vec![0; body.len()];
	let buffer = InOutBuf::new(body, &mut plain).ok()?;
	Aes256Gcm::new(&(*key).into())
		.decrypt_inout_detached(&nonce.into(), &aad(grant, id, kind), buffer, &tag.into())
		.ok()?;
	Some(plain)
}

/// How many bytes `c` takes inside a JSON string as `serde_json` writes
/// it: a quote, a backslash and the control characters are escaped.
const fn escaped(c: char) -> usize {
	match c {
		'"' | '\\' | '\u{8}' | '\t' | '\n' | '\u{c}' | '\r' => 2,
		'\0'..='\u{1f}' => 6,
		_ => c.len_utf8(),
	}
}

/// How many bytes `text` takes inside a JSON string ([`escaped`]): what a
/// plaintext grows by when it says `text`.
pub(crate) fn written(text: &str) -> usize {
	text.chars().map(escaped).sum()
}

/// The longest start of `text` that takes at most `room` bytes inside a
/// JSON string, ending between two characters: how a plaintext too long
/// for its carrier is cut to fit.
pub(crate) fn cut(text: &str, room: usize) -> &str {
	let mut used = 0;
	for (at, c) in text.char_indices() {
		used += escaped(c);
		if used > room {
			return &text[..at];
		}
	}
	text
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The key the tests seal under.
	const KEY: [u8; 32] = [7; 32];

	#[test]
	fn a_sealed_text_opens_only_under_its_key_grant_id_and_kind() {
		let sealed = seal(&KEY, "g", "g.activity", "activity", b"hello", 64).expect("sealed");
		assert_eq!(open(&KEY, "g", "g.activity", "activity", &sealed), Some(b"hello".to_vec()));
		assert_eq!(open(&[8; 32], "g", "g.activity", "activity", &sealed), None, "another key");
		assert_eq!(open(&KEY, "h", "g.activity", "activity", &sealed), None, "another grant");
		assert_eq!(open(&KEY, "g", "g.answer", "activity", &sealed), None, "another id");
		assert_eq!(open(&KEY, "g", "g.activity", "answer", &sealed), None, "another kind");
		// The members are told apart: none borrows from its neighbour.
		assert_eq!(open(&KEY, "g\0g", ".activity", "activity", &sealed), None);
	}

	#[test]
	fn damaged_or_short_text_does_not_open() {
		let sealed = seal(&KEY, "g", "i", "k", b"hello", 64).expect("sealed");
		let mut bytes = URL_SAFE_NO_PAD.decode(&sealed).expect("base64url");
		let last = bytes.len() - 1;
		bytes[last] ^= 1;
		assert_eq!(open(&KEY, "g", "i", "k", &URL_SAFE_NO_PAD.encode(&bytes)), None, "the tag");
		bytes[last] ^= 1;
		bytes[NONCE_LEN] ^= 1;
		assert_eq!(open(&KEY, "g", "i", "k", &URL_SAFE_NO_PAD.encode(&bytes)), None, "the text");
		let tagless = URL_SAFE_NO_PAD.encode([0; OVERHEAD - 1]);
		for short in ["", "AAAA", tagless.as_str(), "not base64url!"] {
			assert_eq!(open(&KEY, "g", "i", "k", short), None, "{short}");
		}
	}

	#[test]
	fn a_text_seals_up_to_the_bound_and_not_a_byte_past_it() {
		let max = 100;
		let fits = vec![b'x'; max - OVERHEAD];
		let sealed = seal(&KEY, "g", "i", "k", &fits, max).expect("sealed");
		assert_eq!(URL_SAFE_NO_PAD.decode(&sealed).expect("base64url").len(), max);
		assert_eq!(open(&KEY, "g", "i", "k", &sealed), Some(fits.clone()));
		let over = [&fits[..], b"x"].concat();
		assert_eq!(seal(&KEY, "g", "i", "k", &over, max), Err(SealError::TooLong));
		// An empty text is the tag and the nonce alone.
		assert_eq!(seal(&KEY, "g", "i", "k", b"", OVERHEAD - 1), Err(SealError::TooLong));
		let empty = seal(&KEY, "g", "i", "k", b"", OVERHEAD).expect("sealed");
		assert_eq!(open(&KEY, "g", "i", "k", &empty), Some(Vec::new()));
	}

	#[test]
	fn two_seals_of_one_text_differ_by_their_nonce() {
		let first = seal(&KEY, "g", "i", "k", b"hello", 64).expect("sealed");
		let second = seal(&KEY, "g", "i", "k", b"hello", 64).expect("sealed");
		assert_ne!(first, second);
	}

	#[test]
	fn a_cut_ends_between_characters_and_counts_escapes_as_written() {
		assert_eq!(cut("héllo", 2), "h", "half a letter does not go in");
		assert_eq!(cut("héllo", 3), "hé");
		assert_eq!(cut("a\"b", 2), "a", "a quote takes two bytes");
		assert_eq!(cut("a\"b", 3), "a\"");
		assert_eq!(cut("\u{1}x", 5), "", "a control character takes six");
		assert_eq!(cut("\u{1}x", 6), "\u{1}");
		assert_eq!(cut("🦀", 3), "");
		assert_eq!(cut("abc", 3), "abc");
		assert_eq!(cut("abc", 0), "");
		let text = "a\"\n\u{1}é🦀";
		let json = serde_json::to_string(text).expect("JSON");
		assert_eq!(written(text), json.len() - 2);
	}
}
