//! Tools and project chords: `sqlite.tools.ID` keymap actions that run in
//! the focused SQLite block whatever area shows (`crate::view::sqlite::tools`
//! and `crate::view::sqlite::project` run them): DB4S's Tools menu, Attach
//! and Detach, the Project items and the Schema sheet's drop options.
//!
//! | keys | action |
//! |---|---|
//! | ⌥⌘S | save all: SQL files, the project, then write changes (DB4S's Ctrl+Shift+S, taken by Aiden) |
//! | ⌃1 … ⌃9 | open recent database N (DB4S's Ctrl+1 … Ctrl+9) |
//! | ⌃⇧1 … ⌃⇧9 (PC: Ctrl+Alt) | open it with read-only inverted, while the Databases preference "Read-only recent shortcuts" is on (DB4S's Ctrl+Shift+N) |
//!
//! Add an action as a variant with its `#[key(…)]`: its label and default
//! keys (spelled as in `super::super::DEFAULTS`).

use aiden_macros::keymap;

/// A tools or project action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Compact Database… (VACUUM the chosen schemas).
	#[key(label = "files_companion.keymap_sqlite_tools.compact_database")]
	Compact,
	/// Integrity Check (`PRAGMA integrity_check` in a new Execute tab).
	#[key(label = "files_companion.keymap_sqlite_tools.integrity_check")]
	IntegrityCheck,
	/// Quick Integrity Check (`PRAGMA quick_check`).
	#[key(label = "files_companion.keymap_sqlite_tools.quick_integrity_check")]
	QuickCheck,
	/// Foreign-Key Check (`PRAGMA foreign_key_check`).
	#[key(label = "files_companion.keymap_sqlite_tools.foreign_key_check")]
	ForeignKeyCheck,
	/// Optimize (`PRAGMA optimize`).
	#[key(label = "files_companion.keymap_sqlite_tools.optimize_database")]
	Optimize,
	/// Show Row Counts (a `UNION` of counts in a new Execute tab).
	#[key(label = "files_companion.keymap_sqlite_tools.show_row_counts_in_a_sql_tab")]
	RowCounts,
	/// Load Extension….
	#[key(label = "files_companion.keymap_sqlite_tools.load_extension")]
	LoadExtension,
	/// Attach Database….
	#[key(label = "files_companion.keymap_sqlite_tools.attach_database")]
	Attach,
	/// Detach an attached database.
	#[key(label = "files_companion.keymap_sqlite_tools.detach_database")]
	Detach,
	/// Open Project….
	#[key(label = "files_companion.keymap_sqlite_tools.open_project")]
	OpenProject,
	/// Save Project.
	#[key(label = "files_companion.keymap_sqlite_tools.save_project")]
	SaveProject,
	/// Save Project As….
	#[key(label = "files_companion.keymap_sqlite_tools.save_project_as")]
	SaveProjectAs,
	/// Save All: SQL files, the project, then Write Changes.
	#[key(label = "files_companion.keymap_sqlite_tools.save_all", keys = ["alt+cmd+s"])]
	SaveAll,
	/// Close Project (and its database).
	#[key(label = "files_companion.keymap_sqlite_tools.close_project")]
	CloseProject,
	/// Save Database As… (a copy through SQLite's backup; the block
	/// continues on it).
	#[key(label = "files_companion.keymap_sqlite_tools.save_database_as")]
	SaveDatabaseAs,
	/// Drops and copies write a `SELECT` of the dragged names.
	#[key(label = "files_companion.keymap_sqlite_tools.schema_drops_select_statement")]
	DropSelect,
	/// Drops and copies write an `INSERT` of them.
	#[key(label = "files_companion.keymap_sqlite_tools.schema_drops_insert_statement")]
	DropInsert,
	/// Drops and copies write just the names.
	#[key(label = "files_companion.keymap_sqlite_tools.schema_drops_just_names")]
	DropNames,
	/// Names come schema-qualified.
	#[key(label = "files_companion.keymap_sqlite_tools.schema_drops_qualified_names")]
	DropQualified,
	/// Names come quoted.
	#[key(label = "files_companion.keymap_sqlite_tools.schema_drops_quoted_names")]
	DropQuoted,
	/// Open recent database N (0-based; the first nine have keys).
	#[key(of = 0, id = "recent_1", text = "Open recent database 1", keys = ["ctrl+1"])]
	#[key(of = 1, id = "recent_2", text = "Open recent database 2", keys = ["ctrl+2"])]
	#[key(of = 2, id = "recent_3", text = "Open recent database 3", keys = ["ctrl+3"])]
	#[key(of = 3, id = "recent_4", text = "Open recent database 4", keys = ["ctrl+4"])]
	#[key(of = 4, id = "recent_5", text = "Open recent database 5", keys = ["ctrl+5"])]
	#[key(of = 5, id = "recent_6", text = "Open recent database 6", keys = ["ctrl+6"])]
	#[key(of = 6, id = "recent_7", text = "Open recent database 7", keys = ["ctrl+7"])]
	#[key(of = 7, id = "recent_8", text = "Open recent database 8", keys = ["ctrl+8"])]
	#[key(of = 8, id = "recent_9", text = "Open recent database 9", keys = ["ctrl+9"])]
	Recent(u8),
	/// Open recent database N with read-only inverted (DB4S's Shift).
	#[key(
		of = 0,
		id = "recent_flipped_1",
		text = "Open recent database 1, read-only inverted",
		keys = ["apple:ctrl+shift+1", "pc:ctrl+alt+shift+1"],
	)]
	#[key(
		of = 1,
		id = "recent_flipped_2",
		text = "Open recent database 2, read-only inverted",
		keys = ["apple:ctrl+shift+2", "pc:ctrl+alt+shift+2"],
	)]
	#[key(
		of = 2,
		id = "recent_flipped_3",
		text = "Open recent database 3, read-only inverted",
		keys = ["apple:ctrl+shift+3", "pc:ctrl+alt+shift+3"],
	)]
	#[key(
		of = 3,
		id = "recent_flipped_4",
		text = "Open recent database 4, read-only inverted",
		keys = ["apple:ctrl+shift+4", "pc:ctrl+alt+shift+4"],
	)]
	#[key(
		of = 4,
		id = "recent_flipped_5",
		text = "Open recent database 5, read-only inverted",
		keys = ["apple:ctrl+shift+5", "pc:ctrl+alt+shift+5"],
	)]
	#[key(
		of = 5,
		id = "recent_flipped_6",
		text = "Open recent database 6, read-only inverted",
		keys = ["apple:ctrl+shift+6", "pc:ctrl+alt+shift+6"],
	)]
	#[key(
		of = 6,
		id = "recent_flipped_7",
		text = "Open recent database 7, read-only inverted",
		keys = ["apple:ctrl+shift+7", "pc:ctrl+alt+shift+7"],
	)]
	#[key(
		of = 7,
		id = "recent_flipped_8",
		text = "Open recent database 8, read-only inverted",
		keys = ["apple:ctrl+shift+8", "pc:ctrl+alt+shift+8"],
	)]
	#[key(
		of = 8,
		id = "recent_flipped_9",
		text = "Open recent database 9, read-only inverted",
		keys = ["apple:ctrl+shift+9", "pc:ctrl+alt+shift+9"],
	)]
	RecentFlipped(u8),
}
