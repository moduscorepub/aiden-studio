//! Sources: the inspected document's stylesheets (grouped for the
//! navigator, editable live through [`Request::Apply`]), and the Changes
//! drawer's diffs of what the devtools edited.
//!
//! The agent republishes the sheet list only when the document's sheet set
//! or [`crate::edits::Edits::version`] changes; sheet text is shared as
//! `Arc<str>` and reused while a sheet is unchanged, so an idle panel copies
//! nothing. Snippets, open editors and the source-file lookup live in the
//! front-end ([`view`]).

mod changes;
pub mod disk;
mod editor;
pub mod view;

use std::{path::Path, sync::Arc};

pub(crate) use changes::save_patch;
use aiden_hash::HashSet;
use aiden_i18n::tr;

use crate::{
	agent::{Cx, Level},
	link::{DrawerTab, Tab},
};

/// How often the sheet list is re-checked while the document changes.
const REFRESH_MS: f64 = 100.0;

/// Where a stylesheet comes from (the navigator's groups under Page).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Group {
	/// The engine's built-in `ua.css` (read-only).
	UserAgent,
	/// The design system's sheets: those [`aiden_kit::install`] added (the
	/// theme packs' and the widgets', [`aiden_kit::Installed`]).
	Kit,
	/// The app's own sheets.
	App,
	/// The devtools' own sheets in the inspected document (`inspector.css`,
	/// the FPS meter's [`crate::fps::SHEET`]).
	Front,
}

impl Group {
	/// Every group, in navigator order.
	pub const ALL: &[Self] = &[Self::UserAgent, Self::Kit, Self::App, Self::Front];

	/// The navigator's label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::UserAgent => tr!("sources.user_agent"),
			Self::Kit => tr!("sources.kit"),
			Self::App => tr!("sources.app"),
			Self::Front => tr!("sources.devtools"),
		}
	}

	/// The group of sheet `name`, given the names of the sheets
	/// [`aiden_kit::install`] added to its document (`kit`).
	pub fn of(name: &str, user_agent: bool, kit: &[&str]) -> Self {
		if user_agent {
			Self::UserAgent
		} else if name == "inspector.css" || name == crate::fps::SHEET.name {
			Self::Front
		} else if kit.contains(&name) {
			Self::Kit
		} else {
			Self::App
		}
	}
}

/// One stylesheet of the inspected document.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sheet {
	/// Its name (`theme.css`).
	pub name:     String,
	/// Source path, when the runtime knows it.
	pub file:     Option<String>,
	/// Where it comes from.
	pub group:    Group,
	/// Its current text.
	pub source:   Arc<str>,
	/// Its text before the devtools first edited it; `None` while unedited.
	pub original: Option<Arc<str>>,
}

impl Sheet {
	/// Edits are refused (the user-agent sheet).
	pub fn read_only(&self) -> bool {
		self.group == Group::UserAgent
	}
}

/// A parse error of the last text applied to a sheet.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SheetError {
	/// The sheet.
	pub sheet:   String,
	/// 1-based line.
	pub line:    u32,
	/// 1-based column.
	pub column:  u32,
	/// What went wrong.
	pub message: String,
}

/// What the Sources panel and the Changes drawer show.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version: u64,
	/// The document's sheets, in cascade order.
	pub sheets:  Vec<Sheet>,
	/// Parse errors of the texts last applied, per sheet.
	pub errors:  Vec<SheetError>,
}

impl Model {
	/// Sheet `name`.
	pub fn sheet(&self, name: &str) -> Option<&Sheet> {
		self.sheets.iter().find(|s| s.name == name)
	}
}

/// What the Sources panel and the Changes drawer ask of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Replaces sheet `sheet`'s text with `source` (through the shared
	/// edits, so Changes shows it); parse errors are published and logged.
	Apply {
		/// The sheet.
		sheet:  String,
		/// Its new text.
		source: String,
	},
	/// Restores sheet `sheet`'s original text.
	Revert(String),
}

