//! The grid driven like a user would: pointer and key input through the
//! document, observed through events, the selection and what is mounted.
#![expect(clippy::single_range_in_vec_init, reason = "lists of one range are the expected values")]

use std::{
	borrow::Cow,
	cell::{Cell as Counter, RefCell},
	ops::Range,
	rc::Rc,
};

use aiden_math::Vec2;
use aiden_ui::{
	Document, DragData, DragKinds, DragOps, DropOp, InputEvent, Key, Modifiers, NodeId, Pointer,
	PointerButton, ScrollBehavior,
};

use super::{
	Cell, CellKind, CellRange, EditMode, Grid, GridEvent, GridHandle, GridModel, Header, MenuTarget,
	Pos,
};

/// A synthetic table: `r{row}c{col}` cells, rows outside `loaded` not yet
/// loaded, column 2 numbers, column 3 read-only, edits stored; row `wide`
/// of column 0 holds [`WIDE`].
struct Model {
	rows:         usize,
	cols:         usize,
	loaded:       Range<usize>,
	wide:         Option<usize>,
	cell_reads:   RefCell<Vec<(usize, usize)>>,
	header_reads: Counter<usize>,
}

/// The text of [`Model::wide`]'s cell, longer than any other.
const WIDE: &str = "the one cell wider than all the rest of its column";

impl GridModel for Model {
	fn rows(&self) -> usize {
		self.rows
	}

	fn columns(&self) -> usize {
		self.cols
	}

	fn header(&self, col: usize) -> Header<'_> {
		self.header_reads.set(self.header_reads.get() + 1);
		Header::new(format!("col {col}"))
	}

	fn cell(&self, row: usize, col: usize) -> Cell<'_> {
		self.cell_reads.borrow_mut().push((row, col));
		let kind = if col == 2 {
			CellKind::Number
		} else {
			CellKind::Plain
		};
		if !self.loaded.contains(&row) {
			return Cell::loading(kind);
		}
		if col == 0 && self.wide == Some(row) {
			return Cell::new(Cow::Borrowed(WIDE), kind);
		}
		Cell::new(Cow::Owned(format!("r{row}c{col}")), kind)
	}

	fn edit_mode(&self, _: usize, col: usize) -> EditMode {
		if col == 3 {
			EditMode::ReadOnly
		} else {
			EditMode::Text
		}
	}

	fn accepts_drop(&self, _: usize, col: usize) -> bool {
		col != 3
	}
}

/// A source whose data can be away for a while (a result set being
/// replaced) and come back.
struct Flaky {
	model: Rc<RefCell<Model>>,
	away:  Counter<bool>,
}

impl super::GridData for Flaky {
	fn with_model(&self, f: &mut dyn FnMut(&dyn GridModel)) -> bool {
		!self.away.get() && self.model.with_model(f)
	}
}

/// A source whose data went away (a closed result set).
struct Gone;

impl super::GridData for Gone {
	fn with_model(&self, _: &mut dyn FnMut(&dyn GridModel)) -> bool {
		false
	}
}

struct App {
	ui:    Document,
	grid:  Option<GridHandle>,
	/// The grid's source: the test changes it between calls.
	model: Rc<RefCell<Model>>,
	/// What the grid reported, but the rows it asked for.
	log:   Rc<RefCell<Vec<GridEvent>>>,
	/// The rows it asked for ([`GridEvent::Need`]).
	needs: Rc<RefCell<Vec<Range<usize>>>>,
	/// The rows and columns a horizontal change painted
	/// ([`GridEvent::Shown`]).
	shown: Rc<RefCell<Vec<(Range<usize>, Range<usize>)>>>,
}

impl App {
	fn handle(&self) -> GridHandle {
		self.grid.expect("mounted")
	}

	/// The grid's state on its root.
	fn grid(&mut self) -> &mut Grid {
		let grid = self.handle();
		grid.get_mut(&mut self.ui).expect("mounted")
	}

	/// Calls `f` with the grid, the document and the model, as the app does.
	fn with<R>(&mut self, f: impl FnOnce(&mut Grid, &mut Document, &dyn GridModel) -> R) -> R {
		let grid = self.handle();
		grid.with(&mut self.ui, f).expect("connected")
	}

	/// Lays out (the engine asks the grid for its rows), then runs the
	/// post-layout effects and delivers the grid's actions, as a frame does.
	fn frame(&mut self) {
		self.ui.update(0.0);
		self.ui.run_callbacks();
		self.effects();
		self.ui.update(0.0);
		self.deliver();
	}

	/// One host refresh: its update, then its callbacks (a paced fill's
	/// next band), then the actions.
	fn refresh_once(&mut self) {
		self.ui.update(0.0);
		self.ui.run_callbacks();
		self.deliver();
	}

	/// A host frame's layout end: post-layout effects, then the actions.
	fn effects(&mut self) {
		self.ui.begin_layout_batch();
		self.ui.update(self.ui.now);
		self.ui.finish_layout(|_| {});
	}

	/// Hands the app what the grid emitted since.
	fn deliver(&mut self) {
		self.ui.drain_work();
	}

	/// Refreshes the grid against the model and lays out.
	fn refresh(&mut self) {
		self.with(|grid, ui, model| grid.refresh(ui, model));
		self.frame();
	}

	/// The rows mounted.
	fn mounted(&self) -> Range<usize> {
		let items = self.handle().get(&self.ui).expect("mounted").items();
		self.ui.mounted_items(items)
	}

