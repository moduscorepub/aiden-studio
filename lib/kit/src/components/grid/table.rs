//! Queryable table contracts and chrome shared by spreadsheet and display
//! tables.
//!
//! [`TableSource`] owns query semantics: filters and SQL never belong to the
//! widget. The same contracts and chrome helpers serve a [`super::Grid`]
//! (through its [`super::GridHandle`]) and the read-only
//! [`crate::table::Table`] with its application-rendered rows. Grid is suited
//! to spreadsheet editing and cell selection; Table is suited to display
//! rows with application-rendered content.
//!
//! The app receives grid events and submits changed queries, then refreshes
//! the grid when results arrive. Filter fields live in Grid's extra-row slots;
//! menus and editor content remain application-provided slots.

use aiden_math::Vec2;
use aiden_ui::{Document, Handle as _, NodeId};

use super::{Align, Pos};
use crate::{FieldAction, FieldHandle, PageAction, Pager, PagerHandle, TextField};

/// The data kind of a queryable column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnKind {
	/// Plain text or an unspecified kind.
	#[default]
	Text,
	/// Numeric values.
	Number,
	/// Date or time values.
	Time,
	/// Boolean values.
	Bool,
	/// Binary values.
	Binary,
	/// Structured JSON values.
	Json,
}

/// A queryable column's presentation and available actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnDef {
	/// Display name.
	pub name:       String,
	/// Data kind.
	pub kind:       ColumnKind,
	/// Optional horizontal alignment.
	pub align:      Option<Align>,
	/// Initial width in CSS pixels.
	pub width:      Option<f32>,
	/// Whether the header requests sorting.
	pub sortable:   bool,
	/// Whether the column has a filter field.
	pub filterable: bool,
	/// Whether the header offers a menu.
	pub menu:       bool,
	/// Whether this is a frozen leading column.
	pub frozen:     bool,
	/// Whether this column is initially hidden.
	pub hidden:     bool,
}

/// A query change requested by table chrome; interpretation belongs to the
/// source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryChange {
	/// Sort a model column.
	Sort {
		/// Model column.
		col:        usize,
		/// Descending rather than ascending.
		descending: bool,
		/// Add to the current sort rather than replacing it.
		add:        bool,
	},
	/// Replace a column's filter text.
	Filter {
		/// Model column.
		col:  usize,
		/// Filter expression, interpreted by the application.
		text: String,
	},
	/// Replace the global filter text.
	Global(String),
	/// Navigate the result set.
	Page(PageAction),
}

/// A format requested when copying a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMode {
	/// Tab-separated text.
	Tsv,
	/// Tab-separated text with column headers.
	TsvWithHeaders,
	/// Comma-separated text with column headers.
	CsvWithHeaders,
	/// SQL INSERT statements, rendered by the source.
	SqlInsert,
}

/// Encodes rows as delimited text, quoting separators, quotes and line breaks.
///
/// Pass `headers` for a header row and choose `','` or `'\\t'` for CSV or TSV.
pub fn delimited<'a>(
	headers: Option<&[&str]>,
	rows: impl IntoIterator<Item = &'a [&'a str]>,
	separator: char,
) -> String {
	fn row(out: &mut String, values: &[&str], separator: char) {
		for (index, value) in values.iter().enumerate() {
			if index != 0 {
				out.push(separator);
			}
			if value.contains([separator, '"', '\r', '\n']) {
				out.push('"');
				for ch in value.chars() {
					if ch == '"' {
						out.push('"');
					}
					out.push(ch);
				}
				out.push('"');
			} else {
				out.push_str(value);
			}
		}
	}
	let mut out = String::new();
	let mut first = if let Some(headers) = headers {
		row(&mut out, headers, separator);
		false
	} else {
		true
	};
	for values in rows {
		if !first {
			out.push('\n');
		}
		row(&mut out, values, separator);
		first = false;
	}
	out
}

/// A cell change proposed by a source's paste planner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellEdit {
	/// Target model position.
	pub pos:   Pos,
	/// Text to write, or null.
	pub value: Option<String>,
}

