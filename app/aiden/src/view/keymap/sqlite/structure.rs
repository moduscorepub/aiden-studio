//! Database Structure chords: `sqlite.structure.ID` keymap actions that run in
//! the Structure area (and the Schema sheet) of the focused SQLite block
//! (`crate::view::sqlite::structure` runs them).
//!
//! | keys | action |
//! |---|---|
//! | F5 / ⌘R / ⌘⏎ | refresh the structure (DB4S's F5, Ctrl+R, Ctrl+Enter) |
//! | ⏎ | browse the selected table or view |
//! | ⌫ / ⌦ | delete the selected object (asks) |
//! | ⌘C | copy the selected object's `CREATE` statement |
//! | ⌥⌘C | copy the selected names |
//! | ⇧⌘C | copy the selection as the editor drop would insert it |
//! | ⇧F10 | the selected row's menu |
//!
//! Add an action as a variant with its `#[key(…)]`: its label and default
//! keys (spelled as in `super::super::DEFAULTS`).
//!
//! Scenario scripts spell an action by its [`Grammar`] word
//! (`sqlite structure counts`).

use aiden_macros::keymap;
use aiden_window::grammar::Grammar;

/// A Database Structure action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum Key {
	/// Reads the schema again (DB4S Refresh).
	#[op("refresh")]
	#[key(
		label = "files_companion.keymap_sqlite_structure.refresh_structure",
		keys = ["f5", "cmd+r", "cmd+enter"],
	)]
	Refresh,
	/// Browses the selected table or view (DB4S Browse Table).
	#[op("browse")]
	#[key(label = "files_companion.keymap_sqlite_structure.browse_selected_table", keys = ["enter"])]
	Browse,
	/// Modifies the selected object: Edit Table, Edit Index, or a view's or
	/// trigger's SQL in a new Execute tab.
	#[op("modify")]
	#[key(label = "files_companion.keymap_sqlite_structure.modify_selected_object")]
	Modify,
	/// Deletes the selected object (asks first).
	#[op("delete")]
	#[key(
		label = "files_companion.keymap_sqlite_structure.delete_selected_object",
		keys = ["backspace", "delete"],
	)]
	Delete,
	/// Copies the selected object's `CREATE` statement.
	#[op("copy-create")]
	#[key(label = "files_companion.keymap_sqlite_structure.copy_create_statement", keys = ["cmd+c"])]
	CopyCreate,
	/// Copies the selected rows' names.
	#[op("copy-name")]
	#[key(label = "files_companion.keymap_sqlite_structure.copy_name", keys = ["alt+cmd+c"])]
	CopyName,
	/// Copies the selection as dropping it on the SQL editor inserts it (the
	/// Schema sheet's Copy).
	#[op("copy-drop")]
	#[key(
		label = "files_companion.keymap_sqlite_structure.copy_for_the_sql_editor",
		keys = ["shift+cmd+c"],
	)]
	CopyDrop,
	/// Opens the selected row's context menu.
	#[op("menu-key")]
	#[key(
		label = "files_companion.keymap_sqlite_structure.selected_object_s_menu",
		keys = ["shift+f10"],
	)]
	Menu,
	/// Shows or hides each table's row count.
	#[op("counts")]
	#[key(label = "files_companion.keymap_sqlite_structure.show_row_counts_in_the_structure")]
	RowCounts,
	/// Unfolds every table, view and index.
	#[op("unfold-all")]
	#[key(label = "files_companion.keymap_sqlite_structure.unfold_all_objects")]
	UnfoldAll,
	/// Folds everything.
	#[op("fold-all")]
	#[key(label = "files_companion.keymap_sqlite_structure.fold_all_objects")]
	FoldAll,
}
