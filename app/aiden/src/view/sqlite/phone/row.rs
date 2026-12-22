//! The row page (new on the phone): the record as label/value pairs with
//! PK and FK marks, over the grid. A value opens the cell editor sheet; a
//! foreign key's link pushes the referenced row; ⌃ ⌄ step through the rows
//! in the grid's order. The pill: Duplicate · Filter like this · Delete
//! (instant, with Undo: nothing is written until Write). + Record pushes it
//! empty, with Insert.

use std::collections::HashMap;

use aiden_db::sqlite::{
	ObjectId, Value, ident,
	ops::{Op, Reply, Ticket},
	schema::Affinity,
};
use aiden_i18n::tr;
use aiden_kit::{MenuItem, SelectMode, grid::Pos};
use aiden_ui::{Document, NodeId, PointerButton, RetainedComponent, Tag, ui};
use aiden_studio_icons::Icon;

use super::{
	super::{
		SqliteView,
		browse::{self, columns, edit, filters, model::RowCount, records},
		cell::{CellRef, Source},
	},
	DRAFT_ROW, Draft, Jump, RowLevel,
};
use crate::view::{
	Aiden,
	block_pill::{self, Act, Pill},
	menus, phone_sheet,
	touch::{self, Haptic},
};

/// The row page.
pub struct RowPage {
	/// `.sqp-row` (`RowPagePane` root).
	pub root: NodeId,
	/// Its action pill.
	pub pill: Pill,
	/// Which pill it offers: a new record's (Insert) or a record's.
	new:      Option<bool>,
	/// The referenced rows' names a foreign key's link shows, by table,
	/// referenced column and key literal: the label column's value, `None`
	/// when the row has none (the link names its key).
	names:    HashMap<RowName, Option<String>>,
	/// The name lookups in flight.
	asked:    Vec<(Ticket, RowName)>,
}

/// A referenced row: its table, the referenced column and the key's SQL
/// literal.
type RowName = (ObjectId, String, String);

impl RowPage {
	/// Lands the referenced rows' names from `inbox`; whether any did (the
	/// page draws again).
	pub fn poll(&mut self, inbox: &mut super::super::Inbox) -> bool {
		let mut landed = false;
		let mut i = 0;
		while i < self.asked.len() {
			if let Some(reply) = inbox.take_ticket(self.asked[i].0) {
				let (_, key) = self.asked.swap_remove(i);
				let name = match reply {
					Reply::Value(Ok(v)) if !v.is_null() => {
						Some(v.text().chars().take(60).collect::<String>())
							.filter(|t| !t.trim().is_empty())
					},
					_ => None,
				};
				self.names.insert(key, name);
				landed = true;
			} else {
				i += 1;
			}
		}
		landed
	}
}

#[derive(Clone, PartialEq, Eq)]
struct RowFieldItem {
	idx:       usize,
	name:      String,
	pk:        bool,
	has_fk:    bool,
	marks:     Option<String>,
	value:     String,
	null:      bool,
	pending:   bool,
	fk_button: Option<(String, String)>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct RowPageProps {
	on:         bool,
	title:      String,
	sub:        String,
	disable_up: bool,
	disable_dn: bool,
	count_text: String,
	error:      String,
	fields:     Vec<RowFieldItem>,
}

#[derive(Clone)]
enum RowPageAct {
	Step(isize),
	CopySql,
	ClickField(String),
	FieldMenu { name: String, x: f32, y: f32 },
	FollowFk(usize),
}

struct RowPagePane;

impl RetainedComponent for RowPagePane {
	type Action = RowPageAct;
	type Props<'a> = RowPageProps;
	type State = (RowPageProps, bool);

