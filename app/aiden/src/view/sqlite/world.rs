//! `sqlite …` world commands.
//!
//! They open databases (a fixture built from
//! `goldens/fixtures/sqlite/NAME.sql`, a file, a new one, memory), switch
//! areas and sheets, write, revert and undo, run SQL, close, and drive the
//! areas through their own grammars (`sqlite structure …`, `sqlite browse …`,
//! …), flattened in. Every command waits until the focused block's jobs
//! settled ([`super::settled`]).

#[cfg(native)]
use std::path::{Path, PathBuf};

#[cfg(native)]
use aiden_harness::{CommandError, Settle};
#[cfg(native)]
use aiden_i18n::tr;
use aiden_window::grammar::{Grammar, OnOff};

use super::{browse, cell, dialogs, execute, plot, pragmas, structure, tools};
use crate::session::sqlite::{Area, Sheet};
#[cfg(native)]
use crate::{
	session::{
		file::Where,
		sqlite::{Start, Target},
	},
	view::{Aiden, guard},
};

/// App time (ms) a command waits once its jobs settled, for the views to
/// draw.
pub const SETTLE_MS: f64 = 300.0;

/// Where the committed SQL fixtures live, under the crate.
#[cfg(native)]
const FIXTURES: &str = "goldens/fixtures/sqlite";

/// A `sqlite` world command.
#[derive(Clone, Debug, PartialEq, Grammar)]
pub enum Script {
	/// Opens a fresh database built from a SQL fixture beside the focused
	/// pane, read-only after `ro`.
	///
	/// The fixture is `goldens/fixtures/sqlite/NAME.sql`, built into
	/// `sqlite/NAME.db` in the session's scratch folder (`scratch_dir`), so
	/// no other run sees it.
	#[op("sqlite fixture {name} [ro]")]
	Fixture {
		/// The fixture.
		name: String,
		/// Open it read-only.
		ro:   bool,
	},
	/// Opens a database or project file, read-only after `ro`.
	#[op("sqlite open {path} [ro]")]
	Open {
		/// The file.
		path: String,
		/// Open it read-only.
		ro:   bool,
	},
	/// Creates a database at a path (replacing a file there) and opens it.
	#[op("sqlite new {path}")]
	New(String),
	/// Opens an in-memory database.
	#[op("sqlite memory")]
	Memory,
	/// Shows an area of the focused block.
	#[op("sqlite area {area}")]
	Area(Area),
	/// Shows a right sheet in the focused block.
	#[op("sqlite sheet {sheet}")]
	Sheet(Sheet),
	/// Hides the focused block's right sheet.
	#[op("sqlite sheet off")]
	NoSheet,
	/// Shows or hides the focused block's log drawer.
	#[op("sqlite log {on}")]
	Log(OnOff),
	/// Writes the focused block's changes.
	#[op("sqlite write")]
	Write,
	/// Reverts the focused block's changes, asking first.
	///
	/// Answer with `dialog button N`.
	#[op("sqlite revert")]
	Revert,
	/// Takes back the focused block's last change.
	#[op("sqlite undo")]
	Undo,
	/// Runs SQL statements in the focused block's savepoints.
	///
	/// The block turns dirty; Undo takes them back.
	#[op("sqlite exec {sql}")]
	Exec(String),
	/// Closes the focused block through the close guard.
	#[op("sqlite close")]
	Close,
	/// Shows the focused block's CSV file as text, in a file block in its
	/// place (the Table / Text switch).
	#[op("sqlite text")]
	Text,
	/// The phone: ⋯ on the database page, the database sheet.
	#[op("sqlite phone db-sheet")]
	PhoneDbSheet,
	/// The phone: the SQL page's results sheet drops to its peek bar.
	#[op("sqlite phone results peek")]
	PhonePeek,
	/// The phone: the SQL page's results sheet rises to Medium.
	#[op("sqlite phone results medium")]
	PhoneMedium,
	/// The phone: the plot page holds sideways row `row` (from 1) for its
	/// readout, as a press and hold would.
	#[op("sqlite phone readout {row}")]
	PhoneReadout(String),
	/// Database Structure commands.
	#[op(flatten)]
	Structure(structure::Script),
	/// Browse Data commands.
	#[op(flatten)]
	Browse(browse::Script),
	/// Execute SQL commands.
	#[op(flatten)]
	Execute(execute::Script),
	/// Edit Pragmas commands.
	#[op(flatten)]
	Pragmas(pragmas::Script),
	/// Edit Cell commands.
	#[op(flatten)]
	Cell(cell::Script),
	/// Plot commands.
	#[op(flatten)]
	Plot(plot::Script),
	/// The block's dialogs' commands.
	#[op(flatten)]
	Dialogs(dialogs::Script),
	/// Tools, Attach/Detach, Project and drop-option commands.
	#[op(flatten)]
	Tools(tools::Script),
	/// The phone pages' gestures (`sqlite phone …`).
	#[op(flatten)]
	Phone(super::phone::Script),
}

