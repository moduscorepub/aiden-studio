//! Edit Pragmas chords: `sqlite.pragmas.ID` keymap actions that run in the
//! Pragmas area of the focused SQLite block (`crate::view::sqlite::pragmas`
//! runs them).
//!
//! | keys | action |
//! |---|---|
//! | ⌘⏎ | save the edited pragmas (DB4S Save) |
//! | ⎋ | drop the edits (DB4S Cancel / Reset) |
//! | F5 / ⌘R | read the pragmas again (DB4S's refresh) |
//!
//! Add an action as a variant with its `#[key(…)]`: its label and default
//! keys (spelled as in `super::super::DEFAULTS`).

use aiden_macros::keymap;

/// An Edit Pragmas action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Save the edited pragmas.
	#[key(label = "files_companion.keymap_sqlite_pragmas.save_pragmas", keys = ["cmd+enter"])]
	Save,
	/// Drop the edits, back to the database's values.
	#[key(label = "files_companion.keymap_sqlite_pragmas.reset_pragma_edits", keys = ["escape"])]
	Reset,
	/// Read every pragma again.
	#[key(label = "files_companion.keymap_sqlite_pragmas.reload_pragmas", keys = ["f5", "cmd+r"])]
	Refresh,
}
