//! The `UITextPosition`, `UITextRange` and `UITextSelectionRect` subclasses
//! the view hands the input system: UTF-16 offsets into its
//! [`Document`](super::document::Document), each with the revision of the
//! document's text it was handed out at
//! ([`Document::revision`](super::document::Document::revision)), and the
//! rects of its ranges' highlights.

use objc2::{
	AnyThread, DefinedClass, define_class, msg_send,
	rc::Retained,
	runtime::{AnyObject, Bool, NSObjectProtocol},
};
use objc2_core_foundation::CGRect;
use objc2_foundation::NSString;

use super::{
	document::Highlight,
	uikit::{self, UITextPosition, UITextRange, UITextSelectionRect},
};

define_class!(
	// SAFETY:
	// - UITextPosition is an abstract NSObject subclass meant for subclassing;
	//   it has no requirements.
	// - `TextPosition` does not implement `Drop`.
	#[unsafe(super(UITextPosition))]
	#[ivars = Stamp]
	pub struct TextPosition;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for TextPosition {}

	// SAFETY: the signatures match `NSObject`'s `isEqual:` and `hash`.
	impl TextPosition {
		/// Positions are equal by their offsets: the input system gets a
		/// new object for every position it asks for, and tells by this
		/// whether a touch moved the caret (a hold that leaves it where
		/// it was is the one that brings the edit menu).
		#[unsafe(method(isEqual:))]
		fn is_equal(&self, other: Option<&AnyObject>) -> bool {
			other
				.and_then(|other| other.downcast_ref::<Self>())
				.is_some_and(|other| other.offset() == self.offset())
		}

		#[unsafe(method(hash))]
		fn hash(&self) -> usize {
			self.offset()
		}
	}
);

impl TextPosition {
	/// The position `offset` UTF-16 units into the document as of text
	/// revision `revision`.
	pub fn new(offset: usize, revision: u64) -> Retained<Self> {
		let this = Self::alloc().set_ivars(Stamp { offset, revision });
		// SAFETY: `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Its offset.
	pub fn offset(&self) -> usize {
		self.ivars().offset
	}

	/// Its offset and the text revision it was handed out at.
	pub fn stamp(&self) -> Stamp {
		*self.ivars()
	}
}

/// Where a [`TextPosition`] is, and as of which text.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
	/// UTF-16 offset into the document.
	pub offset:   usize,
	/// The document's text revision it was handed out at: the input system
	/// keeps positions and ranges across edits (the corrections it
	/// underlined), which may then lie anywhere in a text that changed.
	pub revision: u64,
}

/// The ends of a [`TextRange`].
#[derive(Clone, Copy, Debug)]
pub struct Span {
	/// First offset.
	pub start:    usize,
	/// Offset past the end.
	pub end:      usize,
	/// The document's text revision it was handed out at ([`Stamp`]).
	pub revision: u64,
}

define_class!(
	// SAFETY:
	// - UITextRange is an abstract NSObject subclass whose `start`, `end`
	//   and `isEmpty` subclasses provide.
	// - `TextRange` does not implement `Drop`.
	#[unsafe(super(UITextRange))]
	#[ivars = Span]
	pub struct TextRange;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for TextRange {}

	// SAFETY: the signatures match `UITextRange`'s properties.
	impl TextRange {
		#[unsafe(method_id(start))]
		fn start(&self) -> Retained<UITextPosition> {
			let span = self.span();
			Retained::into_super(TextPosition::new(span.start, span.revision))
		}

		#[unsafe(method_id(end))]
		fn end(&self) -> Retained<UITextPosition> {
			let span = self.span();
			Retained::into_super(TextPosition::new(span.end, span.revision))
		}

		#[unsafe(method(isEmpty))]
		fn is_empty(&self) -> Bool {
			Bool::new(self.ivars().start == self.ivars().end)
		}

		/// Ranges are equal by their ends, as positions are by their
		/// offsets.
		#[unsafe(method(isEqual:))]
		fn is_equal(&self, other: Option<&AnyObject>) -> bool {
			let Span { start, end, .. } = self.span();
			other
				.and_then(|other| other.downcast_ref::<Self>())
				.map(Self::span)
				.is_some_and(|other| other.start == start && other.end == end)
		}

		#[unsafe(method(hash))]
		fn hash(&self) -> usize {
			let Span { start, end, .. } = self.span();
			start.wrapping_mul(31).wrapping_add(end)
		}
	}
);

impl TextRange {
	/// The range from `a` to `b` (in either order) as of text revision
	/// `revision`.
	pub fn new(a: usize, b: usize, revision: u64) -> Retained<Self> {
		let this = Self::alloc().set_ivars(Span { start: a.min(b), end: a.max(b), revision });
		// SAFETY: `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Its ends.
	pub fn span(&self) -> Span {
		*self.ivars()
	}
}

/// The offset of `position`, when it is one of ours.
pub fn offset_of(position: Option<&UITextPosition>) -> Option<usize> {
	position?
		.downcast_ref::<TextPosition>()
		.map(TextPosition::offset)
}

/// The offset and text revision of `position`, when it is one of ours.
pub fn stamp_of(position: Option<&UITextPosition>) -> Option<Stamp> {
	position?
		.downcast_ref::<TextPosition>()
		.map(TextPosition::stamp)
}

/// The ends of `range`, when it is one of ours.
pub fn span_of(range: Option<&UITextRange>) -> Option<Span> {
	range?.downcast_ref::<TextRange>().map(TextRange::span)
}

define_class!(
	// SAFETY:
	// - UITextSelectionRect is an abstract NSObject subclass whose `rect`,
	//   `writingDirection`, `containsStart`, `containsEnd` and `isVertical`
	//   subclasses provide.
	// - `SelectionRect` does not implement `Drop`.
	#[unsafe(super(UITextSelectionRect))]
	#[ivars = Highlight]
	pub struct SelectionRect;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for SelectionRect {}

	// SAFETY: the signatures match `UITextSelectionRect`'s properties.
	impl SelectionRect {
		#[unsafe(method(rect))]
		fn rect(&self) -> CGRect {
			let r = self.ivars().rect;
			uikit::rect(r.x, r.y, r.w, r.h)
		}

		#[unsafe(method(writingDirection))]
		fn writing_direction(&self) -> isize {
			uikit::WRITING_DIRECTION_LTR
		}

		#[unsafe(method(containsStart))]
		fn contains_start(&self) -> bool {
			self.ivars().start
		}

		#[unsafe(method(containsEnd))]
		fn contains_end(&self) -> bool {
			self.ivars().end
		}

		#[unsafe(method(isVertical))]
		fn is_vertical(&self) -> bool {
			self.ivars().vertical
		}
	}
);

impl SelectionRect {
	/// The selection rect of `highlight`.
	pub fn new(highlight: Highlight) -> Retained<Self> {
		let this = Self::alloc().set_ivars(highlight);
		// SAFETY: `NSObject`'s designated initializer.
		unsafe { msg_send![super(this), init] }
	}
}

/// An `NSString` of `text`.
pub fn ns(text: &str) -> Retained<NSString> {
	NSString::from_str(text)
}
