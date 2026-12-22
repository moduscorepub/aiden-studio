//! `notebook …` world commands.
//!
//! They open notebooks (a fixture copied from
//! `goldens/fixtures/notebook/NAME.ipynb` into the temp folder, a new one, a
//! file), move the selection and the mode, type into the edited cell, run
//! cells with the real kernel, change cells, drive the kernel, save, wait for
//! the kernel to go idle, show sheets, find and replace, and complete,
//! accept, inspect or open help. Every command but the opening ones and
//! `notebook wait` acts on the focused notebook block;
//! `state.notebook_blocks` describes them.

use std::{convert::Infallible, fmt, path::PathBuf, str::FromStr};

use aiden_harness::{Awaiting, CommandError, Settle};
use aiden_i18n::tr;
use aiden_notebook::CellKind;
use aiden_window::grammar::{self, Arg, Grammar, Token};

use super::{Focus, kernel, ops};
use crate::{
	session::{
		file::{FileRef, Where},
		notebook::Sheet,
	},
	view::{Aiden, keymap::NotebookChord},
};

/// App time (ms) a command waits for the views to draw.
pub const SETTLE_MS: f64 = 300.0;

/// Where the committed notebook fixtures live, under the crate.
const FIXTURES: &str = "goldens/fixtures/notebook";

/// A `notebook` world command.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Script {
	/// Opens a fresh copy of a committed notebook fixture beside the focused
	/// pane.
	///
	/// `NAME` is `goldens/fixtures/notebook/NAME.ipynb`, copied to
	/// `notebook/NAME.ipynb` in the session's scratch folder
	/// ([`crate::session::scratch_dir`]).
	#[op("notebook fixture {name}")]
	Fixture(String),
	/// Opens a new notebook in a fresh folder of the session's scratch folder.
	#[op("notebook new")]
	New,
	/// Opens a notebook file.
	#[op("notebook open {path}")]
	Open(String),
	/// Selects cell `n` (0-based) alone, in command mode.
	#[op("notebook select {n}")]
	Select(usize),
	/// Enters edit mode on the active cell.
	#[op("notebook edit")]
	Edit,
	/// Enters command mode.
	#[op("notebook command")]
	Command,
	/// Types the rest of the line into the edited cell (`\n` is a newline).
	#[op("notebook type {text...}")]
	Type(Text),
	/// Runs the selected cells and waits for the kernel to finish.
	#[op("notebook run")]
	Run,
	/// Runs every cell and waits for the kernel to finish.
	#[op("notebook run all")]
	RunAll,
	/// Runs cell `n` (0-based) and waits for the kernel to finish.
	#[op("notebook run {n}")]
	RunCell(usize),
	/// Inserts a cell above or below the selection (code unless a kind is
	/// given).
	#[op("notebook insert {place} [{kind}]")]
	Insert {
		/// Where it goes.
		place: ops::Place,
		/// Its kind (`None`: code).
		kind:  Option<Kind>,
	},
	/// Turns the selected cells into a kind.
	#[op("notebook kind {kind}")]
	Kind(Kind),
	/// Deletes the selected cells.
	#[op("notebook delete")]
	Delete,
	/// Undoes the last cell operation.
	#[op("notebook undo")]
	Undo,
	/// Redoes the last undone cell operation.
	#[op("notebook redo")]
	Redo,
	/// Moves the selected cells up.
	#[op("notebook move up")]
	MoveUp,
	/// Moves the selected cells down.
	#[op("notebook move down")]
	MoveDown,
	/// Merges the selected cells.
	#[op("notebook merge")]
	Merge,
	/// Splits the edited cell at its caret.
	#[op("notebook split")]
	Split,
	/// Collapses or expands the selected cells' inputs.
	#[op("notebook collapse input")]
	CollapseInput,
	/// Collapses or expands the selected cells' outputs.
	#[op("notebook collapse output")]
	CollapseOutput,
	/// Clears the selected cells' outputs, or every cell's.
	#[op("notebook clear [all]")]
	Clear {
		/// Every cell's.
		all: bool,
	},
	/// Interrupts the kernel.
	#[op("notebook interrupt")]
	Interrupt,
	/// Restarts the kernel without asking.
	#[op("notebook restart")]
	Restart,
	/// Saves the notebook.
	#[op("notebook save")]
	Save,
	/// Overwrites the focused notebook's file on disk with fixture `NAME`
	/// (another program's write) and waits for the change to reach it.
	#[op("notebook disk {name}")]
	Disk(String),
	/// Waits until every notebook is loaded and its kernel idle.
	#[op("notebook wait")]
	Wait,
	/// Hides the right sheet.
	#[op("notebook sheet none")]
	HideSheet,
	/// Shows a right sheet.
	#[op("notebook sheet {sheet}")]
	Sheet(Sheet),
	/// Opens the find bar searching for text, with the replace row holding
	/// the replacement when one is given.
	///
	/// The search starts at the active cell. Text of several words is one
	/// quoted string (`notebook find "total population" replace count`).
	#[op("notebook find {text} [replace {with}]")]
	Find {
		/// What it searches for.
		text: Text,
		/// What the replace row holds.
		with: Option<Text>,
	},
	/// Makes the next match current, wrapping.
	#[op("notebook find-next")]
	FindNext,
	/// Makes the previous match current, wrapping.
	#[op("notebook find-previous")]
	FindPrevious,
	/// Replaces the current match, or every one.
	#[op("notebook replace [all]")]
	Replace {
		/// Every match.
		all: bool,
	},
	/// Closes the find bar.
	#[op("notebook find-close")]
	FindClose,
	/// Flips a find bar toggle and searches again.
	#[op("notebook find-option {toggle}")]
	FindOption(FindToggle),
	/// Asks the kernel to complete at the edited cell's caret (⇥) and waits
	/// for its answer.
	#[op("notebook complete")]
	Complete,
	/// Accepts the open completion list's choice (⏎).
	#[op("notebook accept")]
	Accept,
	/// Inspects the name at the edited cell's caret (⇧⇥; again: expanded).
	#[op("notebook inspect")]
	Inspect,
	/// Shows the Help sheet on a name (the Variables sheet's Inspect).
	#[op("notebook help {name}")]
	Help(String),
}

