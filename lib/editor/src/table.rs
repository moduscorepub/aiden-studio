//! Delimited text (CSV, TSV) as a table on a phone: the file view's
//! [`Mode::Table`](aiden_code::Mode::Table) under a finger
//! ([`crate::FileView::set_touch`]); the desktop shows the file's table in
//! the host's database view instead.
//!
//! DOM: `.ed-tbl` holding `.tb-find` (the pill's Find: a filter field over
//! the table, hidden until asked for) and the scroller `.tb-scroll`, both
//! ways: a sticky `.tb-head` (the `#` corner, then one `button.tb-h` per
//! shown column with its sort arrow) over `.tb-rows`, an engine virtual
//! container of `.tb-row`s (a sticky `.tb-n` row number, then one `.tb-c`
//! per shown column). Rows are a finger's height (44px; 64px for a value
//! of several lines, which shows its first two); values never wrap
//! otherwise and end in an ellipsis where their column cuts them. The
//! columns' widths follow their values, and a wide table scrolls sideways
//! under its sticky row numbers.
//!
//! A tap on a header sorts by it (ascending, then descending; numbers as
//! numbers); a long press offers Copy column and Hide (and Show all
//! columns once one is hidden). A tap on a row hands its record to the host
//! ([`EditorAction::Record`]), which edits it as a record; the pill's `+`
//! appends an empty record and hands that over. Edits go through the
//! document as one undoable edit each ([`set_field`], [`add_row`]), quoted
//! as the format needs; the table follows the text it shows.
//!
//! The parser ([`parse`]) reads RFC 4180 records: quoted values with
//! doubled quotes, separators and line breaks inside them, CRLF or LF line
//! ends, ragged rows. The first record names the columns.

use std::{borrow::Cow, cmp::Ordering, ops::Range, rc::Rc};

use aiden_code::{Document, Feel};
use aiden_icons::Icon;
use aiden_textbuf::{ChangeSet, EditKind};
use aiden_ui::{
	Document as UiDocument, EventKind, Items, NodeId, PointerButton, ScrollBlock, Tag,
	css::Property as P, ui,
};

use crate::host::{EditorAction, FileHandle, PopupItem, open_popup, with_state};

/// A row's height (px): a finger's.
const ROW: f32 = 44.0;
/// A row showing a value of several lines (its first two).
const ROW_TWO: f32 = 64.0;
/// The row number column's width (px).
const NUM_W: f32 = 48.0;
/// The narrowest and widest a column gets (px).
const COL_MIN: f32 = 56.0;
/// See [`COL_MIN`].
const COL_MAX: f32 = 180.0;
/// A value's average advance per character at the table's 15px (px).
const CHAR_W: f32 = 7.6;
/// A cell's padding, both sides (px).
const PAD: f32 = 24.0;
/// How many records the columns' widths are measured over.
const MEASURE: usize = 200;

/// One value of a [`Record`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
	/// The value, unquoted.
	pub text: String,
	/// Its bytes in the source, quotes included.
	pub span: Range<usize>,
}

/// One record (a line, or several where a quoted value holds line breaks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
	/// Its values, in order.
	pub fields: Vec<Field>,
	/// Its bytes in the source, without the line end.
	pub span:   Range<usize>,
}

impl Record {
	/// Value `col`, empty past the record's end (a ragged row).
	pub fn value(&self, col: usize) -> &str {
		self.fields.get(col).map_or("", |f| f.text.as_str())
	}
}

/// The separator a file named `path` uses: a tab for `.tsv` and `.tab`,
/// else a comma.
pub fn separator(path: &str) -> u8 {
	let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
	if ext.eq_ignore_ascii_case("tsv") || ext.eq_ignore_ascii_case("tab") {
		b'\t'
	} else {
		b','
	}
}

