//! The grid's input: document handlers wired at mount ([`wire`]) borrow the
//! grid from its root node and its model from its source ([`run`]), decide
//! at once (what a key edits, whether a drop is taken) and turn pointer,
//! key, focus and drag input into selection changes, edits and
//! [`GridEvent`]s emitted from the root.

use aiden_math::Vec2;
use aiden_ui::{Document, DropOp, Event, EventKind, Key, NodeId, PointerButton};

use super::{
	EditStart, Grid, GridEvent, GridModel, GridNode, HEADER_HEIGHT, MenuTarget, Pos, Step,
	geom::{HitX, MIN_WIDTH},
	nav_for, step,
};
use crate::components::SelectMode;

/// Auto-scroll tick while a drag selection is past an edge, in ms.
const TICK_MS: f64 = 30.0;

/// Most px an auto-scroll tick moves.
const TICK_MAX: f32 = 80.0;

/// Runs `f` on grid `root`'s state, document and model (nothing when it is
/// gone or its source is disconnected), then emits what it queued from the
/// root, in order.
pub(super) fn run(
	doc: &mut Document,
	root: NodeId,
	f: impl FnOnce(&mut Grid, &mut Document, &dyn GridModel),
) {
	let mut out = Vec::new();
	super::lend(doc, root, |grid, doc, model| {
		f(grid, doc, model);
		out = std::mem::take(&mut grid.outbox);
	});
	for event in out {
		doc.emit(root, event);
	}
}

/// [`run`] for input that reads no data (presses, focus, the editor's own
/// text): it works while the source is disconnected too, so a blur still
/// commits the open editor.
fn run_bare(doc: &mut Document, root: NodeId, f: impl FnOnce(&mut Grid, &mut Document)) {
	let Some(mut node) = doc.take_state::<GridNode>(root) else {
		return;
	};
	f(&mut node.grid, doc);
	let out = std::mem::take(&mut node.grid.outbox);
	doc.set_state(root, node);
	for event in out {
		doc.emit(root, event);
	}
}

/// Subscribes the grid's elements to their input.
pub(super) fn wire(ui: &mut Document, grid: &Grid) {
	let (root, scroller) = (grid.root, grid.scroller);
	ui.on_event(scroller, EventKind::Scroll, move |doc, _| {
		run(doc, root, |g, doc, m| g.sync(doc, m));
	});
	ui.on_event(scroller, EventKind::PointerDown, move |doc, ev| {
		run_bare(doc, root, |g, doc| g.press(doc, ev));
	});
	ui.on_event(scroller, EventKind::PointerMove, move |doc, ev| {
		run(doc, root, |g, doc, m| g.pointer_move(doc, m, ev));
	});
	ui.on_event(scroller, EventKind::PointerUp, move |doc, _| {
		run_bare(doc, root, |g, _| g.release());
	});
	ui.on_event(scroller, EventKind::PointerCancel, move |doc, _| {
		run_bare(doc, root, |g, _| g.release());
	});
	ui.on_event(scroller, EventKind::Click, move |doc, ev| {
		run_bare(doc, root, |g, doc| g.click(doc, ev));
	});
	ui.on_event(scroller, EventKind::DblClick, move |doc, ev| {
		run(doc, root, |g, doc, m| g.double_click(doc, m, ev));
	});
	ui.on_event(scroller, EventKind::DragOver, move |doc, ev| {
		run(doc, root, |g, doc, m| g.drag_over(doc, m, ev));
	});
	ui.on_event(scroller, EventKind::DragLeave, move |doc, _| {
		run_bare(doc, root, |g, doc| {
			if g.drop.take().is_some() {
				g.mark(doc);
			}
		});
	});
	ui.on_event(scroller, EventKind::Drop, move |doc, ev| {
		run(doc, root, |g, doc, m| g.dropped(doc, m, ev));
	});
	ui.on_event(root, EventKind::KeyDown, move |doc, ev| {
		run(doc, root, |g, doc, m| g.on_key(doc, m, ev));
	});
	for kind in [EventKind::FocusIn, EventKind::FocusOut] {
		ui.on_event(root, kind, move |doc, _| {
			run_bare(doc, root, |g, doc| {
				let f = doc.focused();
				let focused = f == Some(g.root) || f.is_some() && f == g.editor.field;
				doc.toggle_class(g.root, "focused", focused);
			});
		});
	}
	for field in [grid.editor.input, grid.editor.area] {
		ui.on_event(field, EventKind::KeyDown, move |doc, ev| {
			run(doc, root, |g, doc, m| g.editor_key(doc, m, ev));
		});
		ui.on_event(field, EventKind::Input, move |doc, _| {
			run_bare(doc, root, |g, doc| g.editor_grew(doc, field));
		});
		ui.on_event(field, EventKind::Blur, move |doc, _| {
			run_bare(doc, root, |g, doc| {
				if g.editor.field == Some(field) {
					g.finish(doc);
				}
			});
		});
	}
}

