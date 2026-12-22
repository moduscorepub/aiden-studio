//! Browse Data chords: `sqlite.browse.ID` keymap actions that run in
//! the Browse area of the focused SQLite block (`crate::view::sqlite::browse`
//! runs them).
//!
//! Add an action as a variant with its `#[key(…)]`: its label and default
//! keys (spelled as in `super::super::DEFAULTS`).
//!
//! | keys | action |
//! |---|---|
//! | F5 / ⌘R | refresh |
//! | ⌃⇞ / ⌃⇟ | previous / next table |
//! | ⇧⌘" / ⌘' | duplicate records / copy cell above |
//! | ⌥⌫ | set to NULL |
//! | ⌫ / ⌦ / ⌘⌫ | empty cells / delete records or empty cells / delete records |
//! | ⌘X, ⇧⌘C, ⌥⌘C | cut, copy with headers, copy as SQL |
//! | ⌘F / ⌥⌘F, F3 ⌘G / ⇧F3 ⇧⌘G | find / replace, next / previous match |
//! | ⌃⇧F | focus the current column's filter |
//! | ⇧⌘F | focus the global filter |
//! | ⌘B / ⌘U | bold / underline the selection's format |

use aiden_macros::keymap;

/// A Browse Data action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	// BrowseGrid: rows, records, clipboard, find (`browse` runs them).
	/// Read the table's rows again.
	#[key(label = "files_companion.keymap_sqlite_browse.refresh", keys = ["f5", "cmd+r"])]
	Refresh,
	/// Browse the previous table or view (wraps).
	#[key(label = "files_companion.keymap_sqlite_browse.previous_table", keys = ["ctrl+page_up"])]
	PreviousTable,
	/// Browse the next table or view (wraps).
	#[key(label = "files_companion.keymap_sqlite_browse.next_table", keys = ["ctrl+page_down"])]
	NextTable,
	/// Open another Data Browser tab.
	#[key(label = "files_companion.keymap_sqlite_browse.new_data_browser")]
	NewTab,
	/// Rename the current Data Browser tab.
	#[key(label = "files_companion.keymap_sqlite_browse.rename_data_browser")]
	RenameTab,
	/// Close the current Data Browser tab.
	#[key(label = "files_companion.keymap_sqlite_browse.close_data_browser")]
	CloseTab,
	/// Add a record with the columns' defaults.
	#[key(label = "files_companion.keymap_sqlite_browse.new_record")]
	NewRecord,
	/// Add a record by filling in its values.
	#[key(label = "files_companion.keymap_sqlite_browse.insert_values")]
	InsertValues,
	/// Delete the selected records.
	#[key(label = "files_companion.keymap_sqlite_browse.delete_records", keys = ["cmd+backspace"])]
	DeleteRecords,
	/// Duplicate the selected records.
	#[key(label = "files_companion.keymap_sqlite_browse.duplicate_records", keys = ["shift+cmd+\""])]
	DuplicateRecord,
	/// Edit the current cell starting from the value above it.
	#[key(label = "files_companion.keymap_sqlite_browse.copy_cell_above", keys = ["cmd+'"])]
	CopyAbove,
	/// Set the selected cells to NULL.
	#[key(
		label = "files_companion.keymap_sqlite_browse.set_to_null",
		keys = ["alt+backspace", "alt+delete"],
	)]
	SetNull,
	/// Empty the selected cells.
	#[key(label = "files_companion.keymap_sqlite_browse.empty_cells", keys = ["backspace"])]
	ClearCells,
	/// Delete whole selected records, else empty the cells.
	#[key(
		label = "files_companion.keymap_sqlite_browse.delete_records_or_empty_cells",
		keys = ["delete"],
	)]
	Delete,
	/// Copy the selected cells, then empty them.
	#[key(label = "files_companion.keymap_sqlite_browse.cut", keys = ["cmd+x"])]
	Cut,
	/// Copy the selection under its column names.
	#[key(label = "files_companion.keymap_sqlite_browse.copy_with_headers", keys = ["shift+cmd+c"])]
	CopyHeaders,
	/// Copy the selection as INSERT statements.
	#[key(label = "files_companion.keymap_sqlite_browse.copy_as_sql", keys = ["alt+cmd+c"])]
	CopySql,
	/// Select every cell (loading every row first).
	#[key(label = "files_companion.keymap_sqlite_browse.select_all", keys = ["cmd+a"])]
	SelectAll,
	/// Open the current cell in the Edit Cell sheet.
	#[key(label = "files_companion.keymap_sqlite_browse.edit_cell")]
	EditCell,
	/// Find in the table.
	#[key(label = "files_companion.keymap_sqlite_browse.find", keys = ["cmd+f"])]
	Find,
	/// Find and replace in the table.
	#[key(label = "files_companion.keymap_sqlite_browse.find_and_replace", keys = ["alt+cmd+f"])]
	Replace,
	/// The next match.
	#[key(label = "files_companion.keymap_sqlite_browse.find_next", keys = ["f3", "cmd+g"])]
	FindNext,
	/// The previous match.
	#[key(
		label = "files_companion.keymap_sqlite_browse.find_previous",
		keys = ["shift+f3", "shift+cmd+g"],
	)]
	FindPrevious,
	/// Replace the current match.
	#[key(label = "files_companion.keymap_sqlite_browse.replace")]
	ReplaceNext,
	/// Replace every match.
	#[key(label = "files_companion.keymap_sqlite_browse.replace_all")]
	ReplaceAll,
	/// Taller rows that wrap their text.
	#[key(label = "files_companion.keymap_sqlite_browse.adjust_rows_to_contents")]
	AdjustRows,
	/// Go to the first row.
	#[key(label = "files_companion.keymap_sqlite_browse.first_page")]
	FirstPage,
	/// Go up a page.
	#[key(label = "files_companion.keymap_sqlite_browse.previous_page")]
	PreviousPage,
	/// Go down a page.
	#[key(label = "files_companion.keymap_sqlite_browse.next_page")]
	NextPage,
	/// Go to the last row.
	#[key(label = "files_companion.keymap_sqlite_browse.last_page")]
	LastPage,
	/// Type a row number to go to.
	#[key(label = "files_companion.keymap_sqlite_browse.go_to_row")]
	GotoRow,
	// BrowseColumns: filters, sorting, columns and formats
	// (`browse::columns` runs them).
	/// Clear every column filter and the global filter.
	#[key(label = "files_companion.keymap_sqlite_browse.clear_filters")]
	ClearFilters,
	/// Clear the sort.
	#[key(label = "files_companion.keymap_sqlite_browse.clear_sorting")]
	ClearSorting,
	/// Focus the current column's filter field.
	#[key(label = "files_companion.keymap_sqlite_browse.filter_this_column", keys = ["ctrl+shift+f"])]
	FocusFilter,
	/// Focus the global filter field.
	#[key(
		label = "files_companion.keymap_sqlite_browse.filter_in_any_column",
		keys = ["apple:shift+cmd+f", "pc:ctrl+alt+shift+f"],
	)]
	GlobalFilter,
	/// Find a column by name.
	#[key(label = "files_companion.keymap_sqlite_browse.find_column")]
	FindColumn,
	/// Show or hide the rowid column.
	#[key(label = "files_companion.keymap_sqlite_browse.show_rowid_column")]
	ShowRowid,
	/// Freeze the columns up to the current one (again: unfreeze).
	#[key(label = "files_companion.keymap_sqlite_browse.freeze_columns_up_to_this_one")]
	FreezeColumns,
	/// Hide the selected (or current) columns.
	#[key(label = "files_companion.keymap_sqlite_browse.hide_columns")]
	HideColumns,
	/// Show every hidden column.
	#[key(label = "files_companion.keymap_sqlite_browse.show_all_columns")]
	ShowAllColumns,
	/// Select the current column.
	#[key(label = "files_companion.keymap_sqlite_browse.select_column")]
	SelectColumn,
	/// Unlock (or lock) a view for editing with a pseudo primary key.
	#[key(label = "files_companion.keymap_sqlite_browse.unlock_view_editing")]
	UnlockView,
	/// Edit the current column's display format.
	#[key(id = "display_format", label = "files_companion.keymap_sqlite_browse.edit_display_format")]
	EditDisplayFormat,
	/// Set the table's text encoding.
	#[key(id = "encoding", label = "files_companion.keymap_sqlite_browse.set_encoding")]
	SetEncoding,
	/// Set the text encoding of every table.
	#[key(
		id = "encoding_all",
		label = "files_companion.keymap_sqlite_browse.set_encoding_for_all_tables"
	)]
	SetEncodingAll,
	/// Copy the current column's name.
	#[key(label = "files_companion.keymap_sqlite_browse.copy_column_name")]
	CopyColumnName,
	/// Edit the current column's conditional formats.
	#[key(id = "cond_formats", label = "files_companion.keymap_sqlite_browse.edit_conditional_formats")]
	EditCondFormats,
	/// Show or hide the format toolbar.
	#[key(label = "files_companion.keymap_sqlite_browse.format_toolbar")]
	FormatToolbar,
	/// Bold.
	#[key(label = "files_companion.keymap_sqlite_browse.bold", keys = ["cmd+b"])]
	Bold,
	/// Italic.
	#[key(label = "files_companion.keymap_sqlite_browse.italic")]
	Italic,
	/// Underline.
	#[key(label = "files_companion.keymap_sqlite_browse.underline", keys = ["cmd+u"])]
	Underline,
	/// Align left.
	#[key(label = "files_companion.keymap_sqlite_browse.align_left")]
	AlignLeft,
	/// Align center.
	#[key(label = "files_companion.keymap_sqlite_browse.align_center")]
	AlignCenter,
	/// Align right.
	#[key(label = "files_companion.keymap_sqlite_browse.align_right")]
	AlignRight,
	/// Justify.
	#[key(label = "files_companion.keymap_sqlite_browse.justify")]
	AlignJustify,
	/// Clear the selection's formats.
	#[key(label = "files_companion.keymap_sqlite_browse.clear_format")]
	ClearFormat,
	/// Save the filtered, sorted rows as a view.
	#[key(label = "files_companion.keymap_sqlite_browse.save_current_filter_as_view")]
	SaveAsView,
	/// Export the filtered, sorted rows as CSV.
	#[key(label = "files_companion.keymap_sqlite_browse.export_filtered_data_as_csv")]
	ExportCsv,
	/// Export the filtered, sorted rows as JSON.
	#[key(label = "files_companion.keymap_sqlite_browse.export_filtered_data_as_json")]
	ExportJson,
}

