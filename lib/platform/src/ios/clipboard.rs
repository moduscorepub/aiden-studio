//! The general pasteboard (`UIPasteboard`): text, HTML, a picture of any
//! type a codec here or the system reads, file URLs and raw flavors of any
//! UTI.
//!
//! `UIPasteboard`'s own shorthands fall short of what apps copy: `hasImages`
//! and `image` know PNG, JPEG, GIF and TIFF, not the WebP Safari copies off
//! a page nor a HEIC, and `string` answers a link's address even where the
//! link only says where a copied picture came from (Safari's Copy on an
//! image holds the picture and its address). Pictures are found by their
//! types' conformance instead ([`is_picture`]), in every item, and a link
//! beside one is not the pasteboard's text ([`text_of`]).

use std::sync::Arc;

use objc2::{
	ClassType, msg_send,
	rc::Retained,
	runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSIndexSet, NSString, NSURL};
use aiden_filetype::clipboard::{CHAT_PICTURES, PNG};

use super::uikit::UIPasteboard;
use crate::{ClipboardData, Image};

/// The UTI of HTML.
const HTML: &str = "public.html";
/// The UTI of UTF-8 plain text.
const TEXT: &str = "public.utf8-plain-text";
/// The UTI every picture's type conforms to.
const ANY_IMAGE: &str = "public.image";
/// The UTI every text's type conforms to (plain text, RTF, HTML): a link's
/// does not.
const ANY_TEXT: &str = "public.text";
/// `UIPasteboard`'s archive of the `UIImage` its `image` setter was given,
/// beside that picture's PNG and JPEG data: no image file itself.
const UIKIT_IMAGE: &str = "com.apple.uikit.image";

/// The general pasteboard.
fn general() -> Retained<UIPasteboard> {
	// SAFETY: a class method returning the system-wide pasteboard.
	unsafe { msg_send![UIPasteboard::class(), generalPasteboard] }
}

/// The pasteboard's plain text ([`text_of`]).
pub fn text() -> Option<String> {
	let board = general();
	text_of(&board, &item_types(&board))
}

/// The plain text of `board`, whose items have the types `items`: a link
/// alone reads as its address (`string` answers it), but not beside a
/// picture and no text, where it only says where the picture came from:
/// pasted, that pasteboard is the picture.
fn text_of(board: &UIPasteboard, items: &[Vec<String>]) -> Option<String> {
	let kinds = || items.iter().flatten();
	if kinds().any(|kind| is_picture(kind)) && !kinds().any(|kind| conforms(kind, ANY_TEXT)) {
		return None;
	}
	// SAFETY: `string` returns the first item's text, or nil.
	let text: Option<Retained<NSString>> = unsafe { msg_send![board, string] };
	text.map(|text| text.to_string())
}

/// Whether the pasteboard holds what Paste takes: text (a link too,
/// `hasStrings`) or a picture of any type (`hasImages`, and the types it
/// does not count). Reads none of it, only what the items are, so asking
/// never shows the system's paste prompt.
pub fn has_content() -> bool {
	let board = general();
	// SAFETY: `hasStrings` and `hasImages` return a `BOOL`.
	let known = unsafe {
		let strings: bool = msg_send![&*board, hasStrings];
		let images: bool = msg_send![&*board, hasImages];
		strings || images
	};
	known
		|| item_types(&board)
			.iter()
			.flatten()
			.any(|kind| is_picture(kind))
}

/// Whether type `kind` (a UTI) conforms to type `to`; false for a type the
/// system does not know.
fn conforms(kind: &str, to: &str) -> bool {
	let Some(types) = AnyClass::get(c"UTType") else {
		return false;
	};
	// SAFETY: `typeWithIdentifier:` takes an identifier and answers its
	// type, or nil when nothing declares it; `conformsToType:` takes a type
	// and returns a `BOOL`.
	unsafe {
		let kind: Option<Retained<AnyObject>> =
			msg_send![types, typeWithIdentifier: &*NSString::from_str(kind)];
		let to: Option<Retained<AnyObject>> =
			msg_send![types, typeWithIdentifier: &*NSString::from_str(to)];
		match (kind, to) {
			(Some(kind), Some(to)) => msg_send![&*kind, conformsToType: &*to],
			_ => false,
		}
	}
}

