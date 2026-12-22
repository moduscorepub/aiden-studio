//! The display format dialog (DB4S `ColumnDisplayFormatDialog`): a column
//! is shown (and filtered) through an SQL expression, one of DB4S's
//! presets or a custom one the database vets before it is used.

use aiden_db::sqlite::{
	format,
	ops::{Op, Reply},
};
use aiden_i18n::tr;
use aiden_kit::{
	Dialog, DialogHandle, DialogSize, FieldAction, FieldHandle, Select, SelectAction, SelectHandle,
	SelectOption, TextField, form,
};
use aiden_ui::Document;

use crate::view::Aiden;

/// The open dialog.
pub struct Editor {
	/// Grid column (≥ 1).
	col:    usize,
	/// The column's name.
	name:   String,
	/// The dialog.
	dialog: DialogHandle,
	/// The format choice.
	choice: SelectHandle<&'static str>,
	/// The expression.
	expr:   FieldHandle,
}

/// The choices in DB4S's order: Default, the presets, Custom.
fn options() -> Vec<SelectOption<&'static str>> {
	let mut v = vec![SelectOption::new(format::DEFAULT, format::default_label())];
	v.extend(
		format::PRESETS
			.iter()
			.map(|p| SelectOption::new(p.key, p.label())),
	);
	v.push(SelectOption::new(format::CUSTOM, format::custom_label()));
	v
}

/// Opens the dialog on grid column `col` (≥ 1) of block `id`'s current
/// table (DB4S `editDisplayFormat`).
pub fn open(app: &mut Aiden, id: u64, col: usize) {
	let Some(view) = app.stage.registered::<crate::view::sqlite::SqliteView>(id) else {
		return;
	};
	let Some((name, table)) = super::tab(view).and_then(|tab| {
		let name = col
			.checked_sub(1)
			.and_then(|i| tab.query.columns.get(i))
			.cloned()?;
		Some((name, tab.table.clone()))
	}) else {
		return;
	};
	let root = view.root;
	let stored = super::super::block_of(&app.session, id)
		.and_then(|b| b.project.settings(&table))
		.and_then(|s| s.display_formats.get(&col).cloned())
		.unwrap_or_default();
	let shown = format::recognize(&name, &stored);
	close(app, id);
	let dialog = Dialog::new(tr!(
		"sqlite.browse_display.display_format_of_name",
		name = aiden_i18n::Arg::display(&(name))
	))
	.subtitle(tr!(
		"sqlite.browse_display.value_cells_show_and_filters_match_the",
		value = aiden_i18n::Arg::display(&(table.name))
	))
	.icon(aiden_studio_icons::Icon::Type)
	.size(DialogSize::Md)
	.primary(tr!("sqlite.browse_display.apply"), move |doc: &mut Document| {
		crate::view::defer(doc, move |app| apply(app, id));
	})
	.cancel(tr!("sqlite.browse_display.cancel"))
	.on_close(move |doc: &mut Document| {
		crate::view::defer(doc, move |app| {
			if let Some(view) = app
				.stage
				.registered_mut::<crate::view::sqlite::SqliteView>(id)
			{
				view.browse.columns.display = None;
			}
		});
	})
	.open(&mut app.ui, root);
	let ui = &mut app.ui;
	let rows = form::section(ui, dialog.body, None);
	let row = form::row(ui, rows, &tr!("sqlite.browse_display.format"));
	let choice = Select::<&'static str>::default()
		.label(tr!("sqlite.browse_display.display_format"))
		.options(options())
		.value(shown.key)
		.mount_in(ui, row.control);
	ui.on_action::<SelectAction>(choice.root(), move |doc, _| {
		if let Some(key) = choice.value(doc) {
			crate::view::defer(doc, move |app| chose(app, id, key));
		}
		true
	});
	let row = form::stack(ui, rows, &tr!("sqlite.browse_display.expression"));
	let expr = TextField::<()>::default()
		.mono(true)
		.label(tr!("sqlite.browse_display.expression"))
		.value(shown.expr)
		.render(ui, row.control);
	ui.on_action::<FieldAction>(expr.root, move |doc, act| {
		if matches!(act, FieldAction::Input(_)) {
			crate::view::defer(doc, move |app| typed(app, id));
		}
		true
	});
	ui.set_attr(expr.input, "spellcheck", "false");
	form::help(ui, dialog.body, &tr!("sqlite.browse_display.a_custom_format_must_apply_a_function"));
	dialog.focus_first(ui);
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	{
		view.browse.columns.display = Some(Editor { col, name, dialog, choice, expr });
	}
}

