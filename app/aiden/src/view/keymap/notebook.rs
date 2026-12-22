//! Notebook block chords: the `notebook.ID` keymap actions, which run in the
//! focused notebook block (`crate::view::notebook`) and list in the palette
//! while one has focus.
//!
//! The keys are Jupyter's. A chord applies in the mode its keys belong to
//! ([`Chord::mode`]): command mode (a cell selected, no editor focused),
//! edit mode (a cell's editor focused) or both; outside a notebook block,
//! and in the other mode, its keys reach whatever has focus, so the
//! single-letter command keys never reach a terminal.
//!
//! Jupyter's double presses (D,D delete, I,I interrupt, 0,0 restart) are the
//! [`Twice`] chords: the first press arms them in the view and a second
//! within half a second runs them. They are not keymap sequences (`d>d`):
//! a sequence's first chord waits for the next key everywhere, so a plain
//! `d` typed into a terminal would stall.
//!
//! | keys | mode | action |
//! |---|---|---|
//! | ⏎ / Esc | command / edit | edit the selected cell / back to command mode (Esc is the editor's: it closes its find bar first) |
//! | ⇧⏎ | both | run, select below (a new cell at the end) |
//! | ⌃⏎, ⌘⏎ | both | run in place |
//! | ⌥⏎ | both | run, insert a cell below |
//! | A / B | command | insert a cell above / below |
//! | X C V ⇧V | command | cut, copy, paste below, paste above |
//! | D,D | command | delete the selected cells |
//! | Z / ⇧Z, ⌘Z / ⇧⌘Z | command | undo / redo cell operations |
//! | Y M R | command | code, markdown, raw |
//! | 1–6 | command | markdown heading 1–6 |
//! | K ↑ / J ↓ | command | select the cell above / below |
//! | ⇧K ⇧↑ / ⇧J ⇧↓ | command | extend the selection up / down |
//! | ⌃⇧↑ / ⌃⇧↓ | command | move the selected cells up / down |
//! | ⇧M | command | merge the selected cells (one: with the cell below) |
//! | ⌃⇧− (PCs: Ctrl+Alt+−) | edit | split the cell at the caret |
//! | I,I / 0,0 | command | interrupt / restart the kernel |
//! | L / ⇧L | command | line numbers in the cell / in every cell |
//! | O / ⇧O | command | collapse the output / scroll it |
//! | S / ⌘S | command / both | save (with a checkpoint) |
//! | Space / ⇧Space | command | scroll down / up |
//! | ⌘A | command | select every cell |
//! | H | command | the keyboard shortcuts |
//! | ⌘= ⌘− ⌘0 | both | notebook text larger, smaller, reset |
//! | ⇥ | edit | complete from the kernel (with text before the caret; else the editor indents) |
//! | ⇧⇥ | edit | the inspection tooltip (again: expanded; with a selection the editor outdents) |
//! | ⌘F / ⌥⌘F | both | find in the notebook / with replace (Aiden's Find command opens it) |
//! | ⌘⏎ | the Properties sheet's metadata editors | apply the JSON |

use aiden_macros::keymap;

use crate::session::notebook::Sheet;

/// Where a chord's keys apply in the focused notebook block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
	/// Command mode: cells selected, no editor focused.
	Command,
	/// Edit mode: a cell's editor focused.
	Edit,
	/// Either mode.
	Any,
}

/// A Jupyter double press: the first press arms it, a second within half a
/// second runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Twice {
	/// D,D: delete the selected cells.
	Delete,
	/// I,I: interrupt the kernel.
	Interrupt,
	/// 0,0: restart the kernel.
	Restart,
}

impl Twice {
	/// The chord a double press runs.
	pub const fn chord(self) -> Chord {
		match self {
			Self::Delete => Chord::Delete,
			Self::Interrupt => Chord::Interrupt,
			Self::Restart => Chord::Restart,
		}
	}
}

