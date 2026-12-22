//! `sqlite execute …` world commands: drive the Execute area as a user
//! would (tabs, typing, selecting, running, stopping, completing, saving,
//! exporting) for goldens and automation. SQL text takes `\n` and `\t`
//! escapes.

use std::{convert::Infallible, fmt, str::FromStr};

use aiden_db::sqlite::conn::Source;
#[cfg(native)]
use aiden_db::sqlite::run::Scope;
#[cfg(native)]
use aiden_harness::{CommandError, Settle};
use aiden_i18n::tr;
use aiden_window::grammar::{self, Arg, Grammar, OnOff, Token};

use super::{Chord, results};
#[cfg(native)]
use super::{complete, log, run, tabs};
#[cfg(native)]
use crate::view::Aiden;

/// A `sqlite execute …` world command.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Script {
	/// Opens a new SQL tab, titled when a title is given.
	#[op("sqlite execute new [{title}]")]
	New(Option<String>),
	/// Replaces the current tab's SQL, leaving the caret at the end.
	#[op("sqlite execute text {sql...}")]
	Text(Text),
	/// Types at the caret, completion following as it does for keys.
	#[op("sqlite execute type {sql...}")]
	Type(Text),
	/// Puts the caret at a byte offset.
	#[op("sqlite execute caret {at}")]
	Caret(usize),
	/// Selects the bytes from one offset to another.
	#[op("sqlite execute select {from} {to}")]
	Select(usize, usize),
	/// Executes all statements, or the selected ones.
	#[op("sqlite execute run")]
	Run,
	/// Executes the current line.
	#[op("sqlite execute line")]
	Line,
	/// Stops the running execution.
	#[op("sqlite execute stop")]
	Stop,
	/// Shows the tab at a 0-based index.
	#[op("sqlite execute tab {index}")]
	Tab(usize),
	/// Closes the current tab, asking as the keys do.
	#[op("sqlite execute close")]
	Close,
	/// Renames the current tab.
	#[op("sqlite execute rename {title...}")]
	Rename(String),
	/// Duplicates the current tab.
	#[op("sqlite execute duplicate")]
	Duplicate,
	/// Moves the tab at one index to another.
	#[op("sqlite execute move {from} {to}")]
	Move(usize, usize),
	/// Opens completion, as ⌃Space does.
	#[op("sqlite execute complete")]
	Complete,
	/// Inserts the selected completion.
	#[op("sqlite execute accept")]
	Accept,
	/// Selects a completion row.
	#[op("sqlite execute pick {row}")]
	Pick(usize),
	/// Opens an SQL file into a tab.
	#[op("sqlite execute open {path}")]
	Open(String),
	/// Saves the current tab to a file.
	#[op("sqlite execute save {path}")]
	Save(String),
	/// Saves the results as a view.
	#[op("sqlite execute view {name...}")]
	View(String),
	/// Selects a results cell.
	#[op("sqlite execute cell {row} {col}")]
	Cell(usize, usize),
	/// Copies the selected results.
	#[op("sqlite execute copy {mode}")]
	Copy(results::CopyMode),
	/// Turns horizontal tiling of the editor and results on or off.
	#[op("sqlite execute tiling {state}")]
	Tiling(OnOff),
	/// Zooms the Execute area in, out or back to its default.
	#[op("sqlite execute zoom {step}")]
	Zoom(Zoom),
	/// Focuses the editor or the results.
	#[op("sqlite execute focus {pane}")]
	Focus(Pane),
	/// Runs an Execute chord by its id.
	#[op("sqlite execute chord {id}")]
	Chord(ChordId),
	/// Chooses which statements the SQL Log shows.
	#[op("sqlite execute log-source {source}")]
	LogSource(LogSource),
	/// Searches the SQL Log with its find bar.
	#[op("sqlite execute log-find {query...}")]
	LogFind(String),
}

/// A `sqlite execute zoom` step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum Zoom {
	/// One step larger.
	#[op("in")]
	In,
	/// One step smaller.
	#[op("out")]
	Out,
	/// Back to the default size.
	#[op("reset")]
	Reset,
}

/// The Execute pane `sqlite execute focus` focuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum Pane {
	/// The SQL editor.
	#[op("editor")]
	Editor,
	/// The results grid.
	#[op("results")]
	Results,
}

