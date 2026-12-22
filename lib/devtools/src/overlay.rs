//! The overlay the agent draws in the inspected document.
//!
//! Chrome's element highlight (margin, border, padding and content boxes in
//! their colors, with a `div.class  120 × 32` label) and the rect layers
//! other panels draw (paint flashing, layer borders, flex and grid outlines,
//! the fingers of touch emulation).
//!
//! It is real DOM, like the runtime's tooltip layer: one
//! `div[data-devtools=overlay]` last under `<body>`, `position:fixed`,
//! `pointer-events:none`, `aria-hidden`, styled inline only (no stylesheet
//! of its own), so hit testing, the accessibility tree and the app's sheets
//! never see it. The Elements tree hides it. Writes happen only when what it
//! shows changed.

use std::borrow::Cow;

use aiden_i18n::tr;
use aiden_ui::{
	Document, InlineStyle, NodeId, Tag,
	css::{Keyword, Property as P},
	gfx::{Insets, Rect, Size},
};

use crate::{ATTR, link::Highlight, node};

/// Chrome's highlight colors.
mod color {
	/// The content box.
	pub const CONTENT: &str = "rgba(111,168,220,.66)";
	/// The padding.
	pub const PADDING: &str = "rgba(147,196,125,.55)";
	/// The border.
	pub const BORDER: &str = "rgba(255,229,153,.66)";
	/// The margin.
	pub const MARGIN: &str = "rgba(246,178,107,.66)";
	/// A highlighted rect without a box model (a layer).
	pub const RECT: &str = "rgba(111,168,220,.5)";
}

/// A rect a panel draws in a named overlay layer ([`Overlay::marks`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
	/// The rect in viewport CSS px.
	pub rect:    Rect,
	/// Fill color (CSS).
	pub fill:    Option<Cow<'static, str>>,
	/// 1px outline color (CSS).
	pub outline: Option<Cow<'static, str>>,
	/// The outline is dashed.
	pub dashed:  bool,
	/// A small tag at its top-left corner.
	pub label:   Option<String>,
	/// It is the ellipse inside `rect` (a finger), not the rect.
	pub round:   bool,
}

/// The highlight's elements.
#[derive(Clone, Copy, Debug)]
struct Boxes {
	/// The margin ring.
	margin:  NodeId,
	/// The border ring.
	border:  NodeId,
	/// The padding ring, filled with the content color.
	padding: NodeId,
	/// The label.
	label:   NodeId,
	/// The label's name part.
	name:    NodeId,
	/// The label's size part.
	size:    NodeId,
}

/// A pooled mark element and what it last showed.
#[derive(Debug)]
struct Slot {
	/// The element.
	node:  NodeId,
	/// Last mark and the zoom it was placed at; `None` while hidden.
	shown: Option<(Mark, f32)>,
}

/// The overlay in one inspected document.
#[derive(Debug, Default)]
pub struct Overlay {
	/// `div[data-devtools=overlay]`, once created.
	root:   Option<NodeId>,
	/// The highlight's elements, once created.
	boxes:  Option<Boxes>,
	/// Last highlight, viewport and zoom; `None` while hidden.
	shown:  Option<(Geometry, Size, f32)>,
	/// Named mark layers and their pooled elements.
	layers: Vec<(&'static str, Vec<Slot>)>,
}

impl Overlay {
	/// The overlay's root element, once created.
	pub const fn root(&self) -> Option<NodeId> {
		self.root
	}

	/// Whether `node` is the overlay or inside it.
	pub fn contains(&self, doc: &Document, node: NodeId) -> bool {
		self
			.root
			.is_some_and(|root| doc.inclusive_ancestors(node).any(|a| a == root))
	}

	/// Shows `what` (the element's box model, or a rect) or hides the
	/// highlight. Call every serve while it shows: the element may move.
	pub fn highlight(&mut self, doc: &mut Document, what: Option<&Highlight>) {
		let geometry = what.and_then(|what| match what {
			Highlight::Node(node) => node_geometry(doc, *node),
			Highlight::Rect { rect, label } => Some(rect_geometry(*rect, label)),
		});
		let Some(geometry) = geometry else {
			if self.shown.take().is_some()
				&& let Some(boxes) = self.boxes
			{
				for node in [boxes.margin, boxes.border, boxes.padding, boxes.label] {
					doc.style(node).set(P::Display, Keyword::None);
				}
			}
			return;
		};
		let root = self.ensure_root(doc);
		let zoom = doc.node(root).style().computed.zoom();
		let boxes = match self.boxes {
			Some(boxes) if doc.contains(boxes.margin) => boxes,
			_ => {
				let boxes = make_boxes(doc, root);
				self.boxes = Some(boxes);
				self.shown = None;
				boxes
			},
		};
		let shown = (geometry, doc.viewport, zoom);
		if self.shown.as_ref() != Some(&shown) {
			shown.0.place(doc, boxes, zoom);
			self.shown = Some(shown);
		}
	}

