//! Conditional formats in the Browse Data grid (DB4S `CondFormat`,
//! `TableBrowser::modifyFormat`, the format toolbar).
//!
//! A table's formats live in its project settings: `cond_formats` per grid
//! column (tried in order, first match wins) and `row_id_formats` per grid
//! column whose condition (`=<rowid>`) is matched against the row's rowid
//! and wins over the column's. [`Styles`] compiles them once per requery so
//! the grid asks [`style`] for every painted cell without a database round
//! trip: [`CondFormat::matches`] answers in Rust and `/regex/` conditions
//! run the same regex engine the connection's `REGEXP` uses (a browser tab
//! has none: the engine decides them). Conditions only SQLite can decide
//! (integers past 2^53, `inf`/`nan`, regexes on the web) are asked of the
//! engine ([`Op::Verdicts`]; DB4S evaluates every condition in SQLite),
//! cached, and the grid repaints with them.
//!
//! The format toolbar ([`Toolbar`], toggled from the column tools) changes
//! the formats of the fully selected columns (under the column's current
//! filter) or, when no whole column is selected, row-id formats of the
//! selected cells, exactly as DB4S's `modifyFormat`; it reflects the
//! current cell's format.

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use aiden_color::{Rgba, Rgba8};
use aiden_db::sqlite::{
	Class, Value,
	format::{self, Align, CondFormat},
	ops::{Engine, Op, Reply, Ticket},
	project::BrowseSettings,
};
use aiden_hash::{HashMap, HashSet};
use aiden_i18n::tr;
use aiden_kit::{
	ColorWell, ColorWellAction, ColorWellHandle, FontAction, FontField, FontFieldHandle,
	NumberAction, NumberField, NumberHandle, NumberRange,
	grid::{Align as GridAlign, CellStyle},
};
use aiden_ui::{Document, Handle as _, NodeId, ui};
use aiden_studio_icons::Icon;

use super::super::{Inbox, SqliteView};
use crate::{
	settings::sqlite::SqliteSettings,
	view::{Aiden, keymap::sqlite::browse::Key as Chord},
};

/// A `/regex/` condition's compiled pattern.
#[cfg(native)]
enum Pattern {
	/// It compiled.
	Valid(aiden_db::sqlite::regex::Regex),
	/// Invalid: matches nothing, as SQLite's `REGEXP` fails.
	Invalid,
}

/// One compiled format.
struct Rule {
	/// The format.
	format: CondFormat,
	/// A `/regex/` condition's pattern, compiled.
	#[cfg(native)]
	regex:  Option<Pattern>,
	/// The look it gives.
	style:  CellStyle,
}

impl Rule {
	/// Compiles `format`.
	fn new(format: &CondFormat) -> Self {
		#[cfg(native)]
		let regex = regex_pattern(&format.filter).map(|p| {
			aiden_db::sqlite::regex::Regex::new(p).map_or(Pattern::Invalid, Pattern::Valid)
		});
		Self {
			format: format.clone(),
			#[cfg(native)]
			regex,
			style: look(format),
		}
	}

	/// Whether a cell showing `text` matches (DB4S
	/// `getMatchingCondFormat`); `None` when only SQLite can tell
	/// (comparisons of integers past 2^53 or `inf`/`nan`, and in a browser
	/// tab regexes).
	fn matches(&self, text: &str, escape: Option<char>) -> Option<bool> {
		#[cfg(native)]
		match &self.regex {
			Some(Pattern::Valid(re)) => return Some(re.is_match(text)),
			Some(Pattern::Invalid) => return Some(false),
			None => {},
		}
		self.format.matches(text, escape)
	}
}

/// A condition Rust could not decide: (row-id format, grid column, rule
/// index, the cell's text).
type Undecided = (bool, usize, usize, String);

/// Where a condition lives: (row-id format, grid column, rule index).
type Slot = (bool, usize, usize);

/// Cell texts by condition, looked up by borrowed text.
type ByText<V> = HashMap<Slot, V>;

/// The pattern of a `/regex/` filter (DB4S: wrapped in `/`, longer than
/// two characters).
#[cfg(native)]
fn regex_pattern(filter: &str) -> Option<&str> {
	filter.strip_circumfix('/', '/').filter(|p| !p.is_empty())
}

/// A format's look as a grid style.
fn look(format: &CondFormat) -> CellStyle {
	let color = |hex: &str| Rgba8::parse_hex(hex).map(Rgba::from);
	CellStyle {
		family:    (!format.font.is_empty()).then(|| Arc::from(format.font.as_str())),
		fg:        color(&format.fg),
		bg:        color(&format.bg),
		bold:      format.bold,
		italic:    format.italic,
		underline: format.underline,
		align:     Some(grid_align(format.align)),
		size:      (format.size > 0.0).then(|| points_to_px(format.size)),
	}
}

