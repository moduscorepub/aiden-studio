//! Keyboard focus shared by the kit's surfaces and apps' own: focusing with
//! the view following, and roving choice groups.
//!
//! Tab itself is the engine's: a window-modal layer or one owning the
//! keyboard keeps it in its band, and a surface that holds focus over
//! something that would keep every Tab (a terminal grid) declares
//! [`Document::set_focus_boundary`] once on its root; [`Document::tab_stops`]
//! lists what Tab visits under a root. Focus moved by code goes through
//! [`focus`] so the target scrolls into view, as Tab's own navigation does.
//!
//! A group of choices (`role="radio"` segments, `role="tab"` page tabs)
//! is one Tab stop: [`roving`] gives the chosen item `tabindex="0"`, the
//! others `-1`, and moves through them with the arrow keys of its [`Axis`],
//! choosing (clicking) the item it lands on, as WAI-ARIA radio groups and
//! automatically activated tab lists do.
//!
//! ```ignore
//! let sheet = ui!(retain doc, parent => <div class="sheet">…</div>);
//! doc.set_focus_boundary(sheet, true);
//! aiden_kit::focus::roving(doc, tabs, Axis::Row);
//! aiden_kit::focus::focus(doc, search_field);
//! ```

use aiden_ui::{Document, Event, EventKind, Key, NodeId, ScrollBlock, Tag};

/// The arrow keys that move through a [`roving`] group (Home and End always
/// go to its ends).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
	/// ← →: a horizontal strip (tabs, segments); ↑ ↓ stay the container's.
	Row,
	/// ↑ ↓: a vertical list.
	Column,
	/// All four, as a radio group takes them.
	Both,
}

/// Scrolls every scroller around `node` as little as needed to show it.
pub fn reveal(doc: &mut Document, node: NodeId) {
	doc.scroll_into_view(node, ScrollBlock::Nearest);
}

/// Focuses `node` as Tab does: a text input's content selected, the view
/// scrolled to show it ([`reveal`]).
pub fn focus(doc: &mut Document, node: NodeId) {
	focus_doc(doc, node);
}

/// [`focus`] against a document (a retained component with no application
/// type).
pub fn focus_doc(doc: &mut Document, node: NodeId) {
	doc.focus(node);
	if doc.node(node).tag() == Some(Tag::Input) {
		let len = doc.input_value(node).len();
		doc.select_input_range(node, 0, len);
	}
	doc.scroll_into_view(node, ScrollBlock::Nearest);
}

/// The choices under `root` a [`roving`] group moves through: enabled
/// `role="radio"` / `role="tab"` buttons not marked `.off`, in tree order.
fn choices(doc: &Document, root: NodeId) -> Vec<NodeId> {
	let mut out = Vec::new();
	let mut stack: Vec<NodeId> = doc.children(root).iter().rev().copied().collect();
	while let Some(n) = stack.pop() {
		let role = doc
			.attr(n, "role")
			.and_then(|v| v.text().map(|t| t.into_owned()));
		if matches!(role.as_deref(), Some("radio" | "tab")) {
			if doc.attr(n, "disabled").is_none() && !doc.has_class(n, "off") {
				out.push(n);
			}
			continue;
		}
		let children: Vec<NodeId> = doc.children(n).iter().rev().copied().collect();
		stack.extend(children);
	}
	out
}

/// Whether choice `n` is the chosen one (`.on`, `aria-checked` or
/// `aria-selected`).
fn chosen(doc: &Document, n: NodeId) -> bool {
	let yes = |attr: &str| {
		doc.attr(n, attr)
			.and_then(|v| v.text().map(|t| t == "true"))
			.unwrap_or(false)
	};
	doc.has_class(n, "on") || yes("aria-checked") || yes("aria-selected")
}

/// Makes the chosen of `root`'s choices (else the first) its one Tab stop.
pub fn rove(doc: &mut Document, root: NodeId) {
	let items = choices(doc, root);
	let current = items.iter().position(|&n| chosen(doc, n)).unwrap_or(0);
	tab_stop(doc, &items, current);
}

/// Makes choice `item` of `root` its one Tab stop (a group whose arrows move
/// focus without choosing, such as a gallery previewing what it lands on);
/// no-op when `item` is not one of them.
pub fn rove_to(doc: &mut Document, root: NodeId, item: NodeId) {
	let items = choices(doc, root);
	if let Some(current) = items.iter().position(|&n| n == item) {
		tab_stop(doc, &items, current);
	}
}

/// Gives `items[current]` `tabindex="0"`, the others `-1`.
fn tab_stop(doc: &mut Document, items: &[NodeId], current: usize) {
	for (i, &n) in items.iter().enumerate() {
		doc.set_attr(n, "tabindex", if i == current { "0" } else { "-1" });
	}
}