/// The agent's Sources state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// Per published sheet: its text's address and length when published
	/// (the document keeps a sheet's text until it is replaced).
	signature:  Vec<(usize, usize)>,
	/// The edits version last published.
	edits_seen: Option<u64>,
	/// A request changed something: republish regardless of throttling.
	force:      bool,
	/// The last re-check while the document changed.
	last:       f64,
	/// The panel or the Changes drawer showed at the last publish.
	was_shown:  bool,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Apply { sheet, source } => {
			let read_only = cx
				.doc()
				.sheets()
				.iter()
				.any(|s| s.name == sheet && s.user_agent);
			if read_only {
				cx.log(Level::Error, sheet, tr!("sources.apply_read_only"));
				return;
			}
			let errors = cx.core.edits.replace(cx.target.document(), &sheet, &source);
			model.errors.retain(|e| e.sheet != sheet);
			for e in errors {
				cx.log(Level::Warn, sheet.as_str(), format!("{}:{}: {}", e.line, e.column, e.message));
				model.errors.push(SheetError {
					sheet:   sheet.clone(),
					line:    e.line,
					column:  e.column,
					message: e.message,
				});
			}
		},
		Request::Revert(sheet) => {
			cx.core.edits.revert(cx.target.document(), &sheet);
			model.errors.retain(|e| e.sheet != sheet);
		},
	}
	state.force = true;
}

/// Brings `model` up to date when the panel or the Changes drawer shows.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let shown = cx.view.tab == Tab::Sources || cx.view.drawer_shows(DrawerTab::Changes);
	let edits = cx.core.edits.version;
	let first = state.edits_seen.is_none();
	let appeared = shown && !state.was_shown;
	state.was_shown = shown;
	state.force |= appeared;
	let edited = state.edits_seen != Some(edits);
	if !(state.force || first || edited || (shown && cx.changed)) {
		return;
	}
	let urgent = state.force || first || edited;
	if !urgent && !cx.due(&mut state.last, REFRESH_MS) {
		return;
	}
	let force = std::mem::take(&mut state.force);
	state.edits_seen = Some(edits);
	let doc: &aiden_ui::Document = cx.target.document();
	// Component hosts carry bound copies of their sheets; edits replace
	// every sheet of a name, so the navigator lists each name once.
	let mut names = HashSet::default();
	let sheets: Vec<_> = doc
		.sheets()
		.into_iter()
		.filter(|s| names.insert(s.name))
		.collect();
	let kit = doc
		.ext_ref::<aiden_kit::Installed>()
		.map_or(&[][..], |installed| &installed.sheets[..]);
	let signature: Vec<(usize, usize)> = sheets
		.iter()
		.map(|s| (s.source.as_ptr().addr(), s.source.len()))
		.collect();
	let same_set = signature == state.signature
		&& sheets.len() == model.sheets.len()
		&& sheets
			.iter()
			.zip(&model.sheets)
			.all(|(s, m)| s.name == m.name && s.file.and_then(Path::to_str) == m.file.as_deref());
	if same_set && !edited && !force {
		return;
	}
	let mut next = Vec::with_capacity(sheets.len());
	for (i, info) in sheets.iter().enumerate() {
		let old = model.sheets.iter().find(|m| m.name == info.name);
		// Address and length say nothing across an edit: a reverted source
		// of the edit's length can come back at the address it had.
		let unchanged = !edited
			&& state.signature.get(i) == signature.get(i)
			&& model.sheets.get(i).is_some_and(|m| m.name == info.name);
		let source = match old {
			Some(m) if unchanged || &*m.source == info.source => Arc::clone(&m.source),
			_ => Arc::from(info.source),
		};
		let original = cx.core.edits.original(info.name).map(|text| match old {
			Some(Sheet { original: Some(o), .. }) => Arc::clone(o),
			_ => Arc::from(text),
		});
		next.push(Sheet {
			name: info.name.to_owned(),
			file: info.file.and_then(Path::to_str).map(str::to_owned),
			group: Group::of(info.name, info.user_agent, kit),
			source,
			original,
		});
	}
	drop(sheets);
	state.signature = signature;
	model.sheets = next;
	cx.bump(&mut model.version);
}

#[cfg(test)]
mod tests;