/// Reads `text`'s records, separated by `sep` (see the module docs). Blank
/// lines between records are no records; an unterminated quote runs to the
/// end of the text.
pub fn parse(text: &str, sep: u8) -> Vec<Record> {
	let b = text.as_bytes();
	let n = b.len();
	let ends = |c: u8| c == sep || c == b'\n' || c == b'\r';
	let mut records = Vec::new();
	let mut i = 0;
	while i < n {
		let start = i;
		let mut fields = Vec::new();
		loop {
			let from = i;
			let mut value = String::new();
			if i < n && b[i] == b'"' {
				i += 1;
				let mut seg = i;
				loop {
					if i >= n {
						value.push_str(&text[seg..n]);
						break;
					}
					if b[i] == b'"' {
						value.push_str(&text[seg..i]);
						if i + 1 < n && b[i + 1] == b'"' {
							value.push('"');
							i += 2;
							seg = i;
						} else {
							i += 1;
							break;
						}
					} else {
						i += 1;
					}
				}
				// Anything between the closing quote and the separator
				// stays, as readers keep it.
				let tail = i;
				while i < n && !ends(b[i]) {
					i += 1;
				}
				value.push_str(&text[tail..i]);
			} else {
				while i < n && !ends(b[i]) {
					i += 1;
				}
				value.push_str(&text[from..i]);
			}
			fields.push(Field { text: value, span: from..i });
			if i < n && b[i] == sep {
				i += 1;
				continue;
			}
			break;
		}
		let end = i;
		if i < n && b[i] == b'\r' {
			i += 1;
		}
		if i < n && b[i] == b'\n' {
			i += 1;
		}
		if end > start {
			records.push(Record { fields, span: start..end });
		}
	}
	records
}

/// `value` as one field of a `sep`-separated file: quoted (quotes doubled)
/// when it holds the separator, a quote or a line break, or starts or ends
/// with a space.
pub fn quote(value: &str, sep: u8) -> Cow<'_, str> {
	let needs = value
		.bytes()
		.any(|c| c == sep || c == b'"' || c == b'\n' || c == b'\r')
		|| value.starts_with(' ')
		|| value.ends_with(' ');
	if needs {
		Cow::Owned(format!("\"{}\"", value.replace('"', "\"\"")))
	} else {
		Cow::Borrowed(value)
	}
}

/// The edit that makes value `col` of record `record` read `value`: the
/// source range and its new text (`None` when the record is not there or
/// already reads so). A ragged record grows to `col`.
pub fn field_edit(
	text: &str,
	sep: u8,
	record: usize,
	col: usize,
	value: &str,
) -> Option<(Range<usize>, String)> {
	let records = parse(text, sep);
	let r = records.get(record)?;
	if r.value(col) == value {
		return None;
	}
	let quoted = quote(value, sep);
	Some(if let Some(f) = r.fields.get(col) {
		(f.span.clone(), quoted.into_owned())
	} else {
		let gap = col + 1 - r.fields.len();
		let mut s = String::with_capacity(gap + quoted.len());
		s.extend(std::iter::repeat_n(char::from(sep), gap));
		s.push_str(&quoted);
		(r.span.end..r.span.end, s)
	})
}

/// The edit appending an empty record of `cols` values to `text`: where it
/// goes and what it inserts, in the text's own line ends.
pub fn row_edit(text: &str, sep: u8, cols: usize) -> (usize, String) {
	let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
	// One value alone would be a blank line, which is no record.
	let row = if cols <= 1 {
		String::from("\"\"")
	} else {
		std::iter::repeat_n(char::from(sep), cols - 1).collect()
	};
	let at = text.len();
	if text.is_empty() || text.ends_with('\n') {
		(at, format!("{row}{eol}"))
	} else {
		(at, format!("{eol}{row}"))
	}
}

/// How two values compare for a sort: numbers as numbers (before text),
/// text without case.
fn compare(a: &str, b: &str) -> Ordering {
	match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
		(Ok(x), Ok(y)) => x.total_cmp(&y),
		(Ok(_), Err(_)) => Ordering::Less,
		(Err(_), Ok(_)) => Ordering::Greater,
		(Err(_), Err(_)) => a
			.chars()
			.flat_map(char::to_lowercase)
			.cmp(b.chars().flat_map(char::to_lowercase)),
	}
}