	fn mount(doc: &mut Document, parent: NodeId, props: Self::Props<'_>) -> (NodeId, Self::State) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "sqp-page");
		doc.add_class(root, "sqp-row");
		doc.set_attr(root, "aria-label", tr!("sqlite.phone_row.record"));
		doc.append(parent, root);
		(root, (props, true))
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut Self::State, props: Self::Props<'_>) {
		if state.0 != props {
			state.0 = props;
			state.1 = true;
		}
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut Self::State) {
		if !state.1 {
			return;
		}
		state.1 = false;
		let p = &state.0;
		ui!(patch doc, root =>
			<div class="sqp-page sqp-row" class:on={p.on} aria-label={tr!("sqlite.phone_row.record")}>
				<div class="sqp-head">
					<span class="sqp-hb-w"/>
					<div class="sqp-ht-w">
						<div class="sqp-ht" role="heading" aria-level="2">{p.title.clone()}</div>
						<div class="sqp-hs">{p.sub.clone()}</div>
					</div>
					<span class="sqp-hb-w end">
						<button class="sqp-hb tp-press tp-btn" type="button"
							aria-label={tr!("sqlite.phone_row.previous_row")}
							disabled={p.disable_up}
							on:click={move |doc, _| doc.emit(root, RowPageAct::Step(-1))}><i:chev-up/></button>
						<button class="sqp-hb tp-press tp-btn" type="button"
							aria-label={tr!("sqlite.phone_row.next_row")}
							disabled={p.disable_dn}
							on:click={move |doc, _| doc.emit(root, RowPageAct::Step(1))}><i:chev/></button>
					</span>
				</div>
				<div class="sqp-scroll">
					<div class="sqp-sec-h row">
						<span>{p.count_text.clone()}</span>
						<button class="sqp-link tp-press" type="button"
							on:click={move |doc, _| doc.emit(root, RowPageAct::CopySql)}>{tr!("sqlite.phone_row.copy_as_sql")}</button>
					</div>
					<div class="sqp-group sqp-fields" role="list">
						for (f, i, name) in p.fields.iter().map(|f| (f, f.idx, f.name.clone())), key = f.name.clone() {
							<div class="sqp-field tp-press" class:warn={f.pending} role="listitem" tabindex="0" data-key={f.name.as_str()}
								on:click={RowPageAct::ClickField(f.name.clone())}
								on:pointerdown={move |doc, ev| {
									if ev.button == PointerButton::Secondary {
										ev.prevent();
										ev.stop();
										doc.emit(root, RowPageAct::FieldMenu { name: name.clone(), x: ev.x, y: ev.y });
									}
								}}>
								<div class="sqp-flbl">
									if f.pk {
										<span class="sqp-mark pk"><i:key/></span>
									} else if f.has_fk {
										<span class="sqp-mark fk"><i:link/></span>
									}
									<span class="nm">{f.name.clone()}</span>
									if f.pk {
										<span class="sqp-pk">"PK"</span>
									}
									if let Some(marks) = &f.marks {
										<span class="sqp-ftype">{marks.clone()}</span>
									}
								</div>
								<div class="sqp-fline">
									<div class="sqp-fval" class:null={f.null}>{f.value.clone()}</div>
									<span class="sqp-fend">
										if let Some((label, table_name)) = &f.fk_button {
											<button class="sqp-fk tp-press" type="button"
												aria-label={tr!(
													"sqlite.phone_row.open_label_in_value",
													label = aiden_i18n::Arg::display(label),
													value = aiden_i18n::Arg::display(table_name)
												)}
												on:click={move |doc, ev| {
													ev.stop();
													doc.emit(root, RowPageAct::FollowFk(i));
												}}>
												<span>{label.clone()}</span><i:chev-r/>
											</button>
										}
									</span>
								</div>
							</div>
						}
					</div>
					<div class="sqp-err" class:on={!p.error.is_empty()} role="alert">{p.error.clone()}</div>
				</div>
			</div>
		);
	}
}

/// Mounts block `id`'s row page into the Browse area `parent`.
pub fn mount(ui: &mut Document, parent: NodeId, id: u64) -> RowPage {
	let root = ui.mount_component::<RowPagePane>(parent, RowPageProps::default());
	ui.on_action(root, move |doc, act: &RowPageAct| {
		let act = act.clone();
		crate::view::defer(doc, move |app| match act {
			RowPageAct::Step(dir) => step(app, id, dir),
			RowPageAct::CopySql => copy_sql(app, id),
			RowPageAct::ClickField(name) => {
				edit_field(app, id, &name);
			},
			RowPageAct::FieldMenu { name, x, y } => {
				super::lifted(app);
				field_menu(app, id, &name, x, y);
			},
			RowPageAct::FollowFk(i) => follow_fk(app, id, i),
		});
		true
	});
	let pill = block_pill::mount(ui, root);
	RowPage { root, pill, new: None, names: HashMap::new(), asked: Vec::new() }
}

/// Brings the page up to date with the top row level.
pub fn sync(ui: &mut Document, view: &mut SqliteView) {
	let id = view.id;
	let root = view.phone.row.root;
	let Some(level) = view.phone.rows.last().cloned() else {
		view.phone.row.names.clear();
		view.phone.row.asked.clear();
		ui.patch_component::<RowPagePane>(root, RowPageProps::default());
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	if view.phone.row.new != Some(level.new) {
		view.phone.row.new = Some(level.new);
		block_pill::set(ui, view.phone.row.pill, acts(id, level.new));
	}
	let (title, sub) = if level.new {
		(
			tr!("sqlite.phone_row.new_record").into_owned(),
			tr!(
				"sqlite.phone_row.value_not_inserted_yet",
				value = aiden_i18n::Arg::display(&(tab.table.name))
			),
		)
	} else {
		let rowid = tab
			.model
			.lead(level.row, 0)
			.map_or_default(|v| v.text().into_owned());
		let of = match tab.model.count() {
			RowCount::Complete(n) | RowCount::Partial(n) => browse::thousands(n),
			RowCount::Unknown => String::from("…"),
		};
		(
			title_of(&tab, level.row),
			tr!(
				"sqlite.phone_row.rowid_rowid_value_of_of",
				rowid = aiden_i18n::Arg::display(&(rowid)),
				value = aiden_i18n::Arg::display(&(level.row + 1)),
				of = aiden_i18n::Arg::display(&(of))
			),
		)
	};
	let last = tab.model.rows().saturating_sub(1);
	let disable_up = level.new || level.row == 0 || level.jump.is_some();
	let disable_dn = level.new || level.row >= last || level.jump.is_some();
	let n = tab.meta.columns.len();
	let count_text = tr!(
		"sqlite.phone_row.n_column_value",
		n = aiden_i18n::Arg::display(&n),
		value = aiden_i18n::Arg::display(&(if n == 1 { "" } else { "s" }))
	);
	let error = view
		.phone
		.draft
		.as_ref()
		.and_then(|d| d.error.clone())
		.unwrap_or_default();
	let table = view.schema.table(&tab.table);
	let mut lookups: Vec<RowName> = Vec::new();
	let mut fields = Vec::with_capacity(tab.meta.columns.len());
	for (i, meta) in tab.meta.columns.iter().enumerate() {
		let value = if level.new {
			view
				.phone
				.draft
				.as_ref()
				.and_then(|d| d.values.get(i).cloned().flatten())
		} else {
			tab.model.value(level.row, i).cloned()
		};
		let field = table.and_then(|t| t.fields.iter().find(|f| f.name == meta.name));
		let mut marks = Vec::new();
		if let Some(f) = field.filter(|f| !f.ty.is_empty()) {
			marks.push(f.ty.to_uppercase());
		}
		if meta.not_null {
			marks.push(String::from("NOT NULL"));
		}
		let key = tab.model.lead(level.row, 0);
		#[expect(
			clippy::suspicious_operation_groupings,
			reason = "an edit's column is matched against this field's name, not the edit's table"
		)]
		let pending = !level.new
			&& key.is_some_and(|k| {
				view
					.phone
					.edits
					.list
					.iter()
					.any(|e| e.table == tab.table && e.column == meta.name && e.key == *k)
			});
		let (text, null) = match &value {
			None if level.new => (String::from("default"), true),
			None => (String::from("…"), true),
			Some(Value::Null) => (String::from("NULL"), true),
			Some(Value::Blob(b)) => (format!("{} bytes", b.len()), true),
			Some(v) => (v.text().chars().take(400).collect(), false),
		};
		let fk_button = if let Some((ref_table, ref_col)) =
			meta.fk.clone().filter(|_| !level.new && !null)
			&& let Some(v) = &value
		{
			let key = (ref_table.clone(), ref_col, ident::literal(v));
			let label = match view.phone.row.names.get(&key) {
				Some(Some(name)) => name.clone(),
				found => {
					if found.is_none() && !view.phone.row.asked.iter().any(|(_, k)| *k == key) {
						lookups.push(key);
					}
					format!("{} {}", ref_table.name, v.text())
				},
			};
			Some((label, ref_table.name))
		} else {
			None
		};
		fields.push(RowFieldItem {
			idx: i,
			name: meta.name.clone(),
			pk: meta.pk,
			has_fk: meta.fk.is_some(),
			marks: (!marks.is_empty()).then(|| marks.join(" · ")),
			value: text,
			null,
			pending,
			fk_button,
		});
	}
	drop(tab);
	ui.patch_component::<RowPagePane>(root, RowPageProps {
		on: true,
		title,
		sub,
		disable_up,
		disable_dn,
		count_text,
		error,
		fields,
	});
	for key in lookups {
		ask_name(view, key);
	}
}

