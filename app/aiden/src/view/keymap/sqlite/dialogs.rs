//! Dialog chords: `sqlite.dialogs.ID` keymap actions that open the block's
//! dialogs (Create Table, Import, Export, …) or act inside them, in the
//! focused SQLite block (`crate::view::sqlite::dialogs` runs them).
//!
//! DB4S gives these no keys (they live in its File and Edit menus), so
//! they have none here either, except Set NULL in Add Record (⌥⌫, DB4S's
//! `NullLineEdit`). The palette lists them while a block has focus.

use aiden_macros::keymap;

/// A dialog action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Create Table…
	#[key(label = "files_companion.keymap_sqlite_dialogs.create_table")]
	CreateTable,
	/// Modify Table… (picks the table).
	#[key(label = "files_companion.keymap_sqlite_dialogs.modify_table")]
	ModifyTable,
	/// Create Index…
	#[key(label = "files_companion.keymap_sqlite_dialogs.create_index")]
	CreateIndex,
	/// Import ▸ Table from CSV file…
	#[key(label = "files_companion.keymap_sqlite_dialogs.import_table_from_csv_file")]
	ImportCsv,
	/// Import ▸ Table from CSV data in Clipboard…
	#[key(label = "files_companion.keymap_sqlite_dialogs.import_table_from_csv_data_in_clipboard")]
	ImportCsvClipboard,
	/// Import ▸ Database from SQL file…
	#[key(label = "files_companion.keymap_sqlite_dialogs.import_database_from_sql_file")]
	ImportSql,
	/// Export ▸ Table(s) as CSV file…
	#[key(label = "files_companion.keymap_sqlite_dialogs.export_table_s_as_csv_file")]
	ExportCsv,
	/// Export ▸ Table(s) to JSON…
	#[key(label = "files_companion.keymap_sqlite_dialogs.export_table_s_to_json")]
	ExportJson,
	/// Export ▸ Database to SQL file…
	#[key(label = "files_companion.keymap_sqlite_dialogs.export_database_to_sql_file")]
	ExportSql,
	/// Add Record: the focused value becomes NULL.
	#[key(label = "files_companion.keymap_sqlite_dialogs.set_value_to_null", keys = ["alt+backspace"])]
	SetNull,
}