/// The records of `records` (past the header) to show, in order: those
/// with a value holding `query` (any case; all for an empty one), sorted
/// by `sort` (column, ascending) and else in file order.
fn order(records: &[Record], query: &str, sort: Option<(usize, bool)>) -> Vec<usize> {
	let query = query.to_lowercase();
	let mut shown: Vec<usize> = (1..records.len())
		.filter(|&r| {
			query.is_empty()
				|| records[r]
					.fields
					.iter()
					.any(|f| f.text.to_lowercase().contains(&query))
		})
		.collect();
	if let Some((col, up)) = sort {
		shown.sort_by(|&a, &b| {
			let o = compare(records[a].value(col), records[b].value(col));
			if up { o } else { o.reverse() }
		});
	}
	shown
}

/// A column's width (px) for the values it shows: its longest line,
/// within [`COL_MIN`] and [`COL_MAX`].
fn width(records: &[Record], col: usize) -> f32 {
	let longest = records
		.iter()
		.take(MEASURE)
		.flat_map(|r| xutf::lines_str(r.value(col), xutf::LineEnds::Lf))
		.map(|l| l.text().chars().count())
		.max()
		.unwrap_or(0);
	// The header's sort arrow takes a little more.
	(longest as f32 * CHAR_W + PAD + 4.0).clamp(COL_MIN, COL_MAX)
}

/// Whether value `text` takes two lines in its cell.
fn tall(text: &str) -> bool {
	text.contains('\n')
}

/// A mounted [`TableView`] stored on its `.ed-tbl` root node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableHandle {
	root: NodeId,
}

impl TableHandle {
	/// Wraps an already-mounted `.ed-tbl` root node.
	#[must_use]
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// `.ed-tbl`.
	#[must_use]
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Returns a read borrow of the table view, when mounted.
	#[must_use]
	pub fn get(self, doc: &UiDocument) -> Option<&TableView> {
		doc.state::<TableView>(self.root)
	}

	/// Calls `f` with the UI document and table view.
	pub fn with<R>(
		self,
		doc: &mut UiDocument,
		f: impl FnOnce(&mut UiDocument, &mut TableView) -> R,
	) -> Option<R> {
		with_state(doc, self.root, f)
	}
}

/// File block's phone table view (see the module docs).
pub struct TableView {
	/// The owning `.ed` file block root.
	file_root: NodeId,
	/// `.ed-tbl`.
	root:      NodeId,
	/// `.tb-find`.
	find:      NodeId,
	/// The filter field.
	find_in:   NodeId,
	/// `.tb-find-n`: how many rows the filter leaves.
	find_n:    NodeId,
	/// `.tb-head`.
	head:      NodeId,
	/// `.tb-rows`, the virtual container.
	rows:      NodeId,
	/// The pill's `+`.
	add:       NodeId,
	/// The separator.
	sep:       u8,
	/// The document version shown.
	seen:      Option<u64>,
	/// The records; the first names the columns.
	records:   Vec<Record>,
	/// How many columns (the widest record's).
	cols:      usize,
	/// The columns' widths (px).
	widths:    Vec<f32>,
	/// Columns hidden from the header's menu.
	hidden:    Vec<bool>,
	/// The sort: column, ascending.
	sort:      Option<(usize, bool)>,
	/// The filter.
	query:     String,
	/// The records shown, in order.
	shown:     Vec<usize>,
	/// The record the host edits (its row is marked).
	open:      Option<usize>,
}