/// What a viewport point hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
	/// The corner (select all).
	Corner,
	/// Shown position `p`'s header label; `edge` when on its right edge.
	Header { col: usize, edge: bool },
	/// The extra row (app content, ignored).
	Extra,
	/// Row `row`'s number.
	Number(usize),
	/// A body cell.
	Cell(Pos),
	/// Nothing (past the columns, the scrollbars).
	None,
}

impl Grid {
	/// Grid-local coordinates of viewport point (`x`, `y`), in the grid's
	/// px (window px over its zoom).
	fn local(&self, ui: &mut Document, x: f32, y: f32) -> Vec2 {
		let r = ui.rect(self.scroller).raw();
		let z = self.zoom(ui);
		Vec2::new((x - r.x) / z, (y - r.y) / z)
	}

	/// Use the same mapped item positions as the rendered rows, including
	/// when an ancestor clips the scroller or the table exceeds MAX_EXTENT.
	fn row_at(&self, ui: &Document, ly: f32) -> Option<usize> {
		let scroll = ui.node(self.scroller).scroll.y;
		ui.item_at(self.items, (ly - self.head_height()).mul_add(self.zoom(ui), scroll))
	}

	/// What grid-local point `[lx, ly]` hits.
	fn zone(&self, ui: &Document, p: Vec2) -> Zone {
		let (lx, ly) = (p.x, p.y);
		let (Vec2 { x: left, .. }, Vec2 { x: cw, y: ch }) = self.viewport(ui);
		if lx < 0.0 || ly < 0.0 || lx >= cw || ly >= ch {
			return Zone::None;
		}
		let head = self.head_height();
		if ly < HEADER_HEIGHT {
			if let Some(p) = self.columns.edge(lx, left) {
				return Zone::Header { col: self.columns.shown[p], edge: true };
			}
			return match self.columns.hit(lx, left) {
				HitX::Head => Zone::Corner,
				HitX::Col(p) => Zone::Header { col: self.columns.shown[p], edge: false },
				HitX::Past => Zone::None,
			};
		}
		if ly < head {
			return Zone::Extra;
		}
		let Some(row) = self.row_at(ui, ly) else {
			return Zone::None;
		};
		match self.columns.hit(lx, left) {
			HitX::Head => Zone::Number(row),
			HitX::Col(p) => Zone::Cell(Pos::new(row, self.columns.shown[p])),
			HitX::Past => Zone::None,
		}
	}

	/// The columns a resize of `col` applies to: every fully selected
	/// shown column when `col` is one of them (as table browsers do), else
	/// `col`.
	fn resize_set(&self, col: usize) -> Vec<usize> {
		let full = self.sel.full_columns(self.rows);
		if self.rows > 0 && full.iter().any(|r| r.contains(&col)) {
			full
				.into_iter()
				.flatten()
				.filter(|&c| self.columns.pos_exact(c).is_some())
				.collect()
		} else {
			vec![col]
		}
	}

