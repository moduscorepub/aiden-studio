//! Clipboard representations. A flavor's offered key names the bytes on the
//! pasteboard; its file type describes those bytes to the receiving program.

use std::borrow::Cow;

use crate::{FileType, mime};

/// The two UTF-8 string representations of a standard clipboard item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Text {
	/// Plain text for insertion.
	Plain,
	/// An HTML fragment.
	Html,
}

impl Text {
	/// Classify either standard string representation, including parameters.
	pub fn from_mime(key: &str) -> Option<Self> {
		if mime::is(key, mime::TEXT_PLAIN) {
			Some(Self::Plain)
		} else if mime::is(key, mime::TEXT_HTML) {
			Some(Self::Html)
		} else {
			None
		}
	}
}

/// Text targets advertised on Linux, most preferred first, including X11 atoms.
pub const LINUX_TEXT: [&str; 5] =
	[mime::TEXT_PLAIN_UTF8, "UTF8_STRING", mime::TEXT_PLAIN, "STRING", "TEXT"];
/// Drag targets accepted on Wayland: file URLs before UTF-8 text.
pub const WAYLAND_DROP: [&str; 4] =
	[mime::TEXT_URI_LIST, LINUX_TEXT[0], LINUX_TEXT[1], LINUX_TEXT[2]];

/// Select an offered key, not a normalized copy. Prefer literal matches in
/// `wanted` order, then equivalent MIME essences; native atoms match exactly.
pub fn preferred<'a>(
	offered: impl IntoIterator<Item = &'a str> + Clone,
	wanted: &[&str],
) -> Option<&'a str> {
	wanted
		.iter()
		.find_map(|&want| offered.clone().into_iter().find(|&offer| offer == want))
		.or_else(|| {
			wanted
				.iter()
				.filter(|want| mime::family(want).is_some())
				.find_map(|&want| {
					offered
						.clone()
						.into_iter()
						.find(|&offer| mime::is(offer, want))
				})
		})
}

/// The narrowest MIME pattern that advertises both share items.
///
/// Unknown vendor types retain their family, and items of unrelated families
/// accept any type. Parameters on otherwise equal types do not change the
/// family.
pub fn share_type<'a>(a: &'a str, b: &'a str) -> Cow<'a, str> {
	if a == b {
		return Cow::Borrowed(a);
	}
	if mime::is(a, b) {
		return Cow::Borrowed(mime::essence(a));
	}
	if let Some(family) = mime::family(a)
		&& mime::is_family(b, family)
	{
		if mime::subtype(a) == Some("*") {
			return Cow::Borrowed(mime::essence(a));
		}
		return Cow::Owned(format!("{family}/*"));
	}
	Cow::Borrowed("*/*")
}

/// An encoded picture and its pasteboard names on hosts that use native types.
#[derive(Clone, Copy)]
pub struct PictureFlavor {
	/// The file type of the encoded bytes.
	pub kind:  FileType,
	/// The native UTI on Apple pasteboards and item providers.
	pub apple: &'static str,
	windows:   Option<&'static str>,
}

/// PNG, the flavor hosts write a copied raster picture in.
pub const PNG: PictureFlavor =
	PictureFlavor { kind: FileType::Png, apple: "public.png", windows: Some("PNG") };

/// Pictures chat programs can receive without re-encoding. This is a
/// clipboard capability, not a restriction on files a decoder can open.
pub const CHAT_PICTURES: [PictureFlavor; 4] = [
	PNG,
	PictureFlavor { kind: FileType::Jpeg, apple: "public.jpeg", windows: Some("JFIF") },
	PictureFlavor { kind: FileType::Gif, apple: "com.compuserve.gif", windows: Some("GIF") },
	PictureFlavor { kind: FileType::Webp, apple: "org.webmproject.webp", windows: None },
];

const CANVAS_EXTRA: [PictureFlavor; 2] = [
	PictureFlavor { kind: FileType::Svg, apple: "public.svg-image", windows: None },
	PictureFlavor { kind: FileType::Tiff, apple: "public.tiff", windows: None },
];

/// Whether this picture encoding can pass through to chat without conversion.
pub fn supports_picture(kind: FileType) -> bool {
	CHAT_PICTURES.iter().any(|picture| picture.kind == kind)
}

/// Classify an advertised chat picture by MIME, recognizing catalog aliases.
pub fn picture_from_mime(key: &str) -> Option<FileType> {
	FileType::from_mime(key).filter(|&kind| supports_picture(kind))
}

/// The longest prefix a chat picture requires for identification.
pub const PICTURE_HEAD: usize = 12;