/// Asks for referenced row `key`'s name: its table's label column (the
/// first text column, as the phone pins it). A table without one names
/// the row by its key, unasked.
fn ask_name(view: &mut SqliteView, key: RowName) {
	let label = view
		.schema
		.table(&key.0)
		.and_then(|t| t.fields.iter().find(|f| f.affinity() == Affinity::Text))
		.map(|f| f.name.clone());
	let (Some(label), Some(db)) = (label, view.db.as_deref()) else {
		view.phone.row.names.insert(key, None);
		return;
	};
	let sql = format!(
		"SELECT {} FROM {} WHERE {} = {} LIMIT 1",
		ident::quote(&label),
		key.0.sql(),
		ident::quote(&key.1),
		key.2
	);
	let ticket = db.submit(Op::Value { sql });
	view.phone.row.asked.push((ticket, key));
}

/// The pill: Duplicate · Filter like this · Delete, or a new record's
/// Cancel · **Insert**.
fn acts(id: u64, new: bool) -> Vec<Act> {
	if new {
		return vec![
			Act::new(tr!("sqlite.phone_row.cancel"))
				.key("cancel")
				.on_click(move |doc| crate::view::defer(doc, move |app| super::phone_pop(app, id, 1))),
			Act::new(tr!("sqlite.phone_row.insert"))
				.icon(Icon::Plus)
				.primary()
				.key("insert")
				.on_click(move |doc| crate::view::defer(doc, move |app| insert(app, id))),
		];
	}
	vec![
		Act::new(tr!("sqlite.phone_row.duplicate"))
			.icon(Icon::Copy)
			.key("duplicate")
			.on_click(move |doc| crate::view::defer(doc, move |app| duplicate(app, id))),
		Act::new(tr!("sqlite.phone_row.filter_like_this"))
			.icon(Icon::Funnel)
			.key("filter")
			.on_click(move |doc| crate::view::defer(doc, move |app| filter_like(app, id))),
		Act::new(tr!("sqlite.phone_row.delete"))
			.icon(Icon::Trash)
			.bare()
			.key("delete")
			.on_click(move |doc| crate::view::defer(doc, move |app| delete(app, id))),
	]
}