	/// A press: selection, drags, resizes and context menus.
	fn press(&mut self, ui: &mut Document, ev: &mut Event) {
		self.resized = false;
		if self.in_app_content(ui, ev.target) {
			if ui
				.inclusive_ancestors(ev.target)
				.any(|n| n == self.editor.slot)
			{
				ev.keep_focus();
			}
			return;
		}
		let primary = ev.button == PointerButton::Primary;
		if !primary && ev.button != PointerButton::Secondary {
			return;
		}
		// ⌃-click is the secondary click on a Mac.
		let menu = !primary || ev.mods.secondary && !ev.mods.shift && !ev.mods.primary;
		let local = self.local(ui, ev.x, ev.y);
		self.pointer = Vec2::new(ev.x, ev.y);
		let mode = SelectMode::of(ev.mods);
		let (x, y) = (ev.x, ev.y);
		match self.zone(ui, local) {
			Zone::Header { col, edge: true } if !menu => {
				let cols = self.resize_set(col);
				self.drag = Some(super::Drag::Resize { col, cols, x0: x, w0: self.width(col) });
				ui.set_pointer_capture(self.scroller);
			},
			Zone::Header { col, .. } if menu => {
				self
					.outbox
					.push(GridEvent::Menu { target: MenuTarget::Header(col), x, y });
			},
			Zone::Corner if menu => {
				self
					.outbox
					.push(GridEvent::Menu { target: MenuTarget::Corner, x, y });
			},
			Zone::Corner => {
				self.select_all(ui);
				self.outbox.push(GridEvent::Selection);
			},
			Zone::Number(row) if menu => {
				if !self
					.sel
					.full_rows(self.cols)
					.iter()
					.any(|r| r.contains(&row))
				{
					self.select_rows(ui, row, SelectMode::Replace);
					self.outbox.push(GridEvent::Selection);
				}
				self
					.outbox
					.push(GridEvent::Menu { target: MenuTarget::RowHeader(row), x, y });
			},
			Zone::Number(row) => {
				self.select_rows(ui, row, mode);
				self.drag = Some(super::Drag::Rows);
				ui.set_pointer_capture(self.scroller);
				self.outbox.push(GridEvent::Selection);
			},
			Zone::Cell(p) if menu => {
				if !self.sel.contains(p.row, p.col) {
					self.select(ui, p, SelectMode::Replace);
					self.outbox.push(GridEvent::Selection);
				}
				self
					.outbox
					.push(GridEvent::Menu { target: MenuTarget::Cell(p), x, y });
			},
			Zone::Cell(p) if ev.mods.shift && (ev.mods.primary || ev.mods.secondary) => {
				self
					.outbox
					.push(GridEvent::ModClick { row: p.row, col: p.col, mods: ev.mods });
			},
			Zone::Cell(p) => {
				self.select(ui, p, mode);
				self.drag = Some(super::Drag::Cells);
				ui.set_pointer_capture(self.scroller);
				self.outbox.push(GridEvent::Selection);
			},
			Zone::Header { .. } | Zone::Extra | Zone::None => {},
		}
	}

	/// Whether `node` is app content inside the grid (extra-row slots,
	/// the editor and its slot), which handles its own input.
	fn in_app_content(&self, ui: &Document, node: NodeId) -> bool {
		let ed = &self.editor;
		ui.inclusive_ancestors(node)
			.any(|n| n == ed.input || n == ed.area || n == ed.slot || self.slots.contains(&n))
	}

	/// Pointer moves: resize or extend the dragged selection.
	fn pointer_move(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &Event) {
		let Some(drag) = &self.drag else {
			return;
		};
		self.pointer = Vec2::new(ev.x, ev.y);
		if let super::Drag::Resize { cols, x0, w0, .. } = drag {
			let w = (w0 + (ev.x - x0) / self.zoom(ui)).max(MIN_WIDTH);
			for c in cols.clone() {
				self.set_width(c, w);
			}
			self.sync(ui, model);
			return;
		}
		if self.extend_drag(ui) {
			self.mark(ui);
		}
		self.auto_scroll(ui);
	}

