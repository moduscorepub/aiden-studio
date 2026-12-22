//! Text-editing commands.

/// Text-editing command resolved by the host's key bindings (AppKit
/// `doCommandBySelector:`, the platform conventions elsewhere) or the Edit
/// menu.
///
/// Single-line fields treat vertical and document-wide moves as line
/// start / end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditCommand {
	/// Caret one character left.
	MoveLeft {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret one character right.
	MoveRight {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the previous word boundary.
	MoveWordLeft {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the next word boundary.
	MoveWordRight {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the start of the line (also paragraph start).
	MoveLineStart {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the end of the line (also paragraph end).
	MoveLineEnd {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret one line up.
	MoveUp {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret one line down.
	MoveDown {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the start of the paragraph, or of the one before when already
	/// there (⌥↑ on a Mac, AppKit's `moveParagraphBackward:`). Views without
	/// paragraphs of their own take it as [`EditCommand::MoveLineStart`].
	MoveParagraphBackward {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the end of the paragraph, or of the one after when already
	/// there (⌥↓ on a Mac, AppKit's `moveParagraphForward:`). Views without
	/// paragraphs of their own take it as [`EditCommand::MoveLineEnd`].
	MoveParagraphForward {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the start of the document.
	MoveDocStart {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret to the end of the document.
	MoveDocEnd {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret a page up (AppKit `pageUp:`, `scrollPageUp:`; ⇞).
	PageUp {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Caret a page down (AppKit `pageDown:`, `scrollPageDown:`; ⇟).
	PageDown {
		/// Extend the selection instead of collapsing it.
		extend: bool,
	},
	/// Scroll to the document's start (AppKit `scrollToBeginningOfDocument:`;
	/// Home on a Mac).
	ScrollToStart,
	/// Scroll to the document's end (AppKit `scrollToEndOfDocument:`; End on
	/// a Mac).
	ScrollToEnd,
	/// Delete the character (or selection) before the caret.
	DeleteBackward,
	/// Delete the character (or selection) after the caret.
	DeleteForward,
	/// Delete back to the previous word boundary.
	DeleteWordBackward,
	/// Delete forward to the next word boundary.
	DeleteWordForward,
	/// Delete back to the start of the line (⌘⌫).
	DeleteToLineStart,
	/// Delete forward to the end of the line (AppKit `deleteToEndOfLine:`,
	/// `deleteToEndOfParagraph:`; ⌘⌦).
	DeleteToLineEnd,
	/// Insert a line break / submit.
	InsertNewline,
	/// Insert a tab / move focus.
	InsertTab,
	/// Escape / cancel.
	Cancel,
	/// Select everything.
	SelectAll,
	/// Copy the selection.
	Copy,
	/// Cut the selection.
	Cut,
	/// Paste the clipboard.
	Paste,
	/// Insert what the last line kills deleted (AppKit `yank:`, ⌃Y).
	Yank,
	/// Undo.
	Undo,
	/// Redo.
	Redo,
}
