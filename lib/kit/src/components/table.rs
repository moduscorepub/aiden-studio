//! Read-only tables with virtual rows.

use std::{
	cell::{Cell, RefCell},
	rc::Rc,
};

use aiden_math::Vec2;
use aiden_ui::{
	Document, EventKind, Items, NodeId, PointerButton, RetainedComponent, Sheet, Tag, sheet,
};

use super::{decorative_glyph, rows};

/// The `data-component` identity of a [`Table`] grid host.
pub const TABLE_HOST: &str = "table";

/// The [`Table`] component sheet (`:host`/`::part`).
pub const TABLE_SHEET: Sheet = sheet!("kit-table.css", "../../styles/kit-table.css");

/// Typed actions emitted on a [`Table`] (its root/header/scroller).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableAction {
	/// Column header `col` was clicked to sort in `direction`.
	Sort(usize, SortDirection),
	/// Virtual row `row` was double-clicked.
	Activate(usize),
	/// Virtual row `row` received a secondary press at viewport point.
	Menu(usize, Vec2),
}

/// The direction of a column's sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
	/// Values increase down the table.
	Ascending,
	/// Values decrease down the table.
	Descending,
}

/// The alignment of a column's contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
	/// Align at the leading edge.
	#[default]
	Start,
	/// Align at the trailing edge.
	End,
}

/// A table column and its header presentation.
pub struct Column<'a> {
	/// The visible header label.
	pub label:    &'a str,
	/// Additional header classes, separated by spaces.
	pub class:    &'a str,
	/// Fixed width in pixels, if any.
	pub width:    Option<f32>,
	/// Relative growth within available space.
	pub grow:     f32,
	/// Header and cell alignment.
	pub align:    Align,
	/// Whether the header changes the sort.
	pub sortable: bool,
}

/// The shared geometry of a table column.
#[derive(Clone, Copy, PartialEq)]
pub struct ColumnGeometry {
	/// Fixed width in pixels, if any.
	pub width: Option<f32>,
	/// Relative growth within available space.
	pub grow:  f32,
	/// Header and cell alignment.
	pub align: Align,
}

impl Column<'_> {
	/// Returns the geometry shared by this column's header and cells.
	pub const fn geometry(&self) -> ColumnGeometry {
		ColumnGeometry { width: self.width, grow: self.grow, align: self.align }
	}
}

/// Creates cached row contents using the table's column geometry.
pub type Create<S> = fn(&mut Document, NodeId, &[ColumnGeometry]) -> S;

/// Props for mounting or patching a retained [`Table`].
pub struct TableProps<'a> {
	/// Column definitions.
	pub columns:   &'a [Column<'a>],
	/// Row stride in window pixels.
	pub stride:    f32,
	/// Number of virtual rows.
	pub row_count: usize,
	/// Active sort column and direction.
	pub sorted:    Option<(usize, SortDirection)>,
	/// Accessible label (`aria-label`).
	pub label:     &'a str,
}

struct Header {
	text:  NodeId,
	class: String,
}

type SortCallback = Rc<dyn Fn(&mut Document, usize, SortDirection)>;

/// Handles for a table's header, scrolling grid and virtual body.
#[derive(Clone)]
pub struct Table {
	/// The `role=grid` root container.
	pub root:     NodeId,
	/// The header row.
	pub head:     NodeId,
	/// The scrolling grid.
	pub scroller: NodeId,
	/// The virtual row container.
	pub body:     NodeId,
	/// Header nodes in column order.
	pub headers:  Vec<NodeId>,
	/// The geometry shared with body cells.
	pub columns:  Rc<[ColumnGeometry]>,
	sort:         Rc<Cell<Option<(usize, SortDirection)>>>,
	sort_headers: Rc<RefCell<Vec<(NodeId, bool)>>>,
	on_sort:      Option<SortCallback>,
}