/// CSS px for a font size in points.
fn points_to_px(points: f32) -> f32 {
	points * 4.0 / 3.0
}

/// The grid's alignment for a format's (justified single-line text reads
/// as left-aligned).
const fn grid_align(align: Align) -> GridAlign {
	match align {
		Align::Left | Align::Justify => GridAlign::Left,
		Align::Center => GridAlign::Center,
		Align::Right => GridAlign::Right,
	}
}

/// A table's conditional and row-id formats, compiled for painting.
#[derive(Default)]
pub struct Styles {
	/// Column formats by grid column.
	columns: BTreeMap<usize, Vec<Rule>>,
	/// Row-id formats by grid column.
	rows:    BTreeMap<usize, Vec<Rule>>,
	/// The filter escape character.
	escape:  Option<char>,
	/// SQLite's verdicts on conditions Rust could not decide.
	decided: ByText<HashMap<Box<str>, bool>>,
	/// Undecided conditions painting met, to ask SQLite (painting holds
	/// the styles shared).
	asked:   RefCell<ByText<HashSet<Box<str>>>>,
	/// The batch the engine decides: its op and the conditions asked, in
	/// order.
	pending: Option<(Ticket, Vec<Undecided>)>,
}

impl Styles {
	/// Compiles `settings`' formats; `escape` is the filter escape setting
	/// ([`super::escape`]).
	pub fn new(settings: &BrowseSettings, escape: Option<char>) -> Self {
		let compile = |map: &BTreeMap<usize, Vec<CondFormat>>| {
			map.iter()
				.filter(|(_, v)| !v.is_empty())
				.map(|(&col, v)| (col, v.iter().map(Rule::new).collect()))
				.collect()
		};
		Self {
			columns: compile(&settings.cond_formats),
			rows: compile(&settings.row_id_formats),
			escape,
			decided: HashMap::default(),
			asked: RefCell::new(HashMap::default()),
			pending: None,
		}
	}

	/// Whether no format is set.
	pub const fn is_empty(&self) -> bool {
		self.columns.is_empty() && self.rows.is_empty()
	}

	/// Whether SQLite is deciding conditions.
	pub const fn busy(&self) -> bool {
		self.pending.is_some()
	}

	/// Sends the undecided conditions painting met to the engine (one
	/// batch at a time; later ones wait for the next call).
	pub fn resolve(&mut self, db: &dyn Engine) {
		if self.pending.is_some() || self.asked.get_mut().is_empty() {
			return;
		}
		let mut asked: Vec<Undecided> = std::mem::take(self.asked.get_mut())
			.into_iter()
			.flat_map(|((rows, col, i), texts)| {
				texts
					.into_iter()
					.map(move |t| (rows, col, i, String::from(t)))
			})
			.collect();
		asked.sort_unstable();
		asked.retain(|k| {
			!self
				.decided
				.get(&(k.0, k.1, k.2))
				.is_some_and(|m| m.contains_key(k.3.as_str()))
		});
		if asked.is_empty() {
			return;
		}
		let (keys, batch): (Vec<Undecided>, Vec<(CondFormat, String)>) = asked
			.into_iter()
			.filter_map(|k| {
				let rules = if k.0 { &self.rows } else { &self.columns };
				let format = rules.get(&k.1)?.get(k.2)?.format.clone();
				let text = k.3.clone();
				Some((k, (format, text)))
			})
			.unzip();
		tracing::debug!(conditions = batch.len(), "deciding conditional formats in SQLite");
		let ticket = db.submit(Op::Verdicts { escape: self.escape, batch });
		self.pending = Some((ticket, keys));
	}

	/// Takes SQLite's landed verdicts from `inbox`; whether any landed (the
	/// grid repaints with them).
	pub fn poll(&mut self, inbox: &mut Inbox) -> bool {
		let Some(reply) = self
			.pending
			.as_ref()
			.and_then(|(ticket, _)| inbox.take_ticket(*ticket))
		else {
			return false;
		};
		let Some((_, keys)) = self.pending.take() else {
			return false;
		};
		match reply {
			Reply::Verdicts(verdicts) => {
				for ((rows, col, i, text), verdict) in keys.into_iter().zip(verdicts) {
					self
						.decided
						.entry((rows, col, i))
						.or_default()
						.insert(text.into_boxed_str(), verdict);
				}
			},
			other => tracing::warn!(?other, "conditional formats got an unexpected reply"),
		}
		true
	}

	/// The format a cell of grid column `col` takes: the first row-id
	/// format matching its row's `rowid`, else the first column format
	/// matching its `value` (DB4S's precedence).
	pub fn matching(&self, col: usize, rowid: &Value, value: &Value) -> Option<&CondFormat> {
		self.rule(col, rowid, value).map(|r| &r.format)
	}

