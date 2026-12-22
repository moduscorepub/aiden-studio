//! `data:` URLs: a media type and parameters, followed by literal or base64
//! bytes.

use std::borrow::Cow;

use crate::{base64, percent};

const DEFAULT_MEDIA_TYPE: &str = aiden_filetype::mime::TEXT_PLAIN;

/// The text after an ASCII-case-insensitive `data:` scheme, if present.
pub fn strip_scheme(url: &str) -> Option<&str> {
	let url = url.trim();
	url.get(..5)
		.filter(|start| start.eq_ignore_ascii_case("data:"))
		.map(|_| &url[5..])
}

/// A parsed `data:` URL, before decoding its payload.
#[derive(Clone, Copy, Debug)]
pub struct DataUrl<'a> {
	metadata: &'a str,
	payload:  &'a str,
	base64:   bool,
}

impl<'a> DataUrl<'a> {
	/// Drops the fragment, splits the URL at its first comma and recognizes a
	/// final `;base64` flag. As in browsers, the fragment starts at the first
	/// `#`, so a `#` meant as data must be written `%23`.
	pub fn parse(url: &'a str) -> Option<Self> {
		let url = strip_scheme(url)?;
		let url = url.split_once('#').map_or(url, |(url, _fragment)| url);
		let (metadata, payload) = url.split_once(',')?;
		let (metadata, base64) = metadata
			.rsplit_once(';')
			.filter(|(_, flag)| flag.trim_ascii().eq_ignore_ascii_case("base64"))
			.map_or((metadata, false), |(metadata, _)| (metadata, true));
		Some(Self { metadata: metadata.trim(), payload, base64 })
	}

	/// Also recognizes a bare `base64` token before other parameters, as
	/// accepted by legacy notebook image imports.
	pub fn parse_with_legacy_base64(url: &'a str) -> Option<Self> {
		let mut data = Self::parse(url)?;
		data.base64 = data.base64
			|| data
				.metadata
				.split(';')
				.any(|part| part.eq_ignore_ascii_case("base64"));
		Some(data)
	}

	/// The declared type and subtype, defaulting to `text/plain` if omitted.
	pub fn media_type(self) -> &'a str {
		let media_type = self.metadata.split(';').next().unwrap_or_default().trim();
		if media_type.is_empty() {
			DEFAULT_MEDIA_TYPE
		} else {
			media_type
		}
	}

	/// The media type and its parameters, excluding a final `;base64` flag.
	pub fn content_type(self) -> Cow<'a, str> {
		if self.metadata.is_empty() {
			Cow::Borrowed(DEFAULT_MEDIA_TYPE)
		} else if self.metadata.starts_with(';') {
			Cow::Owned(format!("{DEFAULT_MEDIA_TYPE}{}", self.metadata))
		} else {
			Cow::Borrowed(self.metadata)
		}
	}

	/// Whether the payload is base64-encoded.
	pub const fn is_base64(self) -> bool {
		self.base64
	}

	/// The payload after percent decoding, but before any base64 decoding.
	pub fn encoded_payload(self) -> Cow<'a, [u8]> {
		percent::decode(self.payload.as_bytes())
	}

	/// Decodes percent escapes, then applies forgiving base64 when flagged.
	///
	/// # Errors
	///
	/// Returns a base64 decoding error for an invalid base64 payload.
	pub fn decode(self) -> Result<Cow<'a, [u8]>, base64::DecodeError> {
		let payload = self.encoded_payload();
		if self.base64 {
			base64::decode_forgiving(&payload).map(Cow::Owned)
		} else {
			Ok(payload)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn encoded_base64_symbols_and_whitespace_are_unescaped_first() {
		let data = DataUrl::parse(" DaTa:Image/SVG+XML;charset=utf-8;BaSe64,%2b%2F8%3D%0A ").unwrap();
		assert_eq!(data.media_type(), "Image/SVG+XML");
		assert_eq!(data.content_type(), "Image/SVG+XML;charset=utf-8");
		assert_eq!(data.decode().unwrap().as_ref(), b"\xfb\xff");
		assert_eq!(
			DataUrl::parse("data:;base64,YQ")
				.unwrap()
				.decode()
				.unwrap()
				.as_ref(),
			b"a",
		);
		assert!(DataUrl::parse("data:;base64,A%").unwrap().decode().is_err());
	}

	#[test]
	fn literal_data_keeps_bytes_and_only_the_final_flag_controls_base64() {
		let data = DataUrl::parse("data:;charset=utf-8;tag=base64,é,%ff%2b+%").unwrap();
		assert_eq!(data.media_type(), "text/plain");
		assert_eq!(data.content_type(), "text/plain;charset=utf-8;tag=base64");
		assert_eq!(data.decode().unwrap().as_ref(), b"\xc3\xa9,\xff++%");
		let data = DataUrl::parse("data:;base64;charset=utf-8,YQ").unwrap();
		assert_eq!(data.decode().unwrap().as_ref(), b"YQ");
		let data = DataUrl::parse("data:,").unwrap();
		assert_eq!(data.content_type(), "text/plain");
		assert!(data.decode().unwrap().is_empty());
		assert!(DataUrl::parse("data:image/png;base64").is_none());
		assert!(DataUrl::parse("file:a,b").is_none());
	}

	#[test]
	fn the_fragment_is_not_data() {
		let data = DataUrl::parse("data:image/svg+xml,<svg fill='#f00'/>#frag").unwrap();
		assert_eq!(data.decode().unwrap().as_ref(), b"<svg fill='");
		let data = DataUrl::parse("data:;base64,YQ#Zm9v").unwrap();
		assert_eq!(data.decode().unwrap().as_ref(), b"a");
		assert_eq!(
			DataUrl::parse("data:,%23#x")
				.unwrap()
				.decode()
				.unwrap()
				.as_ref(),
			b"#"
		);
		// A `#` before the comma leaves no payload separator.
		assert!(DataUrl::parse("data:text/plain#x,abc").is_none());
	}
}