/// The record's name: its pinned (first text) value, else its rowid.
fn title_of(tab: &browse::Tab, row: usize) -> String {
	let text = super::pinned(&tab.meta)
		.and_then(|col| tab.model.value(row, col - 1))
		.filter(|v| !v.is_null())
		.map(|v| v.text().chars().take(60).collect::<String>());
	text.unwrap_or_else(|| {
		tr!(
			"sqlite.phone_row.row_value",
			value = aiden_i18n::Arg::display(
				&(tab
					.model
					.lead(row, 0)
					.map_or_default(|v| v.text().into_owned()))
			)
		)
	})
}

/// Selects grid row `row` (the record ops act on the selection).
fn select(app: &mut Aiden, id: u64, row: usize) {
	browse::with_current(app, id, |grid, ui, _| {
		let col = grid.current().map_or(1, |p| p.col.max(1));
		grid.select(ui, Pos::new(row, col), SelectMode::Replace);
	});
}

/// Pushes the row page of grid row `row` (`jump`: a foreign key's).
pub fn push(app: &mut Aiden, id: u64, row: usize, jump: Option<Jump>) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return;
	};
	let title = view.browse.tab().map_or_default(|t| title_of(&t, row));
	view
		.phone
		.rows
		.push(RowLevel { row, title, jump, new: false });
	let root = view.phone.row.root;
	select(app, id, row);
	super::push_in(&mut app.ui, root);
	app.render();
}