/// Whether type `kind` (a UTI) holds a picture's data.
fn is_picture(kind: &str) -> bool {
	kind != UIKIT_IMAGE && conforms(kind, ANY_IMAGE)
}

/// Replaces the pasteboard with `text`.
pub fn set_text(text: &str) {
	// SAFETY: `setString:` takes a string.
	let _: () = unsafe { msg_send![&*general(), setString: &*NSString::from_str(text)] };
}

/// Every flavor on the pasteboard: its text ([`text_of`]), HTML, picture
/// ([`picture`]) and files.
pub fn read() -> ClipboardData {
	let board = general();
	let items = item_types(&board);
	// SAFETY: `dataForPasteboardType:` takes a UTI and returns the first
	// item's data of that type, or nil.
	let html: Option<Retained<NSData>> =
		unsafe { msg_send![&*board, dataForPasteboardType: &*NSString::from_str(HTML)] };
	// SAFETY: `URLs` returns the items' URLs, or nil.
	let urls: Option<Retained<NSArray<NSURL>>> = unsafe { msg_send![&*board, URLs] };
	ClipboardData {
		text:      text_of(&board, &items),
		html:      html.map(|html| String::from_utf8_lossy_owned(html.to_vec())),
		image:     picture(&board, &items),
		svg_image: None,
		files:     urls.map_or_default(|urls| {
			urls
				.iter()
				.filter(|u| u.isFileURL())
				.filter_map(|u| u.to_file_path())
				.collect()
		}),
		custom:    Vec::new(),
	}
}

/// The picture on `board`, whose items have the types `items`: that of the
/// first item holding one that decodes, read in a type programs take as it
/// is when the item has one (PNG, JPEG, GIF, WebP: what [`flavors`] hands
/// out untouched), else in the first picture type it lists.
fn picture(board: &UIPasteboard, items: &[Vec<String>]) -> Option<Image> {
	items.iter().enumerate().find_map(|(index, kinds)| {
		let kind = CHAT_PICTURES
			.iter()
			.map(|picture| picture.apple)
			.find(|&known| kinds.iter().any(|kind| kind == known))
			.or_else(|| {
				kinds
					.iter()
					.map(String::as_str)
					.find(|kind| is_picture(kind))
			})?;
		decode(&item_data(board, kind, index)?)
	})
}

/// The data of type `kind` (a UTI) of `board`'s item `index`.
fn item_data(board: &UIPasteboard, kind: &str, index: usize) -> Option<Vec<u8>> {
	let set = NSIndexSet::indexSetWithIndex(index);
	// SAFETY: `dataForPasteboardType:inItemSet:` takes a UTI and an index
	// set of existing items and returns their data of that type, or nil.
	let data: Option<Retained<NSArray<AnyObject>>> = unsafe {
		msg_send![
			board,
			dataForPasteboardType: &*NSString::from_str(kind),
			inItemSet: &*set
		]
	};
	data
		.and_then(|data| data.firstObject())
		.and_then(|data| data.downcast::<NSData>().ok())
		.map(|data| data.to_vec())
}

/// Each pasteboard item's types (UTIs), items in order.
fn item_types(board: &UIPasteboard) -> Vec<Vec<String>> {
	// SAFETY: `pasteboardTypesForItemSet:` with nil (every item) returns an
	// array holding each item's array of type strings, or nil.
	let types: Option<Retained<NSArray<NSArray<NSString>>>> =
		unsafe { msg_send![board, pasteboardTypesForItemSet: Option::<&NSIndexSet>::None] };
	types.map_or_default(|items| {
		items
			.iter()
			.map(|item| item.iter().map(|kind| kind.to_string()).collect())
			.collect()
	})
}