	/// Shows `marks` as layer `layer` (replacing what it showed; empty
	/// removes it).
	pub fn marks(&mut self, doc: &mut Document, layer: &'static str, marks: &[Mark]) {
		if marks.is_empty() && !self.layers.iter().any(|(name, _)| *name == layer) {
			return;
		}
		let root = self.ensure_root(doc);
		let zoom = doc.node(root).style().computed.zoom();
		let at = self
			.layers
			.iter()
			.position(|(name, _)| *name == layer)
			.unwrap_or_else(|| {
				self.layers.push((layer, Vec::new()));
				self.layers.len() - 1
			});
		if marks.is_empty() {
			for slot in self.layers.remove(at).1 {
				doc.remove(slot.node);
			}
			return;
		}
		let pool = &mut self.layers[at].1;
		pool.retain(|slot| doc.contains(slot.node));
		while pool.len() < marks.len() {
			let node = doc.create(Tag::Div);
			doc.append(root, node);
			pool.push(Slot { node, shown: None });
		}
		for (i, slot) in pool.iter_mut().enumerate() {
			let Some(mark) = marks.get(i) else {
				if slot.shown.take().is_some() {
					doc.style(slot.node).set(P::Display, Keyword::None);
					doc.set_text(slot.node, "");
				}
				continue;
			};
			if slot
				.shown
				.as_ref()
				.is_some_and(|(m, z)| m == mark && *z == zoom)
			{
				continue;
			}
			doc.set_style(slot.node, mark_style(mark, zoom));
			doc.set_text(slot.node, mark.label.as_deref().unwrap_or(""));
			slot.shown = Some((mark.clone(), zoom));
		}
	}

	/// Removes the overlay from the document (the devtools closed).
	pub fn clear(&mut self, doc: &mut Document) {
		if let Some(root) = self.root.take() {
			doc.remove(root);
		}
		*self = Self::default();
	}