/// + Record: the row page of a new record, its values waiting for Insert.
pub fn push_new(app: &mut Aiden, id: u64) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
		.filter(|v| v.writable())
	else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	view.phone.draft = Some(Draft {
		table:  tab.table.clone(),
		values: vec![None; tab.meta.columns.len()],
		error:  None,
	});
	drop(tab);
	view.phone.rows.push(RowLevel {
		row:   DRAFT_ROW,
		title: tr!("sqlite.phone_row.new_record").into_owned(),
		jump:  None,
		new:   true,
	});
	let root = view.phone.row.root;
	super::push_in(&mut app.ui, root);
	app.render();
}

/// After a pop: the grid keeps the row the page showed in view.
pub fn restore(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	if !view.phone.rows.is_empty() {
		return;
	}
	let Some(p) = view
		.browse
		.tab()
		.and_then(|t| t.grid.get(&app.ui)?.current())
	else {
		return;
	};
	browse::with_current(app, id, |grid, ui, model| {
		grid.scroll_to(ui, model, p, false);
	});
}

/// ⌃ ⌄: the previous or next row in the grid's order.
fn step(app: &mut Aiden, id: u64, by: isize) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return;
	};
	let rows = view.browse.tab().map_or(0, |t| t.model.rows());
	let Some(level) = view
		.phone
		.rows
		.last_mut()
		.filter(|l| !l.new && l.jump.is_none())
	else {
		return;
	};
	let Some(row) = level.row.checked_add_signed(by).filter(|&r| r < rows) else {
		return;
	};
	level.row = row;
	if let Some(t) = view.browse.tab() {
		level.title = title_of(&t, row);
	}
	select(app, id, row);
	touch::haptic(app, Haptic::Selection);
	app.render();
}

/// The cell editor on field `name` of the top row page; whether it has
/// one.
pub fn edit_field(app: &mut Aiden, id: u64, name: &str) -> bool {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return false;
	};
	let Some(level) = view.phone.rows.last().cloned() else {
		return false;
	};
	let Some(tab) = view.browse.tab() else {
		return false;
	};
	let Some(i) = tab.meta.columns.iter().position(|c| c.name == name) else {
		return false;
	};
	let meta = &tab.meta.columns[i];
	let cell = if level.new {
		CellRef {
			source:   Source::Browse,
			table:    Some(tab.table.clone()),
			row:      DRAFT_ROW,
			column:   i,
			name:     meta.name.clone(),
			key:      Value::Null,
			value:    view
				.phone
				.draft
				.as_ref()
				.and_then(|d| d.values.get(i).cloned().flatten())
				.unwrap_or(Value::Null),
			editable: !meta.generated,
		}
	} else {
		let Some(key) = tab.model.lead(level.row, 0).cloned() else {
			return false;
		};
		CellRef {
			source: Source::Browse,
			table: Some(tab.table.clone()),
			row: level.row,
			column: i,
			name: meta.name.clone(),
			key,
			value: tab.model.value(level.row, i).cloned().unwrap_or_default(),
			editable: view.writable()
				&& tab.meta.editable
				&& !meta.generated
				&& !tab.query.formats.contains_key(&meta.name),
		}
	};
	let ty = view
		.schema
		.table(&tab.table)
		.and_then(|t| t.fields.iter().find(|f| f.name == name))
		.map(|f| f.ty.to_uppercase())
		.filter(|t| !t.is_empty());
	let mut sub: Vec<String> = ty.into_iter().collect();
	if meta.not_null {
		sub.push(String::from("NOT NULL"));
	}
	sub.push(tab.table.name.clone());
	if !level.new {
		sub.push(tr!(
			"sqlite.phone_row.rowid_value",
			value = aiden_i18n::Arg::display(&(cell.key.text()))
		));
	}
	let sub = sub.join(" · ");
	drop(tab);
	if !level.new && level.jump.is_none() {
		select(app, id, level.row);
	}
	super::sheets::open_cell(app, id, cell, sub);
	true
}

/// Writes `text` into field `name` of the top row page as typed for its
/// column (scenarios); whether it has one.
#[cfg(native)]
pub fn set_field(app: &mut Aiden, id: u64, name: &str, text: &str) -> bool {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return false;
	};
	let Some(level) = view.phone.rows.last().cloned() else {
		return false;
	};
	let Some(i) = view
		.browse
		.tab()
		.and_then(|t| t.meta.columns.iter().position(|c| c.name == name))
	else {
		return false;
	};
	if level.new {
		if let Some(slot) = view.phone.draft.as_mut().and_then(|d| d.values.get_mut(i)) {
			*slot = Some(Value::Text(text.to_owned()));
		}
	} else {
		edit::commit(app, id, level.row, i + 1, text);
	}
	app.render();
	true
}