	/// The rule [`Self::matching`] finds.
	fn rule(&self, col: usize, rowid: &Value, value: &Value) -> Option<&Rule> {
		self
			.first(true, col, &rowid.text())
			.or_else(|| self.first(false, col, &value.text()))
	}

	/// The first row-id (`rows`) or column rule of grid column `col`
	/// matching a cell showing `text`. A condition only SQLite can decide
	/// takes its cached verdict, or is asked for and skipped meanwhile.
	fn first(&self, rows: bool, col: usize, text: &str) -> Option<&Rule> {
		let rules = if rows { &self.rows } else { &self.columns }.get(&col)?;
		rules.iter().enumerate().find_map(|(i, r)| {
			let hit = r.matches(text, self.escape).unwrap_or_else(|| {
				let slot = (rows, col, i);
				self
					.decided
					.get(&slot)
					.and_then(|m| m.get(text))
					.copied()
					.unwrap_or_else(|| {
						// While a batch is in flight the repaint after it lands asks
						// again.
						if self.pending.is_none() {
							let mut asked = self.asked.borrow_mut();
							let texts = asked.entry(slot).or_default();
							if !texts.contains(text) {
								texts.insert(Box::from(text));
							}
						}
						false
					})
			});
			hit.then_some(r)
		})
	}
}

/// The look a cell of grid column `col` takes from its conditional formats.
///
/// `None` is its kind's. `plain` is false for NULL and binary
/// cells, which keep their own colors and font and take only the
/// format's alignment, as in DB4S.
pub fn style(
	styles: &Styles,
	col: usize,
	rowid: &Value,
	value: &Value,
	plain: bool,
) -> Option<CellStyle> {
	if styles.is_empty() {
		return None;
	}
	let rule = styles.rule(col, rowid, value)?;
	if plain {
		Some(rule.style.clone())
	} else {
		Some(CellStyle { align: rule.style.align, ..CellStyle::default() })
	}
}

/// A change the format toolbar makes to the formats it targets.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
	/// Font family.
	Font(String),
	/// Font size (pt).
	Size(f32),
	/// Bold on or off.
	Bold(bool),
	/// Italic on or off.
	Italic(bool),
	/// Underline on or off.
	Underline(bool),
	/// Text color.
	Fg(String),
	/// Background color.
	Bg(String),
	/// Alignment.
	Align(Align),
}

impl Change {
	/// Applies it to `format`.
	fn apply(&self, format: &mut CondFormat) {
		match self {
			Self::Font(f) => f.clone_into(&mut format.font),
			Self::Size(s) => format.size = *s,
			Self::Bold(on) => format.bold = *on,
			Self::Italic(on) => format.italic = *on,
			Self::Underline(on) => format.underline = *on,
			Self::Fg(c) => c.clone_into(&mut format.fg),
			Self::Bg(c) => c.clone_into(&mut format.bg),
			Self::Align(a) => format.align = *a,
		}
	}
}

/// What a format change targets (DB4S `modifyFormat`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Targets {
	/// Fully selected grid columns with their current filter text: their
	/// column format under that condition.
	Columns(Vec<(usize, String)>),
	/// Selected cells (grid column, the row's rowid text): their row-id
	/// format `=<rowid>`.
	Cells(Vec<(usize, String)>),
}

/// Changes the formats `targets` names in `settings`.
///
/// This is DB4S `modifySingleFormat`: an existing format with the same
/// condition is changed in place; else a new one starts from `base(grid
/// column)` (the cell's current look) and is added in DB4S's order.
pub fn modify(
	settings: &mut BrowseSettings,
	targets: &Targets,
	change: &Change,
	escape: Option<char>,
	base: &dyn Fn(usize) -> CondFormat,
) {
	let (row_id, list): (bool, Vec<(usize, String)>) = match targets {
		Targets::Columns(c) => (false, c.clone()),
		Targets::Cells(c) => (
			true,
			c.iter()
				.map(|(col, rowid)| (*col, format!("={rowid}")))
				.collect(),
		),
	};
	for (col, filter) in list {
		let formats = if row_id {
			&mut settings.row_id_formats
		} else {
			&mut settings.cond_formats
		};
		let formats = formats.entry(col).or_default();
		if let Some(existing) = formats.iter_mut().find(|f| f.filter == filter) {
			change.apply(existing);
		} else {
			let mut new = base(col);
			new.filter = filter;
			change.apply(&mut new);
			format::add_to(formats, new, escape);
		}
	}
}