/// A source's current paging state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageState {
	/// First visible record, zero-based.
	pub first: usize,
	/// Current page, zero-based.
	pub index: usize,
	/// Records per page.
	pub size:  usize,
	/// Total records, if known.
	pub total: Option<u64>,
}

/// Query-side behavior independent of the table's rendering engine.
pub trait TableSource {
	/// Application-specific sort, filter and paging state.
	type Query: Clone;
	/// Selection representation used by the host's rendering engine.
	type Selection;
	/// Clipboard payload, including any rich or typed formats the source needs.
	type Clipboard;

	/// Current query.
	fn query(&self) -> Self::Query;
	/// Submit a new query; the host refreshes the view when results arrive.
	fn submit(&mut self, query: Self::Query);
	/// Columns in model order.
	fn columns(&self) -> Vec<ColumnDef>;
	/// Opens the application's header menu at window coordinates, if supported.
	fn header_menu(&mut self, col: usize, at: Vec2) {
		let _ = (col, at);
	}
	/// Formats the selection, if this source supports the requested format.
	fn copy(&self, selection: &Self::Selection, mode: CopyMode) -> Option<Self::Clipboard> {
		let _ = (selection, mode);
		None
	}
	/// Plans changes for pasted rows without applying them.
	fn paste_plan(&self, at: Pos, rows: &[Vec<Option<String>>]) -> Vec<CellEdit> {
		let _ = (at, rows);
		Vec::new()
	}
	/// Current page, when paging is available.
	fn pager(&self) -> Option<PageState> {
		None
	}
	/// Display text for selection statistics, when available.
	fn stats(&self, selection: &Self::Selection) -> Option<String> {
		let _ = selection;
		None
	}
}

/// Mounts a filter field in a table's extra-row slot.
pub fn filter_field(
	doc: &mut Document,
	slot: NodeId,
	column: usize,
	label: &str,
	on_change: impl Fn(&mut Document, QueryChange) + 'static,
) -> FieldHandle {
	let field = TextField::<()>::default().sm(true).label(label);
	let handle = filter_field_with(doc, slot, field);
	doc.on_action::<FieldAction>(handle.root(), move |doc, action| {
		let FieldAction::Input(text) = action else {
			return false;
		};
		on_change(doc, QueryChange::Filter { col: column, text: text.clone() });
		true
	});
	handle
}

/// Mounts an application-configured filter field in an extra-row slot.
pub fn filter_field_with(doc: &mut Document, slot: NodeId, field: TextField<()>) -> FieldHandle {
	let root = doc.mount_component::<TextField<()>>(slot, field);
	doc.component_state::<TextField<()>>(root)
		.expect("mounted filter TextField")
		.field()
}

/// Mounts an application-configured pager as the table footer.
pub fn footer_with(doc: &mut Document, parent: NodeId, pager: Pager<()>) -> PagerHandle {
	let root = doc.mount_component::<Pager<()>>(parent, pager);
	Pager::handle(doc, root).expect("mounted footer Pager")
}

/// Mounts the common pager, including record label, go-to and statistics slots.
pub fn footer(
	doc: &mut Document,
	parent: NodeId,
	on_page: impl Fn(&mut Document, QueryChange) + 'static,
) -> PagerHandle {
	let handle = footer_with(doc, parent, Pager::<()>::default());
	doc.on_action::<PageAction>(handle.root(), move |doc, action| {
		on_page(doc, QueryChange::Page(*action));
		true
	});
	handle
}

#[cfg(test)]
mod tests {
	use super::delimited;

	#[test]
	fn csv_quotes_delimiters_quotes_and_newlines() {
		let rows: &[&[&str]] = &[&["a,b", "say \"yes\"", "two\nlines"], &["", "plain", "x"]];
		assert_eq!(
			delimited(Some(&["first", "second", "third"]), rows.iter().copied(), ','),
			"first,second,third\n\"a,b\",\"say \"\"yes\"\"\",\"two\nlines\"\n,plain,x",
		);
	}

	#[test]
	fn tsv_without_rows_or_headers_is_empty() {
		assert_eq!(delimited(None, std::iter::empty(), '\t'), "");
	}
}