	/// Viewport center of the element showing `p`.
	fn center(&mut self, p: Pos) -> Vec2 {
		self.frame();
		let node = self.grid().cell_node(p).expect("cell mounted");
		let r = self.ui.rect(node).raw();
		r.center()
	}

	fn input(&mut self, event: InputEvent) {
		self.ui.handle_input(event);
		self.ui.dispatch_pending();
		self.frame();
	}

	fn press(&mut self, point: Vec2, button: PointerButton, mods: Modifiers, clicks: u32) {
		let (x, y) = (point.x, point.y);
		let pointer = Pointer::MOUSE;
		self.input(InputEvent::PointerDown { x, y, button, clicks, pointer, mods });
		self.input(InputEvent::PointerUp { x, y, button, pointer, mods });
	}

	fn click(&mut self, at: Vec2, mods: Modifiers) {
		self.press(at, PointerButton::Primary, mods, 1);
	}

	fn key(&mut self, key: Key, mods: Modifiers) {
		self.input(InputEvent::KeyDown { key, mods, repeat: false, physical: Default::default() });
	}

	fn focused(&self) -> Option<NodeId> {
		self.ui.focused()
	}
}

const NONE: Modifiers = Modifiers {
	shift:     false,
	secondary: false,
	alt:       false,
	primary:   false,
	alt_right: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const META: Modifiers = Modifiers { primary: true, ..NONE };

/// A 600×300 grid over `rows` × `cols` with `loaded` rows loaded.
fn mount(rows: usize, cols: usize, loaded: Range<usize>) -> App {
	let log = Rc::new(RefCell::new(Vec::new()));
	let needs = Rc::new(RefCell::new(Vec::new()));
	let shown = Rc::new(RefCell::new(Vec::new()));
	let mut app = App {
		ui:    Document::new(),
		grid:  None,
		model: Rc::new(RefCell::new(Model {
			rows,
			cols,
			loaded,
			wide: None,
			cell_reads: RefCell::default(),
			header_reads: Counter::default(),
		})),
		log:   Rc::clone(&log),
		needs: Rc::clone(&needs),
		shown: Rc::clone(&shown),
	};
	let errors = app
		.ui
		.add_sheet("grid.css", include_str!("../../../styles/grid.css"));
	assert!(errors.is_empty(), "{errors:?}");
	// kit's theme.css reset.
	let errors = app
		.ui
		.add_sheet("reset.css", "*,*::before,*::after{box-sizing:border-box}");
	assert!(errors.is_empty(), "{errors:?}");
	app.ui.set_viewport(600.0, 300.0, 1.0);
	let body = app.ui.body();
	app.ui.set_style(body, "margin:0");
	let grid = GridHandle::mount(&mut app.ui, body, app.model.clone());
	app.ui
		.set_style(grid.root(), "position:absolute;left:0;top:0;width:600px;height:300px");
	app.ui.on_action::<GridEvent>(grid.root(), move |_, event| {
		match event {
			GridEvent::Need(rows) => needs.borrow_mut().push(rows.clone()),
			GridEvent::Shown { rows, cols } => shown.borrow_mut().push((rows.clone(), cols.clone())),
			event => log.borrow_mut().push(event.clone()),
		}
		true
	});
	app.grid = Some(grid);
	app.ui.update(0.0);
	app.refresh();
	app
}

#[test]
fn a_million_rows_mount_only_the_view_and_ask_for_their_pages() {
	let mut app = mount(1_000_000, 200, 0..100);
	// 300 px of view: ~11 rows plus overscan; ~5 columns plus overscan.
	let mounted = app.mounted();
	assert!(!mounted.is_empty() && mounted.len() < 40, "{mounted:?} rows mounted");
	assert!(app.grid().ring_cols() < 12, "{} columns mounted", app.grid().ring_cols());
	let items = app.grid().items();
	let wanted = app.ui.wanted_items(items);
	assert_eq!(app.needs.borrow().last(), Some(&wanted));
	let node = app.grid().cell_node(Pos::new(3, 1)).expect("mounted");
	assert_eq!(app.ui.text_content(node), "r3c1");

	// Jump to the far corner: the last row and column mount, unloaded rows
	// show skeletons, and the app hears which rows to load.
	app.with(|grid, ui, model| grid.scroll_to(ui, model, Pos::new(999_999, 199), false));
	app.frame();
	let mounted = app.mounted();
	assert!(mounted.contains(&999_999), "{mounted:?}");
	assert!(mounted.len() < 40, "{mounted:?} rows mounted");
	assert!(app.grid().colwin().contains(&199));
	let node = app
		.grid()
		.cell_node(Pos::new(999_999, 199))
		.expect("corner cell mounted");
	assert!(app.ui.text_content(node).is_empty(), "the old corner value must not survive the jump");
	let row = app.ui.item_element(items, 999_999).expect("last row");
	assert!(app.ui.attr(row, "aria-busy").is_some());
	assert_eq!(app.needs.borrow().last().map(|r| r.end), Some(1_000_000));
	// The last row ends at the bottom of the window, where hits find it.
	let r = app.ui.rect(node).raw();
	assert!((r.y + r.h - 300.0).abs() < 1.0, "last row at {}..{}", r.y, r.y + r.h);
	let root = app.grid().root();
	app.click(r.center(), NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(999_999, 199)));
	assert_eq!(app.focused(), Some(root));
}

