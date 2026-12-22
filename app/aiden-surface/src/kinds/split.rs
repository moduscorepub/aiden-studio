//! Splits (`docs/src/elements/layout.md`): `split`, panes the user resizes
//! by dragging the handles between them, in three looks.
//!
//! DOM: `div.sf.sf-split[data-variant=hairline|gutter|tiles][data-dir=row|col]
//! [.held]` > `div.sf-split-box[.fill]` holding, for each child in order, a
//! `div.sf-split-pane > div.sf-split-body > ` the child's element, and
//! between two panes a `div.sf-split-handle[role=separator][.active][.held]`
//! with `span.sf-split-grip` (six `span.sf-split-dot`s, which only the
//! gutter shows) and `span.sf-split-tip > (span.a, span.sep, span.b)`: the
//! shares of the panes before and after it, shown while it is held.
//!
//! Sizes: each pane's `flex-grow` is its fraction over a zero basis, so the
//! panes share what the handles leave; `min` (per pane) is its `min-width`
//! (`min-height` stacked) and bounds a drag too. `h` is the box's height
//! (stacked splits default to 12 lines); a split that grows fills its box.
//!
//! Pointer-only like `el` controls: a drag moves the boundary between the two
//! panes beside the handle at once, both kept at their minimums; the release
//! remembers the fractions by sibling-scoped `key` (else id) in
//! [`Local::splits`](crate::view::Local::splits) and sends `change {value}`. A
//! double click on a handle puts every pane back to `sizes`. A change of
//! `sizes` drops the local fractions, so a program mirroring `change` stays the
//! owner. Surfaces that do not listen draw handles that do not move.

use serde_json::{Value, json};
use aiden_i18n::tr;
use aiden_kit::{Axis, MultiSplit, pane_fractions};
use aiden_term::{Node, surface::Derived};
use aiden_ui::{Document, Event, EventKind, NodeId, PointerButton, Tag, css::Property};

use crate::{
	props::{Extent, Props},
	view::{Cx, Mounted, Pass, State},
};

/// Dots of the gutter's grip (2 × 3).
const DOTS: usize = 6;

/// A drawn split, as its handle handlers read it.
#[derive(Default)]
struct Split {
	/// The box the panes and handles sit in.
	frame:   Option<NodeId>,
	panes:   Vec<Pane>,
	/// `panes.len() - 1` handles, the one after each pane but the last.
	handles: Vec<Handle>,
	/// Stacked (`dir: "col"`): the handles move up and down.
	col:     bool,
	/// Kit-owned pane geometry and interaction state.
	model:   MultiSplit,
	/// Each pane's `min`.
	mins:    Vec<Option<Extent>>,
	/// The local-state identity ([`local`]).
	key:     String,
	/// Props epoch last patched.
	props:   Derived<()>,
}

/// One pane's elements.
struct Pane {
	el:   NodeId,
	/// Holds the child's element.
	body: NodeId,
}

/// One handle's elements.
struct Handle {
	el: NodeId,
	/// The tip's share of the pane before the handle.
	a:  NodeId,
	/// The tip's share of the pane after it.
	b:  NodeId,
}

/// Builds or patches a split (see the module docs).
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let el = m.el;
	if pass.first {
		let frame = div(cx.ui, el, "sf-split-box");
		m.state::<Split>().frame = Some(frame);
	}
	let Some(frame) = m.state::<Split>().frame else {
		return;
	};
	let ids = node.children();
	let rebuilt = frames(cx, node.id(), m.state::<Split>(), frame, ids.len());
	let mut kids = Vec::with_capacity(ids.len());
	for (i, id) in ids.iter().enumerate() {
		let body = m.state::<Split>().panes[i].body;
		kids.extend(cx.place_children(body, std::slice::from_ref(id)));
	}
	m.kids = kids;
	let epoch = cx.doc().node_epoch(node);
	let force = cx.st.look.force;
	let props_due = {
		let s = m.state::<Split>();
		if force {
			s.props.clear();
		}
		if rebuilt || s.props.get(epoch).is_none() {
			s.props.set(epoch, ());
			true
		} else {
			false
		}
	};
	if props_due {
		patch(cx, node, m, frame);
	}
}