/// A cell kind, as commands name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum Kind {
	/// Code the kernel runs.
	#[op("code")]
	Code,
	/// Markdown, rendered.
	#[op("markdown")]
	Markdown,
	/// Raw text, kept as written.
	#[op("raw")]
	Raw,
}

impl From<Kind> for CellKind {
	fn from(kind: Kind) -> Self {
		match kind {
			Kind::Code => Self::Code,
			Kind::Markdown => Self::Markdown,
			Kind::Raw => Self::Raw,
		}
	}
}

/// A find bar toggle, in the bar's order ([`super::find::toggle`]'s index).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum FindToggle {
	/// Matching case.
	#[op("case")]
	Case,
	/// Matching whole words.
	#[op("word")]
	Word,
	/// Reading the text as a regex.
	#[op("regex")]
	Regex,
	/// Searching outputs too.
	#[op("outputs")]
	Outputs,
}

/// Text a command types or finds, where `\n` is a newline; as a command's
/// rest it is the line's words joined by spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(pub String);

impl FromStr for Text {
	type Err = Infallible;

	fn from_str(text: &str) -> Result<Self, Infallible> {
		Ok(Self(text.replace("\\n", "\n")))
	}
}

/// Newlines spelled `\n`, as [`FromStr`] reads them.
impl fmt::Display for Text {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0.replace('\n', "\\n"))
	}
}

impl Arg for Text {
	fn from_rest(tokens: &[Token]) -> Result<Self, String> {
		if tokens.is_empty() {
			return Err(tr!("blocks.notebook.the_text_is_missing").into_owned());
		}
		let words: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
		let Ok(text) = words.join(" ").parse();
		Ok(text)
	}