/// A foreign key's link on field `i`: the referenced row, through a Data
/// Browser tab filtered to it.
fn follow_fk(app: &mut Aiden, id: u64, i: usize) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(level) = view.phone.rows.last() else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	let Some((table, column)) = tab.meta.columns.get(i).and_then(|c| c.fk.clone()) else {
		return;
	};
	let Some(value) = tab
		.model
		.value(level.row, i)
		.cloned()
		.filter(|v| !v.is_null())
	else {
		return;
	};
	drop(tab);
	let from = view.browse.current;
	let title = view
		.phone
		.row
		.names
		.get(&(table.clone(), column.clone(), ident::literal(&value)))
		.cloned()
		.flatten()
		.unwrap_or_else(|| table.name.clone());
	let before = super::super::block_of(&app.session, id)
		.and_then(|b| b.project.settings(&table))
		.and_then(|s| s.filters.get(&column).cloned());
	let filter = format!("={}", value.text());
	app.session.update_sqlite_project(id, |p| {
		p.settings_mut(&table)
			.filters
			.insert(column.clone(), filter.clone());
	});
	browse::new_tab(app, id, Some(table.clone()));
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return;
	};
	view.phone.rows.push(RowLevel {
		row: 0,
		title,
		jump: Some(Jump { from, table, column, before }),
		new: false,
	});
	let root = view.phone.row.root;
	super::push_in(&mut app.ui, root);
	app.render();
}

/// A value's long-press menu: Edit, Copy, Set to NULL, Use as filter (no
/// Edit or Set to NULL where the value can't change).
fn field_menu(app: &mut Aiden, id: u64, name: &str, x: f32, y: f32) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(level) = view.phone.rows.last().filter(|l| !l.new) else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	let Some(i) = tab.meta.columns.iter().position(|c| c.name == name) else {
		return;
	};
	let value = tab.model.value(level.row, i).cloned().unwrap_or_default();
	let can = view.writable() && tab.meta.editable && !tab.meta.columns[i].generated;
	drop(tab);
	let row = level.row;
	let n1 = name.to_owned();
	let v1 = value.text().into_owned();
	let filter_text = match &value {
		Value::Null => String::from("=NULL"),
		v => format!("={}", v.text()),
	};
	let edit_row = MenuItem::new(tr!("sqlite.phone_row.edit"))
		.lead(Icon::Pen)
		.on_click(move |doc: &mut Document| {
			let n1 = n1.clone();
			crate::view::defer(doc, move |app| {
				edit_field(app, id, &n1);
			});
		});
	let copy_row = MenuItem::new(tr!("sqlite.phone_row.copy"))
		.lead(Icon::Copy)
		.on_click(move |doc: &mut Document| {
			doc.copy(v1.clone());
		});
	let null_row = MenuItem::new(tr!("sqlite.phone_row.set_to_null"))
		.lead(Icon::SlashCircle)
		.on_click(move |doc: &mut Document| {
			crate::view::defer(doc, move |app| {
				if let Some(key) = app
					.stage
					.registered::<crate::view::sqlite::SqliteView>(id)
					.and_then(|v| v.browse.tab())
					.and_then(|t| t.model.lead(row, 0).cloned())
				{
					edit::write_cell(app, id, row, i + 1, &key, Value::Null);
				}
			});
		});
	let filter_row = MenuItem::new(tr!("sqlite.phone_row.use_as_filter"))
		.lead(Icon::Funnel)
		.on_click(move |doc: &mut Document| {
			let text = filter_text.clone();
			crate::view::defer(doc, move |app| {
				super::sheets::open_filter(app, id, Some(i + 1), Some(text));
			});
		});
	let items = if can {
		vec![MenuItem::section(name.to_owned()), edit_row, copy_row, null_row, filter_row]
	} else {
		vec![MenuItem::section(name.to_owned()), copy_row, filter_row]
	};
	menus::open_at(app, x, y, items);
}