/// Clear Format (DB4S `actionClearFormat`): every column format of the
/// fully selected `columns` and the row-id formats of the selected
/// `cells` (grid column, rowid text).
pub fn clear(settings: &mut BrowseSettings, columns: &[usize], cells: &[(usize, String)]) {
	for col in columns {
		settings.cond_formats.remove(col);
	}
	for (col, rowid) in cells {
		let filter = format!("={rowid}");
		if let Some(list) = settings.row_id_formats.get_mut(col) {
			list.retain(|f| f.filter != filter);
			if list.is_empty() {
				settings.row_id_formats.remove(col);
			}
		}
	}
}

/// A new format for the filter text `filter` of a column (DB4S
/// `addCondFormatFromFilter`).
///
/// The regular text color, the next serial
/// background for the theme, the grid font, aligned `align` (the column's
/// natural alignment, [`natural_align`], so a formatted number stays
/// right-aligned beside the unformatted ones).
pub fn from_filter(filter: &str, defaults: &Defaults, serial: usize, align: Align) -> CondFormat {
	CondFormat {
		filter: filter.to_owned(),
		fg: defaults.fg.clone(),
		bg: format::serial_color(serial, defaults.dark).to_owned(),
		font: defaults.font.clone(),
		size: defaults.size,
		align,
		..CondFormat::default()
	}
}

/// How grid column `col` of `tab` aligns unformatted: right for numbers
/// (by the column's affinity, else its first loaded value), left otherwise.
pub fn natural_align(tab: &super::Tab, col: usize) -> Align {
	let model = &tab.model;
	let numeric = col
		.checked_sub(model.offset())
		.and_then(|c| model.affinity(c))
		.map_or_else(
			|| {
				model
					.row(0)
					.and_then(|v| v.get(col))
					.is_some_and(|v| matches!(v, Value::Integer(_) | Value::Real(_)))
			},
			|class| matches!(class, Class::Integer | Class::Real),
		);
	if numeric { Align::Right } else { Align::Left }
}

/// The grid's own look new formats start from (DB4S's settings and
/// theme).
#[derive(Clone, Debug, PartialEq)]
pub struct Defaults {
	/// Regular text color.
	pub fg:   String,
	/// Regular background.
	pub bg:   String,
	/// Grid font family (empty: the grid's own face).
	pub font: String,
	/// Grid font size (pt; 0: the grid's own size).
	pub size: f32,
	/// The dark theme shows.
	pub dark: bool,
}

impl Defaults {
	/// From the data browser settings and the theme.
	pub fn of(settings: &SqliteSettings, dark: bool) -> Self {
		let (fg, bg) = if dark {
			("#ededed", "#0a0a0a")
		} else {
			("#171717", "#ffffff")
		};
		Self {
			fg: settings
				.regular_colors
				.fg
				.clone()
				.unwrap_or_else(|| fg.to_owned()),
			bg: settings
				.regular_colors
				.bg
				.clone()
				.unwrap_or_else(|| bg.to_owned()),
			font: settings.browse_font.clone(),
			size: 0.0,
			dark,
		}
	}

	/// A format with this look and no condition, aligned `align`.
	pub fn format(&self, align: Align) -> CondFormat {
		CondFormat {
			fg: self.fg.clone(),
			bg: self.bg.clone(),
			font: self.font.clone(),
			size: self.size,
			align,
			..CondFormat::default()
		}
	}
}

/// How many serial colors `settings` already handed out (the next new
/// format's background index).
pub fn serial_count(settings: &BrowseSettings) -> usize {
	settings.cond_formats.values().map(Vec::len).sum()
}

/// The format toolbar (DB4S `formatFrame`), in the column bar.
pub struct Toolbar {
	/// `.sq-fmt`.
	pub root: NodeId,
	/// Shown.
	pub open: bool,
	/// Font family.
	font:     FontFieldHandle,
	/// Font size.
	size:     NumberHandle,
	/// Bold, italic, underline.
	toggles:  [NodeId; 3],
	/// Text color.
	fg:       ColorWellHandle,
	/// Background color.
	bg:       ColorWellHandle,
	/// Left, center, right, justify.
	aligns:   [NodeId; 4],
	/// What it last showed.
	shown:    Option<CondFormat>,
}