/// Applies the props: look, direction, height, minimums and fractions.
fn patch(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, frame: NodeId) {
	let p = Props(node.props());
	let el = m.el;
	let n = node.children().len();
	let variant = match p.str("variant") {
		Some("gutter") => "gutter",
		Some("tiles") => "tiles",
		_ => "hairline",
	};
	let col = p.str("dir") == Some("col");
	let ui = &mut *cx.ui;
	ui.set_attr(el, "data-variant", variant);
	ui.set_attr(el, "data-dir", if col { "col" } else { "row" });
	ui.toggle_class(frame, "fill", p.num("grow").is_some_and(|g| g > 0.0));
	Extent::apply(&mut ui.style(frame), Property::Height, p.get("h").and_then(Extent::parse));
	let prop = sizes(p, n);
	let key = local(node);
	let s = m.state::<Split>();
	// The program's change of `sizes` wins over the user's drags.
	if s.model.default_changed(&prop) {
		cx.st.local.splits.remove(&key);
	}
	s.col = col;
	s.model.set_axis(if col { Axis::Column } else { Axis::Row });
	s.mins = mins(p, n);
	let (dim, other) = if col {
		(Property::MinHeight, Property::MinWidth)
	} else {
		(Property::MinWidth, Property::MinHeight)
	};
	for (pane, min) in s.panes.iter().zip(&s.mins) {
		let mut style = ui.style(pane.el);
		style.clear(other);
		Extent::apply(&mut style, dim, *min);
	}
	let active = p.count("active");
	for (i, h) in s.handles.iter().enumerate() {
		ui.toggle_class(h.el, "active", active == Some(i));
		ui.set_attr(h.el, "aria-orientation", if col { "horizontal" } else { "vertical" });
		ui.set_attr(h.el, "title", tr!("split.double_click_to_reset"));
	}
	let fr = cx
		.st
		.local
		.splits
		.get(&key)
		.filter(|f| f.len() == n)
		.cloned()
		.unwrap_or_else(|| prop.clone());
	s.key = key;
	let (model, handles) = (&mut s.model, &s.handles);
	model.sync(ui, prop, fr, tip(handles));
}

/// Makes `frame` hold `n` panes with handles between them when it holds
/// another number, with handlers for node `id`; returns whether it did. The
/// children's elements are lifted out of the old panes first, so removing
/// those never takes a child's element with it.
fn frames(cx: &mut Cx<'_>, id: &str, s: &mut Split, frame: NodeId, n: usize) -> bool {
	if s.panes.len() == n {
		return false;
	}
	let ui = &mut *cx.ui;
	for pane in std::mem::take(&mut s.panes) {
		for kid in ui.children(pane.body).to_vec() {
			ui.lift(kid);
		}
		ui.remove(pane.el);
	}
	for h in std::mem::take(&mut s.handles) {
		ui.remove(h.el);
	}
	let (panes, grips) = MultiSplit::panes(cx.ui, frame, n);
	for &el in &panes {
		cx.ui.add_class(el, "sf-split-pane");
		let body = div(cx.ui, el, "sf-split-body");
		s.panes.push(Pane { el, body });
	}
	for (i, &el) in grips.iter().enumerate() {
		let h = handle(cx.ui, el);
		hook(cx, id, i, h.el);
		s.handles.push(h);
	}
	s.model.set_slots(panes, grips);
	true
}

/// Populates a kit separator with the surface's grip and share tip slots.
fn handle(ui: &mut Document, el: NodeId) -> Handle {
	ui.add_class(el, "sf-split-handle");
	ui.set_attr(el, "aria-label", tr!("split.resize_panes"));
	ui.set_attr(el, "aria-valuemin", "0");
	ui.set_attr(el, "aria-valuemax", "100");
	let grip = span(ui, el, "sf-split-grip");
	ui.set_attr(grip, "aria-hidden", "true");
	for _ in 0..DOTS {
		span(ui, grip, "sf-split-dot");
	}
	let tip = span(ui, el, "sf-split-tip");
	ui.set_attr(tip, "aria-hidden", "true");
	let a = span(ui, tip, "a");
	span(ui, tip, "sep");
	let b = span(ui, tip, "b");
	Handle { el, a, b }
}

/// Hooks handle `at` (element `el`) of split node `id`: press, drag,
/// release and double click.
fn hook(cx: &mut Cx<'_>, id: &str, at: usize, el: NodeId) {
	let key = id.to_owned();
	cx.on(el, EventKind::PointerDown, move |st: &mut State, ui, ev| {
		if ev.button == PointerButton::Primary {
			press(st, ui, &key, at, ev);
		}
	});
	let key = id.to_owned();
	cx.on(el, EventKind::PointerMove, move |st: &mut State, ui, ev| drag(st, ui, &key, ev));
	let key = id.to_owned();
	cx.on(el, EventKind::PointerUp, move |st: &mut State, ui, _| release(st, ui, &key));
	let key = id.to_owned();
	cx.on(el, EventKind::PointerCancel, move |st: &mut State, ui, _| release(st, ui, &key));
	let key = id.to_owned();
	cx.on(el, EventKind::DblClick, move |st: &mut State, ui, ev| {
		ev.prevent();
		reset(st, ui, &key);
	});
}