	/// Bare words when they read back as the same text, else one string.
	fn spell_rest(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let line = self.to_string();
		let bare = !line.contains(['\t', '#'])
			&& line
				.split(' ')
				.all(|w| !w.is_empty() && !w.starts_with('"'));
		if bare {
			f.write_str(&line)
		} else {
			grammar::quoted(f, &line)
		}
	}
}

impl Script {
	/// Runs it on the focused notebook block (the opening commands open
	/// one).
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		let _span = tracing::debug_span!("notebook_world").entered();
		let settle = Settle::Until { done: super::settled, then: SETTLE_MS };
		match self {
			Self::Fixture(name) => {
				let path = fixture(name).map_err(CommandError::Failed)?;
				super::open_file(app, FileRef::local(path), Where::Beside);
				return Ok(settle);
			},
			Self::New => {
				let dir = crate::session::scratch_dir().join("notebook-new");
				let _ = std::fs::remove_dir_all(&dir);
				std::fs::create_dir_all(&dir).map_err(|e| CommandError::Failed(e.to_string()))?;
				super::io::create_in(app, FileRef::local(dir));
				return Ok(settle);
			},
			Self::Open(path) => {
				super::open_file(app, FileRef::local(path), Where::Default);
				return Ok(settle);
			},
			Self::Wait => return Ok(settle),
			Self::Disk(name) => {
				let id = super::focused(app).ok_or_else(|| {
					CommandError::Failed(tr!("blocks.notebook.no_notebook_block_has_focus").into_owned())
				})?;
				let path = app
					.session
					.pane(id)
					.and_then(crate::session::Pane::notebook)
					.map(|b| b.path.clone())
					.ok_or_else(not_loaded)?;
				let source = fixture_source(name).map_err(CommandError::Failed)?;
				std::fs::copy(&source, &path)
					.map_err(|e| CommandError::Failed(format!("{}: {e}", path.display())))?;
				return Ok(Settle::Until { done: disk_taken, then: SETTLE_MS });
			},
			_ => {},
		}
		let id = super::focused(app).ok_or_else(|| {
			CommandError::Failed(tr!("blocks.notebook.no_notebook_block_has_focus").into_owned())
		})?;
		let chord = |app: &mut Aiden, chord: NotebookChord| super::chord_in(app, id, chord);
		match self {
			Self::Fixture(_) | Self::New | Self::Open(_) | Self::Wait | Self::Disk(_) => {},
			Self::Select(n) => {
				let view = app
					.stage
					.registered_mut::<crate::view::notebook::NotebookView>(id)
					.ok_or_else(not_loaded)?;
				let model = view.model.as_mut().ok_or_else(not_loaded)?;
				if *n >= model.cells.len() {
					return Err(CommandError::Failed(format!(
						"the notebook has {} cells",
						model.cells.len()
					)));
				}
				model.select(*n);
				view.refocus = Some(Focus::List);
				view.reveal = true;
				app.render();
			},
			Self::Edit => chord(app, NotebookChord::Edit),
			Self::Command => chord(app, NotebookChord::Command),
			Self::Type(text) => type_text(app, id, &text.0)?,
			// A run holds the script until the kernel is done, so what a cell
			// took is measured on time standing still.
			Self::Run => {
				chord(app, NotebookChord::Run);
				return Ok(settle);
			},
			Self::RunAll => {
				chord(app, NotebookChord::RunAll);
				return Ok(settle);
			},
			Self::RunCell(n) => {
				let key = app
					.stage
					.registered::<crate::view::notebook::NotebookView>(id)
					.and_then(|v| v.model.as_ref())
					.and_then(|m| m.cells.get(*n))
					.map(|c| c.key)
					.ok_or_else(|| CommandError::Failed(tr!("blocks.notebook.no_cell_n", n = *n)))?;
				kernel::run(app, id, &[key]);
				app.render();
				return Ok(settle);
			},
			Self::Insert { place, kind } => {
				ops::insert(app, id, *place, kind.map_or(CellKind::Code, CellKind::from), false);
				app.render();
			},
			Self::Kind(kind) => ops::set_kind(app, id, (*kind).into()),
			Self::Delete => chord(app, NotebookChord::Delete),
			Self::Undo => chord(app, NotebookChord::Undo),
			Self::Redo => chord(app, NotebookChord::Redo),
			Self::MoveUp => chord(app, NotebookChord::MoveUp),
			Self::MoveDown => chord(app, NotebookChord::MoveDown),
			Self::Merge => chord(app, NotebookChord::Merge),
			Self::Split => chord(app, NotebookChord::Split),
			Self::CollapseInput => chord(app, NotebookChord::CollapseInput),
			Self::CollapseOutput => chord(app, NotebookChord::CollapseOutput),
			Self::Clear { all } => chord(
				app,
				if *all {
					NotebookChord::ClearAll
				} else {
					NotebookChord::ClearOutput
				},
			),
			Self::Interrupt => chord(app, NotebookChord::Interrupt),
			Self::Restart => kernel::restart(app, id, kernel::After::Nothing),
			Self::Save => chord(app, NotebookChord::Save),
			Self::HideSheet => super::set_sheet(app, id, None),
			Self::Sheet(sheet) => super::set_sheet(app, id, Some(*sheet)),
			Self::Find { text, with } => {
				super::find::script(app, id, &text.0, with.as_ref().map(|w| w.0.as_str()));
			},
			Self::FindNext => super::find::step(app, id, false),
			Self::FindPrevious => super::find::step(app, id, true),
			Self::Replace { all } => super::find::replace(app, id, *all),
			Self::FindClose => super::find::close(app, id),
			Self::FindOption(toggle) => super::find::toggle(app, id, *toggle as usize),
			Self::Complete => {
				if !super::complete::wants_tab(app) {
					return Err(CommandError::Failed(String::from(
						"⇥ indents here: edit a code cell with text before the caret",
					)));
				}
				chord(app, NotebookChord::Complete);
				return Ok(Settle::Await { on: assisting, then: SETTLE_MS });
			},
			Self::Accept => {
				if app
					.stage
					.registered::<crate::view::notebook::NotebookView>(id)
					.is_none_or(|v| !v.complete.is_open())
				{
					return Err(CommandError::Failed(
						tr!("blocks.notebook.no_completion_list_is_open").into_owned(),
					));
				}
				super::complete::tab(app, id);
				app.render();
			},
			Self::Inspect => {
				if !super::inspect::applies(app) {
					return Err(CommandError::Failed(String::from(
						"edit a code cell first (notebook edit)",
					)));
				}
				chord(app, NotebookChord::Inspect);
				return Ok(Settle::Await { on: assisting, then: SETTLE_MS });
			},
			Self::Help(name) => {
				super::help::inspect(app, id, name);
				app.render();
				return Ok(Settle::Await { on: assisting, then: SETTLE_MS });
			},
		}
		Ok(Settle::After(SETTLE_MS))
	}
}