impl TableView {
	/// Mounts the view under `parent` (`.ed-body`), its `+` into the pill's
	/// end `end`.
	pub fn mount(
		ui: &mut UiDocument,
		parent: NodeId,
		file_root: NodeId,
		end: NodeId,
	) -> TableHandle {
		let (mut find, mut find_in, mut find_n, mut done_btn, mut head, mut rows) = (
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
		);
		let root = ui!(retain ui, parent =>
			<div class="ed-tbl" role="table" aria-label={aiden_i18n::tr!("data_table.region")}>
				<div ref={&mut find} class="tb-find" hidden>
					<i:search/>
					<input ref={&mut find_in} class="tb-find-in" type="search" autocomplete="off"
						spellcheck="false" placeholder={aiden_i18n::tr!("data_table.filter")} aria-label={aiden_i18n::tr!("data_table.filter")}/>
					<span ref={&mut find_n} class="tb-find-n"/>
					<button ref={&mut done_btn} class="tb-find-done tp-press tp-btn" type="button">{aiden_i18n::tr!("data_table.done")}</button>
				</div>
				<div class="tb-scroll">
					<div ref={&mut head} class="tb-head" role="row"/>
					<div ref={&mut rows} class="tb-rows" role="rowgroup"/>
				</div>
			</div>
		);
		ui.on_event(find_in, EventKind::Input, move |ui, _| filtered(ui, root));
		ui.on_event(done_btn, EventKind::Click, move |ui, _| close_find(ui, root));
		let add_btn = ui.create(Tag::Button);
		ui.append(end, add_btn);
		ui!(patch ui, add_btn =>
			<button class="ed-tb-add tp-press tp-btn" type="button" aria-label={aiden_i18n::tr!("data_table.add")} hidden><i:plus/></button>
		);
		ui.on_event(add_btn, EventKind::PointerDown, |_, ev| ev.stop());
		ui.on_event(add_btn, EventKind::Click, move |ui, _| add(ui, file_root, root));
		if let Some(&first) = ui.children(end).first()
			&& first != add_btn
		{
			ui.insert_before(end, add_btn, Some(first));
		}
		let view = Self {
			file_root,
			root,
			find,
			find_in,
			find_n,
			head,
			rows,
			add: add_btn,
			sep: b',',
			seen: None,
			records: Vec::new(),
			cols: 0,
			widths: Vec::new(),
			hidden: Vec::new(),
			sort: None,
			query: String::new(),
			shown: Vec::new(),
			open: None,
		};
		ui.set_items(rows, Items {
			mount:   Box::new(move |ui, i| mount_row(ui, root, i)),
			unmount: Box::new(|ui, _, node| ui.remove(node)),
		});
		ui.set_state(root, view);
		TableHandle { root }
	}

	/// `.ed-tbl`.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Shows the table or steps it aside (another mode shows): its `+`
	/// goes with it.
	pub fn reveal(&self, ui: &mut UiDocument, on: bool) {
		ui.toggle_class(self.root, "ed-off", !on);
		ui.set_attr(self.add, "hidden", !on);
	}

	/// Removes the view and its `+`.
	pub fn unmount(self, ui: &mut UiDocument) {
		ui.take_items(self.rows);
		ui.remove(self.add);
		ui.remove(self.root);
	}

	/// The columns' names (the first record's values; `column N` where
	/// it has none).
	pub fn columns(&self) -> Vec<String> {
		(0..self.cols)
			.map(|c| {
				let name = self.records.first().map_or("", |r| r.value(c));
				if name.is_empty() {
					aiden_i18n::tr!("data_table.column", column = c + 1)
				} else {
					name.to_owned()
				}
			})
			.collect()
	}

	/// Record `record` (0 names the columns), as the view last read it.
	pub fn record(&self, record: usize) -> Option<&Record> {
		self.records.get(record)
	}

	/// The records shown, in order (filtered and sorted).
	pub fn shown(&self) -> &[usize] {
		&self.shown
	}

	/// The separator.
	pub const fn sep(&self) -> u8 {
		self.sep
	}

	/// Marks the row of `record` as the one the host edits (`None`: none),
	/// scrolling it into view.
	pub fn set_open(&mut self, ui: &mut UiDocument, record: Option<usize>) {
		if self.open == record {
			return;
		}
		let old = self.open.and_then(|r| self.row_of(r));
		self.open = record;
		if let Some(el) = old.and_then(|i| ui.item_element(self.rows, i)) {
			ui.remove_class(el, "sel");
		}
		if let Some(i) = record.and_then(|r| self.row_of(r)) {
			if let Some(el) = ui.item_element(self.rows, i) {
				ui.add_class(el, "sel");
			}
			ui.reveal_item(self.rows, i, ScrollBlock::Nearest);
		}
	}

	/// Where record `record` shows among the rows.
	fn row_of(&self, record: usize) -> Option<usize> {
		self.shown.iter().position(|&r| r == record)
	}