impl Toolbar {
	/// Mounts it (hidden) into `parent` for block `id`.
	pub fn mount(ui: &mut Document, parent: NodeId, id: u64) -> Self {
		#[derive(Clone)]
		enum FmtAct {
			Toggle(usize),
			Align(Align),
			Chord(Chord),
		}
		let mut font_host = NodeId::default();
		let mut size_host = NodeId::default();
		let mut bold = NodeId::default();
		let mut italic = NodeId::default();
		let mut under = NodeId::default();
		let mut fg_host = NodeId::default();
		let mut bg_host = NodeId::default();
		let mut left = NodeId::default();
		let mut center = NodeId::default();
		let mut right = NodeId::default();
		let mut justify = NodeId::default();
		let mut edit = NodeId::default();
		let mut clear = NodeId::default();
		let root = ui!(retain ui, parent =>
			<div class="sq-fmt" role="toolbar" aria-label={tr!("sqlite.browse_formats.format")} hidden="">
				<span ref={&mut font_host} class="sq-fmt-font"/>
				<span ref={&mut size_host} class="sq-fmt-size"/>
				<span class="sq-div"/>
				<button ref={&mut bold} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Toggle(0)}><i:bold/></button>
				<button ref={&mut italic} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Toggle(1)}><i:italic/></button>
				<button ref={&mut under} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Toggle(2)}><i:underline/></button>
				<span class="sq-div"/>
				<span ref={&mut fg_host} class="sq-fmt-color"/>
				<span ref={&mut bg_host} class="sq-fmt-color"/>
				<span class="sq-div"/>
				<button ref={&mut left} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Align(Align::Left)}><i:align-left/></button>
				<button ref={&mut center} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Align(Align::Center)}><i:align-center/></button>
				<button ref={&mut right} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Align(Align::Right)}><i:align-right/></button>
				<button ref={&mut justify} class="icon-btn sq-hb sq-tg" aria-pressed="false"
					on:click={FmtAct::Align(Align::Justify)}><i:align-justify/></button>
				<span class="sq-div"/>
				<button ref={&mut edit} class="btn sm quiet"
					on:click={FmtAct::Chord(Chord::EditCondFormats)}>{tr!("sqlite.browse_formats.conditional_formats")}</button>
				<button ref={&mut clear} class="icon-btn sq-hb"
					on:click={FmtAct::Chord(Chord::ClearFormat)}><i:eraser/></button>
				<span class="sq-sp"/>
				<button class="icon-btn sq-hb" aria-label={tr!("sqlite.browse_formats.hide_format_toolbar")}
					on:click={FmtAct::Chord(Chord::FormatToolbar)}><i:x/></button>
			</div>
		);
		ui.on_action(root, move |doc, act: &FmtAct| {
			let act = act.clone();
			crate::view::defer(doc, move |app| match act {
				FmtAct::Toggle(i) => toggle(app, id, i),
				FmtAct::Align(a) => change(app, id, &Change::Align(a)),
				FmtAct::Chord(c) => super::columns::run(app, id, c),
			});
			true
		});
		aiden_kit::Toolbar::attach(ui, root);
		let font_root = ui.mount_component::<FontField>(
			font_host,
			FontField::default()
				.sm(true)
				.label(tr!("sqlite.browse_formats.font"))
				.placeholder(tr!("sqlite.browse_formats.grid_font")),
		);
		let font = FontFieldHandle::from_root(ui, font_root).expect("just mounted the font field");
		ui.on_action::<FontAction>(font_root, move |doc, act| {
			let FontAction::Change(v) = act;
			let v = v.trim().to_owned();
			if !v.is_empty() {
				crate::view::defer(doc, move |app| change(app, id, &Change::Font(v)));
			}
			true
		});
		let size = NumberField::<()>::default()
			.sm(true)
			.label(tr!("sqlite.browse_formats.font_size"))
			.range(NumberRange { min: 1, max: 96, step: 1 })
			.unit("pt")
			.render(ui, size_host);
		ui.on_action::<NumberAction>(size.root(), move |doc, act| {
			if let NumberAction::Int(v) = *act {
				#[expect(clippy::cast_precision_loss, reason = "point sizes are tiny")]
				crate::view::defer(doc, move |app| change(app, id, &Change::Size(v as f32)));
			}
			true
		});
		let fg_root = ui.mount_component::<ColorWell<()>>(
			fg_host,
			ColorWell::<()>::default().label(tr!("sqlite.browse_formats.text_color")),
		);
		let fg = ColorWellHandle::from_root(fg_root);
		ui.on_action::<ColorWellAction>(fg_root, move |doc, act| {
			if let ColorWellAction::Change(Some(c)) = act {
				let c = c.clone();
				crate::view::defer(doc, move |app| change(app, id, &Change::Fg(c)));
			}
			true
		});
		let bg_root = ui.mount_component::<ColorWell<()>>(
			bg_host,
			ColorWell::<()>::default().label(tr!("sqlite.browse_formats.background_color")),
		);
		let bg = ColorWellHandle::from_root(bg_root);
		ui.on_action::<ColorWellAction>(bg_root, move |doc, act| {
			if let ColorWellAction::Change(Some(c)) = act {
				let c = c.clone();
				crate::view::defer(doc, move |app| change(app, id, &Change::Bg(c)));
			}
			true
		});
		for (node, chord) in [
			(bold, Chord::Bold),
			(italic, Chord::Italic),
			(under, Chord::Underline),
			(left, Chord::AlignLeft),
			(center, Chord::AlignCenter),
			(right, Chord::AlignRight),
			(justify, Chord::AlignJustify),
			(edit, Chord::EditCondFormats),
			(clear, Chord::ClearFormat),
		] {
			ui.set_attr(node, "title", super::columns::chord_title(chord));
			ui.set_attr(node, "aria-label", chord.label());
		}
		Self {
			root,
			open: false,
			font,
			size,
			toggles: [bold, italic, under],
			fg,
			bg,
			aligns: [left, center, right, justify],
			shown: None,
		}
	}

	/// Shows or hides it.
	pub fn set_open(&mut self, ui: &mut Document, open: bool) {
		self.open = open;
		if open {
			ui.remove_attr(self.root, "hidden");
		} else {
			ui.set_attr(self.root, "hidden", "");
		}
	}

	/// Reflects the current cell's format `current` (DB4S
	/// `currentIndexChanged`).
	/// `grid_pt` is the grid's font size, shown for formats that keep it.
	pub fn show(&mut self, ui: &mut Document, current: &CondFormat, grid_pt: f32) {
		if self.shown.as_ref() == Some(current) {
			return;
		}
		self.font.set_value(ui, &current.font);
		let size = if current.size > 0.0 {
			current.size
		} else {
			grid_pt
		};
		#[expect(clippy::cast_possible_truncation, reason = "point sizes are tiny")]
		self.size.set_number(ui, size.round() as i64);
		for (node, on) in self
			.toggles
			.iter()
			.zip([current.bold, current.italic, current.underline])
		{
			press(ui, *node, on);
		}
		self.fg.set_value(ui, Some(current.fg.clone()));
		self.bg.set_value(ui, Some(current.bg.clone()));
		for (node, align) in
			self
				.aligns
				.iter()
				.zip([Align::Left, Align::Center, Align::Right, Align::Justify])
		{
			press(ui, *node, current.align == align);
		}
		self.shown = Some(current.clone());
	}
}