impl Script {
	/// Runs it: opening commands open a block, the rest act on the focused
	/// one; then waits for its jobs.
	#[cfg(native)]
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		let _span = tracing::debug_span!("sqlite_world").entered();
		let settle = Settle::Until { done: super::settled, then: SETTLE_MS };
		match self {
			Self::Fixture { name, ro } => {
				let path = fixture(name).map_err(CommandError::Failed)?;
				app.session.new_sqlite(
					Target::File { path, read_only: *ro },
					Start::Open,
					Where::Beside,
				);
				app.render();
				return Ok(settle);
			},
			Self::Open { path, ro } => {
				super::open_path(app, Path::new(path), *ro, Where::Default);
				return Ok(settle);
			},
			Self::New(path) => {
				let path = PathBuf::from(path);
				let _ = std::fs::remove_file(&path);
				app.session.new_sqlite(
					Target::File { path, read_only: false },
					Start::Create,
					Where::Beside,
				);
				app.render();
				return Ok(settle);
			},
			Self::Memory => {
				super::new_memory(app);
				return Ok(settle);
			},
			_ => {},
		}
		let id = super::focused(app).ok_or_else(|| {
			CommandError::Failed(tr!("sqlite.world.no_sqlite_block_has_focus").into_owned())
		})?;
		match self {
			Self::Fixture { .. } | Self::Open { .. } | Self::New(_) | Self::Memory => {},
			Self::Area(area) => super::show_area(app, id, *area),
			Self::Sheet(sheet) => super::set_sheet(app, id, Some(*sheet)),
			Self::NoSheet => super::set_sheet(app, id, None),
			Self::Log(on) => {
				app.session.set_sqlite_log(id, on.on());
				app.render();
			},
			Self::Write => super::write(app, id),
			Self::Revert => super::ask_revert(app, id),
			Self::Undo => super::undo(app, id),
			Self::Exec(sql) => {
				let view = app
					.stage
					.registered_mut::<super::SqliteView>(id)
					.filter(|v| v.writable())
					.ok_or_else(|| {
						CommandError::Failed(
							tr!("sqlite.world.the_database_isn_t_open_for_writing").into_owned(),
						)
					})?;
				// As DB4S's runs do: Undo takes back this one.
				view.submit(
					tr!("sqlite.world.ran_the_statements"),
					true,
					aiden_db::sqlite::ops::Op::Batch {
						sql:        sql.clone(),
						mode:       aiden_db::sqlite::run::Batch::Revertible,
						undo_point: true,
					},
				);
				app.render();
			},
			Self::Close => {
				guard::close(app, guard::Target::Pane(id));
			},
			Self::Text => super::show_text(app, id),
			Self::PhoneDbSheet => super::phone_query::open_db_sheet(app, id),
			Self::PhonePeek => {
				super::execute::phone::set_detent(app, id, super::execute::phone::Detent::Peek);
			},
			Self::PhoneMedium => {
				super::execute::phone::set_detent(app, id, super::execute::phone::Detent::Medium);
			},
			Self::PhoneReadout(row) => {
				let row = row
					.parse::<usize>()
					.ok()
					.and_then(|r| r.checked_sub(1))
					.ok_or_else(|| {
						CommandError::Failed(tr!(
							"sqlite.world.not_a_row_row",
							row = aiden_i18n::Arg::display(&(row))
						))
					})?;
				super::plot::phone_readout(app, id, Some(row));
			},
			Self::Structure(s) => return s.run(app, id),
			Self::Browse(s) => return s.run(app, id),
			Self::Execute(s) => return s.run(app, id),
			Self::Pragmas(s) => return s.run(app, id),
			Self::Cell(s) => return s.run(app, id),
			Self::Plot(s) => return s.run(app, id),
			Self::Dialogs(s) => return s.run(app, id),
			Self::Tools(s) => return s.run(app, id),
			Self::Phone(s) => return s.run(app, id),
		}
		Ok(settle)
	}
}