	/// Shows `doc`'s text as a table of `sep`-separated values; cheap when
	/// it is the version shown.
	pub fn show(&mut self, ui: &mut UiDocument, doc: &Document, sep: u8) {
		if self.seen == Some(doc.version) && self.sep == sep {
			return;
		}
		let _span = tracing::debug_span!("table_show", bytes = doc.text.len()).entered();
		self.seen = Some(doc.version);
		self.sep = sep;
		let text = doc.text.text(0..doc.text.len());
		self.records = parse(&text, sep);
		self.cols = self
			.records
			.iter()
			.map(|r| r.fields.len())
			.max()
			.unwrap_or(0);
		self.widths = (0..self.cols).map(|c| width(&self.records, c)).collect();
		self.hidden.resize(self.cols, false);
		if self.sort.is_some_and(|(c, _)| c >= self.cols) {
			self.sort = None;
		}
		tracing::debug!(records = self.records.len(), cols = self.cols, "table read");
		self.relayout(ui);
	}

	/// Rebuilds the header and the rows from the records, the sort, the
	/// filter and the hidden columns.
	fn relayout(&mut self, ui: &mut UiDocument) {
		self.shown = order(&self.records, &self.query, self.sort);
		let root = self.root;
		let total = NUM_W
			+ (0..self.cols)
				.filter(|&c| !self.hidden[c])
				.map(|c| self.widths[c])
				.sum::<f32>();
		for node in [self.head, self.rows] {
			ui.style(node).set(P::MinWidth, total);
		}
		let headers = self
			.columns()
			.into_iter()
			.enumerate()
			.filter_map(|(c, name)| {
				if self.hidden[c] {
					return None;
				}
				let (arrow, sort) = match self.sort {
					Some((s, true)) if s == c => ("↑", "ascending"),
					Some((s, false)) if s == c => ("↓", "descending"),
					_ => ("", "none"),
				};
				Some((c, name, arrow, sort))
			});
		ui!(patch ui, self.head =>
			<div class="tb-head" role="row">
				<span class="tb-hn" role="columnheader" aria-label={aiden_i18n::tr!("data_table.row")}>
					{aiden_i18n::tr!("data_table.row_number")}
				</span>
				for (c, name, arrow, sort) in headers, key = c {
					<button class="tb-h tp-press" type="button" role="columnheader" aria-sort={sort}
						data-col={c.to_string()}
						on:click={move |ui, _| sort_by(ui, root, c)}
						on:pointerdown={move |ui, ev| {
							if ev.button == PointerButton::Secondary {
								header_menu(ui, root, c, ev.current);
							}
						}}>
						<span class="tb-hl">{name}</span>
						<span class="tb-ha" aria-hidden="true">{arrow}</span>
					</button>
				}
			</div>
		);
		self.size_cells(ui, self.head);
		self.refill(ui);
		let n = self.shown.len();
		let all = self.records.len().saturating_sub(1);
		let count = if self.query.is_empty() {
			String::new()
		} else {
			aiden_i18n::tr!("data_table.count", n = n, all = all)
		};
		ui.set_text(self.find_n, &count);
	}

	/// The first cell is the row number; all others follow visible column order.
	fn size_cells(&self, ui: &mut UiDocument, row: NodeId) {
		for (i, c) in (0..self.cols).filter(|&c| !self.hidden[c]).enumerate() {
			let cell = ui.children(row)[i + 1];
			ui.style(cell).set(P::Width, self.widths[c]);
		}
	}

	/// Keep mounted records in sync even when only their displayed position
	/// changed.
	fn refill(&self, ui: &mut UiDocument) {
		let zoom = ui.zoom_of(self.rows);
		let est = |r: usize| {
			let two = self.records[r].fields.iter().any(|f| tall(&f.text));
			zoom.window(if two { ROW_TWO } else { ROW })
		};
		let shown = &self.shown;
		ui.sync_items(
			self.rows,
			aiden_ui::ItemSelection::Widget,
			shown.iter().map(|&r| (r as u64, self.seen.unwrap_or(0))),
			|i, _| est(shown[i]),
		);
		for place in 0..ui.children(self.rows).len() {
			let row = ui.children(self.rows)[place];
			if let Some(i) = ui.item_index(self.rows, row) {
				self.patch_row(ui, row, i);
			}
		}
	}