/// Sets a toggle's pressed state.
fn press(ui: &mut Document, node: NodeId, on: bool) {
	ui.set_attr(node, "aria-pressed", if on { "true" } else { "false" });
	ui.toggle_class(node, "on", on);
}

/// Bold (0), italic (1) or underline (2) flipped from what the toolbar
/// shows.
fn toggle(app: &mut Aiden, id: u64, which: usize) {
	let dark = app.theme == aiden_kit::Theme::Dark;
	let defaults = Defaults::of(&app.session.settings.sqlite, dark);
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let current = super::tab(view)
		.and_then(|t| t.grid.get(&app.ui)?.current())
		.unwrap_or_default();
	let shown = current_look(view, &defaults, current.row, current.col);
	let c = match which {
		0 => Change::Bold(!shown.bold),
		1 => Change::Italic(!shown.italic),
		_ => Change::Underline(!shown.underline),
	};
	change(app, id, &c);
}

/// Runs a toolbar chord (⌘B, ⌘U, alignments…) in block `id`.
pub fn chord(app: &mut Aiden, id: u64, chord: Chord) {
	match chord {
		Chord::Bold => toggle(app, id, 0),
		Chord::Italic => toggle(app, id, 1),
		Chord::Underline => toggle(app, id, 2),
		Chord::AlignLeft => change(app, id, &Change::Align(Align::Left)),
		Chord::AlignCenter => change(app, id, &Change::Align(Align::Center)),
		Chord::AlignRight => change(app, id, &Change::Align(Align::Right)),
		Chord::AlignJustify => change(app, id, &Change::Align(Align::Justify)),
		Chord::ClearFormat => clear_selection(app, id),
		_ => {},
	}
}

/// The selection's targets in block `id`'s current tab (DB4S
/// `modifyFormat`): fully selected columns with their filter text, else
/// every selected loaded cell with its rowid.
fn targets(
	ui: &aiden_ui::Document,
	view: &SqliteView,
	settings: &BrowseSettings,
) -> Option<(Targets, Vec<usize>)> {
	let tab = super::tab(view)?;
	let grid = tab.grid.get(ui)?;
	let sel = grid.selection();
	let (rows, cols) = grid.shape();
	let full: Vec<usize> = sel
		.full_columns(rows)
		.into_iter()
		.flatten()
		.filter(|&c| c < cols)
		.collect();
	if !full.is_empty() {
		let with_filter = full
			.iter()
			.map(|&c| {
				let name = c.checked_sub(1).and_then(|i| tab.query.columns.get(i));
				(
					c,
					name
						.and_then(|n| settings.filters.get(n))
						.cloned()
						.unwrap_or_default(),
				)
			})
			.collect();
		return Some((Targets::Columns(with_filter), full));
	}
	let mut cells = Vec::new();
	for range in sel.ranges() {
		for row in range.rows.clone() {
			let Some(values) = tab.model.row(row) else {
				continue;
			};
			let rowid = values.first().map_or_default(|v| v.text().into_owned());
			for col in range.cols.clone() {
				if !cells.contains(&(col, rowid.clone())) {
					cells.push((col, rowid.clone()));
				}
			}
		}
	}
	(!cells.is_empty()).then_some((Targets::Cells(cells), Vec::new()))
}

