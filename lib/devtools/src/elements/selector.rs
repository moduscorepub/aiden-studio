//! Unique CSS selectors for inspected elements: Copy selector, the
//! console's `$("…")` paths and the recorder's steps.
//!
//! The shortest selector that matches the element alone, built from the
//! most stable features first: `#id`, then `[data-*]`, `[aria-label]` and
//! `[role]` attributes, then classes, then `:nth-child()`, prefixed by
//! ancestors (`>` steps) only while the element's own features are
//! ambiguous.

use aiden_ui::{Document, NodeId, NodeKind};

/// Attributes whose values identify an element well enough for a
/// selector, most stable first.
const ATTRS: &[&str] = &["data-testid", "data-id", "aria-label", "name", "role", "title"];

/// Ancestor steps a selector takes at most before it gives up on
/// shortening and returns the full `>` path from the body.
const DEPTH: usize = 6;

/// The shortest selector matching `node` alone in `doc` (`#save`,
/// `.tab-row > button:nth-child(2)`); the full child path from `<html>`
/// when no shorter one is unique. Text nodes get their parent's selector.
pub fn unique(doc: &Document, node: NodeId) -> String {
	let node = if doc.node(node).is_text() {
		doc.parent(node).unwrap_or(node)
	} else {
		node
	};
	let mut path: Vec<String> = Vec::new();
	let mut at = node;
	for _ in 0..DEPTH {
		let candidates = steps(doc, at);
		for step in &candidates {
			let selector = join(step, &path);
			if is_unique(doc, &selector, node) {
				return selector;
			}
		}
		// Ambiguous on its own: keep the most specific step and qualify it
		// by the parent.
		let Some(best) = candidates.into_iter().last() else {
			break;
		};
		path.insert(0, best);
		match doc.parent(at) {
			Some(parent) if doc.node(parent).tag().is_some() => at = parent,
			_ => break,
		}
	}
	full_path(doc, node)
}

/// Candidate compound selectors for `node` alone, most stable first, the
/// last one the most specific (`tag.classes:nth-child(n)`).
fn steps(doc: &Document, node: NodeId) -> Vec<String> {
	let n = doc.node(node);
	let NodeKind::Element(tag) = n.kind else {
		return Vec::new();
	};
	let tag = tag.name();
	let mut out = Vec::new();
	if let Some(id) = doc.attr(node, "id").and_then(|v| v.text())
		&& is_ident(&id)
	{
		out.push(format!("#{id}"));
	}
	for name in ATTRS {
		if let Some(value) = doc.attr(node, name).and_then(|v| v.text())
			&& !value.is_empty()
		{
			out.push(format!("{tag}[{name}=\"{}\"]", escape(&value)));
		}
	}
	let mut classes = String::new();
	for class in n.classes.iter().map(|c| c.text()).filter(|c| is_ident(c)) {
		classes.push('.');
		classes.push_str(&class);
	}
	if !classes.is_empty() {
		out.push(format!("{tag}{classes}"));
	}
	out.push(tag.to_owned());
	out.push(format!("{tag}{classes}:nth-child({})", nth(doc, node)));
	out
}

/// `step` followed by the descendant path `path`, joined by `>`.
fn join(step: &str, path: &[String]) -> String {
	let mut s = step.to_owned();
	for p in path {
		s.push_str(" > ");
		s.push_str(p);
	}
	s
}

/// Whether `selector` matches exactly `node` (and parses).
fn is_unique(doc: &Document, selector: &str, node: NodeId) -> bool {
	doc.query_all(selector)
		.is_ok_and(|found| found.len() == 1 && found[0] == node)
}

/// The `>` path of `:nth-child` steps from `<html>` down to `node`.
fn full_path(doc: &Document, node: NodeId) -> String {
	let mut steps: Vec<String> = doc
		.inclusive_ancestors(node)
		.filter_map(|n| {
			let tag = doc.node(n).tag()?.name();
			Some(if doc.parent(n).is_some() {
				format!("{tag}:nth-child({})", nth(doc, n))
			} else {
				tag.to_owned()
			})
		})
		.collect();
	steps.reverse();
	steps.join(" > ")
}

/// `node`'s 1-based position among its parent's element children.
fn nth(doc: &Document, node: NodeId) -> usize {
	doc.parent(node).map_or(1, |parent| {
		doc.children(parent)
			.iter()
			.filter(|c| doc.node(**c).tag().is_some())
			.position(|c| *c == node)
			.map_or(1, |i| i + 1)
	})
}

/// Whether `s` is a CSS identifier usable without escapes.
fn is_ident(s: &str) -> bool {
	let mut chars = s.chars();
	chars
		.next()
		.is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
		&& chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `value` escaped for a double-quoted attribute selector.
fn escape(value: &str) -> String {
	value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, Tag};

	use super::unique;

	#[test]
	fn prefers_an_id_then_attributes_then_classes_then_position() {
		let mut doc = Document::new();
		let body = doc.body();
		let el = |doc: &mut Document, parent, tag, classes: &[&str]| {
			let n = doc.create(tag);
			for c in classes {
				doc.add_class(n, c);
			}
			doc.append(parent, n);
			n
		};
		let bar = el(&mut doc, body, Tag::Div, &["bar"]);
		let save = el(&mut doc, bar, Tag::Button, &["btn"]);
		doc.set_attr(save, "id", "save");
		let first = el(&mut doc, bar, Tag::Button, &["btn"]);
		doc.set_attr(first, "aria-label", "Close");
		let plain = el(&mut doc, bar, Tag::Button, &["btn"]);
		let other = el(&mut doc, body, Tag::Div, &["bar"]);
		let twin = el(&mut doc, other, Tag::Button, &["btn"]);
		assert_eq!(unique(&doc, save), "#save");
		assert_eq!(unique(&doc, first), "button[aria-label=\"Close\"]");
		assert_eq!(unique(&doc, plain), "button.btn:nth-child(3)");
		for node in [save, first, plain, twin] {
			let found = doc.query_all(&unique(&doc, node)).unwrap();
			assert_eq!(found, vec![node], "{}", unique(&doc, node));
		}
	}
}
