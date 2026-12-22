//! Aiden's side of the kit data grid: the conventions every SQLite grid
//! shares — a Browse Data tab's, the Execute SQL results', a dialog's
//! preview — and the presentation inputs their sources read.
//!
//! Each grid reads its area's canonical rows through a [`GridSource`] (the
//! rows themselves are never copied) and reports to its area through the
//! [`GridEvent`] actions of its own root.

use std::{cell::RefCell, rc::Rc};

use aiden_kit::grid::{CellStyle, GridEvent, GridHandle, GridPolicy, GridSource};
use aiden_ui::{Document, NodeId};

use super::{browse::model::Display, phone::Tint};
use crate::{settings::sqlite::SqliteSettings, view::Aiden};

/// DB4S's grid conventions: a table's first look caps each column at 300 px.
pub const POLICY: GridPolicy = GridPolicy { autofit_cap: Some(300.0) };

/// How a block's cells read and look, shared by its grids' sources: the
/// settings' display and colors, the phone's tint of unwritten edits and
/// whether the connection takes writes. The block's sync keeps the look
/// current; the access follows each change of the connection's phase or
/// status at once ([`super::SqliteView::set_status`]). It is the only
/// copy.
#[derive(Default)]
pub struct Presentation {
	/// How cells read.
	pub display:  Display,
	/// Settings colors: regular, NULL, binary, formatted.
	pub colors:   [Option<CellStyle>; 4],
	/// The phone's tint of cells with unwritten edits.
	pub tint:     Option<Tint>,
	/// The connection takes writes ([`super::SqliteView::writable`]), as
	/// of its last phase or status change.
	pub writable: bool,
}

impl Presentation {
	/// Follows `settings`' display; whether it changed.
	pub fn follow(&mut self, settings: &SqliteSettings) -> bool {
		if self.display.matches(settings) {
			return false;
		}
		self.display = Display::of(settings);
		true
	}
}

/// A block's [`Presentation`], shared with its grids.
pub type SharedLook = Rc<RefCell<Presentation>>;

/// A grid under `parent` reading `source`, on [`POLICY`]; `on_event`
/// receives what it reports, in order.
pub fn mount(
	ui: &mut Document,
	parent: NodeId,
	source: GridSource,
	on_event: impl Fn(&mut Aiden, &GridEvent) + 'static,
) -> GridHandle {
	let grid = GridHandle::mount(ui, parent, source);
	// Grid owns its cells, header slots and editor, including recycled rows.
	ui.attach_component_sheets(grid.root(), aiden_kit::grid::GRID_HOST, [
		&super::SHEET,
		&super::BROWSE,
		&super::COLUMNS,
		&super::PHONE,
		&super::QUERY,
	]);
	if let Some(g) = grid.get_mut(ui) {
		g.set_policy(POLICY);
	}
	let on_event = Rc::new(on_event);
	ui.on_action::<GridEvent>(grid.root(), move |doc, event| {
		let on_event = Rc::clone(&on_event);
		let event = event.clone();
		crate::view::defer(doc, move |app| on_event(app, &event));
		true
	});
	grid
}