	/// The root, created (or re-created after the app cleared `<body>`) as
	/// the body's last child.
	fn ensure_root(&mut self, doc: &mut Document) -> NodeId {
		if let Some(root) = self.root
			&& doc.is_attached(root)
		{
			return root;
		}
		*self = Self::default();
		let root = doc.create(Tag::Div);
		doc.set_attr(root, ATTR, "overlay");
		doc.set_attr(root, "aria-hidden", "true");
		doc.set_style(
			root,
			"position:fixed;left:0;top:0;width:0;height:0;overflow:visible;pointer-events:none;\
			 z-index:2147483647;margin:0;padding:0;border:0",
		);
		let body = doc.body();
		doc.append(body, root);
		self.root = Some(root);
		root
	}
}

/// What the highlight shows, in viewport CSS px.
#[derive(Debug, PartialEq)]
struct Geometry {
	/// Margin box (none for a bare rect).
	margin:  Option<Rect>,
	/// Margin widths.
	margins: Insets,
	/// Border box.
	border:  Rect,
	/// Border widths.
	borders: Insets,
	/// Padding widths.
	padding: Insets,
	/// The fill when there is no box model.
	plain:   bool,
	/// The label's name.
	name:    String,
	/// The label's size.
	size:    String,
}

impl Geometry {
	/// Places the boxes in overlay CSS px (viewport px over `zoom`).
	fn place(&self, doc: &mut Document, boxes: Boxes, zoom: f32) {
		let viewport = doc.viewport;
		let z = |v: f32| v / zoom.max(0.01);
		let mut ring = |node, rect: Option<Rect>, widths: Insets| {
			let Some(rect) = rect else {
				doc.style(node).set(P::Display, Keyword::None);
				return;
			};
			doc.style(node)
				.clear(P::Display)
				.set(P::Left, z(rect.x))
				.set(P::Top, z(rect.y))
				.set(P::Width, z(rect.w.max(0.0)))
				.set(P::Height, z(rect.h.max(0.0)))
				.set(P::BorderTopWidth, z(widths.top))
				.set(P::BorderRightWidth, z(widths.right))
				.set(P::BorderBottomWidth, z(widths.bottom))
				.set(P::BorderLeftWidth, z(widths.left));
		};
		ring(boxes.margin, self.margin, self.margins);
		ring(boxes.border, (!self.plain).then_some(self.border), self.borders);
		ring(boxes.padding, Some(self.border.inset(&self.borders)), self.padding);
		doc.style(boxes.padding).text(
			P::BackgroundColor,
			if self.plain {
				color::RECT
			} else {
				color::CONTENT
			},
		);
		// Below the box when it fits in the viewport, else above it, else
		// inside its top.
		let outer = self.margin.unwrap_or(self.border);
		let (h, gap) = (22.0, 6.0);
		let y = if outer.y + outer.h + gap + h <= viewport.h {
			outer.y + outer.h + gap
		} else if outer.y - gap - h >= 0.0 {
			outer.y - gap - h
		} else {
			outer.y.max(0.0) + gap
		};
		let x = outer.x.clamp(0.0, (viewport.w - 120.0).max(0.0));
		doc.style(boxes.label)
			.set(P::Display, Keyword::Flex)
			.set(P::Left, z(x))
			.set(P::Top, z(y))
			.set(P::Height, z(h));
		doc.set_text(boxes.name, &self.name);
		doc.set_text(boxes.size, &self.size);
	}
}

/// The box model of element `node`, or `None` when it shows nothing.
fn node_geometry(doc: &Document, node: NodeId) -> Option<Geometry> {
	if !doc.contains(node) || !doc.is_attached(node) || doc.node(node).is_text() {
		return None;
	}
	let r = doc.rect_now(node).raw();
	let n = doc.node(node);
	let base = doc
		.parent(node)
		.map_or(doc.viewport.w, |p| doc.node(p).layout().width);
	let style = &n.style().computed;
	let margins = Insets {
		top:    style.px(P::MarginTop, base).max(0.0),
		right:  style.px(P::MarginRight, base).max(0.0),
		bottom: style.px(P::MarginBottom, base).max(0.0),
		left:   style.px(P::MarginLeft, base).max(0.0),
	};
	let margin = r.outset_by(&margins);
	Some(Geometry {
		margin: Some(margin),
		margins,
		border: r,
		borders: n.layout().border,
		padding: n.layout().padding,
		plain: false,
		name: node::describe(doc, node),
		size: tr!("overlay.dimensions", width = round(r.w), height = round(r.h)),
	})
}

/// A bare highlighted rect.
fn rect_geometry(rect: Rect, label: &str) -> Geometry {
	Geometry {
		margin:  None,
		margins: Insets::ZERO,
		border:  rect,
		borders: Insets::ZERO,
		padding: Insets::ZERO,
		plain:   true,
		name:    label.to_owned(),
		size:    tr!("overlay.dimensions", width = round(rect.w), height = round(rect.h)),
	}
}

/// The highlight's elements under `root`.
fn make_boxes(doc: &mut Document, root: NodeId) -> Boxes {
	let mut div = || {
		let node = doc.create(Tag::Div);
		doc.append(root, node);
		node
	};
	let (margin, border, padding, label) = (div(), div(), div(), div());
	for (node, color) in
		[(margin, color::MARGIN), (border, color::BORDER), (padding, color::PADDING)]
	{
		doc.set_style(
			node,
			InlineStyle::from(
				"position:absolute;box-sizing:border-box;border-style:solid;background:transparent",
			)
			.with_text(P::BorderColor, color),
		);
	}
	doc.set_style(
		label,
		"position:absolute;align-items:center;gap:8px;padding:0 \
		 8px;border-radius:4px;background:#fff;color:#1d1d1f;box-shadow:0 0 0 1px rgba(0,0,0,.12),0 \
		 6px 16px -6px rgba(0,0,0,.4);font:500 11px/1 var(--sans,system-ui);white-space:nowrap",
	);
	let name = doc.create(Tag::Span);
	doc.set_style(name, "color:#a626a4");
	doc.append(label, name);
	let size = doc.create(Tag::Span);
	doc.set_style(size, "color:#6e6e73");
	doc.append(label, size);
	Boxes { margin, border, padding, label, name, size }
}

/// The inline style of a layer mark.
fn mark_style(mark: &Mark, zoom: f32) -> InlineStyle {
	let z = |v: f32| v / zoom.max(0.01);
	let Rect { x, y, w, h } = mark.rect;
	let mut style = InlineStyle::from(
		"position:absolute;box-sizing:border-box;font:500 10px/14px \
		 var(--sans,system-ui);color:#fff;padding:0 3px;white-space:nowrap;overflow:visible",
	)
	.with(P::Left, z(x))
	.with(P::Top, z(y))
	.with(P::Width, z(w.max(0.0)))
	.with(P::Height, z(h.max(0.0)));
	if let Some(fill) = &mark.fill {
		style = style.with_text(P::BackgroundColor, fill);
	}
	if let Some(outline) = &mark.outline {
		style = style
			.with_text(P::BorderWidth, "1px")
			.with_text(P::BorderStyle, if mark.dashed { "dashed" } else { "solid" })
			.with_text(P::BorderColor, outline);
	}
	if mark.round {
		style = style.with_text(P::BorderRadius, "50%");
	}
	style
}

/// `v` rounded to two decimals, without trailing zeros (`120`, `120.5`).
fn round(v: f32) -> String {
	let s = format!("{v:.2}");
	s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