/// What the SQL Log shows ([`Source`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum LogSource {
	/// The statements the user ran.
	#[op("user")]
	User,
	/// The statements the app ran.
	#[op("app")]
	App,
	/// The statements that failed.
	#[op("error")]
	Error,
}

impl From<LogSource> for Source {
	fn from(source: LogSource) -> Self {
		match source {
			LogSource::User => Self::User,
			LogSource::App => Self::App,
			LogSource::Error => Self::Error,
		}
	}
}

/// An Execute chord named by its id ([`Chord::id`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChordId(pub Chord);

impl FromStr for ChordId {
	type Err = String;

	fn from_str(id: &str) -> Result<Self, String> {
		Chord::ALL
			.into_iter()
			.find(|c| c.id() == id)
			.map(Self)
			.ok_or_else(|| tr!("sqlite.execute_script.not_an_execute_chord_s_id_execute").into_owned())
	}
}

impl fmt::Display for ChordId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.0.id())
	}
}

impl Arg for ChordId {}

/// SQL text where `\n` and `\t` stand for a newline and a tab, so the
/// command stays one line; as a command's rest it is the line's words
/// joined by spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(pub String);

impl FromStr for Text {
	type Err = Infallible;

	fn from_str(text: &str) -> Result<Self, Infallible> {
		Ok(Self(text.replace("\\n", "\n").replace("\\t", "\t")))
	}
}

/// Newlines and tabs spelled `\n` and `\t`, as [`FromStr`] reads them.
impl fmt::Display for Text {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0.replace('\n', "\\n").replace('\t', "\\t"))
	}
}

impl Arg for Text {
	fn from_rest(tokens: &[Token]) -> Result<Self, String> {
		let words: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
		let Ok(text) = words.join(" ").parse();
		Ok(text)
	}

	/// Bare words when they read back as the same text, else one string;
	/// nothing for no text.
	fn spell_rest(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let line = self.to_string();
		if line.is_empty() {
			return Ok(());
		}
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
	/// Runs it on block `id`.
	#[cfg(native)]
	pub fn run(&self, app: &mut Aiden, id: u64) -> Result<Settle<Aiden>, CommandError> {
		let settle = Settle::Until {
			done: crate::view::sqlite::settled,
			then: crate::view::sqlite::world::SETTLE_MS,
		};
		if app
			.stage
			.registered::<crate::view::sqlite::SqliteView>(id)
			.is_none_or(|v| !v.is_open())
		{
			return Err(CommandError::Failed(
				tr!("sqlite.execute_script.the_database_isn_t_open").into_owned(),
			));
		}
		if app
			.stage
			.registered::<crate::view::sqlite::SqliteView>(id)
			.is_some_and(|v| !v.execute.loaded)
		{
			tabs::load(app, id);
		}
		match self {
			Self::New(title) => tabs::new_tab(app, id, title.clone(), String::new()),
			Self::Text(Text(text)) => {
				let key = current_key(app, id)?;
				tabs::set_text(app, id, key, text);
			},
			Self::Type(Text(text)) => {
				for chunk in text.split_inclusive(['.', ' ', '\n']) {
					tabs::type_text(app, id, chunk);
				}
			},
			Self::Caret(at) => tabs::select_range(app, id, *at, *at),
			Self::Select(from, to) => tabs::select_range(app, id, *from, *to),
			Self::Run => run::execute(app, id, Scope::All),
			Self::Line => run::execute(app, id, Scope::Line),
			Self::Stop => run::stop(app, id),
			Self::Tab(i) => {
				let key = app
					.stage
					.registered::<crate::view::sqlite::SqliteView>(id)
					.and_then(|v| v.execute.tabs.get(*i).map(|t| t.key))
					.ok_or_else(|| {
						CommandError::Failed(tr!(
							"sqlite.execute_script.no_sql_tab_i",
							i = aiden_i18n::Arg::display(&(i))
						))
					})?;
				tabs::select_key(app, id, key);
			},
			Self::Close => tabs::ask_close(app, id, None),
			Self::Rename(title) => {
				let key = current_key(app, id)?;
				tabs::rename(app, id, key, title);
			},
			Self::Duplicate => tabs::duplicate(app, id, None),
			Self::Move(from, to) => tabs::move_tab(app, id, *from, *to),
			Self::Complete => tabs::complete(app, id, true),
			Self::Accept => complete::accept(app, id, None),
			Self::Pick(i) => complete::select(app, id, *i, true),
			Self::Open(path) => tabs::open_files(app, id, &[std::path::PathBuf::from(path)]),
			Self::Save(path) => {
				let key = current_key(app, id)?;
				tabs::save_to(app, id, key, std::path::PathBuf::from(path));
			},
			Self::View(name) => results::save_view_named(app, id, name),
			Self::Cell(row, col) => results::select_cell(app, id, *row, *col),
			Self::Copy(mode) => {
				if !results::copy(app, id, *mode) {
					return Err(CommandError::Failed(
						tr!("sqlite.execute_script.no_results_are_selected").into_owned(),
					));
				}
			},
			Self::Tiling(state) => {
				app.session.settings.sqlite.horizontal_tiling = state.on();
				app.session.save_settings();
			},
			Self::Zoom(step) => {
				let by = match step {
					Zoom::In => 1,
					Zoom::Out => -1,
					Zoom::Reset => 0,
				};
				super::zoom(app, id, by);
			},
			Self::Focus(Pane::Editor) => super::focus_editor(app, id),
			Self::Focus(Pane::Results) => results::focus(app, id),
			Self::Chord(ChordId(chord)) => super::chord(app, id, *chord),
			Self::LogSource(source) => log::set_source(app, id, (*source).into()),
			Self::LogFind(query) => {
				if !log::search(app, id, query) {
					return Err(CommandError::Failed(
						tr!("sqlite.execute_script.the_sql_log_isn_t_open").into_owned(),
					));
				}
			},
		}
		app.render();
		Ok(settle)
	}
}

/// The current tab's key.
#[cfg(native)]
fn current_key(app: &Aiden, id: u64) -> Result<u32, CommandError> {
	app.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.execute.tab().map(|t| t.key))
		.ok_or_else(|| CommandError::Failed(tr!("sqlite.execute_script.no_sql_tab").into_owned()))
}