/// Builds fixture `name` (`goldens/fixtures/sqlite/NAME.sql`) into a fresh
/// `sqlite/NAME.db` in the session's scratch folder: created, the script
/// run and written, on an engine session of its own.
#[cfg(native)]
fn fixture(name: &str) -> Result<PathBuf, String> {
	use aiden_db::sqlite::{
		engine::{Generations, Session},
		ops::{Op, PageCaps, Reply},
		run::Batch,
	};

	let source = aiden_harness::fixture_root!()
		.map_err(|e| e.to_string())?
		.join(FIXTURES)
		.join(format!("{name}.sql"));
	let sql = std::fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
	// The session's own folder: no other run builds or opens these, and the
	// header shows the same path in every one.
	let dir = crate::session::scratch_dir().join("sqlite");
	std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
	let path = dir.join(format!("{name}.db"));
	let _ = std::fs::remove_file(&path);
	let failed = |e: &dyn std::fmt::Display| format!("{name}.sql: {e}");
	let mut session = Session::new(Generations::default(), PageCaps::default());
	let target = aiden_db::sqlite::conn::Target::Create(path.clone());
	session
		.conn_mut()
		.open(target, &aiden_db::sqlite::conn::OpenOptions::default())
		.map_err(|e| failed(&e))?;
	for op in [Op::Batch { sql, mode: Batch::Revertible, undo_point: false }, Op::Write, Op::Close] {
		match session.apply(0, op, &mut |_| {}) {
			Reply::Landed(landed) => landed.result.map_err(|e| failed(&e))?,
			other => {
				return Err(failed(&tr!(
					"sqlite.world.unexpected_reply_other",
					other = format!("{:?}", other)
				)));
			},
		};
	}
	Ok(path)
}

#[cfg(test)]
mod tests {
	use super::Script;

	#[test]
	fn sqlite_world_commands_print_back_as_they_parse() {
		for (line, spelled) in [
			("sqlite fixture sample", "sqlite fixture sample"),
			("sqlite fixture sample ro", "sqlite fixture sample ro"),
			("sqlite open \"/tmp/a b.db\" ro", "sqlite open \"/tmp/a b.db\" ro"),
			("sqlite new \"/tmp/new.db\"", "sqlite new /tmp/new.db"),
			("sqlite memory", "sqlite memory"),
			("sqlite area browse", "sqlite area browse"),
			("sqlite sheet schema", "sqlite sheet schema"),
			("sqlite sheet off", "sqlite sheet off"),
			("sqlite log on", "sqlite log on"),
			("sqlite write", "sqlite write"),
			("sqlite revert", "sqlite revert"),
			("sqlite undo", "sqlite undo"),
			("sqlite exec \"DELETE FROM t\"", "sqlite exec \"DELETE FROM t\""),
			("sqlite close", "sqlite close"),
		] {
			let script: Script = line.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
			assert_eq!(script.to_string(), spelled, "{line}");
			assert_eq!(spelled.parse(), Ok(script), "{spelled}");
		}
	}

	#[test]
	fn area_commands_spell_back_with_their_prefix() {
		let line = "sqlite structure open \"artists\"";
		let script: Script = line.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
		assert!(matches!(script, Script::Structure(_)), "{script:?}");
		let spelled = script.to_string();
		assert!(spelled.starts_with("sqlite structure "), "{spelled}");
		assert_eq!(spelled.parse(), Ok(script), "{spelled}");
	}
}
