//! Keyed retention for a kind's data-driven children: the document's keyed
//! reconciliation ([`aiden_ui::Document::reconcile_children`]) with the
//! values each child was last drawn from, so a redraw touches only the
//! children that are new or whose value changed.

use std::{cell::RefCell, hash::Hash};

use aiden_hash::HashMap;
use aiden_ui::{Document, NodeId, Tag};

/// What [`keyed_children`] last drew under one parent, by key (with its
/// occurrence among equal keys).
pub(crate) struct Drawn<K, V>(HashMap<(K, usize), V>);

impl<K, V> Default for Drawn<K, V> {
	fn default() -> Self {
		Self(HashMap::default())
	}
}

/// [`keyed_children`] without the values last drawn: every row's element
/// comes back to fill, a kept key still keeping its element. For children
/// whose patch costs no more than the comparison (a bar's custom
/// properties), or whose parent keeps no state between draws.
pub(crate) fn keyed_rows<K, V>(
	doc: &mut aiden_ui::Document,
	parent: NodeId,
	rows: impl IntoIterator<Item = (K, V)>,
	mut mount: impl FnMut(&mut aiden_ui::Document, &V) -> NodeId,
) -> Vec<(NodeId, V)>
where
	K: Clone + Eq + Hash + 'static,
	V: Clone,
{
	let rows = occurrences(rows);
	let out = RefCell::new(Vec::with_capacity(rows.len()));
	doc.reconcile_children(
		parent,
		rows.iter().map(|(key, value)| (parent, key.clone(), value)),
		|doc, _, _, value| {
			let el = mount(doc, *value);
			out.borrow_mut().push((el, V::clone(*value)));
			el
		},
		|_, el, _, value| out.borrow_mut().push((el, V::clone(*value))),
	);
	out.into_inner()
}

/// Structural slots identified by their tag and permanent class names.
/// Optional siblings may appear or disappear without invalidating the
/// others. Data rows with their own identities use [`keyed_rows`] instead.
pub(crate) fn slots<I: IntoIterator<Item = (Tag, &'static str)>>(
	doc: &mut Document,
	parent: NodeId,
	parts: I,
) -> impl Iterator<Item = (NodeId, &'static str)> + use<I> {
	keyed_rows(doc, parent, parts.into_iter().map(|part| (part, part)), |doc, &(tag, classes)| {
		let el = doc.create(tag);
		for class in classes.split_ascii_whitespace() {
			doc.add_class(el, class);
		}
		el
	})
	.into_iter()
	.map(|(el, (_, classes))| (el, classes))
}

/// `rows` keyed by key and occurrence: a repeated key is its own child.
fn occurrences<K: Clone + Eq + Hash, V>(
	rows: impl IntoIterator<Item = (K, V)>,
) -> Vec<((K, usize), V)> {
	let mut seen: HashMap<K, usize> = HashMap::default();
	rows
		.into_iter()
		.map(|(key, value)| {
			let n = seen.entry(key.clone()).or_insert(0);
			let at = *n;
			*n += 1;
			((key, at), value)
		})
		.collect()
}

/// Makes `parent`'s children exactly `rows`, in order: a key kept keeps its
/// element (focus, hover, tooltips and motion with it) and moves only when
/// out of place, a new key's element comes from `mount` (built in the
/// document alone; [`crate::view::on_doc`] subscribes its view-only
/// handlers), and a key gone takes its element with it. A key repeated is
/// told apart by its occurrence, never merged. Returns the elements to fill,
/// with their values: the new ones and those whose value differs from what
/// `drawn` holds, which then holds `rows`' values.
pub(crate) fn keyed_children<K, V>(
	doc: &mut aiden_ui::Document,
	parent: NodeId,
	rows: impl IntoIterator<Item = (K, V)>,
	drawn: &mut Drawn<K, V>,
	mut mount: impl FnMut(&mut aiden_ui::Document, &V) -> NodeId,
) -> Vec<(NodeId, V)>
where
	K: Clone + Eq + Hash + 'static,
	V: Clone + PartialEq,
{
	let rows = occurrences(rows);
	let due = RefCell::new(Vec::new());
	let last = &drawn.0;
	doc.reconcile_children(
		parent,
		rows.iter().map(|(key, value)| (parent, key.clone(), value)),
		|doc, _, _, value| {
			let el = mount(doc, *value);
			due.borrow_mut().push((el, V::clone(*value)));
			el
		},
		|_, el, key, value| {
			if last.get(key) != Some(*value) {
				due.borrow_mut().push((el, V::clone(*value)));
			}
		},
	);
	drawn.0 = rows.into_iter().collect();
	due.into_inner()
}
