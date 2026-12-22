//! SQLite block chords: the `sqlite.ID` keymap actions, which run in the
//! focused SQLite block (`crate::view::sqlite`) and list in the palette
//! while one has focus.
//!
//! Block-wide chords are [`Chord`]'s own variants; each area adds its
//! actions as a `#[keymap]` `Key` enum in its own file here
//! (`sqlite/browse.rs`, …), named `sqlite.<area>.<id>`. Defaults:
//!
//! | keys | action |
//! |---|---|
//! | ⌘S | write changes |
//! | ⌘Z (outside text fields) | undo the last change |
//! | ⌥⌘1 … ⌥⌘4 | Structure, Browse, Execute, Pragmas |
//! | ⌘E / ⌥⌘D / ⌘I | Edit Cell / Plot / Schema sheet |
//! | ⌘L | SQL Log drawer |

pub mod browse;
pub mod cell;
pub mod dialogs;
pub mod execute;
pub mod plot;
pub mod pragmas;
pub mod structure;
pub mod tools;

use aiden_macros::keymap;

use crate::session::sqlite::{Area, Sheet};

/// A SQLite block action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
	/// Write Changes: commit every edit (DB4S `releaseAllSavepoints`).
	#[key(label = "files_companion.keymap_sqlite.write_changes", keys = ["cmd+s"])]
	Write,
	/// Revert Changes: drop every edit since the last write (asks first).
	#[key(label = "files_companion.keymap_sqlite.revert_changes")]
	Revert,
	/// Undo the last change (DB4S `revertToUndoSavepoint`).
	#[key(label = "files_companion.keymap_sqlite.undo_last_change", keys = ["cmd+z"])]
	Undo,
	/// Show an area.
	#[key(
		of = Area::Structure,
		id = "area.structure",
		label = "files_companion.keymap_sqlite.show_database_structure",
		keys = ["alt+cmd+1"],
	)]
	#[key(
		of = Area::Browse,
		id = "area.browse",
		label = "files_companion.keymap_sqlite.browse_data",
		keys = ["alt+cmd+2"],
	)]
	#[key(
		of = Area::Execute,
		id = "area.execute",
		label = "files_companion.keymap_sqlite.execute_sql",
		keys = ["alt+cmd+3"],
	)]
	#[key(
		of = Area::Pragmas,
		id = "area.pragmas",
		label = "files_companion.keymap_sqlite.edit_pragmas",
		keys = ["alt+cmd+4"],
	)]
	Area(Area),
	/// Show or hide a sheet.
	#[key(
		of = Sheet::Cell,
		id = "sheet.cell",
		label = "files_companion.keymap_sqlite.edit_cell_sheet",
		keys = ["cmd+e"],
	)]
	#[key(
		of = Sheet::Plot,
		id = "sheet.plot",
		label = "files_companion.keymap_sqlite.plot_sheet",
		keys = ["alt+cmd+d"],
	)]
	#[key(
		of = Sheet::Schema,
		id = "sheet.schema",
		label = "files_companion.keymap_sqlite.schema_sheet",
		keys = ["cmd+i"],
	)]
	Sheet(Sheet),
	/// Show or hide the SQL Log drawer.
	#[key(label = "files_companion.keymap_sqlite.sql_log", keys = ["cmd+l"])]
	Log,
	/// Reopen the database read-only, or writable again.
	#[key(label = "files_companion.keymap_sqlite.reopen_read_only_writable")]
	ReadOnly,
	/// Close the database (and the block; asks about unwritten changes).
	#[key(label = "files_companion.keymap_sqlite.close_database")]
	Close,
	/// A Database Structure action.
	#[key(nested = "structure")]
	Structure(structure::Key),
	/// A Browse Data action.
	#[key(nested = "browse")]
	Browse(browse::Key),
	/// An Execute SQL action.
	#[key(nested = "execute")]
	Execute(execute::Key),
	/// An Edit Pragmas action.
	#[key(nested = "pragmas")]
	Pragmas(pragmas::Key),
	/// An Edit Cell action.
	#[key(nested = "cell")]
	Cell(cell::Key),
	/// A Plot action.
	#[key(nested = "plot")]
	Plot(plot::Key),
	/// A dialog's action (Import, Export, Edit Table…).
	#[key(nested = "dialogs")]
	Dialogs(dialogs::Key),
	/// A tools or project action (any area).
	#[key(nested = "tools")]
	Tools(tools::Key),
}

impl Chord {
	/// The area it belongs to (`None`: the whole block): the palette lists
	/// an area's chords while that area shows.
	pub const fn area(self) -> Option<Area> {
		match self {
			Self::Structure(_) => Some(Area::Structure),
			Self::Browse(_) => Some(Area::Browse),
			Self::Execute(_) => Some(Area::Execute),
			Self::Pragmas(_) => Some(Area::Pragmas),
			_ => None,
		}
	}
}