	/// Extends the dragged selection to the cell under the last pointer
	/// position, clamped into the body. Returns whether marks changed.
	pub(super) fn extend_drag(&mut self, ui: &mut Document) -> bool {
		let rows_drag = matches!(self.drag, Some(super::Drag::Rows));
		let (_, Vec2 { x: cw, y: ch }) = self.viewport(ui);
		let Vec2 { x: lx, y: ly } = self.local(ui, self.pointer.x, self.pointer.y);
		let head = self.head_height();
		let lx = lx.clamp(self.columns.head, (cw - 1.0).max(self.columns.head));
		let ly = ly.clamp(head, (ch - 1.0).max(head));
		let p = match self.zone(ui, Vec2::new(lx, ly)) {
			Zone::Cell(p) => p,
			Zone::Number(row) => Pos::new(row, self.columns.shown.first().copied().unwrap_or(0)),
			_ => {
				// Past the last column: the last shown one.
				let (Some(row), Some(&col)) = (self.row_at(ui, ly), self.columns.shown.last()) else {
					return false;
				};
				Pos::new(row, col)
			},
		};
		let before = self.sel.clone();
		if rows_drag {
			self.sel.rows(
				p.row,
				before.cursor().map_or(p.col, |c| c.col),
				self.cols,
				SelectMode::Extend,
			);
		} else {
			self.sel.extend(p);
		}
		let changed = self.sel != before;
		if changed {
			self.outbox.push(GridEvent::Selection);
		}
		changed
	}

	/// How far past the body's edges the drag pointer is, `[dx, dy]` (0
	/// inside).
	fn overshoot(&self, ui: &mut Document) -> Vec2 {
		let (_, Vec2 { x: cw, y: ch }) = self.viewport(ui);
		let Vec2 { x: lx, y: ly } = self.local(ui, self.pointer.x, self.pointer.y);
		let head = self.head_height();
		let past = |v: f32, lo: f32, hi: f32| {
			if v < lo {
				v - lo
			} else if v > hi {
				v - hi
			} else {
				0.0
			}
		};
		let dx = if matches!(self.drag, Some(super::Drag::Rows)) {
			0.0
		} else {
			past(lx, self.columns.sticky(), cw)
		};
		Vec2::new(dx, past(ly, head, ch))
	}

	/// Starts auto-scrolling while the drag pointer is past an edge.
	fn auto_scroll(&mut self, ui: &mut Document) {
		if self.ticking || self.overshoot(ui) == Vec2::ZERO {
			return;
		}
		self.ticking = true;
		let root = self.root;
		ui.after_for(root, TICK_MS, move |doc| run(doc, root, |g, doc, m| g.tick(doc, m)));
	}

	/// One auto-scroll step: scroll toward the pointer, extend, go on.
	fn tick(&mut self, ui: &mut Document, model: &dyn GridModel) {
		self.ticking = false;
		if !matches!(self.drag, Some(super::Drag::Cells | super::Drag::Rows)) {
			return;
		}
		let Vec2 { x: dx, y: dy } = self.overshoot(ui);
		if dx == 0.0 && dy == 0.0 {
			return;
		}
		let (Vec2 { x: left, y: top }, _) = self.viewport(ui);
		let step = |d: f32| (d * 0.5).clamp(-TICK_MAX, TICK_MAX);
		let z = self.zoom(ui);
		ui.scroll_to(
			self.scroller,
			(left + step(dx)) * z,
			(top + step(dy)) * z,
			aiden_ui::ScrollBehavior::Auto,
		);
		self.sync_drag(ui, model);
		self.auto_scroll(ui);
	}

	/// The press ended: a resize reports its widths.
	fn release(&mut self) {
		if let Some(super::Drag::Resize { col, cols, w0, .. }) = self.drag.take() {
			self.resized = true;
			if self.width(col) != w0 {
				let widths = cols.into_iter().map(|c| (c, self.width(c))).collect();
				self.outbox.push(GridEvent::Resized(widths));
			}
		}
	}

	/// A click on a header label is the app's (sort, select).
	fn click(&mut self, ui: &mut Document, ev: &Event) {
		if std::mem::take(&mut self.resized)
			|| ev.button != PointerButton::Primary
			|| ev.mods.secondary && !ev.mods.shift && !ev.mods.primary
		{
			return;
		}
		if self.in_app_content(ui, ev.target) {
			return;
		}
		let local = self.local(ui, ev.x, ev.y);
		if let Zone::Header { col, edge: false } = self.zone(ui, local) {
			self
				.outbox
				.push(GridEvent::HeaderClick { col, mods: ev.mods });
		}
	}

