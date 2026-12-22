//! Execute SQL chords: `sqlite.execute.ID` keymap actions that run in
//! the Execute area of the focused SQLite block (`crate::view::sqlite::execute`
//! runs them).
//!
//! New and close SQL tab can't take ⌘T / ⌘W on a Mac (Aiden's new terminal
//! tab and close pane), so they take ⌃T / ⌃W there (Ctrl+T / Ctrl+W on a
//! PC); the editor's zoom takes the font-size keys while it has focus.
//!
//! | keys | action |
//! |---|---|
//! | ⌘⏎, F5, ⌘R | execute all (or the selection) |
//! | ⇧F5 | execute the current line |
//! | ⌘. | stop |
//! | ⌃T / ⌃⇧T | new SQL tab / open SQL file… |
//! | ⌃W | close the SQL tab |
//! | ⌃⇥ / ⌃⌥⇥ | next / previous SQL tab |
//! | ⌃⇞ / ⌃⇟ | focus the editor / the results |
//! | ⌃Space | complete |
//! | ⌘= ⌘− ⌘0 (editor focused) | zoom in, out, reset |
//! | ⇧⌘C / ⌥⌘C (results focused) | copy with headers / as SQL |

use aiden_macros::keymap;

/// An Execute SQL action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Execute all statements, or the selected ones.
	#[key(
		label = "files_companion.keymap_sqlite_execute.execute_all_selected_sql",
		keys = ["apple:cmd+enter", "pc:ctrl+enter", "f5", "apple:cmd+r", "pc:ctrl+r"],
	)]
	Execute,
	/// Execute the statement on the caret's line.
	#[key(label = "files_companion.keymap_sqlite_execute.execute_current_line", keys = ["shift+f5"])]
	ExecuteLine,
	/// Stop the running statements.
	#[key(
		label = "files_companion.keymap_sqlite_execute.stop_sql_execution",
		keys = ["apple:cmd+.", "pc:ctrl+."],
	)]
	Stop,
	/// A new SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.new_sql_tab", keys = ["ctrl+t"])]
	NewTab,
	/// Open SQL files into tabs.
	#[key(
		label = "files_companion.keymap_sqlite_execute.open_sql_file",
		keys = ["apple:ctrl+shift+t", "pc:ctrl+o"],
	)]
	OpenFile,
	/// Save the tab's SQL to its file (asks where when it has none).
	#[key(label = "files_companion.keymap_sqlite_execute.save_sql_file")]
	SaveFile,
	/// Save the tab's SQL to a new file.
	#[key(label = "files_companion.keymap_sqlite_execute.save_sql_file_as")]
	SaveFileAs,
	/// Close the SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.close_sql_tab", keys = ["ctrl+w"])]
	CloseTab,
	/// Rename the SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.rename_sql_tab")]
	RenameTab,
	/// Duplicate the SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.duplicate_sql_tab")]
	DuplicateTab,
	/// The next SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.next_sql_tab", keys = ["ctrl+tab"])]
	NextTab,
	/// The previous SQL tab.
	#[key(label = "files_companion.keymap_sqlite_execute.previous_sql_tab", keys = ["ctrl+alt+tab"])]
	PreviousTab,
	/// Keyboard focus to the editor.
	#[key(label = "files_companion.keymap_sqlite_execute.focus_sql_editor", keys = ["ctrl+page_up"])]
	FocusEditor,
	/// Keyboard focus to the results.
	#[key(label = "files_companion.keymap_sqlite_execute.focus_sql_results", keys = ["ctrl+page_down"])]
	FocusResults,
	/// Open the completion list at the caret.
	#[key(label = "files_companion.keymap_sqlite_execute.complete_sql", keys = ["ctrl+space"])]
	Complete,
	/// Larger editor text.
	#[key(
		label = "files_companion.keymap_sqlite_execute.zoom_sql_editor_in",
		keys = ["apple:cmd+=", "apple:shift+cmd+=", "pc:ctrl+shift+equal"],
	)]
	ZoomIn,
	/// Smaller editor text.
	#[key(
		label = "files_companion.keymap_sqlite_execute.zoom_sql_editor_out",
		keys = ["cmd+-", "pc:ctrl+shift+minus"],
	)]
	ZoomOut,
	/// The editor text at its set size.
	#[key(
		label = "files_companion.keymap_sqlite_execute.reset_sql_editor_zoom",
		keys = ["apple:cmd+0", "pc:ctrl+shift+backspace"],
	)]
	ZoomReset,
	/// Copy the selected results with their column names.
	#[key(
		id = "copy_with_headers",
		label = "files_companion.keymap_sqlite_execute.copy_results_with_headers",
		keys = ["apple:shift+cmd+c"],
	)]
	CopyHeaders,
	/// Copy the selected results as `INSERT` statements.
	#[key(
		id = "copy_as_sql",
		label = "files_companion.keymap_sqlite_execute.copy_results_as_sql",
		keys = ["apple:alt+cmd+c"],
	)]
	CopySql,
	/// Export the results to a CSV file.
	#[key(label = "files_companion.keymap_sqlite_execute.export_results_to_csv")]
	ExportCsv,
	/// Export the results to a JSON file.
	#[key(label = "files_companion.keymap_sqlite_execute.export_results_to_json")]
	ExportJson,
	/// Save the results' query as a view.
	#[key(id = "save_as_view", label = "files_companion.keymap_sqlite_execute.save_results_as_view")]
	SaveView,
	/// Put the results beside the editor, or under it.
	#[key(
		id = "toggle_tiling",
		label = "files_companion.keymap_sqlite_execute.results_beside_the_editor"
	)]
	Tiling,
}
