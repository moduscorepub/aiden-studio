//! Edit Cell chords: `sqlite.cell.ID` keymap actions that run in the Edit
//! Cell sheet of the focused SQLite block (`crate::view::sqlite::cell` runs
//! them) while it shows a cell. Defaults follow DB4S's Edit Cell dock:
//!
//! | keys | action |
//! |---|---|
//! | ⌘⏎ (Ctrl+Enter) | Apply the edited value to the cell |
//! | Esc | discard the edits (reload the cell) |
//! | ⇧⌘C (Ctrl+Shift+C) | copy the hex editor's selection as hex and ASCII |
//!
//! They take their keys only while focus is in the sheet; the rest are
//! toolbar, menu and palette actions.

use aiden_macros::keymap;

/// An Edit Cell action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Apply the edited value.
	#[key(
		label = "files_companion.keymap_sqlite_cell.edit_cell_apply",
		keys = ["apple:cmd+enter", "pc:ctrl+enter"],
	)]
	Apply,
	/// Drop the edits and show the cell again.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_discard_edits", keys = ["escape"])]
	Discard,
	/// Empty the editor; Apply writes `NULL`.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_set_as_null")]
	SetNull,
	/// Read a file into the editor.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_import_from_file")]
	Import,
	/// Put a file's path in the editor (DB4S Save file reference).
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_save_file_reference")]
	ImportReference,
	/// Write the value to a file.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_export_to_file")]
	Export,
	/// Write the bytes as a readable hex dump.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_export_hex_dump")]
	ExportDump,
	/// Edit the value in its default application.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_open_in_external_application")]
	OpenExternal,
	/// Open the text as a URL or path.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_open_in_default_application_or_browser")]
	OpenDefault,
	/// Copy the hex editor's selection as hex and ASCII.
	#[key(
		label = "files_companion.keymap_sqlite_cell.edit_cell_copy_hex_and_ascii",
		keys = ["apple:shift+cmd+c", "pc:ctrl+shift+c"],
	)]
	CopyHexAscii,
	/// Switch every cell editor between inserting and overwriting (the
	/// sheet also takes Insert for it).
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_overwrite_mode")]
	Overwrite,
	/// Word wrap.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_word_wrap")]
	WordWrap,
	/// Pretty-print JSON and XML on load, compact on Apply.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_auto_format")]
	AutoFormat,
	/// Sort JSON keys when formatting.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_sort_keys")]
	SortKeys,
	/// Pick the mode by the data.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_auto_switch_mode")]
	AutoSwitch,
	/// Focus the editor.
	#[key(label = "files_companion.keymap_sqlite_cell.edit_cell_focus_the_editor")]
	Focus,
	/// Text mode.
	#[key(id = "mode.text", label = "files_companion.keymap_sqlite_cell.edit_cell_text_mode")]
	ModeText,
	/// Right-to-left text mode.
	#[key(id = "mode.rtl", label = "files_companion.keymap_sqlite_cell.edit_cell_rtl_text_mode")]
	ModeRtl,
	/// Binary (hex) mode.
	#[key(id = "mode.binary", label = "files_companion.keymap_sqlite_cell.edit_cell_binary_mode")]
	ModeBinary,
	/// Image mode.
	#[key(id = "mode.image", label = "files_companion.keymap_sqlite_cell.edit_cell_image_mode")]
	ModeImage,
	/// JSON mode.
	#[key(id = "mode.json", label = "files_companion.keymap_sqlite_cell.edit_cell_json_mode")]
	ModeJson,
	/// XML mode.
	#[key(id = "mode.xml", label = "files_companion.keymap_sqlite_cell.edit_cell_xml_mode")]
	ModeXml,
	/// SVG mode.
	#[key(id = "mode.svg", label = "files_companion.keymap_sqlite_cell.edit_cell_svg_mode")]
	ModeSvg,
	/// Evaluation (SQL expression) mode.
	#[key(
		id = "mode.evaluation",
		label = "files_companion.keymap_sqlite_cell.edit_cell_evaluation_mode"
	)]
	ModeEvaluation,
}