	/// Double-click: a header edge fits its columns, a cell edits.
	fn double_click(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &Event) {
		if ev.button != PointerButton::Primary || self.in_app_content(ui, ev.target) {
			return;
		}
		let local = self.local(ui, ev.x, ev.y);
		match self.zone(ui, local) {
			Zone::Header { col, edge: true } => {
				let cols = self.resize_set(col);
				let widths = self.fit(ui, model, &cols, None);
				self.outbox.push(GridEvent::Resized(widths));
			},
			Zone::Cell(p) if !ev.mods.shift && !ev.mods.primary && self.activate => {
				self.finish(ui);
				self
					.outbox
					.push(GridEvent::Activated { row: p.row, col: p.col });
			},
			Zone::Cell(p) if !ev.mods.shift && !ev.mods.primary => self.start_edit(ui, model, p, None),
			_ => {},
		}
	}

	/// Opens an editor on `p` and reports how (an open editor commits
	/// first).
	fn start_edit(
		&mut self,
		ui: &mut Document,
		model: &dyn GridModel,
		p: Pos,
		initial: Option<String>,
	) {
		self.finish(ui);
		let (row, col) = (p.row, p.col);
		let event = match self.edit(ui, model, p, initial.as_deref()) {
			EditStart::Opened { input, slot } => GridEvent::EditOpened { row, col, input, slot },
			EditStart::Custom => GridEvent::EditRequested { row, col, initial },
			EditStart::Denied => GridEvent::Denied { row, col },
		};
		self.outbox.push(event);
	}

	/// Commits the open editor, reporting it.
	fn finish(&mut self, ui: &mut Document) {
		if let Some((p, text)) = self.commit(ui) {
			self
				.outbox
				.push(GridEvent::Commit { row: p.row, col: p.col, text });
			self
				.outbox
				.push(GridEvent::EditClosed { row: p.row, col: p.col });
		}
	}

	/// Moves the current cell to `p` (⇧: extending), revealed.
	fn go(&mut self, ui: &mut Document, model: &dyn GridModel, p: Pos, extend: bool) {
		if extend {
			self.sel.extend(p);
		} else {
			self.sel.select(p);
		}
		self.reveal_selection(ui, model, p);
		self.outbox.push(GridEvent::Selection);
	}

	/// The current cell, or the first one.
	fn here(&self) -> Option<Pos> {
		self.sel.cursor().or_else(|| {
			let col = *self.columns.shown.first()?;
			(self.rows > 0).then_some(Pos::new(0, col))
		})
	}

	/// Keys on the focused grid (see the module's table).
	fn on_key(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &mut Event) {
		if ev.target != self.root {
			return;
		}
		let Some(key) = ev.key else {
			return;
		};
		let mods = ev.mods;
		// ⌥Tab / ⌥⇧Tab leave the grid (Tab moves between its cells): the next
		// or previous control, as Tab would move outside it (within its
		// dialog's modal band or focus boundary).
		if key == Key::Tab && mods.alt && !mods.primary && !mods.secondary {
			ui.tab_focus(!mods.shift);
			ev.prevent();
			ev.stop();
			return;
		}
		let Some(here) = self.here() else {
			return;
		};
		if let Some((nav, extend)) = nav_for(&key, mods) {
			let page = self.row_geom(ui).page();
			match step(here, nav, self.rows, &self.columns.shown, page) {
				Some(Step::To(p)) => self.go(ui, model, p, extend),
				Some(Step::PastEnd) => self.outbox.push(GridEvent::TabPastEnd),
				None => return,
			}
			ev.prevent();
			ev.stop();
			return;
		}
		let plain = !mods.primary && !mods.secondary && !mods.alt;
		// ⌘A / Ctrl+A on any layout: a non-Latin letter reads as its US key.
		let select_all = ev
			.key_press()
			.is_some_and(|p| p.latin_key() == Key::Char('a'));
		match key {
			Key::Enter if plain && !mods.shift => self.start_edit(ui, model, here, None),
			Key::Escape if plain => {
				if self.sel.is_single() || self.sel.is_empty() {
					return;
				}
				self.sel.collapse();
				self.mark(ui);
				self.outbox.push(GridEvent::Selection);
			},
			Key::Char(_)
				if select_all && (mods.primary || mods.secondary) && !mods.shift && !mods.alt =>
			{
				self.select_all(ui);
				self.outbox.push(GridEvent::Selection);
			},
			Key::Space if mods.secondary && !mods.shift && !mods.primary => {
				self.select_columns(ui, here.col, SelectMode::Replace);
				self.outbox.push(GridEvent::Selection);
			},
			Key::Space if mods.shift && !mods.secondary && !mods.primary => {
				self.select_rows(ui, here.row, SelectMode::Replace);
				self.outbox.push(GridEvent::Selection);
			},
			Key::Space if plain => self.start_edit(ui, model, here, Some(" ".to_owned())),
			Key::Char(c) if !mods.primary && !mods.secondary && !c.is_control() => {
				let text: String = if mods.shift {
					c.to_uppercase().collect()
				} else {
					c.to_string()
				};
				self.start_edit(ui, model, here, Some(text));
			},
			_ => return,
		}
		ev.prevent();
		ev.stop();
	}