impl RetainedComponent for Table {
	type Action = TableAction;
	type Props<'a> = TableProps<'a>;
	type State = Self;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some((TABLE_HOST, &TABLE_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: TableProps<'_>) -> (NodeId, Self) {
		let head = doc.create(Tag::Div);
		doc.append(parent, head);
		let scroller = doc.create(Tag::Div);
		doc.set_attr(scroller, "aria-label", props.label.to_owned());
		doc.append(parent, scroller);
		let table = Self::mount_pull(doc, head, scroller, props.columns, props.stride);
		doc.set_uniform_items(
			table.body,
			aiden_ui::ItemSelection::Widget,
			props.row_count,
			props.stride,
		);
		table.set_sort(doc, props.sorted);
		(table.root, table)
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut Self, props: TableProps<'_>) {
		doc.patch_attr(state.root, "aria-label", props.label);
		if state
			.columns
			.iter()
			.copied()
			.ne(props.columns.iter().map(Column::geometry))
		{
			state.columns = props.columns.iter().map(Column::geometry).collect();
		}
		state.sync_headers(doc, props.columns);
		doc.set_uniform_items(
			state.body,
			aiden_ui::ItemSelection::Widget,
			props.row_count,
			props.stride,
		);
		state.set_sort(doc, props.sorted);
	}
}

impl Table {
	/// Builds headers and a virtual body in existing host-provided slots.
	pub fn mount(
		doc: &mut Document,
		head: NodeId,
		scroller: NodeId,
		columns: &[Column<'_>],
		stride: f32,
		items: Items,
		on_sort: impl Fn(&mut Document, usize, SortDirection) + 'static,
	) -> Self {
		let table = Self::mount_pull_with(doc, head, scroller, columns, stride, on_sort);
		doc.set_items(table.body, items);
		table
	}

	/// Builds column headers around a document-owned pull row binding,
	/// emitting [`TableAction`] on sort, activate, and menu gestures.
	pub fn mount_pull(
		doc: &mut Document,
		head: NodeId,
		scroller: NodeId,
		columns: &[Column<'_>],
		stride: f32,
	) -> Self {
		let body = rows::container(doc, scroller, 0, stride);
		let geometry = columns.iter().map(Column::geometry).collect::<Rc<[_]>>();
		Self::with_body(doc, head, scroller, body, columns, geometry, None)
	}

	/// Builds column headers around a document-owned pull row binding with a
	/// sort callback.
	pub fn mount_pull_with(
		doc: &mut Document,
		head: NodeId,
		scroller: NodeId,
		columns: &[Column<'_>],
		stride: f32,
		on_sort: impl Fn(&mut Document, usize, SortDirection) + 'static,
	) -> Self {
		let body = rows::container(doc, scroller, 0, stride);
		let geometry = columns.iter().map(Column::geometry).collect::<Rc<[_]>>();
		Self::with_body(doc, head, scroller, body, columns, geometry, Some(Rc::new(on_sort)))
	}

	/// Builds a table around a cached virtual row list.
	pub fn mount_cached<S: 'static>(
		doc: &mut Document,
		head: NodeId,
		scroller: NodeId,
		columns: &[Column<'_>],
		stride: f32,
		class: &str,
		row_class: &str,
		create: Create<S>,
		fill: rows::Fill<S>,
		on_sort: impl Fn(&mut Document, usize, SortDirection) + 'static,
	) -> (Self, rows::VirtualList) {
		let geometry = columns.iter().map(Column::geometry).collect::<Rc<[_]>>();
		let row_geometry = Rc::clone(&geometry);
		let rows = rows::VirtualList::mount(
			doc,
			scroller,
			stride,
			class,
			row_class,
			move |doc, node| create(doc, node, &row_geometry),
			fill,
		);
		let table =
			Self::with_body(doc, head, scroller, rows.el, columns, geometry, Some(Rc::new(on_sort)));
		(table, rows)
	}

	fn with_body(
		doc: &mut Document,
		head: NodeId,
		scroller: NodeId,
		body: NodeId,
		columns: &[Column<'_>],
		geometry: Rc<[ColumnGeometry]>,
		on_sort: Option<SortCallback>,
	) -> Self {
		let mut head_branch = head;
		let mut scroller_branch = scroller;
		let mut head_ancestors = Vec::new();
		let mut at = Some(head);
		while let Some(node) = at {
			head_ancestors.push(node);
			at = doc.parent(node);
		}
		let mut common = scroller;
		while !head_ancestors.contains(&common) {
			scroller_branch = common;
			common = doc.parent(common).expect("table slots share an ancestor");
		}
		while doc.parent(head_branch) != Some(common) {
			head_branch = doc.parent(head_branch).expect("header is below grid");
		}
		let grid = doc.create(Tag::Div);
		doc.set_style(grid, "display:contents");
		doc.set_attr(grid, "role", "grid");
		let label = doc
			.attr(scroller, "aria-label")
			.and_then(|value| value.text())
			.map(|label| label.into_owned());
		if let Some(label) = label {
			doc.set_attr(grid, "aria-label", label);
		}
		doc.insert_before(common, grid, Some(head_branch));
		doc.append(grid, head_branch);
		if scroller_branch != head_branch {
			doc.append(grid, scroller_branch);
		}
		doc.remove_attr(scroller, "role");
		doc.remove_attr(scroller, "aria-label");
		let group = doc.create(Tag::Div);
		doc.set_style(group, "display:contents");
		doc.set_attr(group, "role", "rowgroup");
		let parent = doc.parent(head).expect("header belongs to grid");
		doc.insert_before(parent, group, Some(head));
		doc.append(group, head);
		doc.set_attr(head, "role", "row");
		doc.set_attr(head, "part", "head");
		doc.set_attr(scroller, "part", "scroller");
		doc.set_attr(body, "role", "rowgroup");
		doc.set_attr(body, "part", "body");
		doc.on_event(scroller, EventKind::DblClick, move |doc, ev| {
			if let Some(row) = doc.item_index(body, ev.target) {
				doc.emit(scroller, TableAction::Activate(row));
			}
		});
		doc.on_event(scroller, EventKind::PointerDown, move |doc, ev| {
			if ev.button == PointerButton::Secondary
				&& let Some(row) = doc.item_index(body, ev.target)
			{
				doc.emit(scroller, TableAction::Menu(row, Vec2::new(ev.x, ev.y)));
			}
		});
		let mut table = Self {
			root: grid,
			head,
			scroller,
			body,
			headers: Vec::with_capacity(columns.len()),
			columns: geometry,
			sort: Rc::new(Cell::new(None)),
			sort_headers: Rc::new(RefCell::new(Vec::with_capacity(columns.len()))),
			on_sort,
		};
		table.sync_headers(doc, columns);
		doc.attach_component::<Self>(grid, table.clone());
		table
	}

	/// Columns are positional; only a change between button and plain header
	/// needs a different element. Keep focus and the sort listener otherwise.
	fn sync_headers(&mut self, doc: &mut Document, columns: &[Column<'_>]) {
		let head = self.head;
		doc.reconcile_children(
			head,
			columns
				.iter()
				.enumerate()
				.map(|(i, col)| (head, (i, col.sortable), col)),
			|doc, parent, &(index, sortable), col| {
				let node = doc.create(if sortable { Tag::Button } else { Tag::Span });
				doc.set_attr(node, "role", "columnheader");
				doc.set_attr(node, "part", "column");
				doc.append(parent, node);
				let label = doc.create(Tag::Span);
				doc.add_class(label, "lbl");
				doc.append(node, label);
				let text = doc.append_text(label, col.label);
				doc.set_state(node, Header { text, class: String::new() });
				sync_header(doc, node, col);
				if sortable {
					doc.set_attr(node, "aria-sort", "none");
					let icon = decorative_glyph(doc, |glyphs| glyphs.chev, node);
					doc.set_attr(icon, "part", "sort-icon");
					let sort = Rc::clone(&self.sort);
					let on_sort = self.on_sort.clone();
					let headers = Rc::clone(&self.sort_headers);
					doc.on_event(node, EventKind::Click, move |doc, _| {
						let direction = match sort.get() {
							Some((col, SortDirection::Ascending)) if col == index => {
								SortDirection::Descending
							},
							_ => SortDirection::Ascending,
						};
						let selected = Some((index, direction));
						sort.set(selected);
						paint_sort(doc, &headers.borrow(), selected);
						doc.emit(head, TableAction::Sort(index, direction));
						if let Some(on_sort) = &on_sort {
							on_sort(doc, index, direction);
						}
					});
				}
				node
			},
			|doc, node, _, col| sync_header(doc, node, col),
		);
		self.headers.clear();
		let mut headers = self.sort_headers.borrow_mut();
		headers.clear();
		for (&node, col) in doc
			.children(head)
			.iter()
			.filter(|&&n| doc.state::<Header>(n).is_some())
			.zip(columns)
		{
			self.headers.push(node);
			headers.push((node, col.sortable));
		}
	}

	/// Inserts a slot immediately above the header for a filter field.
	pub fn filter_slot(&self, doc: &mut Document) -> Option<NodeId> {
		let group = doc.parent(self.head)?;
		let parent = doc.parent(group)?;
		let slot = doc.create(Tag::Div);
		doc.add_class(slot, "table-filter");
		doc.insert_before(parent, slot, Some(group));
		Some(slot)
	}

	/// Synchronizes the header's accessible sort state with the model.
	pub fn set_sort(&self, doc: &mut Document, sorted: Option<(usize, SortDirection)>) {
		self.sort.set(sorted);
		paint_sort(doc, &self.sort_headers.borrow(), sorted);
	}

	/// Invokes a callback when a virtual row is double-clicked.
	pub fn on_activate(
		&self,
		doc: &mut Document,
		callback: impl Fn(&mut Document, usize) + 'static,
	) {
		let body = self.body;
		doc.on_event(self.scroller, EventKind::DblClick, move |doc, ev| {
			if let Some(row) = doc.item_index(body, ev.target) {
				callback(doc, row);
			}
		});
	}

	/// Invokes a callback for a secondary press on a virtual row.
	pub fn on_menu(
		&self,
		doc: &mut Document,
		callback: impl Fn(&mut Document, usize, Vec2) + 'static,
	) {
		let body = self.body;
		doc.on_event(self.scroller, EventKind::PointerDown, move |doc, ev| {
			if ev.button == PointerButton::Secondary
				&& let Some(row) = doc.item_index(body, ev.target)
			{
				callback(doc, row, Vec2::new(ev.x, ev.y));
			}
		});
	}
}

fn paint_sort(
	doc: &mut Document,
	headers: &[(NodeId, bool)],
	sorted: Option<(usize, SortDirection)>,
) {
	for (index, &(head, sortable)) in headers.iter().enumerate() {
		if !sortable {
			continue;
		}
		let on = sorted.is_some_and(|(col, _)| col == index);
		let up = sorted == Some((index, SortDirection::Ascending));
		doc.toggle_class(head, "on", on);
		doc.toggle_class(head, "up", up);
		doc.set_attr(
			head,
			"aria-sort",
			if !on {
				"none"
			} else if up {
				"ascending"
			} else {
				"descending"
			},
		);
	}
}

fn sync_header(doc: &mut Document, node: NodeId, col: &Column<'_>) {
	let header = doc.state_mut::<Header>(node).expect("mounted table header");
	let text = header.text;
	if header.class != col.class {
		let old = std::mem::replace(&mut header.class, col.class.to_owned());
		for class in old.split_ascii_whitespace() {
			doc.remove_class(node, class);
		}
		for class in col.class.split_ascii_whitespace() {
			doc.add_class(node, class);
		}
	}
	doc.set_text(text, col.label);
	doc.toggle_class(node, "table-column", col.sortable);
	apply_geometry(doc, node, col.geometry());
}

fn apply_geometry(doc: &mut Document, node: NodeId, geometry: ColumnGeometry) {
	use aiden_ui::css::Property;

	doc.toggle_class(node, "table-end", geometry.align == Align::End);
	let mut style = doc.style(node);
	if let Some(width) = geometry.width {
		style.set(Property::Width, width);
	} else {
		style.clear(Property::Width);
	}
	if geometry.width.is_some() || geometry.grow != 0.0 {
		style.set(Property::FlexGrow, geometry.grow);
	} else {
		style.clear(Property::FlexGrow);
	}
}

/// The semantic role of a cell in a read-only table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableCellRole {
	/// A body cell.
	Cell,
	/// A column header.
	ColumnHeader,
}

/// A read-only table frame with caller-owned headers, rows and chrome.
pub struct TableFrame {
	/// The table element.
	pub root: NodeId,
	/// The virtual row group.
	pub body: NodeId,
}

impl TableFrame {
	/// Appends a table and its row group, using the caller's styling classes.
	pub fn mount(doc: &mut Document, parent: NodeId, table_class: &str, body_class: &str) -> Self {
		let root = doc.create(Tag::Div);
		doc.add_class(root, table_class);
		doc.set_attr(root, "role", "table");
		doc.append(parent, root);
		let body = doc.create(Tag::Div);
		doc.add_class(body, body_class);
		doc.set_attr(body, "role", "rowgroup");
		doc.set_attr(body, "part", "body");
		doc.append(root, body);
		Self { root, body }
	}

	/// Creates a detached table row for caller-rendered content.
	pub fn row(doc: &mut Document, class: &str) -> NodeId {
		let row = doc.create(Tag::Div);
		doc.add_class(row, class);
		doc.set_attr(row, "role", "row");
		row
	}

	/// Creates a detached table cell or header for caller-rendered content.
	pub fn cell(doc: &mut Document, class: &str, role: TableCellRole) -> NodeId {
		let cell = doc.create(Tag::Div);
		doc.add_class(cell, class);
		doc.set_attr(cell, "role", match role {
			TableCellRole::Cell => "cell",
			TableCellRole::ColumnHeader => "columnheader",
		});
		cell
	}

	/// Finds the row under an event target and returns its stable key.
	pub fn hit_row(
		doc: &Document,
		body: NodeId,
		target: NodeId,
		row_class: &str,
		key_attr: &str,
	) -> Option<(NodeId, String)> {
		let row = doc
			.inclusive_ancestors(target)
			.take_while(|&node| node != body)
			.find(|&node| doc.has_class(node, row_class))?;
		let key = doc.attr(row, key_attr)?.text()?.into_owned();
		Some((row, key))
	}
}

/// How a row click changes a multi-row selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickMode {
	/// Toggle the clicked row.
	Toggle,
	/// Add the enabled rows between the anchor and the clicked row.
	Range,
}

/// Applies a row pick while retaining insertion order and skipping disabled
/// rows.
pub fn pick_row<K: Clone + Eq>(
	picked: &mut Vec<K>,
	anchor: &mut Option<K>,
	rows: &[(K, bool)],
	item: &K,
	mode: PickMode,
) {
	let at = |key: &K| rows.iter().position(|(row, _)| row == key);
	let span = anchor
		.as_ref()
		.filter(|_| mode == PickMode::Range)
		.and_then(at)
		.zip(at(item));
	match span {
		Some((a, b)) => {
			for (row, disabled) in &rows[a.min(b)..=a.max(b)] {
				if !disabled && !picked.contains(row) {
					picked.push(row.clone());
				}
			}
		},
		None => match picked.iter().position(|row| row == item) {
			Some(i) => {
				picked.remove(i);
			},
			None => picked.push(item.clone()),
		},
	}
	*anchor = Some(item.clone());
}

/// Chooses columns to fit, dropping lowest priority first and ties from the
/// right.
pub fn visible_columns(widths: &[f32], priorities: &[f64], available: f32) -> Vec<bool> {
	let mut shown = vec![true; widths.len()];
	let mut total: f32 = widths.iter().sum();
	let mut order: Vec<usize> = (0..widths.len()).collect();
	let priority = |i: usize| priorities.get(i).copied().unwrap_or(0.0);
	order.sort_by(|&a, &b| priority(a).total_cmp(&priority(b)).then(b.cmp(&a)));
	let mut left = widths.len();
	for i in order {
		if total <= available + 0.01 || left <= 1 {
			break;
		}
		shown[i] = false;
		total -= widths[i];
		left -= 1;
	}
	shown
}

/// Width needed to show a column, limiting growable columns to `floor`.
pub fn needed_width(natural: f32, grow: f64, floor: f32) -> f32 {
	if grow > 0.0 {
		natural.min(floor)
	} else {
		natural
	}
}

/// Sizes visible tracks, distributing spare space or overflow by grow weight.
pub fn track_widths(natural: &[f32], grow: &[f64], available: f32, floor: f32) -> Vec<f32> {
	let sum: f32 = natural.iter().sum();
	let spare = available - sum;
	let weight: f64 = grow.iter().sum();
	if spare < 0.0 && sum > 0.0 {
		let room: Vec<f32> = natural
			.iter()
			.zip(grow)
			.map(|(&w, &g)| if g > 0.0 { (w - floor).max(0.0) } else { 0.0 })
			.collect();
		let elastic: f32 = room.iter().sum();
		let taken = (-spare).min(elastic);
		let widths: Vec<f32> = natural
			.iter()
			.zip(&room)
			.map(|(&w, &r)| {
				if elastic > 0.0 {
					w - taken * r / elastic
				} else {
					w
				}
			})
			.collect();
		let rest = -spare - taken;
		let left: f32 = widths.iter().sum();
		return widths
			.iter()
			.map(|&w| {
				if rest > 0.0 && left > 0.0 {
					(w - rest * w / left).max(0.0)
				} else {
					w
				}
			})
			.collect();
	}
	natural
		.iter()
		.zip(grow)
		.map(|(&w, &g)| {
			if spare > 0.0 && weight > 0.0 {
				#[expect(clippy::cast_possible_truncation, reason = "a share in 0..=1")]
				let share = (g / weight) as f32;
				w + spare * share
			} else {
				w
			}
		})
		.collect()
}

/// Marks an app-rendered node as a selectable table row.
pub fn row(ui: &mut aiden_ui::Document, node: NodeId) {
	ui.set_attr(node, "role", "row");
	ui.set_attr(node, "aria-selected", "false");
}

/// Marks a table cell and applies its column's shared geometry.
pub fn cell(ui: &mut aiden_ui::Document, node: NodeId, geometry: ColumnGeometry) {
	ui.set_attr(node, "role", "gridcell");
	apply_geometry(ui, node, geometry);
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, NodeId, Sheet, Tag, css::Property};

	use super::{Align, Column, SortDirection, Table, TableProps};

	/// An outer component sheet, as a scoped app pane's (the profiler's), that
	/// reaches the table's exported parts through the host class the app puts
	/// on the grid.
	const PROBE: Sheet = aiden_ui::css! { "probe.css" =>
		.fl-table::part(scroller) { flex-grow: 2 }
		.fl-table::part(sort-icon) { opacity: 0.25 }
	};

	fn attr(doc: &Document, node: NodeId, name: &str) -> String {
		doc.attr(node, name)
			.and_then(|value| value.text())
			.map(|value| value.into_owned())
			.unwrap_or_default()
	}

	fn columns(sortable: bool) -> [Column<'static>; 1] {
		[Column { label: "name", class: "", width: None, grow: 1.0, align: Align::Start, sortable }]
	}

	fn sort_icon(doc: &Document, header: NodeId) -> Option<NodeId> {
		doc.children(header)
			.iter()
			.copied()
			.find(|&node| attr(doc, node, "part") == "sort-icon")
	}

	/// The node's computed numeric property after a restyle.
	fn number(doc: &mut Document, node: NodeId, property: Property) -> Option<f32> {
		let _ = doc.update(0.0);
		doc.node(node).style().computed.number(property)
	}

	/// A component host whose sheet styles the parts of a table mounted in it.
	fn probe_host(doc: &mut Document) -> NodeId {
		let body = doc.body();
		let outer = doc.create(Tag::Div);
		doc.append(body, outer);
		doc.attach_component_sheets(outer, "probe", &[PROBE]);
		outer
	}

	#[test]
	fn an_outer_sheet_styles_the_retained_tables_parts_across_a_patch() {
		let mut doc = Document::new();
		doc.set_viewport(320.0, 240.0, 1.0);
		let outer = probe_host(&mut doc);
		let cols = columns(true);
		let props =
			|sorted| TableProps { columns: &cols, stride: 20.0, row_count: 3, sorted, label: "Rows" };
		let root = doc.mount_component::<Table>(outer, props(None));
		doc.add_class(root, "fl-table");
		let (scroller, header) = {
			let table = doc
				.component_state::<Table>(root)
				.expect("the grid is the table host");
			(table.scroller, table.headers[0])
		};
		let glyph = sort_icon(&doc, header).expect("a sortable column exports its sort glyph");
		assert_eq!(
			number(&mut doc, scroller, Property::FlexGrow),
			Some(2.0),
			"the outer sheet reaches the scroller"
		);
		assert_eq!(
			number(&mut doc, glyph, Property::Opacity),
			Some(0.25),
			"the outer sheet reaches the sort glyph"
		);

		// A sort patch repaints the header in place: the exported nodes and the
		// outer sheet's reach into them survive.
		doc.patch_component::<Table>(root, props(Some((0, SortDirection::Ascending))));
		let (scroller_now, header_now) = {
			let table = doc
				.component_state::<Table>(root)
				.expect("the grid is the table host");
			(table.scroller, table.headers[0])
		};
		assert_eq!(scroller_now, scroller, "a sort patch keeps the scroller node");
		assert_eq!(sort_icon(&doc, header_now), Some(glyph), "a sort patch keeps the sort glyph");
		assert_eq!(attr(&doc, header_now, "aria-sort"), "ascending", "the patch took the new sort");
		assert_eq!(number(&mut doc, scroller, Property::FlexGrow), Some(2.0));
		assert_eq!(number(&mut doc, glyph, Property::Opacity), Some(0.25));
	}

	#[test]
	fn an_outer_sheet_reaches_the_pull_tables_scroller_and_sort_icon() {
		for with_callback in [false, true] {
			let mut doc = Document::new();
			doc.set_viewport(320.0, 240.0, 1.0);
			let outer = probe_host(&mut doc);
			let head = doc.create(Tag::Div);
			doc.append(outer, head);
			let scroller = doc.create(Tag::Div);
			doc.append(outer, scroller);
			let cols = columns(true);
			let table = if with_callback {
				Table::mount_pull_with(&mut doc, head, scroller, &cols, 20.0, |_, _, _| {})
			} else {
				Table::mount_pull(&mut doc, head, scroller, &cols, 20.0)
			};
			doc.add_class(table.root, "fl-table");
			let header = table.headers[0];
			let glyph = sort_icon(&doc, header).expect("a sortable column exports its sort glyph");
			assert_eq!(
				number(&mut doc, scroller, Property::FlexGrow),
				Some(2.0),
				"the outer sheet reaches the scroller"
			);
			assert_eq!(
				number(&mut doc, glyph, Property::Opacity),
				Some(0.25),
				"the outer sheet reaches the sort glyph"
			);

			// An update that rebuilds the sort direction repaints in place: the
			// exported nodes and the outer sheet's reach into them survive.
			table.set_sort(&mut doc, Some((0, SortDirection::Descending)));
			assert_eq!(attr(&doc, header, "aria-sort"), "descending", "the update took the sort");
			assert_eq!(sort_icon(&doc, header), Some(glyph), "the update keeps the sort glyph");
			assert_eq!(number(&mut doc, scroller, Property::FlexGrow), Some(2.0));
			assert_eq!(number(&mut doc, glyph, Property::Opacity), Some(0.25));
		}
	}
}