	/// Patches a virtual row in place, keeping cells keyed by source column.
	fn patch_row(&self, ui: &mut UiDocument, row: NodeId, i: usize) {
		let record = self.shown[i];
		let r = &self.records[record];
		let file_root = self.file_root;
		let root = self.root;
		let cells = (0..self.cols).filter(|&c| !self.hidden[c]).map(|c| {
			let mut lines = xutf::lines_str(r.value(c), xutf::LineEnds::Lf).map(|line| line.text());
			let first = lines.next().unwrap_or_default();
			let second = lines.next().map(|line| {
				if lines.next().is_some() {
					Cow::Owned(format!("{line}…"))
				} else {
					Cow::Borrowed(line)
				}
			});
			(c, first, second)
		});
		ui!(patch ui, row =>
			<div class="tb-row tp-press" role="row" data-row={i.to_string()}
				class:two={r.fields.iter().any(|f| tall(&f.text))}
				class:sel={self.open == Some(record)}
				on:click={move |ui, _| tap_row(ui, file_root, root, record)}>
				<span class="tb-n" role="rowheader">{(i + 1).to_string()}</span>
				for (c, first, second) in cells, key = c {
					<span class="tb-c" role="cell">
						<span class="tb-l">{first}</span>
						if let Some(line) = second {
							<span class="tb-l">{&*line}</span>
						}
					</span>
				}
			</div>
		);
		self.size_cells(ui, row);
	}

	/// The pill's Find: the filter field shows and takes the keyboard.
	pub fn open_find(&self, ui: &mut UiDocument) {
		ui.remove_attr(self.find, "hidden");
		ui.add_class(self.root, "finding");
		ui.focus(self.find_in);
	}
}

/// Mounts row `i` of table `root` (the virtual container's builder).
fn mount_row(ui: &mut UiDocument, root: NodeId, i: usize) -> NodeId {
	let row = ui.create(Tag::Div);
	with_state::<TableView, _>(ui, root, |ui, t| t.patch_row(ui, row, i));
	row
}

/// A tap on header `col`: sorts by it, ascending first, then flipping.
fn sort_by(ui: &mut UiDocument, root: NodeId, col: usize) {
	with_state::<TableView, _>(ui, root, |ui, t| {
		t.sort = match t.sort {
			Some((c, up)) if c == col => Some((col, !up)),
			_ => Some((col, true)),
		};
		tracing::debug!(col, sort = ?t.sort, "table sorted");
		t.relayout(ui);
	});
	ui.emit(root, EditorAction::Feel(Feel::Selection));
}

/// A long press on header `col` (`invoker`): Copy column, Hide, and Show
/// all columns once one is hidden.
fn header_menu(ui: &mut UiDocument, root: NodeId, col: usize, invoker: NodeId) {
	let Some((visible, hidden)) = ui
		.state::<TableView>(root)
		.map(|t| (t.hidden.iter().filter(|h| !**h).count(), t.hidden.contains(&true)))
	else {
		return;
	};
	let mut items = vec![PopupItem::Row {
		label:    aiden_i18n::tr!("data_table.copy_column").into_owned(),
		detail:   None,
		keys:     None,
		icon:     None,
		checked:  None,
		radio:    false,
		disabled: false,
		danger:   false,
		on_click: Rc::new(move |ui| {
			with_state::<TableView, _>(ui, root, |ui, t| {
				let mut text = String::new();
				for &r in std::iter::once(&0).chain(t.shown.iter()) {
					if let Some(rec) = t.records.get(r) {
						text.push_str(rec.value(col));
						text.push('\n');
					}
				}
				ui.copy(text);
			});
		}),
	}];
	if visible > 1 {
		items.push(PopupItem::Row {
			label:    aiden_i18n::tr!("data_table.hide").into_owned(),
			detail:   None,
			keys:     None,
			icon:     None,
			checked:  None,
			radio:    false,
			disabled: false,
			danger:   false,
			on_click: Rc::new(move |ui| {
				with_state::<TableView, _>(ui, root, |ui, t| {
					t.hidden[col] = true;
					if t.sort.is_some_and(|(c, _)| c == col) {
						t.sort = None;
					}
					t.relayout(ui);
				});
			}),
		});
	}
	if hidden {
		items.push(PopupItem::Row {
			label:    aiden_i18n::tr!("data_table.show_columns").into_owned(),
			detail:   None,
			keys:     None,
			icon:     None,
			checked:  None,
			radio:    false,
			disabled: false,
			danger:   false,
			on_click: Rc::new(move |ui| {
				with_state::<TableView, _>(ui, root, |ui, t| {
					t.hidden.iter_mut().for_each(|h| *h = false);
					t.relayout(ui);
				});
			}),
		});
	}
	let rect = ui.rect(invoker).raw();
	ui.emit(root, EditorAction::Feel(Feel::Medium));
	open_popup(ui, root, rect.x, rect.y + rect.h + 4.0, Some(invoker), items);
}

