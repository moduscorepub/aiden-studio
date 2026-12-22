//! The data grid ([`Grid`]) over a synthetic 100 000 × 50 table: row
//! numbers, a frozen key column, a filter row, a two-column sort, primary
//! and foreign key headers, numbers, NULLs, BLOBs, formatted and
//! conditionally styled cells, skeleton rows past the loaded page and a
//! selected range → `target/kit-gallery-grid-<theme>.png`; the inline
//! editor open on a multi-line value with app content in its slot →
//! `target/kit-gallery-grid-edit-<theme>.png`; scrolled deep and far right,
//! the row numbers, frozen column and header staying put →
//! `target/kit-gallery-grid-scrolled-<theme>.png`.

use std::{borrow::Cow, cell::RefCell, ops::Range, path::Path, rc::Rc};

use aiden_hash::HashMap;
use aiden_kit::{
	Grid, GridEvent, GridHandle, GridModel, SelectMode, Theme,
	grid::{Cell, CellKind, CellStyle, EditStart, GridPolicy, GridSource, Header, Pos, Sort},
};
use aiden_ui::{Document, NodeId, Sheet, color::Rgba, gfx, sheet, ui};

/// Window size in CSS px.
const SIZE: (u32, u32) = (1280, 720);
/// Rows.
const ROWS: usize = 100_000;
/// Columns.
const COLS: usize = 50;

/// The page around the grid and the app's filter inputs.
const SHEET: Sheet = sheet!("gallery-grid.css", "demo.css");

/// First names cells cycle through.
const NAMES: [&str; 12] = [
	"Ada Lovelace",
	"Grace Hopper",
	"Edsger Dijkstra",
	"Barbara Liskov",
	"Donald Knuth",
	"Frances Allen",
	"Ken Thompson",
	"Margaret Hamilton",
	"Dennis Ritchie",
	"Radia Perlman",
	"John Backus",
	"Shafi Goldwasser",
];

/// Cities (the foreign key column shows them).
const CITIES: [&str; 6] = ["Lisbon", "Kyoto", "Montréal", "Nairobi", "Oslo", "Valparaíso"];

/// A deterministic hash of a cell for synthetic values.
const fn mix(row: usize, col: usize) -> usize {
	let x = (row as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
		^ (col as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
	(x ^ (x >> 29)) as usize
}

/// The synthetic table: rows past `loaded` are still loading.
struct Demo {
	/// Rows loaded so far.
	loaded: Range<usize>,
	/// Only cells the user has changed need storage.
	edits:  HashMap<(usize, usize), String>,
}

impl GridModel for Demo {
	fn rows(&self) -> usize {
		ROWS
	}

	fn columns(&self) -> usize {
		COLS
	}

	fn header(&self, col: usize) -> Header<'_> {
		match col {
			0 => Header::new("id")
				.underline()
				.title("id INTEGER PRIMARY KEY"),
			1 => Header::new("name").sort(Sort { descending: false, ordinal: Some(2) }),
			2 => Header::new("email"),
			3 => Header::new("city_id")
				.italic()
				.title("References cities(id)\nHold ⌘⇧ and click to jump there"),
			4 => Header::new("score").sort(Sort { descending: true, ordinal: Some(1) }),
			5 => Header::new("notes"),
			6 => Header::new("avatar"),
			7 => Header::new("created"),
			n => Header::new(format!("metric_{n}")),
		}
	}

	fn cell(&self, row: usize, col: usize) -> Cell<'_> {
		let kind = match col {
			1..=3 | 5 => CellKind::Plain,
			6 => CellKind::Binary,
			7 => CellKind::Formatted,
			_ => CellKind::Number,
		};
		if let Some(text) = self.edits.get(&(row, col)) {
			return Cell::new(text.as_str(), kind);
		}
		if !self.loaded.contains(&row) {
			return Cell::loading(kind);
		}
		let h = mix(row, col);
		match col {
			0 => Cell::new(format!("{}", row + 1), CellKind::Number),
			1 => Cell::new(NAMES[h % NAMES.len()], CellKind::Plain),
			2 => {
				let name = NAMES[h % NAMES.len()]
					.split(' ')
					.next()
					.unwrap_or("x")
					.to_lowercase();
				Cell::new(format!("{name}.{}@example.org", row + 1), CellKind::Plain)
			},
			3 => Cell::new(CITIES[h % CITIES.len()], CellKind::Plain).title("References cities(id)"),
			4 => {
				let score = (h % 1000) as f64 / 10.0;
				let cell = Cell::new(format!("{score:.1}"), CellKind::Number);
				if score >= 90.0 {
					cell.style(CellStyle {
						fg: Some(Rgba::new(0.13, 0.62, 0.4, 1.0)),
						bold: true,
						..CellStyle::default()
					})
				} else {
					cell
				}
			},
			5 if h.is_multiple_of(3) => Cell::new("NULL", CellKind::Absent),
			5 => Cell::new("Prefers async reviews; ships on Fridays …", CellKind::Plain),
			6 => Cell::new("BLOB", CellKind::Binary),
			7 => Cell::new(format!("2024-{:02}-{:02}", 1 + h % 12, 1 + h % 28), CellKind::Formatted),
			_ if h.is_multiple_of(2) => Cell::new(format!("{}", h % 100_000), CellKind::Number),
			_ => Cell::new(format!("{:.3}", (h % 10_000) as f64 / 7.0), CellKind::Number),
		}
	}

	fn edit_text(&self, row: usize, col: usize) -> Cow<'_, str> {
		if col == 5 && !self.edits.contains_key(&(row, col)) {
			return Cow::Borrowed(
				"Prefers async reviews;\nships on Fridays.\nAsk about the compiler.",
			);
		}
		self.cell(row, col).text
	}
}