/// Closes the dialog without applying.
pub fn close(app: &mut Aiden, id: u64) {
	if let Some(e) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.browse.columns.display.take())
	{
		e.dialog.close(&mut app.ui);
	}
}

/// A choice puts its expression in the field (DB4S `updateSqlCode`).
fn chose(app: &mut Aiden, id: u64, key: &str) {
	let Some(e) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.browse.columns.display.as_ref())
	else {
		return;
	};
	if let Some(expr) = format::expr_for(key, &e.name) {
		e.expr.set_value(&mut app.ui, &expr);
	}
	e.dialog.set_error(&mut app.ui, None);
}

/// Typing makes the choice Custom (DB4S `setCustom`).
fn typed(app: &mut Aiden, id: u64) {
	let Some(e) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.browse.columns.display.as_ref())
	else {
		return;
	};
	if e.choice.value(&app.ui) != Some(format::CUSTOM) {
		e.choice.set_value(&mut app.ui, Some(format::CUSTOM));
	}
	e.dialog.set_error(&mut app.ui, None);
}

/// Types `expr` as a custom expression and applies it (scripts).
pub fn type_custom(app: &mut Aiden, id: u64, expr: &str) {
	let Some(e) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(|v| v.browse.columns.display.as_ref())
	else {
		return;
	};
	e.expr.set_value(&mut app.ui, expr);
	typed(app, id);
	apply(app, id);
}

/// Apply: Default clears the format, a preset is stored as is, a custom
/// expression first runs against the table (DB4S `accept`).
fn apply(app: &mut Aiden, id: u64) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::sqlite::SqliteView>(id)
	else {
		return;
	};
	let Some(table) = super::tab(view).map(|t| t.table.clone()) else {
		return;
	};
	let Some(e) = view.browse.columns.display.as_ref() else {
		return;
	};
	let key = e.choice.value(&app.ui).unwrap_or(format::DEFAULT);
	let expr = e.expr.value(&app.ui);
	let (col, name, dialog) = (e.col, e.name.clone(), e.dialog);
	if key != format::CUSTOM {
		let stored = if key == format::DEFAULT {
			String::new()
		} else {
			expr
		};
		store(app, id, col, &stored);
		return;
	}
	dialog.set_busy(&mut app.ui, true);
	let op = Op::CheckFormat { table, column: name, expr: expr.clone() };
	super::columns::submit(view, op, move |app: &mut Aiden, reply| {
		dialog.set_busy(&mut app.ui, false);
		let message = match reply {
			Reply::Text(Ok(_)) => return store(app, id, col, &expr),
			Reply::Text(Err(message)) => message,
			other => {
				tr!("sqlite.browse_display.unexpected_reply_other", other = format!("{:?}", other))
			},
		};
		dialog.set_error(&mut app.ui, Some(&message));
		dialog.shake(&mut app.ui);
	});
}

/// Stores `expr` (empty: Default) as grid column `col`'s display format
/// and closes the dialog.
fn store(app: &mut Aiden, id: u64, col: usize, expr: &str) {
	let Some(table) = app
		.stage
		.registered::<crate::view::sqlite::SqliteView>(id)
		.and_then(super::tab)
		.map(|t| t.table.clone())
	else {
		return;
	};
	app.session.update_sqlite_project(id, |p| {
		let s = p.settings_mut(&table);
		if expr.is_empty() {
			s.display_formats.remove(&col);
		} else {
			s.display_formats.insert(col, expr.to_owned());
		}
	});
	close(app, id);
	super::requery(app, id);
	let detail = if expr.is_empty() {
		String::from("default")
	} else {
		expr.to_owned()
	};
	aiden_kit::toast_level(
		&mut app.ui,
		aiden_kit::ToastLevel::Success,
		&tr!("sqlite.browse_display.set_display_format"),
		&detail,
	);
}