#[test]
fn a_jump_rebinds_cells_in_order_without_lending_the_pinned_row() {
	let mut app = mount(300, 20, 0..300);
	app.grid().set_frozen(1);
	app.refresh();
	let items = app.grid().items();
	let root = app.grid().root();
	let col = app.grid().colwin().end - 1;
	let slots: Vec<_> = app
		.mounted()
		.map(|row| {
			let el = app.ui.item_element(items, row).expect("row");
			let cell = app.grid().cell_node(Pos::new(row, 0)).expect("frozen cell");
			(el, cell)
		})
		.collect();
	app.ui.pin_item(items, Some(2));
	// Shrink the column window before recycling; its hidden ring slots
	// will show the same columns again, but on different rows.
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:180px;height:300px");
	app.ui.update(0.0);
	app.with(|grid, ui, model| {
		grid.sync(ui, model);
		assert!(!grid.colwin().contains(&col));
		grid.select(ui, Pos::new(0, 0), crate::components::SelectMode::Replace);
		grid.scroll_to(ui, model, Pos::new(150, 0), true);
	});
	app.frame();

	let window = app.mounted();
	let mut reused = 0;
	assert_eq!(app.ui.children(items)[0], slots[2].0);
	assert_eq!(app.ui.item_index(items, slots[2].1), Some(2));
	for (k, row) in window.clone().enumerate() {
		let el = app.ui.children(items)[k + 1];
		let cell = app.grid().cell_node(Pos::new(row, 0)).expect("frozen cell");
		assert_eq!(app.ui.item_index(items, el), Some(row));
		let index = aiden_ui::AttrValue::Num(super::geom::float(row + 2));
		assert_eq!(app.ui.attr(el, "aria-rowindex"), Some(&index));
		assert_eq!(app.ui.text_content(cell), format!("r{row}c0"));
		assert!(!app.ui.has_class(cell, "cur"));
		if let Some(&(_, old_cell)) = slots.iter().find(|&&(old, _)| old == el) {
			assert_eq!(old_cell, cell);
			reused += 1;
		}
	}
	assert_eq!(reused, window.len().min(slots.len() - 1));
	assert_eq!(app.needs.borrow().last(), Some(&window));

	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:600px;height:300px");
	app.ui.update(0.0);
	app.handle().sync(&mut app.ui);
	for row in window {
		let cell = app
			.grid()
			.cell_node(Pos::new(row, col))
			.expect("revealed again");
		assert_eq!(app.ui.text_content(cell), format!("r{row}c{col}"));
	}
}

#[test]
fn page_refresh_reads_only_intersecting_rows_even_when_one_is_pinned() {
	let mut app = mount(300, 20, 2..3);
	app.grid().set_frozen(1);
	app.refresh();
	let items = app.grid().items();
	app.ui.pin_item(items, Some(2));

	{
		let model = app.model.borrow();
		model.cell_reads.borrow_mut().clear();
		model.header_reads.set(0);
	}
	app.with(|grid, ui, model| grid.scroll_to(ui, model, Pos::new(150, 0), true));
	// The engine's row demand, not the scroll handler, reads the new rows.
	assert!(app.model.borrow().cell_reads.borrow().is_empty());
	app.frame();
	let window = app.mounted();
	assert!(!window.contains(&2));
	assert_eq!(app.model.borrow().header_reads.get(), 0);
	assert!(
		app.model
			.borrow()
			.cell_reads
			.borrow()
			.iter()
			.all(|&(row, _)| window.contains(&row))
	);

	app.model.borrow().cell_reads.borrow_mut().clear();
	app.needs.borrow_mut().clear();
	app.with(|grid, ui, model| grid.refresh_rows(ui, model, &[60..75]));
	app.deliver();
	assert!(app.model.borrow().cell_reads.borrow().is_empty());
	assert_eq!(*app.needs.borrow(), [window.clone()], "a truncated reply can request more");

	// Evict the held row and deliver two mounted rows. Overlapping ranges
	// must not format the same cell twice.
	let start = window.start;
	let number = app
		.grid()
		.cell_node(Pos::new(start, 2))
		.expect("numeric column");
	assert!(app.ui.has_class(number, "num") && app.ui.text_content(number).is_empty());
	app.model.borrow_mut().loaded = start..start + 2;
	let colwin = app.with(|grid, ui, model| {
		grid.refresh_rows(ui, model, &[2..3, start..start + 2, start + 1..start + 2]);
		grid.colwin()
	});
	let expected: Vec<_> = [2, start, start + 1]
		.into_iter()
		.flat_map(|r| {
			std::iter::once(0)
				.chain(colwin.clone())
				.map(move |c| (r, c))
		})
		.collect();
	{
		let model = app.model.borrow();
		let mut reads = model.cell_reads.borrow_mut();
		reads.sort_unstable();
		assert_eq!(*reads, expected);
		assert_eq!(model.header_reads.get(), 0);
	}
	let held = app.grid().cell_node(Pos::new(2, 0)).expect("pinned");
	assert!(app.ui.text_content(held).is_empty());
	assert!(app.ui.has_class(number, "num"));
	assert_eq!(app.ui.text_content(number), format!("r{start}c2"));
	for row in start..start + 2 {
		let cell = app.grid().cell_node(Pos::new(row, 1)).expect("loaded row");
		assert_eq!(app.ui.text_content(cell), format!("r{row}c1"));
		let element = app.ui.item_element(items, row).expect("mounted row");
		assert!(app.ui.attr(element, "aria-busy").is_none());
	}
}

fn large_blank_grid() -> App {
	let mut app = mount(160, 20, 0..0);
	let root = app.grid().root();
	let items = app.grid().items();
	app.ui.set_viewport(1300.0, 1900.0, 1.0);
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:1250px;height:1800px");
	app.ui.update(0.0);
	app.refresh();
	for _ in 0..32 {
		if app.mounted() == app.ui.wanted_items(items) {
			break;
		}
		app.frame();
	}
	app
}