impl Key {
	/// Whether `crate::view::sqlite::browse::columns` runs it.
	pub const fn is_columns(self) -> bool {
		match self {
			Self::Refresh
			| Self::PreviousTable
			| Self::NextTable
			| Self::NewTab
			| Self::RenameTab
			| Self::CloseTab
			| Self::NewRecord
			| Self::InsertValues
			| Self::DeleteRecords
			| Self::DuplicateRecord
			| Self::CopyAbove
			| Self::SetNull
			| Self::ClearCells
			| Self::Delete
			| Self::Cut
			| Self::CopyHeaders
			| Self::CopySql
			| Self::SelectAll
			| Self::EditCell
			| Self::Find
			| Self::Replace
			| Self::FindNext
			| Self::FindPrevious
			| Self::ReplaceNext
			| Self::ReplaceAll
			| Self::AdjustRows
			| Self::FirstPage
			| Self::PreviousPage
			| Self::NextPage
			| Self::LastPage
			| Self::GotoRow => false,
			// BrowseColumns
			Self::ClearFilters
			| Self::ClearSorting
			| Self::FocusFilter
			| Self::GlobalFilter
			| Self::FindColumn
			| Self::ShowRowid
			| Self::FreezeColumns
			| Self::HideColumns
			| Self::ShowAllColumns
			| Self::SelectColumn
			| Self::UnlockView
			| Self::EditDisplayFormat
			| Self::SetEncoding
			| Self::SetEncodingAll
			| Self::CopyColumnName
			| Self::EditCondFormats
			| Self::FormatToolbar
			| Self::Bold
			| Self::Italic
			| Self::Underline
			| Self::AlignLeft
			| Self::AlignCenter
			| Self::AlignRight
			| Self::AlignJustify
			| Self::ClearFormat
			| Self::SaveAsView
			| Self::ExportCsv
			| Self::ExportJson => true,
		}
	}
}