/// Copy as SQL: the record as an `INSERT`.
fn copy_sql(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(level) = view.phone.rows.last().filter(|l| !l.new) else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	let names: Vec<String> = tab
		.meta
		.columns
		.iter()
		.map(|c| ident::quote(&c.name))
		.collect();
	let values: Vec<String> = (0..tab.meta.columns.len())
		.map(|i| {
			tab.model
				.value(level.row, i)
				.map_or_else(|| String::from("NULL"), ident::literal)
		})
		.collect();
	let sql = format!(
		"INSERT INTO {} ({}) VALUES ({});",
		ident::quote(&tab.table.name),
		names.join(", "),
		values.join(", ")
	);
	app.ui.copy(sql);
	aiden_kit::toast_level(
		&mut app.ui,
		aiden_kit::ToastLevel::Success,
		&tr!("sqlite.phone_row.copied_as_sql"),
		"",
	);
}

/// Duplicate: a copy of the record (pending until Write).
fn duplicate(app: &mut Aiden, id: u64) {
	let Some(row) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.phone.rows.last())
		.map(|l| l.row)
	else {
		return;
	};
	select(app, id, row);
	records::duplicate(app, id);
	touch::haptic(app, Haptic::Light);
}

/// Filter like this: the filter sheet on the record's name, set to it.
fn filter_like(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some(level) = view.phone.rows.last() else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	let col = super::pinned(&tab.meta).unwrap_or(1);
	let text = match tab.model.value(level.row, col - 1) {
		Some(Value::Null) | None => String::from("=NULL"),
		Some(v) => format!("={}", v.text()),
	};
	drop(tab);
	super::sheets::open_filter(app, id, Some(col), Some(text));
}

/// Delete: at once, with Undo (nothing is written until Write).
fn delete(app: &mut Aiden, id: u64) {
	let Some(row) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.filter(|v| v.writable())
		.and_then(|v| v.phone.rows.last())
		.map(|l| l.row)
	else {
		return;
	};
	select(app, id, row);
	records::delete(app, id);
	super::phone_pop(app, id, 1);
	touch::haptic(app, Haptic::Light);
	phone_sheet::undo_toast(app, &tr!("sqlite.phone_row.deleted_a_record"), move |app| {
		super::super::undo(app, id);
	});
}

/// Insert: the new record's values go in (pending until Write); SQLite's
/// refusal stays under the fields.
fn insert(app: &mut Aiden, id: u64) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return;
	};
	let Some(draft) = view.phone.draft.clone() else {
		return;
	};
	let Some(tab) = view.browse.tab() else {
		return;
	};
	let set: Vec<(String, String)> = tab
		.meta
		.columns
		.iter()
		.zip(&draft.values)
		.filter_map(|(c, v)| Some((ident::quote(&c.name), ident::literal(v.as_ref()?))))
		.collect();
	drop(tab);
	let table = ident::quote(&draft.table.name);
	let sql = if set.is_empty() {
		format!("INSERT INTO {table} DEFAULT VALUES;")
	} else {
		let (names, values): (Vec<String>, Vec<String>) = set.into_iter().unzip();
		format!("INSERT INTO {table} ({}) VALUES ({});", names.join(", "), values.join(", "))
	};
	let oid = draft.table;
	columns::submit(view, Op::Insert { sql }, move |app: &mut Aiden, reply: Reply| {
		let failed = match reply {
			Reply::Landed(landed) => landed.result.err(),
			other => {
				Some(tr!("sqlite.phone_row.unexpected_reply_other", other = format!("{:?}", other)))
			},
		};
		let Some(view) = app
			.stage
			.registered_mut::<crate::view::sqlite::SqliteView>(id)
		else {
			return;
		};
		match failed {
			None => {
				view.submit("", true, Op::Refresh { schema: false });
				super::noted_change(view, &oid, tr!("sqlite.phone_row.inserted_a_record"));
				super::phone_pop(app, id, 1);
				touch::haptic(app, Haptic::Light);
			},
			Some(message) => {
				if let Some(d) = view.phone.draft.as_mut() {
					d.error = Some(message);
				}
				touch::haptic(app, Haptic::Error);
				app.render();
			},
		}
	});
	app.render();
}

/// Grid column `col`'s filter text (a filter chip's sheet).
pub fn filter_text(app: &Aiden, id: u64, col: usize) -> Option<String> {
	let name = filters::column_name(app, id, col)?;
	app.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.browse.tab())
		.and_then(|t| t.settings.filters.get(&name).cloned())
}