/// What a gallery page shows beyond the grid at rest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shot {
	/// A selection.
	Rest,
	/// The inline editor open.
	Edit,
	/// Scrolled to a cell far down and right.
	Scrolled,
}

/// Builds the browse page: heading, then the grid in a card, fitted and
/// filtered, with a range selected (and the editor open, or scrolled).
fn build(doc: &mut Document, shot: Shot) {
	let loaded = if shot == Shot::Scrolled {
		79_980..80_016
	} else {
		0..18
	};
	let model = Rc::new(RefCell::new(Demo { loaded, edits: HashMap::default() }));
	let source: GridSource = model.clone();
	let body = doc.body();
	doc.set_style(body, "margin:0");
	let mut root = NodeId::default();
	ui!(retain doc, body =>
		<div class="demo">
			<div class="demo-head">
				<span class="demo-t">"users"</span>
				<span class="demo-m">"100,000 rows · 50 columns"</span>
			</div>
			<div class="demo-card">
				<Grid ref={&mut root} props={source} on:action={move |doc, root, event| {
					match event {
						GridEvent::EditOpened { col: 5, slot, .. } => suggestions(doc, *slot),
						GridEvent::Commit { row, col, text } => {
							model.borrow_mut().edits.insert((*row, *col), text.clone());
							let changed = *row..*row + 1;
							GridHandle::from_root(root).refresh_rows(doc, std::slice::from_ref(&changed));
						},
						_ => return false,
					}
					true
				}}/>
			</div>
		</div>
	);
	let grid = GridHandle::from_root(root);
	let g = grid.get_mut(doc).expect("mounted grid");
	g.set_frozen(1);
	g.set_extra_row(true);
	g.set_policy(GridPolicy { autofit_cap: Some(300.0) });
	grid.refresh(doc);
	doc.after_layout(root, move |doc| {
		grid
			.with(doc, |grid, doc, model| {
				grid.fit_all(doc, model);
				for col in 0..8 {
					let Some(slot) = grid.extra_slot(col) else {
						continue;
					};
					let input = ui!(retain doc, slot =>
						<input class="demo-f" placeholder="Filter" spellcheck="false"/>
					);
					if col == 4 {
						doc.set_input_value(input, ">= 80");
					}
				}
				grid.select(doc, Pos::new(3, 1), SelectMode::Replace);
				grid.select(doc, Pos::new(7, 4), SelectMode::Extend);
				grid.select(doc, Pos::new(11, 2), SelectMode::Toggle);
				grid.focus(doc);
				match shot {
					Shot::Rest => {},
					Shot::Scrolled => grid.scroll_to(doc, model, Pos::new(80_000, 30), true),
					Shot::Edit => {
						let EditStart::Opened { slot, .. } = grid.edit(doc, model, Pos::new(9, 5), None)
						else {
							panic!("the notes cell must be editable");
						};
						suggestions(doc, slot);
					},
				}
			})
			.expect("connected grid");
		doc.after_layout(root, move |doc| grid.sync(doc));
	});
}

/// The suggestions slot below the grid's own multi-line notes editor.
fn suggestions(doc: &mut Document, slot: NodeId) {
	ui!(retain doc, slot =>
		<div class="demo-pop">
			<div class="on">"Prefers async reviews"</div>
			<div>"Prefers pairing"</div>
			<div>"Prefers email"</div>
		</div>
	);
}

/// Renders the grid pages in both themes into `out`.
pub fn run(gpu: &gfx::Gpu, out: &Path) {
	for (name, shot) in
		[("grid", Shot::Rest), ("grid-edit", Shot::Edit), ("grid-scrolled", Shot::Scrolled)]
	{
		for theme in [Theme::Light, Theme::Dark] {
			let mut renderer = gfx::Renderer::new(gpu);
			let mut doc = Document::new();
			aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
			aiden_kit::add_sheets(&mut doc, &[SHEET]);
			#[expect(clippy::cast_precision_loss, reason = "small viewport sizes")]
			doc.set_viewport(SIZE.0 as f32, SIZE.1 as f32, crate::SCALE);
			theme.apply(&mut doc);
			build(&mut doc, shot);
			let path = out.join(format!("kit-gallery-{name}-{}.png", theme.name()));
			crate::shoot(&mut doc, gpu, &mut renderer, SIZE, theme, 0.0, &path);
			println!("{name} {}: {}", theme.name(), path.display());
		}
	}
}
