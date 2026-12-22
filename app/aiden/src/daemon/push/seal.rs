//! What a push says, sealed for the one phone that holds the grant's key:
//! the gateway and the push services carry it without reading it.
//!
//! The sealing is [`crate::sealed`]'s, bound to the notification's id and
//! its kind, so a payload opens only as the notification of the grant, id
//! and kind it was sealed for. The plaintext is JSON ([`Text`]); the
//! gateway takes at most [`MAX_SEALED`] bytes, so the text is cut to fit.

use serde::Serialize;

use crate::sealed::{OVERHEAD, cut, written};

/// The most bytes of a sealed payload (before its base64url) the gateway
/// takes: with its envelope it must fit an APNs payload and an FCM
/// message's data.
pub(super) const MAX_SEALED: usize = 2560;

/// The most bytes of plaintext that seal into [`MAX_SEALED`].
const MAX_PLAIN: usize = MAX_SEALED - OVERHEAD;

/// What a push says, in the clear.
#[derive(Clone, Copy, Debug)]
pub(super) struct Text<'a> {
	/// Its number among the grant's pushes: the phone drops one that is
	/// not above the last it showed for the notification.
	pub(super) seq:   u64,
	/// When it was said, in Unix seconds.
	pub(super) at:    u64,
	/// This host's name.
	pub(super) host:  &'a str,
	/// The pane it is about.
	pub(super) pane:  u64,
	/// The notification's title.
	pub(super) title: &'a str,
	/// Its body.
	pub(super) body:  &'a str,
}

/// [`Text`] as the phone reads it (version 1 of the plaintext).
#[derive(Serialize)]
struct Plain<'a> {
	/// The plaintext's version.
	v:       u8,
	/// [`Text::seq`].
	seq:     u64,
	/// [`Text::at`].
	at:      u64,
	/// [`Text::host`].
	host:    &'a str,
	/// [`Text::pane`].
	pane:    u64,
	/// [`Text::title`], cut to fit.
	title:   &'a str,
	/// [`Text::body`], cut to fit.
	body:    &'a str,
	/// The notification's buttons: none, an approval is answered in the
	/// app.
	actions: &'static [&'static str],
}

impl Text<'_> {
	/// The plaintext: its JSON, within [`MAX_PLAIN`] bytes. A text too long
	/// for that loses the end of its body, and only once the body is gone
	/// the end of its title, each cut between two characters.
	pub(super) fn plain(&self) -> Vec<u8> {
		let whole = self.json(self.title, self.body);
		if whole.len() <= MAX_PLAIN {
			return whole;
		}
		let room = MAX_PLAIN.saturating_sub(self.json("", "").len());
		let title = cut(self.title, room);
		let body = cut(self.body, room - written(title));
		self.json(title, body)
	}

	/// The plaintext saying `title` and `body`.
	fn json(&self, title: &str, body: &str) -> Vec<u8> {
		let plain = Plain {
			v: 1,
			seq: self.seq,
			at: self.at,
			host: self.host,
			pane: self.pane,
			title,
			body,
			actions: &[],
		};
		serde_json::to_vec(&plain).unwrap_or_default()
	}
}

#[cfg(test)]
mod tests {
	use aiden_encoding::{
		base64::{Engine as _, URL_SAFE_NO_PAD},
		hex,
	};

	use super::{super::Kind, *};
	use crate::sealed::{NONCE_LEN, SealError, aad, open, seal_with};

	/// The known-answer vector made with another implementation.
	const VECTOR: &str = include_str!("testdata/sealed-v1.json");

	/// The vector's member `name`.
	fn member(vector: &serde_json::Value, name: &str) -> String {
		vector[name].as_str().expect("a string member").to_owned()
	}

	/// A text of host `h` saying `title` and `body`.
	fn text<'a>(title: &'a str, body: &'a str) -> Text<'a> {
		Text { seq: 1, at: 1, host: "h", pane: 1, title, body }
	}

	/// The title and body `plain` says.
	fn said(plain: &[u8]) -> (String, String) {
		let json: serde_json::Value = serde_json::from_slice(plain).expect("JSON");
		(member(&json, "title"), member(&json, "body"))
	}