/// The look a cell of the current tab has now: its matching format, else
/// the grid's defaults with the column's natural alignment (DB4S's
/// `CondFormat(filter, model, index)`).
fn current_look(view: &SqliteView, defaults: &Defaults, row: usize, col: usize) -> CondFormat {
	let Some(tab) = super::tab(view) else {
		return defaults.format(Align::Left);
	};
	let values = tab.model.row(row);
	let null = Value::Null;
	let rowid = values.and_then(|v| v.first()).unwrap_or(&null);
	let value = values.and_then(|v| v.get(col)).unwrap_or(&null);
	if let Some(f) = tab.styles.matching(col, rowid, value) {
		return f.clone();
	}
	let numeric = matches!(value, Value::Integer(_) | Value::Real(_));
	defaults.format(if numeric { Align::Right } else { Align::Left })
}

/// Applies `change` to the formats the selection targets in block `id`
/// and toasts it.
pub fn change(app: &mut Aiden, id: u64, change: &Change) {
	let dark = app.theme == aiden_kit::Theme::Dark;
	let defaults = Defaults::of(&app.session.settings.sqlite, dark);
	let escape = super::escape(&app.session.settings.sqlite);
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(table) = super::tab(view).map(|t| t.table.clone()) else {
		return;
	};
	let current = super::tab(view)
		.and_then(|t| t.grid.get(&app.ui)?.current())
		.unwrap_or_default();
	let project = super::super::block_of(&app.session, id).map_or_default(|b| b.project.clone());
	let settings = project.settings(&table).cloned().unwrap_or_default();
	let Some((targets, _)) = targets(&app.ui, view, &settings) else {
		aiden_kit::toast_level(
			&mut app.ui,
			aiden_kit::ToastLevel::Info,
			&tr!("sqlite.browse_formats.select_cells_or_columns_first"),
			"",
		);
		return;
	};
	let bases: BTreeMap<usize, CondFormat> = match &targets {
		Targets::Columns(c) => c
			.iter()
			.map(|(col, _)| (*col, current_look(view, &defaults, current.row, *col)))
			.collect(),
		Targets::Cells(c) => c
			.iter()
			.map(|(col, _)| (*col, current_look(view, &defaults, current.row, *col)))
			.collect(),
	};
	let base = |col: usize| {
		bases
			.get(&col)
			.cloned()
			.unwrap_or_else(|| defaults.format(Align::Left))
	};
	app.session.update_sqlite_project(id, |p| {
		modify(p.settings_mut(&table), &targets, change, escape, &base);
	});
	super::requery(app, id);
}

/// Clear Format on block `id`'s selection.
fn clear_selection(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(table) = super::tab(view).map(|t| t.table.clone()) else {
		return;
	};
	let project = super::super::block_of(&app.session, id).map_or_default(|b| b.project.clone());
	let settings = project.settings(&table).cloned().unwrap_or_default();
	let Some((targets, full)) = targets(&app.ui, view, &settings) else {
		return;
	};
	let cells = match targets {
		Targets::Cells(c) => c,
		Targets::Columns(_) => Vec::new(),
	};
	app.session
		.update_sqlite_project(id, |p| clear(p.settings_mut(&table), &full, &cells));
	super::requery(app, id);
	aiden_kit::toast_level(
		&mut app.ui,
		aiden_kit::ToastLevel::Success,
		&tr!("sqlite.browse_formats.cleared_formats"),
		"",
	);
}

/// Reflects the current cell in the toolbar of block `id`'s view, when
/// it shows.
pub fn sync(ui: &mut Document, view: &mut SqliteView, settings: &SqliteSettings, dark: bool) {
	if !view.browse.columns.toolbar.open {
		return;
	}
	let defaults = Defaults::of(settings, dark);
	let current = super::tab(view)
		.and_then(|t| t.grid.get(ui)?.current())
		.unwrap_or_default();
	let look = current_look(view, &defaults, current.row, current.col.max(1));
	view
		.browse
		.columns
		.toolbar
		.show(ui, &look, f32::from(settings.browse_font_size));
}