	/// Keys in the inline editor: ⏎ commits, Tab commits and moves, Esc
	/// cancels.
	fn editor_key(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &mut Event) {
		let Some(key) = ev.key else {
			return;
		};
		let Some(at) = self.editor.pos else {
			return;
		};
		let m = ev.mods;
		match key {
			Key::Enter if !m.shift && !m.alt && !m.primary && !m.secondary => self.finish(ui),
			Key::Escape => {
				if let Some(p) = self.cancel(ui) {
					self
						.outbox
						.push(GridEvent::EditClosed { row: p.row, col: p.col });
				}
			},
			Key::Tab if !m.primary && !m.secondary && !m.alt => {
				self.finish(ui);
				let nav = if m.shift {
					super::Nav::Prev
				} else {
					super::Nav::Next
				};
				match step(at, nav, self.rows, &self.columns.shown, 1) {
					Some(Step::To(p)) => self.go(ui, model, p, false),
					Some(Step::PastEnd) => self.outbox.push(GridEvent::TabPastEnd),
					None => {},
				}
			},
			_ => return,
		}
		ev.prevent();
		ev.stop();
	}

	/// The multi-line editor grows with its lines.
	fn editor_grew(&mut self, ui: &mut Document, field: NodeId) {
		if field != self.editor.area || self.editor.field != Some(field) {
			return;
		}
		let lines = ui.input_value(field).lines().count().max(1);
		if lines != self.editor.lines {
			self.editor.lines = lines;
			self.place_editor(ui);
		}
	}

	/// The body cell under a drag at viewport (`x`, `y`) when the model
	/// takes drops there.
	fn drop_cell(&self, ui: &mut Document, model: &dyn GridModel, x: f32, y: f32) -> Option<Pos> {
		let local = self.local(ui, x, y);
		match self.zone(ui, local) {
			Zone::Cell(p) if model.accepts_drop(p.row, p.col) => Some(p),
			_ => None,
		}
	}

	/// A drag hovers: accept (and highlight) cells the model takes.
	fn drag_over(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &mut Event) {
		let at = self.drop_cell(ui, model, ev.x, ev.y);
		if at.is_some() {
			ev.set_drop_operation(Some(DropOp::Copy));
		}
		if at != self.drop {
			self.drop = at;
			self.mark(ui);
		}
	}

	/// A drop on an accepting cell is the app's.
	fn dropped(&mut self, ui: &mut Document, model: &dyn GridModel, ev: &mut Event) {
		let at = self.drop_cell(ui, model, ev.x, ev.y);
		self.drop = None;
		self.mark(ui);
		// Only an accepting cell takes the payload; elsewhere it bubbles on
		// intact to the parent's drop handler.
		let Some(p) = at else {
			return;
		};
		if let Some(data) = ev.data.take() {
			self
				.outbox
				.push(GridEvent::Drop { row: p.row, col: p.col, data });
			ev.prevent();
			ev.stop();
		}
	}
}
