//! Declarative widget faces: a widget's skin (`skins`) says what it draws as
//! a tree of elements ([`El`]: HTML or SVG, with classes, attributes, inline
//! style and text or an icon), and [`sync`] brings the widget's DOM to it.
//!
//! A tree of the same shape as the one drawn before (the same tags, child
//! counts, kinds of content and icons, level by level) is updated in place:
//! classes, attributes, inline styles and text change on the elements already
//! there, so CSS transitions run and nothing flickers. Any other tree is
//! mounted afresh.
//!
//! ```ignore
//! El::span("wg-cpu-cores").kids(cores.iter().map(|&load| {
//! 	El::span("wg-cpu-core").style(InlineStyle::new().with(Property::Height, Length::Percent(load * 100.0)))
//! }))
//! ```

use aiden_ui::{Document, EventKind, InlineStyle, NodeId, Tag};

use super::draw::{Act, Glyph};

/// One element of a widget's face.
#[derive(Clone, Debug, PartialEq)]
pub struct El {
	/// Its tag.
	tag:   Tag,
	/// Its classes, space-separated.
	class: String,
	/// Its attributes (an SVG's `viewBox`, a path's `d`, `title`).
	attrs: Vec<(&'static str, String)>,
	/// Only styled elements need the inline declaration slots.
	style: Option<Box<InlineStyle>>,
	/// What a click on it does (outside the editor), in place of the
	/// widget's own click.
	act:   Option<Act>,
	/// What it holds.
	body:  Body,
}

/// What an [`El`] holds: nothing, text, an icon, or elements.
#[derive(Clone, Debug, PartialEq)]
enum Body {
	/// Nothing.
	None,
	/// Text.
	Text(String),
	/// An icon, sized by the sheet.
	Glyph(Glyph),
	/// Elements.
	Kids(Vec<El>),
}

impl El {
	/// An empty `tag` element of classes `class`.
	pub fn new(tag: Tag, class: impl Into<String>) -> Self {
		Self { tag, class: class.into(), attrs: Vec::new(), style: None, act: None, body: Body::None }
	}

	/// A `span` of classes `class`.
	pub fn span(class: impl Into<String>) -> Self {
		Self::new(Tag::Span, class)
	}

	/// An `svg` of classes `class` drawing `w` × `h` user units (its
	/// `viewBox`), `aria-hidden`; the sheet sizes it.
	pub fn svg(class: impl Into<String>, w: f64, h: f64) -> Self {
		Self::new(Tag::Svg, class)
			.attr("viewBox", format!("0 0 {w} {h}"))
			.attr("aria-hidden", "true")
	}

	/// A `span` of classes `class` holding icon `glyph`.
	pub fn icon(class: impl Into<String>, glyph: Glyph) -> Self {
		Self::span(class).attr("aria-hidden", "true").glyph(glyph)
	}

	/// It with attribute `name` set to `value`.
	#[must_use]
	pub fn attr(mut self, name: &'static str, value: impl Into<String>) -> Self {
		let value = value.into();
		match self.attrs.iter_mut().find(|(n, _)| *n == name) {
			Some((_, v)) => *v = value,
			None => self.attrs.push((name, value)),
		}
		self
	}

	/// It with class `class` added when `on`.
	#[must_use]
	pub fn class_if(mut self, class: &str, on: bool) -> Self {
		if on {
			if !self.class.is_empty() {
				self.class.push(' ');
			}
			self.class.push_str(class);
		}
		self
	}

	/// It with the given inline declarations.
	#[must_use]
	pub fn style(mut self, style: InlineStyle) -> Self {
		self.style = Some(Box::new(style));
		self
	}

	/// It as a button doing `act` on a click (a plugin segment's command),
	/// instead of the widget's own click (its card); the editor's clicks
	/// stay the editor's.
	#[must_use]
	pub fn act(mut self, act: Act) -> Self {
		self.act = Some(act);
		self.attr("role", "button")
	}

	/// It holding `text`.
	#[must_use]
	pub fn text(mut self, text: impl Into<String>) -> Self {
		self.body = Body::Text(text.into());
		self
	}

	/// It holding icon `glyph`.
	#[must_use]
	pub fn glyph(mut self, glyph: Glyph) -> Self {
		self.body = Body::Glyph(glyph);
		self
	}

	/// It with `kid` appended.
	#[must_use]
	pub fn kid(mut self, kid: Self) -> Self {
		match &mut self.body {
			Body::Kids(kids) => kids.push(kid),
			body => *body = Body::Kids(vec![kid]),
		}
		self
	}