#[test]
fn a_large_late_page_reveals_its_values_across_refreshes() {
	let mut app = large_blank_grid();
	let items = app.grid().items();
	let visible = app.grid().visible_rows();
	assert!(visible.len() > 50);
	let busy = |app: &App| {
		visible
			.clone()
			.filter(|&i| {
				let row = app.ui.item_element(items, i).expect("mounted");
				app.ui.attr(row, "aria-busy").is_some()
			})
			.count()
	};
	assert_eq!(busy(&app), visible.len());
	let window = app.mounted();
	app.model.borrow_mut().loaded = window.clone();
	app.with(|grid, ui, model| grid.refresh_rows(ui, model, std::slice::from_ref(&window)));
	assert_eq!(busy(&app), visible.len(), "values wait for the next layout");

	app.effects();
	let remaining = busy(&app);
	assert!(remaining > 0 && remaining < visible.len(), "a band of rows received its values");
	app.ui.update(app.ui.now);
	assert_eq!(busy(&app), remaining, "a frame between bands publishes nothing");

	for _ in 0..32 {
		if busy(&app) == 0 {
			break;
		}
		app.effects();
	}
	assert_eq!(busy(&app), 0);
	for i in visible {
		let node = app.grid().cell_node(Pos::new(i, 1)).expect("visible cell");
		assert_eq!(app.ui.text_content(node), format!("r{i}c1"));
	}
}

#[test]
fn a_late_page_resumes_on_the_same_rows_after_a_model_loan_fails() {
	let mut app = large_blank_grid();
	let grid = app.handle();
	let source = Rc::new(Flaky { model: app.model.clone(), away: Counter::new(false) });
	grid.set_source(&mut app.ui, source.clone());
	app.frame();
	let window = app.mounted();
	let visible = app.grid().visible_rows();
	let cells: Vec<_> = visible
		.map(|row| (row, app.grid().cell_node(Pos::new(row, 1)).expect("mounted")))
		.collect();
	app.model.borrow_mut().loaded = window.clone();
	app.with(|grid, ui, model| grid.refresh_rows(ui, model, std::slice::from_ref(&window)));

	// Lose a publication to a short loan: the next layout must retry
	// without an input event, a scroll or another model notification.
	source.away.set(true);
	app.effects();
	source.away.set(false);
	// A layout batch can settle several rounds. Interrupt at the first
	// visible progress, before the next batch can complete the page.
	let mut ready = 0;
	for _ in 0..4 {
		app.effects();
		ready = cells
			.iter()
			.filter(|(_, node)| !app.ui.text_content(*node).is_empty())
			.count();
		if ready != 0 {
			break;
		}
	}
	assert!(ready > 0 && ready < cells.len(), "resumed {ready}/{} cells", cells.len());

	// Stay disconnected through the retry, then reconnect without moving
	// the window. Demand alone must restore the still-deferred values.
	source.away.set(true);
	for _ in 0..4 {
		app.effects();
	}
	source.away.set(false);
	grid.set_source(&mut app.ui, app.model.clone());
	for _ in 0..32 {
		app.effects();
		if cells
			.iter()
			.all(|(_, node)| !app.ui.text_content(*node).is_empty())
		{
			break;
		}
	}
	for (row, node) in cells {
		assert_eq!(app.grid().cell_node(Pos::new(row, 1)), Some(node));
		assert_eq!(app.ui.text_content(node), format!("r{row}c1"));
	}
}

#[test]
fn page_refresh_during_column_remap_and_resize_keeps_cells_current() {
	let mut app = mount(100, 30, 0..0);
	let root = app.handle().root();
	let scroller = app.grid().scroller();
	app.with(|grid, ui, _| grid.select(ui, Pos::new(1, 8), crate::components::SelectMode::Replace));
	app.ui.scroll_to(scroller, 900.0, 0.0, ScrollBehavior::Auto);
	app.model.borrow_mut().loaded = 1..2;
	app.model.borrow().cell_reads.borrow_mut().clear();
	let columns = app.with(|grid, ui, model| {
		grid.refresh_rows(ui, model, &[1..2]);
		grid.colwin()
	});
	{
		let model = app.model.borrow();
		let mut reads = model.cell_reads.borrow_mut();
		reads.sort_unstable();
		assert!(reads.windows(2).all(|pair| pair[0] != pair[1]), "read only once per cell");
		assert_eq!(
			reads
				.iter()
				.filter_map(|&(r, c)| (r == 1).then_some(c))
				.collect::<Vec<_>>(),
			columns.clone().collect::<Vec<_>>()
		);
	}
	let current = app
		.grid()
		.cell_node(Pos::new(1, 8))
		.expect("scrolled to the new columns");
	assert_eq!(app.ui.text_content(current), "r1c8");
	assert!(app.ui.has_class(current, "cur") && app.ui.has_class(current, "on"));

	// Hide the rightmost ring slot, deliver a new value for its row,
	// then grow back into the same slot without scrolling.
	let last = columns.end - 1;
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:180px;height:300px");
	app.ui.update(0.0);
	app.model.borrow_mut().loaded = 0..0;
	app.with(|grid, ui, model| grid.refresh_rows(ui, model, &[1..2]));
	assert!(app.grid().cell_node(Pos::new(1, last)).is_none());
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:600px;height:300px");
	app.ui.update(0.0);
	app.handle().sync(&mut app.ui);
	let revealed = app
		.grid()
		.cell_node(Pos::new(1, last))
		.expect("shown again");
	assert!(app.ui.text_content(revealed).is_empty(), "a hidden column must not keep the old page");
}