/// A notebook block action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
	/// Edit the selected cell (edit mode).
	#[key(label = "files_companion.keymap_notebook.edit_cell", keys = ["enter"])]
	Edit,
	/// Leave the editor (command mode).
	#[key(label = "files_companion.keymap_notebook.leave_cell_editor")]
	Command,
	/// Run the selected cells and select the one below (inserting a cell
	/// at the end).
	#[key(label = "files_companion.keymap_notebook.run_cell_select_below", keys = ["shift+enter"])]
	RunSelectBelow,
	/// Run the selected cells in place.
	#[key(
		label = "files_companion.keymap_notebook.run_selected_cells",
		keys = ["ctrl+enter", "apple:cmd+enter"],
	)]
	Run,
	/// Run the selected cells and insert a code cell below.
	#[key(label = "files_companion.keymap_notebook.run_cell_insert_below", keys = ["alt+enter"])]
	RunInsertBelow,
	/// Run every cell.
	#[key(label = "files_companion.keymap_notebook.run_all_cells")]
	RunAll,
	/// Run the cells above the selected one.
	#[key(label = "files_companion.keymap_notebook.run_cells_above")]
	RunAbove,
	/// Run the selected cell and every one below it.
	#[key(label = "files_companion.keymap_notebook.run_selected_cell_and_below")]
	RunBelow,
	/// Insert a code cell above.
	#[key(label = "files_companion.keymap_notebook.insert_cell_above", keys = ["a"])]
	InsertAbove,
	/// Insert a code cell below.
	#[key(label = "files_companion.keymap_notebook.insert_cell_below", keys = ["b"])]
	InsertBelow,
	/// Cut the selected cells.
	#[key(label = "files_companion.keymap_notebook.cut_cells", keys = ["x"])]
	Cut,
	/// Copy the selected cells.
	#[key(label = "files_companion.keymap_notebook.copy_cells", keys = ["c"])]
	Copy,
	/// Paste cells below the selection.
	#[key(label = "files_companion.keymap_notebook.paste_cells_below", keys = ["v"])]
	PasteBelow,
	/// Paste cells above the selection.
	#[key(label = "files_companion.keymap_notebook.paste_cells_above", keys = ["shift+v"])]
	PasteAbove,
	/// Duplicate the selected cells below them.
	#[key(label = "files_companion.keymap_notebook.duplicate_cells")]
	Duplicate,
	/// Delete the selected cells.
	#[key(label = "files_companion.keymap_notebook.delete_cells")]
	Delete,
	/// A double press's key ([`Twice`]).
	#[key(
		of = Twice::Delete,
		id = "twice.delete",
		label = "files_companion.keymap_notebook.delete_cells_press_twice",
		keys = ["d"],
	)]
	#[key(
		of = Twice::Interrupt,
		id = "twice.interrupt",
		label = "files_companion.keymap_notebook.interrupt_kernel_press_twice",
		keys = ["i"],
	)]
	#[key(
		of = Twice::Restart,
		id = "twice.restart",
		label = "files_companion.keymap_notebook.restart_kernel_press_twice",
		keys = ["0"],
	)]
	Twice(Twice),
	/// Undo the last cell operation.
	#[key(label = "files_companion.keymap_notebook.undo_cell_operation", keys = ["z", "cmd+z"])]
	Undo,
	/// Redo the last undone cell operation.
	#[key(
		label = "files_companion.keymap_notebook.redo_cell_operation",
		keys = ["shift+z", "apple:shift+cmd+z"],
	)]
	Redo,
	/// Turn the selected cells into code.
	#[key(label = "files_companion.keymap_notebook.change_to_code", keys = ["y"])]
	ToCode,
	/// Turn the selected cells into markdown.
	#[key(label = "files_companion.keymap_notebook.change_to_markdown", keys = ["m"])]
	ToMarkdown,
	/// Turn the selected cells into raw cells.
	#[key(label = "files_companion.keymap_notebook.change_to_raw", keys = ["r"])]
	ToRaw,
	/// Turn the selected cells into a markdown heading of this level
	/// (1–6).
	#[key(of = 1, id = "heading.1", label = "files_companion.keymap_notebook.heading_1", keys = ["1"])]
	#[key(of = 2, id = "heading.2", label = "files_companion.keymap_notebook.heading_2", keys = ["2"])]
	#[key(of = 3, id = "heading.3", label = "files_companion.keymap_notebook.heading_3", keys = ["3"])]
	#[key(of = 4, id = "heading.4", label = "files_companion.keymap_notebook.heading_4", keys = ["4"])]
	#[key(of = 5, id = "heading.5", label = "files_companion.keymap_notebook.heading_5", keys = ["5"])]
	#[key(of = 6, id = "heading.6", label = "files_companion.keymap_notebook.heading_6", keys = ["6"])]
	Heading(u8),
	/// Select the cell above.
	#[key(label = "files_companion.keymap_notebook.select_cell_above", keys = ["k", "up"])]
	SelectAbove,
	/// Select the cell below.
	#[key(label = "files_companion.keymap_notebook.select_cell_below", keys = ["j", "down"])]
	SelectBelow,
	/// Extend the selection up.
	#[key(
		label = "files_companion.keymap_notebook.extend_selection_above",
		keys = ["shift+k", "shift+up"],
	)]
	ExtendAbove,
	/// Extend the selection down.
	#[key(
		label = "files_companion.keymap_notebook.extend_selection_below",
		keys = ["shift+j", "shift+down"],
	)]
	ExtendBelow,
	/// Select every cell.
	#[key(label = "files_companion.keymap_notebook.select_all_cells", keys = ["cmd+a"])]
	SelectAll,
	/// Move the selected cells up.
	#[key(label = "files_companion.keymap_notebook.move_cells_up", keys = ["ctrl+shift+up"])]
	MoveUp,
	/// Move the selected cells down.
	#[key(label = "files_companion.keymap_notebook.move_cells_down", keys = ["ctrl+shift+down"])]
	MoveDown,
	/// Merge the selected cells (one selected: with the cell below).
	#[key(label = "files_companion.keymap_notebook.merge_selected_cells", keys = ["shift+m"])]
	Merge,
	/// Merge the selected cell into the one above.
	#[key(label = "files_companion.keymap_notebook.merge_cell_above")]
	MergeAbove,
	/// Merge the cell below into the selected one.
	#[key(label = "files_companion.keymap_notebook.merge_cell_below")]
	MergeBelow,
	/// Split the edited cell at the caret.
	#[key(
		label = "files_companion.keymap_notebook.split_cell",
		keys = ["apple:ctrl+shift+minus", "pc:ctrl+alt+minus"],
	)]
	Split,
	/// Collapse or expand the selected cells' inputs.
	#[key(label = "files_companion.keymap_notebook.collapse_input")]
	CollapseInput,
	/// Collapse or expand the selected cells' outputs.
	#[key(label = "files_companion.keymap_notebook.collapse_output", keys = ["o"])]
	CollapseOutput,
	/// Scroll the selected cells' outputs, or let them grow.
	#[key(label = "files_companion.keymap_notebook.scroll_output", keys = ["shift+o"])]
	ScrollOutput,
	/// Line numbers in the selected cells, on or off.
	#[key(label = "files_companion.keymap_notebook.line_numbers", keys = ["l"])]
	LineNumbers,
	/// Line numbers in every cell, on or off.
	#[key(label = "files_companion.keymap_notebook.line_numbers_in_all_cells", keys = ["shift+l"])]
	AllLineNumbers,
	/// Clear the selected cells' outputs.
	#[key(label = "files_companion.keymap_notebook.clear_cell_output")]
	ClearOutput,
	/// Clear every cell's outputs.
	#[key(label = "files_companion.keymap_notebook.clear_all_outputs")]
	ClearAll,
	/// Interrupt the kernel.
	#[key(label = "files_companion.keymap_notebook.interrupt_kernel")]
	Interrupt,
	/// Restart the kernel (asks first unless the setting is off).
	#[key(label = "files_companion.keymap_notebook.restart_kernel")]
	Restart,
	/// Restart the kernel and clear every output.
	#[key(label = "files_companion.keymap_notebook.restart_kernel_and_clear_outputs")]
	RestartClear,
	/// Restart the kernel and run every cell.
	#[key(label = "files_companion.keymap_notebook.restart_kernel_and_run_all")]
	RestartRunAll,
	/// Shut the kernel down.
	#[key(label = "files_companion.keymap_notebook.shut_down_kernel")]
	Shutdown,
	/// Choose the interpreter the kernel runs.
	#[key(label = "files_companion.keymap_notebook.change_interpreter")]
	Interpreter,
	/// Save the notebook (and its checkpoint).
	#[key(label = "files_companion.keymap_notebook.save_notebook", keys = ["cmd+s"])]
	Save,
	/// Save from command mode's plain key (S), which edit mode types.
	#[key(label = "files_companion.keymap_notebook.save_notebook_command_mode", keys = ["s"])]
	SaveKey,
	/// Save the notebook to another file and go on there.
	#[key(label = "files_companion.keymap_notebook.save_notebook_as")]
	SaveAs,
	/// Rename the notebook's file.
	#[key(label = "files_companion.keymap_notebook.rename_notebook")]
	Rename,
	/// Go back to the last checkpoint.
	#[key(label = "files_companion.keymap_notebook.revert_notebook_to_checkpoint")]
	RevertCheckpoint,
	/// Read the notebook from disk again.
	#[key(label = "files_companion.keymap_notebook.reload_notebook_from_disk")]
	Reload,
	/// Export as a Python script.
	#[key(label = "files_companion.keymap_notebook.export_notebook_as_python")]
	ExportPython,
	/// Export as Markdown (images beside it).
	#[key(label = "files_companion.keymap_notebook.export_notebook_as_markdown")]
	ExportMarkdown,
	/// Export as a static HTML page.
	#[key(label = "files_companion.keymap_notebook.export_notebook_as_html")]
	ExportHtml,
	/// Scroll the notebook down a page.
	#[key(label = "files_companion.keymap_notebook.scroll_notebook_down", keys = ["space"])]
	ScrollDown,
	/// Scroll the notebook up a page.
	#[key(label = "files_companion.keymap_notebook.scroll_notebook_up", keys = ["shift+space"])]
	ScrollUp,
	/// Larger notebook text.
	#[key(
		label = "files_companion.keymap_notebook.zoom_notebook_in",
		keys = ["apple:cmd+=", "apple:shift+cmd+=", "pc:ctrl+shift+equal"],
	)]
	ZoomIn,
	/// Smaller notebook text.
	#[key(label = "files_companion.keymap_notebook.zoom_notebook_out", keys = ["cmd+-"])]
	ZoomOut,
	/// The notebook text at the terminal's size.
	#[key(
		label = "files_companion.keymap_notebook.reset_notebook_zoom",
		keys = ["apple:cmd+0", "pc:ctrl+shift+backspace"],
	)]
	ZoomReset,
	/// Show or hide a right sheet.
	#[key(
		of = Sheet::Contents,
		id = "sheet.contents",
		label = "files_companion.keymap_notebook.table_of_contents",
	)]
	#[key(
		of = Sheet::Properties,
		id = "sheet.properties",
		label = "files_companion.keymap_notebook.cell_properties",
	)]
	#[key(
		of = Sheet::Variables,
		id = "sheet.variables",
		label = "files_companion.keymap_notebook.variables",
	)]
	#[key(
		of = Sheet::Help,
		id = "sheet.help",
		label = "files_companion.keymap_notebook.contextual_help",
	)]
	Sheet(Sheet),
	/// The keyboard shortcuts (Preferences › Keyboard on the notebook
	/// chords).
	#[key(label = "files_companion.keymap_notebook.notebook_keyboard_shortcuts", keys = ["h"])]
	Shortcuts,
	/// Find and replace across the notebook's cells.
	#[key(label = "files_companion.keymap_notebook.find_and_replace_in_notebook", keys = ["alt+cmd+f"])]
	FindReplace,
	/// Apply the metadata JSON being edited in the Properties sheet.
	#[key(
		label = "files_companion.keymap_notebook.apply_metadata",
		keys = ["apple:cmd+enter", "pc:ctrl+enter"],
	)]
	ApplyMetadata,
	/// Complete at the caret from the kernel (with something before the
	/// caret on its line; else ⇥ indents).
	#[key(label = "files_companion.keymap_notebook.complete", keys = ["tab"])]
	Complete,
	/// The inspection tooltip at the caret (a second press expands it).
	#[key(label = "files_companion.keymap_notebook.show_inspection_tooltip", keys = ["shift+tab"])]
	Inspect,
}