/// A tap on the row of `record`: the host edits it as a record.
fn tap_row(ui: &mut UiDocument, file_root: NodeId, root: NodeId, record: usize) {
	with_state::<TableView, _>(ui, root, |ui, t| t.set_open(ui, Some(record)));
	ui.emit(file_root, EditorAction::Record(record));
}

/// The filter field changed: the rows follow.
fn filtered(ui: &mut UiDocument, root: NodeId) {
	with_state::<TableView, _>(ui, root, |ui, t| {
		t.query = ui.input_value(t.find_in).to_owned();
		t.relayout(ui);
	});
}

/// The filter's Done: it clears and goes.
fn close_find(ui: &mut UiDocument, root: NodeId) {
	with_state::<TableView, _>(ui, root, |ui, t| {
		ui.set_attr(t.find, "hidden", true);
		ui.remove_class(t.root, "finding");
		ui.set_input_value(t.find_in, "");
		if ui.focused() == Some(t.find_in) {
			ui.blur();
		}
		if !t.query.is_empty() {
			t.query.clear();
			t.relayout(ui);
		}
	});
}

/// The pill's `+`: appends an empty record and hands it to the host.
fn add(ui: &mut UiDocument, file_root: NodeId, root: NodeId) {
	if let Some(record) = add_row(ui, file_root) {
		with_state::<TableView, _>(ui, root, |ui, t| t.set_open(ui, Some(record)));
		ui.emit(file_root, EditorAction::Record(record));
	}
}

/// Sets value `col` of record `record` of file block `file_root`'s table to
/// `value`, quoted as needed, as one undoable edit of its document; false when
/// there was nothing to change.
pub fn set_field(
	ui: &mut UiDocument,
	file_root: NodeId,
	record: usize,
	col: usize,
	value: &str,
) -> bool {
	let sep = FileHandle::from_root(file_root)
		.view(ui)
		.and_then(|v| v.table())
		.and_then(|t| t.get(ui))
		.map_or(b',', TableView::sep);
	let edit = FileHandle::from_root(file_root)
		.with(ui, |_, _, doc| {
			let doc = doc?;
			let text = doc.text.text(0..doc.text.len());
			field_edit(&text, sep, record, col, value).map(|(range, s)| (doc.text.len(), range, s))
		})
		.flatten();
	let Some((len, range, s)) = edit else {
		return false;
	};
	tracing::debug!(record, col, "table value edited");
	crate::host::apply_edit(ui, file_root, ChangeSet::replace(len, range, s), EditKind::Other);
	true
}