#[test]
fn clicks_extend_toggle_and_keys_move_the_current_cell() {
	let mut app = mount(50, 6, 0..50);
	let at = app.center(Pos::new(1, 1));
	app.click(at, NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(1, 1)));
	assert_eq!(app.focused(), Some(app.grid().root()), "a click focuses the grid");
	let at = app.center(Pos::new(3, 2));
	app.click(at, SHIFT);
	assert_eq!(app.grid().selection().ranges(), [CellRange { rows: 1..4, cols: 1..3 }]);
	let at = app.center(Pos::new(5, 0));
	app.click(at, META);
	assert!(app.grid().selection().contains(5, 0) && app.grid().selection().contains(2, 2));

	app.key(Key::Escape, NONE);
	assert!(app.grid().selection().is_single(), "Esc collapses to the current cell");
	app.key(Key::Down, NONE);
	app.key(Key::Right, SHIFT);
	app.key(Key::Right, SHIFT);
	assert_eq!(app.grid().current(), Some(Pos::new(6, 2)));
	assert_eq!(app.grid().selection().ranges(), [CellRange { rows: 6..7, cols: 0..3 }]);
	let current = app
		.grid()
		.cell_node(Pos::new(6, 2))
		.expect("current mounted");
	assert!(app.ui.has_class(current, "cur") && app.ui.has_class(current, "on"));
	let old = app.grid().cell_node(Pos::new(5, 0)).expect("previous row");
	assert!(!app.ui.has_class(old, "on"));
	app.key(Key::Down, META);
	assert_eq!(app.grid().current(), Some(Pos::new(49, 2)));
	assert!(app.grid().visible_rows().contains(&49), "moves scroll the cell into view");
	let current = app.grid().cell_node(Pos::new(49, 2)).expect("newly bound");
	assert!(app.ui.has_class(current, "cur") && app.ui.has_class(current, "on"));
	app.key(Key::End, META);
	app.key(Key::Tab, NONE);
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::TabPastEnd));
	assert!(app.log.borrow().contains(&GridEvent::Selection));
}

#[test]
fn row_numbers_select_rows_and_secondary_clicks_open_menus() {
	let mut app = mount(50, 6, 0..50);
	let cell = app.center(Pos::new(2, 0));
	let number = Vec2::new(10.0, cell.y);
	app.click(number, NONE);
	assert_eq!(app.grid().selection().full_rows(6), [2..3]);
	let below = Vec2::new(10.0, app.center(Pos::new(4, 0)).y);
	app.click(below, SHIFT);
	assert_eq!(app.grid().selection().full_rows(6), [2..5]);

	// A secondary click on an unselected cell selects it first.
	let at = app.center(Pos::new(8, 1));
	app.press(at, PointerButton::Secondary, NONE, 1);
	assert_eq!(app.grid().current(), Some(Pos::new(8, 1)));
	assert!(matches!(
		app.log.borrow().last(),
		Some(GridEvent::Menu { target: MenuTarget::Cell(Pos { row: 8, col: 1 }), .. })
	));
	app.press(number, PointerButton::Secondary, NONE, 1);
	assert!(matches!(
		app.log.borrow().last(),
		Some(GridEvent::Menu { target: MenuTarget::RowHeader(2), .. })
	));
	// ⌘⇧-click reports and leaves the selection alone.
	let at = app.center(Pos::new(3, 4));
	app.click(at, Modifiers { shift: true, primary: true, ..NONE });
	assert!(matches!(app.log.borrow().last(), Some(GridEvent::ModClick { row: 3, col: 4, .. })));
	assert_eq!(app.grid().current(), Some(Pos::new(2, 1)));
}

#[test]
fn a_row_drag_marks_its_extended_selection_after_vertical_auto_scroll() {
	let mut app = mount(100, 8, 0..100);
	let y = app.center(Pos::new(2, 0)).y;
	let (x, pointer, button, mods) = (10.0, Pointer::MOUSE, PointerButton::Primary, NONE);
	app.input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
	app.input(InputEvent::PointerMove { x, y: 380.0, pointer, mods });
	let before = app.grid().current().expect("dragging").row;

	app.ui.update(50.0);
	app.ui.run_callbacks();
	let current = app.grid().current().expect("drag extended");
	assert!(current.row > before);
	let cell = app.grid().cell_node(current).expect("current row");
	assert!(app.ui.has_class(cell, "cur") && app.ui.has_class(cell, "on"));
	let old = app
		.grid()
		.cell_node(Pos::new(before, 0))
		.expect("previous row still mounted");
	assert!(app.ui.has_class(old, "on") && !app.ui.has_class(old, "cur"));
	let last = app
		.grid()
		.cell_node(Pos::new(current.row, 3))
		.expect("row's other cells");
	assert!(app.ui.has_class(last, "on"));
	app.input(InputEvent::PointerUp { x, y: 380.0, button, pointer, mods });
}