/// Identify a chat picture from its bounded prefix.
pub fn sniff_picture(bytes: &[u8]) -> Option<FileType> {
	FileType::sniff(&bytes[..bytes.len().min(PICTURE_HEAD)]).filter(|&kind| supports_picture(kind))
}

fn picture_rank<'a>(key: &str, formats: impl Iterator<Item = &'a PictureFlavor>) -> Option<usize> {
	let declared = mime::family(key).and_then(|_| FileType::from_mime(key));
	formats.enumerate().find_map(|(i, picture)| {
		let offset = if key == picture.apple {
			0
		} else if declared == Some(picture.kind) {
			1
		} else if picture.windows == Some(key) {
			2
		} else {
			return None;
		};
		Some(3 * i + offset)
	})
}

/// Canvas image flavors in paste preference order. Unrecognized flavors
/// are not requested, even if they happen to contain a picture.
pub fn canvas_picture_rank(key: &str) -> Option<usize> {
	picture_rank(key, CHAT_PICTURES.iter().chain(&CANVAS_EXTRA))
}

/// Raw keys to request for a chat. Some providers can return a picture
/// under its own MIME type even when the clipboard description omits it.
pub fn chat_picture_keys<'a>(offered: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
	let mut keys: Vec<_> = CHAT_PICTURES.iter().map(|p| p.kind.mime()).collect();
	for key in offered {
		if !keys.contains(&key) && picture_rank(key, CHAT_PICTURES.iter()).is_some() {
			keys.push(key);
		}
	}
	keys
}

/// A chat's OSC paste request: PNG, JPEG, WebP, GIF, else plain text.
/// Return both the original key to request and the type to declare.
pub fn chat_offer<'a>(
	offered: impl Iterator<Item = &'a str> + Clone,
) -> Option<(&'a str, FileType)> {
	for kind in [FileType::Png, FileType::Jpeg, FileType::Webp, FileType::Gif, FileType::PlainText] {
		if let Some(key) = preferred(offered.clone(), kind.mimes()) {
			return Some((key, kind));
		}
	}
	None
}

/// What the paste receiver accepts: original picture bytes or PNG alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PictureAs {
	/// Use originally encoded bytes when chat accepts their format.
	Copied,
	/// A file-saving receiver requires a lossless PNG.
	Png,
}

/// What to hand the consumer for the selected pasteboard representation.
pub enum PictureBytes<B> {
	/// Original encoded bytes and the type actually identified.
	Ready(FileType, B),
	/// A PNG-only receiver must decode and re-encode these bytes.
	Decode(B),
}

impl PictureAs {
	/// Identify bytes rather than trusting flavor names. A copied animation
	/// wins when offered first; for JPEG prefer a later lossless PNG. A PNG-
	/// only receiver can use another picture only after decoding it.
	pub fn select<B: AsRef<[u8]>>(self, copies: impl Iterator<Item = B>) -> Option<PictureBytes<B>> {
		let mut first = None;
		for bytes in copies {
			let Some(kind) = sniff_picture(bytes.as_ref()) else {
				continue;
			};
			if kind == FileType::Png
				|| (self == Self::Copied && first.is_none() && kind != FileType::Jpeg)
			{
				return Some(PictureBytes::Ready(kind, bytes));
			}
			if first.is_none() {
				first = Some((kind, bytes));
			}
		}
		first.map(|(kind, bytes)| match self {
			Self::Copied => PictureBytes::Ready(kind, bytes),
			Self::Png => PictureBytes::Decode(bytes),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn requests_the_offered_spelling_but_declares_the_image_identity() {
		let offers = ["text/plain", "image/webp", " IMAGE/PJPEG;name=photo.jpg "];
		assert_eq!(chat_offer(offers.into_iter()), Some((offers[2], FileType::Jpeg)));
		let text = ["text/plainly", "TEXT/PLAIN;charset=utf-8"];
		assert_eq!(chat_offer(text.into_iter()), Some((text[1], FileType::PlainText)));
	}

	#[test]
	fn shares_vendor_types_without_confining_them_to_known_formats() {
		assert_eq!(share_type("model/vnd.one", "MODEL/vnd.two"), "model/*");
		assert_eq!(share_type("model/*", "audio/vnd.two"), "*/*");
		assert_eq!(share_type("text/plain;charset=utf-8", "TEXT/PLAIN"), "text/plain");
	}

	#[test]
	fn reads_the_literal_native_target_before_a_parameterized_fallback() {
		let offers = ["TEXT/PLAIN;charset=UTF-16", "UTF8_STRING"];
		assert_eq!(preferred(offers, &LINUX_TEXT), Some("UTF8_STRING"));
		assert_eq!(
			preferred(["TEXT/HTML;charset=utf-8"], &[mime::TEXT_HTML]),
			Some("TEXT/HTML;charset=utf-8")
		);
	}
}
