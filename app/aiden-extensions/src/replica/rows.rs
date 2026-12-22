//! Windowed virtual rows. The wire carries the dataset's length and only the
//! identities of the rows a script rendered around the viewport, so updates,
//! checkpoints and browser replays stay bounded whatever the dataset's size.
//! Row nodes are owned by the list, keyed `list#key` in the instance, and
//! patched by the script like any node; the native item engine places them,
//! and a viewport outside the window asks the script for another (`range`).

use std::{
	cell::RefCell,
	collections::{HashMap, HashSet},
	rc::Rc,
};

use serde::{Deserialize, Serialize};
use aiden_ui::{Document, ItemSelection, NodeId, ScrollBlock, Tag};

use super::{Events, Listener, UiEvent};

/// Most items one window renders.
pub const MAX_WINDOW: usize = 4096;
/// Most items a virtual list or grid holds.
pub const MAX_LEN: u32 = 50_000_000;
/// Rows rendered beyond each side of the viewport.
pub const OVERSCAN: usize = 8;

/// One list's rendered window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
	/// Row height in CSS px.
	pub stride:  u16,
	/// Items per row in a grid; 0 for a list.
	pub columns: u16,
	/// Items in the dataset.
	pub len:     u32,
	/// Index of the first rendered item.
	pub start:   u32,
	/// Identity and content stamp of each rendered item from `start`.
	pub keys:    Vec<(u64, u64)>,
}
impl Window {
	/// Instance key of item `key`'s node in `list`.
	pub fn node_key(list: &str, key: u64) -> String {
		format!("{list}#{key}")
	}

	/// Virtual rows (grid rows for a grid).
	pub fn rows(&self) -> usize {
		let len = self.len as usize;
		match usize::from(self.columns) {
			0 => len,
			c => len.div_ceil(c),
		}
	}

	pub(super) fn validate(&self, list: &str) -> Result<(), String> {
		let unique = self.keys.iter().map(|k| k.0).collect::<HashSet<_>>().len() == self.keys.len();
		if self.stride == 0
			|| self.columns > 256
			|| self.len > MAX_LEN
			|| self.keys.len() > MAX_WINDOW
			|| self.start as usize + self.keys.len() > self.len as usize
			|| !unique
			|| list.len() + 21 > 128
		{
			return Err("invalid virtual window".into());
		}
		Ok(())
	}

	/// Item index range a viewport of virtual rows `rows` asks for, widened by
	/// [`OVERSCAN`] rows and bounded by [`MAX_WINDOW`].
	pub fn wanted(&self, rows: std::ops::Range<usize>) -> std::ops::Range<usize> {
		let span = usize::from(self.columns).max(1);
		let len = self.len as usize;
		let a = rows.start.saturating_sub(OVERSCAN) * span;
		let b = (rows.end + OVERSCAN)
			.saturating_mul(span)
			.min(len)
			.min(a + MAX_WINDOW);
		a.min(b)..b
	}
}

/// A bound list's native half: its row nodes and the placement pool.
#[derive(Default)]
pub(super) struct Live {
	pub(super) window: Window,
	/// Item nodes in the window.
	pub(super) nodes:  HashMap<u64, NodeId>,
	/// Placeholder rows (list) or cells (grid) by item index, shown while the
	/// script renders a new window.
	spare:             HashMap<usize, NodeId>,
	/// Grid rows by virtual row index.
	groups:            HashMap<usize, NodeId>,
	placed:            Vec<NodeId>,
	asked:             Option<(usize, usize)>,
}

impl Live {
	/// Item node or placeholder at item index `i`.
	fn item(&mut self, doc: &mut Document, i: usize, used: &mut HashSet<NodeId>) -> NodeId {
		let start = self.window.start as usize;
		let grid = self.window.columns != 0;
		let node = match i.checked_sub(start).and_then(|o| self.window.keys.get(o)) {
			Some((key, _)) => self.nodes[key],
			None => *self.spare.entry(i).or_insert_with(|| {
				let n = doc.create(Tag::Div);
				doc.add_class(n, if grid { "plugin-cell" } else { "plugin-row" });
				doc.add_class(n, "pending");
				n
			}),
		};
		used.insert(node);
		node
	}

	/// Place the viewport's rows; with `ask`, returns an item range to request
	/// from the script when the viewport left the rendered window.
	pub(super) fn bind(
		&mut self,
		doc: &mut Document,
		list: NodeId,
		ask: bool,
	) -> Option<(usize, usize)> {
		let wanted = doc.wanted_items(list);
		let band = doc.item_band(list, wanted.clone());
		let columns = usize::from(self.window.columns);
		let len = self.window.len as usize;
		let mut used = HashSet::new();
		let mut roots = Vec::new();
		for row in band.indices() {
			if columns == 0 {
				roots.push(self.item(doc, row, &mut used));
				continue;
			}
			let cells: Vec<NodeId> = (row * columns..((row + 1) * columns).min(len))
				.map(|i| self.item(doc, i, &mut used))
				.collect();
			let group = *self.groups.entry(row).or_insert_with(|| {
				let g = doc.create(Tag::Div);
				doc.add_class(g, "plugin-grid-row");
				g
			});
			if doc.children(group) != cells.as_slice() {
				for c in doc.children(group).to_vec() {
					if !cells.contains(&c) {
						doc.detach(c);
					}
				}
				for &c in &cells {
					doc.append(group, c);
				}
			}
			used.insert(group);
			roots.push(group);
		}
		let keyed: HashSet<NodeId> = self.nodes.values().copied().collect();
		for old in std::mem::take(&mut self.placed) {
			if !used.contains(&old) && doc.contains(old) && keyed.contains(&old) {
				doc.detach(old);
			}
		}
		self.release_unused(doc, &used, &keyed);
		band.place(doc, &roots);
		self.placed = roots;
		let span = columns.max(1);
		let want = self.window.wanted(wanted);
		let (start, end) =
			(self.window.start as usize, self.window.start as usize + self.window.keys.len());
		let inside = want.start >= start && want.end <= end;
		(ask && want.start < want.end && !inside && self.asked != Some((want.start, want.end))).then(
			|| {
				self.asked = Some((want.start, want.end));
				(want.start, want.end.max(want.start + span).min(len))
			},
		)
	}