#[test]
fn typing_edits_enter_commits_escape_cancels_tab_moves() {
	let mut app = mount(10, 5, 0..10);
	let at = app.center(Pos::new(1, 1));
	app.click(at, NONE);
	app.key(Key::Char('q'), SHIFT);
	let Some(GridEvent::EditOpened { input, row: 1, col: 1, .. }) = app.log.borrow().last().cloned()
	else {
		panic!("no editor: {:?}", app.log.borrow().last());
	};
	assert_eq!(app.ui.input_value(input), "Q");
	assert_eq!(app.focused(), Some(input));
	app.key(Key::Enter, NONE);
	assert!(
		app.log
			.borrow()
			.contains(&GridEvent::Commit { row: 1, col: 1, text: "Q".into() })
	);
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::EditClosed { row: 1, col: 1 }));
	assert_eq!(app.focused(), Some(app.grid().root()), "focus returns to the grid");

	// Enter starts from the full value; Esc drops the change.
	app.key(Key::Enter, NONE);
	assert_eq!(app.ui.input_value(input), "r1c1");
	app.log.borrow_mut().clear();
	app.key(Key::Escape, NONE);
	assert_eq!(*app.log.borrow(), [GridEvent::EditClosed { row: 1, col: 1 }]);

	// Tab commits and moves right.
	app.key(Key::Enter, NONE);
	app.key(Key::Tab, NONE);
	assert!(
		app.log
			.borrow()
			.contains(&GridEvent::Commit { row: 1, col: 1, text: "r1c1".into() })
	);
	assert_eq!(app.grid().current(), Some(Pos::new(1, 2)));

	// A click elsewhere commits through the blur.
	app.key(Key::Char('7'), NONE);
	let other = app.center(Pos::new(4, 0));
	app.click(other, NONE);
	assert!(
		app.log
			.borrow()
			.contains(&GridEvent::Commit { row: 1, col: 2, text: "7".into() })
	);
	assert_eq!(app.grid().editing(), None);

	// Read-only cells refuse.
	let ro = app.center(Pos::new(2, 3));
	app.press(ro, PointerButton::Primary, NONE, 1);
	app.press(ro, PointerButton::Primary, NONE, 2);
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::Denied { row: 2, col: 3 }));
}

#[test]
fn header_clicks_go_to_the_app_and_edges_resize_selected_columns() {
	let mut app = mount(10, 5, 0..10);
	let head = |app: &mut App, col: usize| {
		let p = app.center(Pos::new(0, col));
		Vec2::new(p.x, 15.0)
	};
	let at = head(&mut app, 1);
	app.click(at, NONE);
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::HeaderClick { col: 1, mods: NONE }));

	// Select columns 1 and 2 whole, then drag column 1's right edge.
	app.with(|grid, ui, _| {
		grid.select_columns(ui, 1, crate::components::SelectMode::Replace);
		grid.select_columns(ui, 2, crate::components::SelectMode::Extend);
	});
	let resized = app.grid().cell_node(Pos::new(0, 2)).expect("mounted cell");
	let old_width = app.ui.rect(resized).raw().w;
	let edge = app.grid().columns().x[2];
	let (x, y) = (edge - 1.0, 15.0);
	let (pointer, button, mods) = (Pointer::MOUSE, PointerButton::Primary, NONE);
	app.input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
	app.input(InputEvent::PointerMove { x: x + 30.0, y, pointer, mods });
	app.input(InputEvent::PointerUp { x: x + 30.0, y, button, pointer, mods });
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::Resized(vec![(1, 150.0), (2, 150.0)])));
	assert_eq!(app.grid().width(2), 150.0);
	assert_eq!(app.ui.rect(resized).raw().w - old_width, 30.0);
	let sorts = app
		.log
		.borrow()
		.iter()
		.filter(|e| matches!(e, GridEvent::HeaderClick { .. }))
		.count();
	assert_eq!(sorts, 1, "a resize is not a sort");
}

#[test]
fn a_fit_sizes_a_column_to_its_widest_cell_wherever_the_sample_holds_it() {
	let fit = |rows: usize, wide: Option<usize>| {
		let mut app = mount(rows, 2, 0..rows);
		app.model.borrow_mut().wide = wide;
		app.with(|grid, ui, model| grid.fit(ui, model, &[0], None))
	};
	let alone = fit(1, Some(0));
	assert!(alone[0].1 > fit(1, None)[0].1, "the wide text measures wider");
	assert_eq!(fit(1000, Some(990)), alone, "past the first rows of the sample");
	assert_eq!(fit(1000, Some(3)), alone, "among the first rows");
}

#[test]
fn a_fit_uses_the_cells_own_font_and_padding_before_the_next_frame() {
	let mut app = mount(1, 2, 0..1);
	let fit = |app: &mut App| app.with(|grid, ui, model| grid.fit(ui, model, &[0], None)[0].1);
	let original = fit(&mut app);
	let errors = app
		.ui
		.add_sheet("data.css", ".gr .gr-c { font-size: 24px; padding: 0 20px; }");
	assert!(errors.is_empty(), "{errors:?}");
	let larger = fit(&mut app);
	// The larger font needs more room in addition to the 24px of new padding.
	assert!(larger > original + 24.0, "original {original}, larger {larger}");
}

