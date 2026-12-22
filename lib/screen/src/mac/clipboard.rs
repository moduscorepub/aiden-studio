//! The general pasteboard's plain text, polled by its change count.

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::{Failure, FailureKind};

/// The host's clipboard as one session sees it.
pub struct Clipboard {
	/// The pasteboard's change count when the session last read or wrote
	/// it.
	seen: isize,
}

impl Clipboard {
	/// Starts watching: what the pasteboard holds now is not news.
	pub fn new() -> Self {
		Self { seen: autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount()) }
	}

	/// The pasteboard's text when it changed since the last call (`None`:
	/// unchanged, or no text).
	pub fn changed(&mut self) -> Option<String> {
		autoreleasepool(|_| {
			let pasteboard = NSPasteboard::generalPasteboard();
			let count = pasteboard.changeCount();
			if count == self.seen {
				return None;
			}
			self.seen = count;
			// SAFETY: an immutable AppKit pasteboard-type constant.
			let kind = unsafe { NSPasteboardTypeString };
			pasteboard.stringForType(kind).map(|text| text.to_string())
		})
	}

	/// Replaces the pasteboard's contents with `text`; that change is not
	/// news to [`Clipboard::changed`].
	///
	/// # Errors
	///
	/// [`FailureKind::Other`] when the pasteboard refuses the text.
	pub fn set(&mut self, text: &str) -> Result<(), Failure> {
		autoreleasepool(|_| {
			let pasteboard = NSPasteboard::generalPasteboard();
			pasteboard.clearContents();
			// SAFETY: an immutable AppKit pasteboard-type constant.
			let kind = unsafe { NSPasteboardTypeString };
			let written = pasteboard.setString_forType(&NSString::from_str(text), kind);
			self.seen = pasteboard.changeCount();
			written.ok_or_else(|| {
				Failure::new(FailureKind::Other, aiden_i18n::tr!("mac.clipboard_refused"))
			})
		})
	}
}