/// Appends an empty record to file block `file_root`'s table as one undoable
/// edit; returns its record number.
pub fn add_row(ui: &mut UiDocument, file_root: NodeId) -> Option<usize> {
	let (sep, cols) = FileHandle::from_root(file_root)
		.view(ui)
		.and_then(|v| v.table())
		.and_then(|t| t.get(ui))
		.map(|t| (t.sep, t.cols.max(1)))?;
	let (len, at, s, record) = FileHandle::from_root(file_root)
		.with(ui, |_, _, doc| {
			let doc = doc?;
			if doc.read_only() {
				return None;
			}
			let text = doc.text.text(0..doc.text.len());
			let (at, s) = row_edit(&text, sep, cols);
			Some((doc.text.len(), at, s, parse(&text, sep).len()))
		})
		.flatten()?;
	tracing::debug!(record, "table row added");
	crate::host::apply_edit(ui, file_root, ChangeSet::insert(len, at, s), EditKind::Other);
	Some(record)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn values(text: &str, sep: u8) -> Vec<Vec<String>> {
		parse(text, sep)
			.into_iter()
			.map(|r| r.fields.into_iter().map(|f| f.text).collect())
			.collect()
	}

	#[test]
	fn quoted_values_keep_separators_quotes_and_line_breaks() {
		let text = "id,note\n1,\"Analyst, poet\nand engineer\"\n2,\"say \"\"hi\"\"\"\r\n3,plain\n";
		assert_eq!(values(text, b','), [
			vec!["id", "note"],
			vec!["1", "Analyst, poet\nand engineer"],
			vec!["2", "say \"hi\""],
			vec!["3", "plain"],
		]);
	}

	#[test]
	fn spans_cover_the_source_quotes_included() {
		let text = "a,\"b,c\"\n";
		let r = &parse(text, b',')[0];
		assert_eq!(&text[r.fields[1].span.clone()], "\"b,c\"");
		assert_eq!(&text[r.span.clone()], "a,\"b,c\"");
	}

	#[test]
	fn empty_and_ragged_rows_and_blank_lines() {
		assert_eq!(values("a,,b,\n\nc\n", b','), [vec!["a", "", "b", ""], vec!["c"]]);
		assert_eq!(values("x,\"open", b','), [vec!["x", "open"]]);
		assert!(parse("", b',').is_empty());
	}

	#[test]
	fn tabs_separate_tsv() {
		assert_eq!(separator("scores.TSV"), b'\t');
		assert_eq!(separator("people.csv"), b',');
		assert_eq!(values("a\tb,c\n", b'\t'), [vec!["a", "b,c"]]);
	}

	#[test]
	fn values_are_quoted_only_when_they_need_it() {
		assert_eq!(quote("plain", b','), "plain");
		assert_eq!(quote("a,b", b','), "\"a,b\"");
		assert_eq!(quote("a,b", b'\t'), "a,b");
		assert_eq!(quote("say \"hi\"", b','), "\"say \"\"hi\"\"\"");
		assert_eq!(quote("two\nlines", b','), "\"two\nlines\"");
		assert_eq!(quote(" pad", b','), "\" pad\"");
	}

	#[test]
	fn field_edits_replace_the_value_and_round_trip() {
		let text = "id,name\n1,Ada\n2\n";
		let (range, s) = field_edit(text, b',', 1, 1, "Lovelace, Ada").unwrap();
		let mut out = text.to_owned();
		out.replace_range(range, &s);
		assert_eq!(out, "id,name\n1,\"Lovelace, Ada\"\n2\n");
		assert_eq!(values(&out, b',')[1][1], "Lovelace, Ada");
		// A ragged record grows to the column.
		let (range, s) = field_edit(text, b',', 2, 1, "Grace").unwrap();
		let mut out = text.to_owned();
		out.replace_range(range, &s);
		assert_eq!(out, "id,name\n1,Ada\n2,Grace\n");
		// Nothing to do.
		assert_eq!(field_edit(text, b',', 1, 1, "Ada"), None);
		assert_eq!(field_edit(text, b',', 9, 0, "x"), None);
	}

	#[test]
	fn new_rows_follow_the_line_ends() {
		assert_eq!(row_edit("a,b,c\n", b',', 3), (6, String::from(",,\n")));
		assert_eq!(row_edit("a,b\r\n", b',', 2), (5, String::from(",\r\n")));
		assert_eq!(row_edit("a,b", b',', 2), (3, String::from("\n,")));
		let (at, s) = row_edit("a\n", b',', 1);
		let mut out = String::from("a\n");
		out.insert_str(at, &s);
		assert_eq!(values(&out, b','), [vec!["a"], vec![""]]);
	}

	#[test]
	fn sorts_numbers_as_numbers_and_text_without_case() {
		let records = parse("n,s\n10,b\n9,A\nx,c\n", b',');
		assert_eq!(order(&records, "", Some((0, true))), [2, 1, 3]);
		assert_eq!(order(&records, "", Some((0, false))), [3, 1, 2]);
		assert_eq!(order(&records, "", Some((1, true))), [2, 1, 3]);
		assert_eq!(order(&records, "C", None), [3]);
	}
}