#[cfg(test)]
mod tests {
	use super::{Script, Text};

	#[test]
	fn commands_round_trip() {
		for line in [
			"sqlite execute new",
			"sqlite execute new Report",
			"sqlite execute text SELECT 1;\\nSELECT 2;",
			"sqlite execute text",
			"sqlite execute type SELECT al",
			"sqlite execute caret 4",
			"sqlite execute select 0 9",
			"sqlite execute run",
			"sqlite execute line",
			"sqlite execute stop",
			"sqlite execute tab 1",
			"sqlite execute close",
			"sqlite execute rename My query",
			"sqlite execute duplicate",
			"sqlite execute move 0 2",
			"sqlite execute complete",
			"sqlite execute accept",
			"sqlite execute pick 2",
			"sqlite execute open /tmp/a.sql",
			"sqlite execute save /tmp/b.sql",
			"sqlite execute view top_albums",
			"sqlite execute cell 0 1",
			"sqlite execute copy headers",
			"sqlite execute tiling on",
			"sqlite execute zoom in",
			"sqlite execute focus results",
			"sqlite execute chord execute_line",
			"sqlite execute log-source error",
			"sqlite execute log-find SELECT",
		] {
			let script: Script = line.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
			assert_eq!(script.to_string().parse::<Script>(), Ok(script), "{line}");
		}
		assert!("sqlite execute bogus".parse::<Script>().is_err());
	}

	#[test]
	fn text_reads_escapes() {
		for (line, sql) in [
			("sqlite execute text SELECT 1;\\n\\tSELECT  2", "SELECT 1;\n\tSELECT 2"),
			("sqlite execute text \"SELECT 1;\\n\\tSELECT  2\"", "SELECT 1;\n\tSELECT  2"),
		] {
			let script: Script = line.parse().unwrap();
			assert_eq!(script, Script::Text(Text(sql.to_owned())), "{line}");
			assert_eq!(script.to_string().parse::<Script>(), Ok(script), "{line}");
		}
	}
}