	#[test]
	fn the_known_answer_seals_byte_for_byte_and_opens_only_as_its_kind() {
		let vector: serde_json::Value = serde_json::from_str(VECTOR).expect("the vector");
		let key: [u8; 32] =
			hex::decode_array(member(&vector, "key_hex").as_bytes()).expect("the key");
		let nonce: [u8; NONCE_LEN] =
			hex::decode_array(member(&vector, "nonce_hex").as_bytes()).expect("the nonce");
		let (grant, id) = (member(&vector, "grant"), member(&vector, "id"));
		let sealed = member(&vector, "sealed");
		let data = aad(&grant, &id, Kind::NeedsYou.as_str());
		assert_eq!(hex::encode(&data), member(&vector, "aad_hex"));

		let plain = Text {
			seq:   7,
			at:    1_794_330_000,
			host:  "devbox",
			pane:  12,
			title: "omp · aiden",
			body:  "Waiting for you: Allow edit to src/main.rs?",
		}
		.plain();
		assert_eq!(String::from_utf8_lossy(&plain), member(&vector, "plaintext"));
		assert_eq!(seal_with(&key, nonce, &data, &plain, MAX_SEALED).as_deref(), Ok(sealed.as_str()));
		assert_eq!(open(&key, &grant, &id, Kind::NeedsYou.as_str(), &sealed), Some(plain));

		assert_eq!(member(&vector, "tampered_kind"), Kind::Finished.as_str());
		assert_eq!(open(&key, &grant, &id, Kind::Finished.as_str(), &sealed), None);
		assert_eq!(
			open(&[9; 32], &grant, &id, Kind::NeedsYou.as_str(), &sealed),
			None,
			"another phone's key"
		);
	}

	#[test]
	fn a_text_fits_whole_at_the_limit_and_loses_a_character_one_byte_past_it() {
		let room = MAX_PLAIN - text("", "").plain().len();
		let fits = "x".repeat(room - 2);
		let plain = text("ab", &fits).plain();
		assert_eq!(plain.len(), MAX_PLAIN);
		assert_eq!(said(&plain), (String::from("ab"), fits.clone()));
		let sealed = seal_with(&[1; 32], [2; NONCE_LEN], b"", &plain, MAX_SEALED).expect("sealed");
		assert_eq!(URL_SAFE_NO_PAD.decode(&sealed).expect("base64url").len(), MAX_SEALED);
		let longer = [&plain[..], b" "].concat();
		assert_eq!(
			seal_with(&[1; 32], [2; NONCE_LEN], b"", &longer, MAX_SEALED),
			Err(SealError::TooLong)
		);

		let over = format!("{fits}x");
		let plain = text("ab", &over).plain();
		assert_eq!(plain.len(), MAX_PLAIN);
		assert_eq!(said(&plain), (String::from("ab"), fits));
	}

	#[test]
	fn a_long_text_is_cut_between_characters_the_body_before_the_title() {
		let room = MAX_PLAIN - text("", "").plain().len();
		// An odd number of bytes is left for a body of two-byte letters.
		let title = if room % 2 == 0 { "a" } else { "ab" };
		let left = room - title.len();
		let plain = text(title, &"é".repeat(room)).plain();
		assert_eq!(plain.len(), MAX_PLAIN - 1, "half a letter does not go in");
		assert_eq!(said(&plain), (title.to_owned(), "é".repeat(left / 2)));

		// Escapes count as what they take written out.
		let plain = text(title, &"\"\n\u{1}🦀".repeat(room)).plain();
		assert!(plain.len() <= MAX_PLAIN && plain.len() > MAX_PLAIN - 6, "{}", plain.len());
		let (_, body) = said(&plain);
		assert!("\"\n\u{1}🦀".repeat(room).starts_with(&body));

		// The title gives way only once the body is gone.
		let plain = text(&"é".repeat(room), "éé").plain();
		assert!(plain.len() <= MAX_PLAIN);
		assert_eq!(said(&plain), ("é".repeat(room / 2), String::new()));
	}
}