impl Chord {
	/// Where its keys apply ([`Mode`]); the palette and menus run any chord
	/// in either mode.
	pub const fn mode(self) -> Mode {
		match self {
			Self::Edit
			| Self::InsertAbove
			| Self::InsertBelow
			| Self::Cut
			| Self::Copy
			| Self::PasteBelow
			| Self::PasteAbove
			| Self::Duplicate
			| Self::Delete
			| Self::Twice(_)
			| Self::Undo
			| Self::Redo
			| Self::ToCode
			| Self::ToMarkdown
			| Self::ToRaw
			| Self::Heading(_)
			| Self::SelectAbove
			| Self::SelectBelow
			| Self::ExtendAbove
			| Self::ExtendBelow
			| Self::SelectAll
			| Self::MoveUp
			| Self::MoveDown
			| Self::Merge
			| Self::MergeAbove
			| Self::MergeBelow
			| Self::CollapseInput
			| Self::CollapseOutput
			| Self::ScrollOutput
			| Self::LineNumbers
			| Self::AllLineNumbers
			| Self::ClearOutput
			| Self::ScrollDown
			| Self::ScrollUp
			| Self::SaveKey
			| Self::Shortcuts => Mode::Command,
			Self::Command | Self::Split | Self::Complete | Self::Inspect => Mode::Edit,
			_ => Mode::Any,
		}
	}
}