	/// It with `kids` appended.
	#[must_use]
	pub fn kids(mut self, kids: impl IntoIterator<Item = Self>) -> Self {
		match &mut self.body {
			Body::Kids(have) => have.extend(kids),
			body => *body = Body::Kids(kids.into_iter().collect()),
		}
		self
	}
}

/// Brings `host`'s first children to `els`, which replace `was` (what they
/// showed; `None`: nothing of them is mounted): in place when `was` has
/// their shape, else mounted afresh (children after them, such as the
/// editor's remove button, stay).
pub fn sync(doc: &mut Document, host: NodeId, was: Option<&[El]>, els: &[El]) {
	let mounted = content(doc, host);
	match was {
		Some(was) if same_shape(was, els) && mounted.len() >= els.len() => {
			for ((&node, was), el) in mounted.iter().zip(was).zip(els) {
				patch(doc, node, was, el);
			}
		},
		_ => {
			let before = mounted.get(was.map_or(0, <[El]>::len)).copied();
			for &node in mounted.iter().take(was.map_or(0, <[El]>::len)) {
				doc.remove(node);
			}
			for el in els {
				let node = mount(doc, el);
				doc.insert_before(host, node, before);
			}
		},
	}
}

/// Whether `a` and `b` have one shape: the same tags, child counts, kinds of
/// content and icons, level by level.
fn same_shape(a: &[El], b: &[El]) -> bool {
	a.len() == b.len()
		&& a.iter().zip(b).all(|(a, b)| {
			a.tag == b.tag
				&& a.act == b.act
				&& match (&a.body, &b.body) {
					(Body::None, Body::None) | (Body::Text(_), Body::Text(_)) => true,
					(Body::Glyph(x), Body::Glyph(y)) => x == y,
					(Body::Kids(x), Body::Kids(y)) => same_shape(x, y),
					_ => false,
				}
		})
}

/// Creates `el`'s element and what it holds (not yet in the document).
fn mount(doc: &mut Document, el: &El) -> NodeId {
	let node = doc.create(el.tag);
	for class in el.class.split_whitespace() {
		doc.add_class(node, class);
	}
	for (name, value) in &el.attrs {
		doc.set_attr(node, name, value.clone());
	}
	if let Some(style) = el.style.as_deref() {
		doc.set_style(node, style.clone());
	}
	if let Some(act) = el.act.clone() {
		doc.on(node, EventKind::Click, move |doc, ev| {
			if doc
				.closest(ev.current, "#widgetbar:not(.editing)")
				.is_none()
			{
				return;
			}
			ev.stop();
			let act = act.clone();
			crate::view::defer(doc, move |app| {
				if !super::editing(app) {
					super::act(app, &act);
				}
			});
		});
	}
	match &el.body {
		Body::None => {},
		Body::Text(text) => doc.set_text(node, text),
		Body::Glyph(glyph) => super::draw::glyph_into(doc, node, glyph),
		Body::Kids(kids) => {
			for kid in kids {
				let child = mount(doc, kid);
				doc.append(node, child);
			}
		},
	}
	node
}

/// Updates element `node`, which shows `was`, to show `el` (of its shape).
fn patch(doc: &mut Document, node: NodeId, was: &El, el: &El) {
	if was.class != el.class {
		for class in was.class.split_whitespace() {
			if !el.class.split_whitespace().any(|c| c == class) {
				doc.remove_class(node, class);
			}
		}
		for class in el.class.split_whitespace() {
			doc.add_class(node, class);
		}
	}
	if was.attrs != el.attrs {
		for (name, _) in &was.attrs {
			if !el.attrs.iter().any(|(n, _)| n == name) {
				doc.remove_attr(node, name);
			}
		}
		for (name, value) in &el.attrs {
			doc.set_attr(node, name, value.clone());
		}
	}
	if was.style != el.style {
		doc.set_style(node, el.style.as_deref().cloned().unwrap_or_default());
	}
	match (&was.body, &el.body) {
		(Body::Text(a), Body::Text(b)) if a != b => doc.set_text(node, b),
		(Body::Kids(a), Body::Kids(b)) => {
			for ((kid, was), el) in content(doc, node).into_iter().zip(a).zip(b) {
				patch(doc, kid, was, el);
			}
		},
		_ => {},
	}
}

/// `node`'s children an [`El`] can stand for: not the `::before` / `::after`
/// boxes its sheet generates, which the style stage adds whenever a rule
/// starts matching (`::before` first: the divided look's hairline on
/// `.wg.next`), so counting them would pair every element with the one
/// before it.
fn content(doc: &Document, node: NodeId) -> Vec<NodeId> {
	doc.children(node)
		.iter()
		.copied()
		.filter(|&c| doc.node(c).pseudo.is_none())
		.collect()
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use aiden_ui::css::{Length, Property};

	use super::*;
	use crate::{session::Session, settings::Settings, view::Aiden};

	/// A tree of the same shape updates the elements already drawn (so
	/// transitions run); another shape replaces them, and what follows them
	/// in the host stays. A `::before` the host's sheet generates after the
	/// first draw (the divided look's hairline) is none of them.
	#[test]
	fn a_tree_of_one_shape_updates_in_place() {
		let mut app = Aiden::new(Session::new(Settings::default(), PathBuf::from("/tmp"), true));
		let doc = &mut app.ui;
		doc.add_sheet("probe", ".hair::before { content: ''; }");
		let host = doc.create(Tag::Span);
		let body = doc.body();
		doc.append(body, host);
		let tail = doc.create(Tag::Span);
		doc.append(host, tail);
		let bar = |pct: u8, text: &str| {
			let style = InlineStyle::new().with(Property::Width, Length::Percent(f32::from(pct)));
			vec![El::span("bar").kid(El::span("fill").style(style)), El::span("v").text(text)]
		};
		let a = bar(10, "10%");
		sync(doc, host, None, &a);
		let fill = doc.children(doc.children(host)[0])[0];
		doc.add_class(host, "hair");
		doc.update(0.0);
		assert!(doc.node(doc.children(host)[0]).pseudo.is_some(), "the ::before comes first");
		let b = bar(40, "40%");
		sync(doc, host, Some(&a), &b);
		let drawn = content(doc, host);
		assert_eq!(doc.children(drawn[0])[0], fill, "the fill is the one drawn before");
		assert_eq!(doc.text_content(drawn[1]), "40%");
		let c = vec![El::span("v").text("—")];
		sync(doc, host, Some(&b), &c);
		let drawn = content(doc, host);
		assert_eq!(drawn.len(), 2, "the new tree, then the tail");
		assert_eq!(doc.text_content(drawn[0]), "—");
		assert_eq!(drawn[1], tail);
	}
}