/// A primary press on handle `at` of split `id`: measures the panes and
/// holds the handle, when the surface listens.
fn press(st: &mut State, ui: &mut Document, id: &str, at: usize, ev: &mut Event) {
	if !st.host.listens {
		return;
	}
	let cell = st.grid().1.w;
	let line = st.text_line();
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let host = m.el;
	let s = m.state::<Split>();
	let Some(frame) = s.frame else {
		return;
	};
	let col = s.col;
	let r = ui.rect(frame).raw();
	let total = if col { r.h } else { r.w };
	let mins = s
		.mins
		.iter()
		.map(|e| e.map_or(0.0, |e| min_px(e, cell, line, total)))
		.collect();
	let pos = if col { ev.y } else { ev.x };
	if s.model.press(ui, host, at, mins, pos, "held") {
		ev.prevent();
		ev.stop();
	}
}

/// Extent `e` as window px: cells of `cell` px, lines of `line` px, or a
/// fraction of the box's `total` px (as the pane's CSS minimum reads it).
#[expect(clippy::cast_possible_truncation, reason = "px")]
fn min_px(e: Extent, cell: f32, line: f32, total: f32) -> f32 {
	match e {
		Extent::Ch(n) => n as f32 * cell,
		Extent::Lines(n) => n as f32 * line,
		Extent::Fraction(f) => f as f32 * total,
	}
}

/// The pointer moving with split `id`'s handle held: moves the boundary.
fn drag(st: &mut State, ui: &mut Document, id: &str, ev: &mut Event) {
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let s = m.state::<Split>();
	let pos = if s.col { ev.y } else { ev.x };
	let (model, handles) = (&mut s.model, &s.handles);
	if model.move_to(ui, pos, tip(handles)) {
		ev.stop();
	}
}

/// The release of split `id`'s held handle: remembers what it shows and
/// sends `change` when that moved.
fn release(st: &mut State, ui: &mut Document, id: &str) {
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let host = m.el;
	let s = m.state::<Split>();
	let Some(fr) = s.model.release(ui, host, "held") else {
		return;
	};
	let key = s.key.clone();
	st.event(json!({ "ev": "change", "id": id, "value": wire(&fr) }));
	st.local.splits.insert(key, fr);
	st.dirty = true;
}

/// A double click on one of split `id`'s handles: every pane back to
/// `sizes`, telling the program when that moved something.
fn reset(st: &mut State, ui: &mut Document, id: &str) {
	if !st.host.listens {
		return;
	}
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let s = m.state::<Split>();
	let (model, handles) = (&mut s.model, &s.handles);
	let Some((moved, prop)) = model.reset(ui, tip(handles)) else {
		return;
	};
	let key = s.key.clone();
	st.local.splits.remove(&key);
	if moved {
		st.event(json!({ "ev": "change", "id": id, "value": wire(&prop) }));
		st.dirty = true;
	}
}

/// Updates the surface-specific share tip slots when kit draws a boundary.
fn tip(handles: &[Handle]) -> impl FnMut(&mut aiden_ui::Document, usize, u32, u32) + '_ {
	move |ui, i, a, b| {
		ui.set_text(handles[i].a, &format!("{a}%"));
		ui.set_text(handles[i].b, &format!("{b}%"));
	}
}

/// Fractions as the wire's numbers, to four places.
fn wire(fr: &[f32]) -> Value {
	fr.iter()
		.map(|&f| ((f64::from(f) * 10_000.0).round() / 10_000.0).into())
		.collect::<Vec<Value>>()
		.into()
}

/// The `sizes` prop for `n` panes, summing to 1: positive entries keep
/// their proportions; missing or other entries share what the given ones
/// leave of 1 (their average when they leave nothing); none at all is equal
/// panes.
#[expect(clippy::cast_possible_truncation, reason = "fractions")]
fn sizes(p: Props<'_>, n: usize) -> Vec<f32> {
	let given = p
		.arr("sizes")
		.iter()
		.take(n)
		.map(|v| {
			v.as_f64()
				.filter(|f| f.is_finite() && *f > 0.0)
				.unwrap_or(0.0) as f32
		})
		.collect();
	pane_fractions(given, n)
}

/// The `min` prop for `n` panes: an array gives each pane its own (`null`
/// for none), one extent applies to every pane. An object is the common
/// `{w, h}` bound of the split itself, not the panes'.
fn mins(p: Props<'_>, n: usize) -> Vec<Option<Extent>> {
	match p.get("min") {
		Some(Value::Array(a)) => (0..n).map(|i| a.get(i).and_then(Extent::parse)).collect(),
		Some(v) if v.is_string() || v.is_number() => vec![Extent::parse(v); n],
		_ => vec![None; n],
	}
}

/// `node`'s local-state identity: its `key` among its siblings, else its id.
fn local(node: &Node) -> String {
	match Props(node.props()).str("key") {
		Some(key) => format!("{}\u{1f}{key}", node.parent().unwrap_or_default()),
		None => format!("\u{1e}{}", node.id()),
	}
}

/// Appends a `div.<class>` to `parent`.
fn div(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = ui.create(Tag::Div);
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}

/// Appends a `span.<class>` to `parent`.
fn span(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = ui.create(Tag::Span);
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}