/// Where a key moves in a group of `len` items from `at` along `axis`
/// (Home/End: the ends); `None` for other keys, with ⌘ ⌃ ⌥ held, or past
/// an end, so the key goes on to what holds the group (a settings page's
/// row navigation, a list around it).
fn stepped(ev: &Event, axis: Axis, len: usize, at: usize) -> Option<usize> {
	let m = ev.mods;
	if len == 0 || m.primary || m.secondary || m.alt {
		return None;
	}
	let row = matches!(axis, Axis::Row | Axis::Both);
	let column = matches!(axis, Axis::Column | Axis::Both);
	match ev.key.as_ref()? {
		Key::Left if row => at.checked_sub(1),
		Key::Up if column => at.checked_sub(1),
		Key::Right if row => Some(at + 1).filter(|&n| n < len),
		Key::Down if column => Some(at + 1).filter(|&n| n < len),
		Key::Home => Some(0),
		Key::End => Some(len - 1),
		_ => None,
	}
}

/// Makes `root`'s choices (`role="radio"` / `role="tab"` buttons) one Tab stop
/// ([`rove`]).
///
/// Its `axis` arrows, Home and End move focus to another
/// and click it (choosing it); an arrow past an end is left to the
/// group's container. A click on one makes it the Tab stop. Call once the
/// choices are mounted; a group that rebuilds them calls [`rove`] after.
pub fn roving(doc: &mut Document, root: NodeId, axis: Axis) {
	wire(doc, root, Some(axis), Activation::Follow);
}

/// [`roving`] along the axis `root`'s `aria-orientation` names when a key
/// arrives (`vertical`: the column, else the row).
///
/// For a group whose layout turns at runtime (a settings sheet's pages: a
/// strip, or a column once it has room).
pub fn roving_oriented(doc: &mut Document, root: NodeId) {
	wire(doc, root, None, Activation::Follow);
}

/// [`roving`] without choosing.
///
/// The arrows only move focus (and the Tab
/// stop with it), and ⏎ / Space press the focused item. For choices whose
/// click does more than choose (a window's tab strip switching tabs and
/// handing the keys to the tab).
pub fn roving_manual(doc: &mut Document, root: NodeId, axis: Axis) {
	wire(doc, root, Some(axis), Activation::Manual);
}

/// [`roving`] driven from the document, for a retained component with no
/// application type: its `axis` arrows, Home and End move focus within
/// `root` and call `activate` on the item they land on (the widget's own
/// selection), keeping the Tab stop with it. Clicks are the widget's own
/// (markup `on:click` or a bound handler).
pub fn roving_doc<Site: 'static>(
	doc: &mut Document,
	root: NodeId,
	axis: Axis,
	activate: impl Fn(&mut Document, NodeId) + 'static,
) {
	rove(doc, root);
	doc.bind_event::<Site, _>(root, EventKind::KeyDown, move |doc, ev| {
		if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
			return;
		}
		let items = choices(doc, root);
		let Some(at) = doc
			.focused()
			.and_then(|f| items.iter().position(|&n| n == f))
		else {
			return;
		};
		let Some(next) = stepped(ev, axis, items.len(), at) else {
			return;
		};
		ev.prevent();
		ev.stop();
		let target = items[next];
		focus_doc(doc, target);
		activate(doc, target);
		rove(doc, root);
	});
}

/// Whether a [`roving`] group's arrows choose what they land on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Activation {
	/// They click it.
	Follow,
	/// They only focus it.
	Manual,
}

/// Wires a roving group (see [`roving`]); without an `axis`, each key reads
/// it from `root`'s `aria-orientation` ([`roving_oriented`]).
fn wire(doc: &mut Document, root: NodeId, axis: Option<Axis>, activation: Activation) {
	rove(doc, root);
	doc.on_event(root, EventKind::KeyDown, move |doc: &mut Document, ev: &mut Event| {
		let items = choices(doc, root);
		let Some(at) = doc
			.focused()
			.and_then(|f| items.iter().position(|&n| n == f))
		else {
			return;
		};
		let axis = axis.unwrap_or_else(|| {
			let vertical = doc
				.attr(root, "aria-orientation")
				.and_then(|v| v.text())
				.is_some_and(|v| v == "vertical");
			if vertical { Axis::Column } else { Axis::Row }
		});
		let Some(next) = stepped(ev, axis, items.len(), at) else {
			return;
		};
		ev.prevent();
		ev.stop();
		let target = items[next];
		focus(doc, target);
		match activation {
			// The click bubbles to the handler below, which moves the Tab stop.
			Activation::Follow => {
				doc.click(target);
			},
			Activation::Manual => tab_stop(doc, &items, next),
		}
	});
	doc.on_event(root, EventKind::Click, move |doc: &mut Document, _: &mut Event| {
		if doc.contains(root) {
			rove(doc, root);
		}
	});
}