#[test]
fn under_a_zoom_hits_resizes_and_reveals_work_in_the_grids_own_px() {
	let mut app = mount(50, 8, 0..50);
	// Half the px, twice the zoom: the same 600×300 window px.
	let root = app.grid().root();
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:300px;height:150px;zoom:2");
	app.ui.update(0.0);
	app.refresh();
	for p in [Pos::new(1, 1), Pos::new(3, 0)] {
		let at = app.center(p);
		app.click(at, NONE);
		assert_eq!(app.grid().current(), Some(p), "the cell under the pointer");
	}
	// Dragging an edge 30 window px widens the column 15 of its px.
	let edge = app.grid().columns().x[2] * 2.0;
	let (x, y) = (edge - 1.0, 15.0);
	let (pointer, button, mods) = (Pointer::MOUSE, PointerButton::Primary, NONE);
	app.input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
	app.input(InputEvent::PointerMove { x: x + 30.0, y, pointer, mods });
	app.input(InputEvent::PointerUp { x: x + 30.0, y, button, pointer, mods });
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::Resized(vec![(1, 135.0)])));
	// A far row scrolls whole into the window.
	app.with(|grid, ui, model| grid.scroll_to(ui, model, Pos::new(40, 6), false));
	app.ui.update(0.0);
	let Vec2 { x, y } = app.center(Pos::new(40, 6));
	assert!((0.0..600.0).contains(&x) && (0.0..300.0).contains(&y), "shown at {x},{y}");
	app.click(Vec2::new(x, y), NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(40, 6)));
}

#[test]
fn frozen_columns_stay_under_the_pointer_while_the_rest_scrolls() {
	let mut app = mount(10, 30, 0..10);
	app.grid().set_frozen(1);
	app.refresh();
	let frozen = app.center(Pos::new(2, 0));
	let scroller = app.grid().scroller();
	app.ui.scroll_to(scroller, 900.0, 0.0, ScrollBehavior::Auto);
	app.ui.dispatch_pending();
	app.ui.update(0.0);
	assert!(app.grid().colwin().start > 3, "scrolled: {:?}", app.grid().colwin());
	app.click(frozen, NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(2, 0)));
	assert_eq!(app.center(Pos::new(2, 0)), frozen, "the frozen cell did not move");
	// Past it, content x maps to the scrolled column under the pointer.
	let next = Vec2::new(frozen.x + 100.0, frozen.y);
	app.click(next, NONE);
	let col = app.grid().current().expect("current").col;
	assert!(col > 5, "column {col} under the pointer");
}

#[test]
fn drops_are_taken_only_by_cells_the_model_accepts() {
	let mut app = mount(10, 5, 0..10);
	let refuse = app.center(Pos::new(2, 3));
	let take = app.center(Pos::new(2, 1));
	let kinds = DragKinds { files: 1, ..DragKinds::default() };
	let data = DragData { files: vec!["/tmp/a.csv".into()], ..DragData::default() };
	let (allowed, mods) = (DragOps::ALL, NONE);

	app.input(InputEvent::DragEnter { x: refuse.x, y: refuse.y, kinds, allowed, mods });
	assert_eq!(app.ui.input().drop_operation(), None, "a read-only cell declines");
	app.input(InputEvent::Drop {
		x:    refuse.x,
		y:    refuse.y,
		data: data.clone(),
		op:   DropOp::Copy,
	});
	assert!(
		!app
			.log
			.borrow()
			.iter()
			.any(|e| matches!(e, GridEvent::Drop { .. }))
	);

	app.input(InputEvent::DragEnter { x: take.x, y: take.y, kinds, allowed, mods });
	assert_eq!(app.ui.input().drop_operation(), Some(DropOp::Copy), "decided at the event");
	app.input(InputEvent::Drop {
		x:    take.x,
		y:    take.y,
		data: data.clone(),
		op:   DropOp::Copy,
	});
	assert_eq!(app.log.borrow().last(), Some(&GridEvent::Drop { row: 2, col: 1, data }));
}

#[test]
fn a_disconnected_source_leaves_the_grid_alone_until_reconnected() {
	let mut app = mount(20, 4, 0..20);
	let at = app.center(Pos::new(1, 1));
	app.click(at, NONE);
	let shown = app.grid().cell_node(Pos::new(1, 1)).expect("mounted");
	app.log.borrow_mut().clear();

	let grid = app.handle();
	grid.set_source(&mut app.ui, Rc::new(Gone));
	app.key(Key::Down, NONE);
	app.key(Key::Char('x'), NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(1, 1)), "nothing to move over");
	assert_eq!(app.grid().editing(), None, "nothing to edit");
	assert!(app.log.borrow().is_empty(), "{:?}", app.log.borrow());
	assert!(grid.with(&mut app.ui, |_, _, _| ()).is_none());
	assert!(!grid.refresh(&mut app.ui));
	assert_eq!(app.ui.text_content(shown), "r1c1", "what it showed stays");

	grid.set_source(&mut app.ui, app.model.clone());
	app.key(Key::Down, NONE);
	assert_eq!(app.grid().current(), Some(Pos::new(2, 1)));
	assert!(app.log.borrow().contains(&GridEvent::Selection));
}

#[test]
fn rows_wanted_while_the_grid_is_lent_bind_when_it_comes_back() {
	let mut app = mount(200, 4, 0..200);
	let root = app.handle().root();
	let before = app.mounted();
	// A frame inside the app's own call asks for more rows while the grid
	// is lent out; they bind before the call returns. Demand is clipped by
	// the window, so grow the viewport along with the grid.
	app.with(|_, ui, _| {
		ui.set_viewport(600.0, 600.0, 1.0);
		ui.set_style(root, "position:absolute;left:0;top:0;width:600px;height:600px");
		ui.update(ui.now);
	});
	let after = app.mounted();
	assert!(after.end > before.end, "{before:?} then {after:?}");
	let last = after.end - 1;
	let node = app
		.grid()
		.cell_node(Pos::new(last, 1))
		.expect("bound on return");
	assert_eq!(app.ui.text_content(node), format!("r{last}c1"));
}