/// What a command completing, inspecting or opening help still waits for:
/// the views to settle and the kernel to answer every completion, inspection
/// and help request (background work), then the Help sheet's pause after a
/// caret move (the app's clock).
fn assisting(app: &Aiden) -> Awaiting {
	let views = || {
		app.stage
			.registered_views::<crate::view::notebook::NotebookView>()
	};
	if !super::settled(app)
		|| views().any(|v| v.complete.asking() || v.tip.asking() || v.help.asking())
	{
		Awaiting::Work
	} else {
		Awaiting::clock(views().all(|v| !v.help.pausing()))
	}
}

/// Whether another program's write reached the notebooks: the file hub
/// heard of it ([`crate::view::file::disk_caught_up`], in real time), every
/// notebook took it up (reloading, or asking about unsaved changes) and the
/// views settled.
fn disk_taken(app: &Aiden) -> bool {
	crate::view::file::disk_caught_up(app) && super::io::disks_taken(app) && super::settled(app)
}

/// The error of a command on a notebook still loading (or failed).
fn not_loaded() -> CommandError {
	CommandError::Failed(tr!("blocks.notebook.the_notebook_isn_t_loaded").into_owned())
}

/// Types `text` at the edited cell's carets of block `id`.
fn type_text(app: &mut Aiden, id: u64, text: &str) -> Result<(), CommandError> {
	let key = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.editing(&app.ui))
		.ok_or_else(|| {
			CommandError::Failed(
				tr!("blocks.notebook.no_cell_is_being_edited_notebook_edit").into_owned(),
			)
		})?;
	let handle = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.views.get(key)?.code)
		.ok_or_else(not_loaded)?;
	let tx = handle
		.with(&mut app.ui, |ui, view, doc| view.insert_text(ui, doc, text))
		.flatten();
	if let Some(tx) = tx {
		super::edited(app, super::code_id(id, key), &tx);
	}
	app.render();
	Ok(())
}