	/// Remove placeholders and grid rows nothing shows, keeping keyed items.
	fn release_unused(
		&mut self,
		doc: &mut Document,
		used: &HashSet<NodeId>,
		keyed: &HashSet<NodeId>,
	) {
		self.groups.retain(|_, g| {
			if used.contains(g) {
				return true;
			}
			for c in doc.children(*g).to_vec() {
				if keyed.contains(&c) {
					doc.detach(c);
				}
			}
			doc.remove(*g);
			false
		});
		self.spare.retain(|_, n| {
			if used.contains(n) {
				return true;
			}
			if doc.contains(*n) {
				doc.remove(*n);
			}
			false
		});
	}

	/// Free every node the list owns that its container does not hold, before
	/// the list itself goes.
	pub(super) fn release(&mut self, doc: &mut Document) {
		for n in self
			.nodes
			.drain()
			.map(|(_, n)| n)
			.chain(self.spare.drain().map(|(_, n)| n))
			.chain(self.groups.drain().map(|(_, n)| n))
		{
			if doc.contains(n) {
				doc.remove(n);
			}
		}
		self.placed.clear();
	}
}

/// The rows a stable scroll anchor follows: the first visible item's key and
/// virtual row, to keep it in place when items are inserted or removed above.
pub(super) fn anchor(doc: &Document, list: NodeId, live: &Live) -> Option<(u64, usize)> {
	if !doc.user_scrollable(list)[1] || doc.node(list).scroll.y <= 0.0 {
		return None;
	}
	let row = doc.visible_items(list).start;
	let span = usize::from(live.window.columns).max(1);
	let item = row * span;
	let key = item
		.checked_sub(live.window.start as usize)
		.and_then(|o| live.window.keys.get(o))?
		.0;
	Some((key, row))
}

/// Keep the anchored item where it was on screen after a window update.
pub(super) fn restore(doc: &mut Document, list: NodeId, window: &Window, anchor: (u64, usize)) {
	let span = usize::from(window.columns).max(1);
	let Some(at) = window
		.keys
		.iter()
		.position(|k| k.0 == anchor.0)
		.map(|o| (window.start as usize + o) / span)
	else {
		return;
	};
	if at == anchor.1 {
		return;
	}
	let zoom = doc.current_zoom(list);
	let delta = (at as f32 - anchor.1 as f32) * f32::from(window.stride) * zoom;
	let s = doc.node(list).scroll;
	doc.set_scroll(list, s.x, s.y + delta);
}

/// The list's virtual model and demand hook, installed on its first window.
pub(super) fn install(
	doc: &mut Document,
	list: NodeId,
	key: &str,
	live: &Rc<RefCell<Live>>,
	events: Events,
	listener: Option<Listener>,
) {
	doc.add_class(
		list,
		if live.borrow().window.columns == 0 {
			"plugin-vlist"
		} else {
			"plugin-vgrid"
		},
	);
	let live = live.clone();
	let key = key.to_owned();
	doc.on_item_demand(list, move |doc, list| {
		let ask = live.borrow_mut().bind(doc, list, true);
		if let Some((a, b)) = ask {
			let (events, listener, key) = (events.clone(), listener.clone(), key.clone());
			// Coalesces the list's window requests into one after the current
			// pass: demand runs inside layout, where the instance may be
			// mid-patch.
			doc.debounce(list, 0.0, move |doc| {
				super::emit(
					doc,
					&events,
					&listener,
					&UiEvent::named(&key, "range", &format!("{a} {b}")),
				);
			});
		}
	});
}

/// Uniform virtual model for `window`.
pub(super) fn model(doc: &mut Document, list: NodeId, window: &Window) {
	if window.columns != 0 {
		doc.style(list).var("--plugin-columns", window.columns);
	}
	doc.set_uniform_items_css(list, ItemSelection::Mount, window.rows(), f32::from(window.stride));
}

/// A script's alignment name (empty: `nearest`).
pub(super) fn block(name: &str) -> Result<ScrollBlock, String> {
	Ok(match name {
		"" | "nearest" => ScrollBlock::Nearest,
		"start" => ScrollBlock::Start,
		"center" => ScrollBlock::Center,
		"end" => ScrollBlock::End,
		_ => return Err("unknown reveal alignment".into()),
	})
}

/// Scroll item `index` of a bound list into view.
pub(super) fn reveal(
	doc: &mut Document,
	list: NodeId,
	window: &Window,
	index: u32,
	block: &str,
) -> Result<(), String> {
	let block = self::block(block)?;
	if index >= window.len {
		return Err("reveal index out of range".into());
	}
	let row = index as usize / usize::from(window.columns).max(1);
	doc.reveal_item(list, row, block);
	Ok(())
}