#[test]
fn rows_wanted_while_the_source_was_away_bind_once_it_reads_again() {
	let mut app = mount(200, 4, 0..200);
	let flaky = Rc::new(Flaky { model: app.model.clone(), away: Counter::new(false) });
	let grid = app.handle();
	grid.set_source(&mut app.ui, flaky.clone());
	app.frame();
	let before = app.mounted();
	flaky.away.set(true);
	app.ui.set_viewport(600.0, 600.0, 1.0);
	app.ui
		.set_style(grid.root(), "position:absolute;left:0;top:0;width:600px;height:600px");
	app.frame();
	let items = app.grid().items();
	let wanted = app.ui.wanted_items(items);
	assert!(wanted.end > before.end, "{before:?} then {wanted:?}");
	assert_eq!(app.mounted(), before, "nothing binds while the source is away");

	// It is back: the first read re-asks the demand, so the rows bind on
	// the next frame with no layout change of their own.
	flaky.away.set(false);
	assert!(grid.with(&mut app.ui, |_, _, _| ()).is_some());
	app.frame();
	assert_eq!(app.mounted(), wanted);
	let last = wanted.end - 1;
	let node = app.grid().cell_node(Pos::new(last, 1)).expect("bound");
	assert_eq!(app.ui.text_content(node), format!("r{last}c1"));
}

#[test]
fn a_horizontal_scroll_paints_and_reports_only_the_cells_it_brought_in() {
	let mut app = mount(1_000, 60, 0..1_000);
	let before = app.grid().colwin();
	let mounted = app.mounted();
	app.model.borrow().cell_reads.borrow_mut().clear();
	app.shown.borrow_mut().clear();
	app.needs.borrow_mut().clear();
	app.with(|grid, ui, model| grid.scroll_to(ui, model, Pos::new(0, 30), false));
	app.frame();
	let after = app.grid().colwin();
	assert!(after.start >= before.end, "{before:?} then {after:?}: a disjoint column window");
	assert_eq!(app.mounted(), mounted, "rows stay");
	let reads = app.model.borrow().cell_reads.take();
	assert!(!reads.is_empty());
	// No column hidden or frozen: positions are model columns.
	assert!(
		reads
			.iter()
			.all(|&(row, col)| mounted.contains(&row) && after.contains(&col)),
		"{reads:?}"
	);
	let (rows, cols) = app
		.shown
		.borrow()
		.iter()
		.cloned()
		.reduce(|(r, c), (r2, c2)| {
			(r.start.min(r2.start)..r.end.max(r2.end), c.start.min(c2.start)..c.end.max(c2.end))
		})
		.expect("the painted cells are reported");
	assert!(
		reads
			.iter()
			.all(|(row, col)| rows.contains(row) && cols.contains(col))
	);
	assert!(cols.start >= before.end && cols.end <= after.end, "{cols:?}");
	assert!(app.needs.borrow().is_empty(), "no rows to load: {:?}", app.needs.borrow());
}

#[test]
fn a_far_jump_binds_a_band_per_refresh_and_stays_busy_until_the_view_is_whole() {
	let mut app = mount(100_000, 40, 0..100_000);
	let root = app.handle().root();
	// A tall view: a jump brings in more rows than two bands.
	app.ui.set_viewport(600.0, 2000.0, 1.0);
	app.ui
		.set_style(root, "position:absolute;left:0;top:0;width:600px;height:2000px");
	let items = app.grid().items();
	let settle = |app: &mut App| {
		for _ in 0..200 {
			app.refresh_once();
			if app.mounted() == app.ui.wanted_items(items) {
				return;
			}
		}
		panic!("the view never settled");
	};
	settle(&mut app);
	assert!(app.ui.attr(items, "aria-busy").is_none());
	let band = (super::view::BAND_CELLS / app.grid().colwin().len().max(1)).max(1);

	app.with(|grid, ui, model| grid.scroll_to(ui, model, Pos::new(50_000, 1), true));
	let mut refreshes = 0;
	let mut bound = 0;
	loop {
		app.model.borrow().cell_reads.borrow_mut().clear();
		app.refresh_once();
		refreshes += 1;
		let reads = app.model.borrow().cell_reads.take();
		let mut rows: Vec<usize> = reads.iter().map(|&(row, _)| row).collect();
		rows.sort_unstable();
		rows.dedup();
		// One band of rows a refresh, never the whole view at once.
		assert!(rows.len() <= band, "refresh {refreshes} bound {} rows (band {band})", rows.len());
		bound += rows.len();
		let wanted = app.ui.wanted_items(items);
		let mounted = app.mounted();
		if mounted == wanted {
			break;
		}
		assert!(wanted.len() > 2 * band, "{wanted:?}: the jump is paced");
		assert!(
			app.ui.attr(items, "aria-busy").is_some(),
			"refresh {refreshes}: the rowgroup is busy while {mounted:?} of {wanted:?} are bound"
		);
		assert!(refreshes < 200, "the jump never finished");
	}
	assert!(refreshes > 2, "{refreshes} refreshes");
	let wanted = app.ui.wanted_items(items);
	assert!(bound >= wanted.len() - band, "{bound} rows bound for {wanted:?}");
	assert!(app.ui.attr(items, "aria-busy").is_none(), "whole again");
	for row in app.ui.visible_items(items) {
		let node = app
			.grid()
			.cell_node(Pos::new(row, 1))
			.expect("visible row bound");
		assert_eq!(app.ui.text_content(node), format!("r{row}c1"));
	}
	assert_eq!(app.needs.borrow().last(), Some(&wanted));
}