/// Copies fixture `name` (`goldens/fixtures/notebook/NAME.ipynb`) to a
/// fresh `NAME.ipynb` in the session's scratch folder (its checkpoints gone).
fn fixture(name: &str) -> Result<PathBuf, String> {
	let source = fixture_source(name)?;
	let dir = crate::session::scratch_dir().join("notebook");
	std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
	let path = dir.join(format!("{name}.ipynb"));
	let _ = std::fs::remove_dir_all(dir.join(".ipynb_checkpoints"));
	std::fs::copy(&source, &path).map_err(|e| format!("{}: {e}", source.display()))?;
	Ok(path)
}

/// Where committed fixture `name` is.
fn fixture_source(name: &str) -> Result<PathBuf, String> {
	Ok(aiden_harness::fixture_root!()
		.map_err(|e| e.to_string())?
		.join(FIXTURES)
		.join(format!("{name}.ipynb")))
}

#[cfg(test)]
mod tests {
	use super::{Script, Text};

	#[test]
	fn notebook_world_commands_print_back_as_they_parse() {
		for text in [
			"notebook fixture tour",
			"notebook disk tour",
			"notebook new",
			"notebook open \"/tmp/a b.ipynb\"",
			"notebook select 3",
			"notebook edit",
			"notebook command",
			"notebook type x = 1\\nprint(x)",
			"notebook run",
			"notebook run all",
			"notebook run 2",
			"notebook insert below markdown",
			"notebook insert above",
			"notebook kind raw",
			"notebook move up",
			"notebook collapse output",
			"notebook clear all",
			"notebook clear",
			"notebook sheet contents",
			"notebook sheet none",
			"notebook wait",
			"notebook find df",
			"notebook find \"total population\" replace count",
			"notebook find df replace frame",
			"notebook find (unclosed",
			"notebook replace",
			"notebook find-next",
			"notebook find-previous",
			"notebook replace all",
			"notebook find-close",
			"notebook find-option regex",
			"notebook complete",
			"notebook accept",
			"notebook inspect",
			"notebook help os.path.join",
		] {
			let script: Script = text.parse().expect(text);
			assert_eq!(script.to_string(), text);
			assert_eq!(script.to_string().parse::<Script>().expect(text), script);
		}
	}

	#[test]
	fn notebook_text_reads_backslash_n_as_a_newline() {
		let typed: Script = r"notebook type answer = 41 + 1\n".parse().unwrap();
		assert_eq!(typed, Script::Type(Text(String::from("answer = 41 + 1\n"))));
		let found: Script = "notebook find df replace frame".parse().unwrap();
		assert_eq!(found, Script::Find {
			text: Text(String::from("df")),
			with: Some(Text(String::from("frame"))),
		});
	}
}