/// The distinct types (UTIs) of every pasteboard item, in pasteboard order.
pub fn types() -> Vec<String> {
	let mut types: Vec<String> = Vec::new();
	for kind in item_types(&general()).into_iter().flatten() {
		if !types.contains(&kind) {
			types.push(kind);
		}
	}
	types
}

/// The raw bytes of each of `types` present on the pasteboard, in pasteboard
/// order (items in order, each item's types in order; the first occurrence
/// of a type wins).
pub fn flavors(types: &[&str]) -> Vec<(String, Vec<u8>)> {
	let board = general();
	let mut found: Vec<(String, Vec<u8>)> = Vec::new();
	for (index, kinds) in item_types(&board).into_iter().enumerate() {
		for kind in kinds {
			if !types.contains(&kind.as_str()) || found.iter().any(|(k, _)| *k == kind) {
				continue;
			}
			if let Some(bytes) = item_data(&board, &kind, index) {
				found.push((kind, bytes));
			}
		}
	}
	tracing::debug!(asked = types.len(), found = found.len(), "pasteboard flavors read");
	found
}

/// Replaces the pasteboard with one item holding `data`'s flavors, custom
/// flavors as `NSData` under their UTIs (empty data clears it).
pub fn write(data: &ClipboardData) {
	let mut keys: Vec<Retained<NSString>> = Vec::new();
	let mut values: Vec<Retained<AnyObject>> = Vec::new();
	if let Some(text) = &data.text {
		keys.push(NSString::from_str(TEXT));
		values.push(Retained::into_super(Retained::into_super(NSString::from_str(text))));
	}
	if let Some(html) = &data.html {
		keys.push(NSString::from_str(HTML));
		values.push(Retained::into_super(Retained::into_super(NSData::with_bytes(html.as_bytes()))));
	}
	if let Some(png) = data.image.as_ref().and_then(crate::clipboard_png::encode) {
		keys.push(NSString::from_str(PNG.apple));
		values.push(Retained::into_super(Retained::into_super(NSData::from_vec(png))));
	}
	if let Some(url) = data
		.files
		.first()
		.and_then(|file| NSURL::from_file_path(file))
	{
		keys.push(NSString::from_str("public.file-url"));
		values.push(Retained::into_super(Retained::into_super(url)));
	}
	for (index, (kind, bytes)) in data.custom.iter().enumerate() {
		if !data.custom[..index].iter().any(|(k, _)| k == kind) {
			keys.push(NSString::from_str(kind));
			values.push(Retained::into_super(Retained::into_super(NSData::with_bytes(bytes))));
		}
	}
	let keys: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
	let values: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
	let item = NSDictionary::from_slices(&keys, &values);
	let items = NSArray::from_retained_slice(&[item]);
	// SAFETY: `setItems:` takes an array of UTI → value dictionaries.
	let _: () = unsafe { msg_send![&*general(), setItems: &*items] };
}

/// The picture `bytes` hold as an image at scale 1, upright with straight
/// alpha: through the codec for its format, else (a HEIC, which none here
/// reads) through the system's.
fn decode(bytes: &[u8]) -> Option<Image> {
	let limits = aiden_image::Limits::NONE;
	let image = aiden_image::Format::sniff(bytes)
		.and_then(|format| {
			aiden_image::decode(format, bytes, limits)
				.inspect_err(|e| tracing::debug!(error = %e, "cannot decode the pasteboard image"))
				.ok()
		})
		.or_else(|| aiden_image::decode_system(bytes, limits))?;
	Some(Image {
		width:    image.width,
		height:   image.height,
		scale:    1.0,
		pixels:   Arc::from(image.pixels),
		template: false,
	})
}