#[cfg(test)]
mod tests {
	use aiden_db::sqlite::{Value, format::Align, project::BrowseSettings};

	use super::{Change, Defaults, Styles, Targets, clear, from_filter, modify, style};

	fn defaults() -> Defaults {
		Defaults {
			fg:   "#000000".into(),
			bg:   "#ffffff".into(),
			font: "Mono".into(),
			size: 10.0,
			dark: false,
		}
	}

	#[test]
	fn row_id_formats_win_over_column_formats_and_null_cells_keep_only_alignment() {
		let mut s = BrowseSettings::default();
		let base = |_| defaults().format(Align::Left);
		modify(&mut s, &Targets::Columns(vec![(1, ">5".into())]), &Change::Bold(true), None, &base);
		modify(
			&mut s,
			&Targets::Cells(vec![(1, "3".into())]),
			&Change::Align(Align::Center),
			None,
			&base,
		);
		let styles = Styles::new(&s, None);
		let bold = style(&styles, 1, &Value::Integer(1), &Value::Integer(9), true).unwrap();
		assert!(bold.bold);
		assert!(style(&styles, 1, &Value::Integer(1), &Value::Integer(2), true).is_none());
		let row = style(&styles, 1, &Value::Integer(3), &Value::Integer(9), true).unwrap();
		assert!(!row.bold, "the row-id format wins");
		let null = style(&styles, 1, &Value::Integer(3), &Value::Null, false).unwrap();
		assert!(null.fg.is_none() && null.align.is_some());
		assert!(style(&styles, 2, &Value::Integer(3), &Value::Integer(9), true).is_none());
	}

	#[test]
	fn modifying_the_same_condition_changes_it_in_place_and_conditionless_go_last() {
		let mut s = BrowseSettings::default();
		let base = |_| defaults().format(Align::Left);
		modify(
			&mut s,
			&Targets::Columns(vec![(2, String::new())]),
			&Change::Italic(true),
			None,
			&base,
		);
		modify(
			&mut s,
			&Targets::Columns(vec![(2, "foo".into())]),
			&Change::Fg("#ff0000".into()),
			None,
			&base,
		);
		modify(&mut s, &Targets::Columns(vec![(2, "foo".into())]), &Change::Bold(true), None, &base);
		let list = &s.cond_formats[&2];
		assert_eq!(list.len(), 2);
		assert_eq!(list[0].filter, "foo");
		assert!(list[0].bold && list[0].fg == "#ff0000");
		assert_eq!(list[1].filter, "");
		clear(&mut s, &[2], &[]);
		assert!(s.cond_formats.is_empty());
	}

	#[test]
	fn regex_conditions_match_like_sqlite_regexp_and_invalid_ones_never() {
		let mut s = BrowseSettings::default();
		s.cond_formats.insert(1, vec![
			from_filter("/^ab+c$/", &defaults(), 0, Align::Left),
			from_filter("/(/", &defaults(), 1, Align::Left),
		]);
		let styles = Styles::new(&s, None);
		assert!(
			styles
				.matching(1, &Value::Null, &Value::Text("abbbc".into()))
				.is_some()
		);
		assert!(
			styles
				.matching(1, &Value::Null, &Value::Text("xabc".into()))
				.is_none()
		);
	}

	#[test]
	fn conditions_only_sqlite_decides_match_once_it_answers() {
		use crate::view::sqlite::{Inbox, memory_db};

		let mut s = BrowseSettings::default();
		s.cond_formats
			.insert(1, vec![from_filter(">0", &defaults(), 0, Align::Left)]);
		let mut styles = Styles::new(&s, None);
		// Past 2^53: Rust can't compare it exactly, SQLite can.
		let big = Value::Integer(9_007_199_254_740_993);
		assert!(styles.matching(1, &Value::Null, &big).is_none(), "undecided until asked");
		let db = memory_db("");
		styles.resolve(&db);
		assert!(styles.busy());
		let mut inbox = Inbox::default();
		while !styles.poll(&mut inbox) {
			db.settle();
			inbox.fill(&db);
		}
		assert!(styles.matching(1, &Value::Null, &big).is_some());
		styles.resolve(&db);
		assert!(!styles.busy(), "a decided condition is not asked again");
	}

	#[test]
	fn clearing_cells_removes_only_their_rows() {
		let mut s = BrowseSettings::default();
		let base = |_| defaults().format(Align::Left);
		let cells = Targets::Cells(vec![(1, "1".into()), (1, "2".into())]);
		modify(&mut s, &cells, &Change::Bold(true), None, &base);
		clear(&mut s, &[], &[(1, "1".into())]);
		assert_eq!(s.row_id_formats[&1].len(), 1);
		assert_eq!(s.row_id_formats[&1][0].filter, "=2");
	}
}
