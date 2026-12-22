//! Loading placeholders (`docs/src/elements/motion.md`): `skeleton`, the
//! shape of content that has not arrived yet, so the layout holds still when
//! it does.
//!
//! DOM: `div.sf-skeleton[data-variant][data-shape](role=status, aria-busy)`
//! holding `div.sk-in`, every drawn shape in it an `i.sk-b` (`aria-hidden`
//! through its container):
//! - `text`: `div.sk-line > i.sk-b` per line, one text line tall each;
//! - `avatar`: `i.sk-b.sk-av + div.sk-col > div.sk-line > i.sk-b` (two);
//! - `rows`: `div.sk-row > [i.sk-b.sk-dot, i.sk-b.sk-bar, i.sk-b.sk-end]`;
//! - `card`: `div.sk-tile > [i.sk-b.sk-lbl, i.sk-b.sk-val, i.sk-b.sk-sub]`;
//! - `block`: `i.sk-b.sk-blk`, filling the node (sized by `min`/`max`).
//!
//! Widths come from a generator seeded by the node id, so a node draws the
//! same ragged edge on every frame and every redraw. The `shimmer` variant's
//! band is one sweep across the whole skeleton on the `shimmer` kind's clock
//! (2 s, stepped on the 20 Hz beat): after layout, [`fit`] gives `div.sk-in`
//! the run (`--sk-run`, its width plus a band) and band width (`--sk-band`),
//! and each shape its offset in it (`--sk-x`), so every shape shows its slice
//! of the same band. The sheet holds the shapes still under `.sf-paused`.

use std::hash::{Hash, Hasher};

use aiden_i18n::tr;
use aiden_kit::{Empty, PlaceholderShape};
use aiden_term::Node;
use aiden_ui::{NodeId, css::Length};

use crate::{
	props::Props,
	view::{Cx, FitWhen, Mounted, Pass},
};

/// Lines a `text` skeleton draws by default, and at most.
const LINES: (usize, usize) = (3, 24);
/// Rows a `rows` skeleton draws by default, and at most.
const ROWS: (usize, usize) = (4, 50);
/// Tiles a `card` skeleton draws by default, and at most.
const TILES: (usize, usize) = (3, 8);
/// The sweep's band: this share of the skeleton's width, within these px.
const BAND: (f32, f32, f32) = (0.35, 96.0, 260.0);

/// What is drawn, to rebuild only when the shape changes.
#[derive(Default)]
struct Drawn {
	/// The inner element holding the shapes (and the sweep's run).
	inner:  Option<NodeId>,
	/// Shape and count drawn.
	shape:  (&'static str, usize),
	/// Whether the variant is `shimmer` (the only one [`fit`] measures for).
	sweep:  bool,
	/// Every `i.sk-b`, in order.
	shapes: Vec<NodeId>,
}

/// Builds or patches a `skeleton` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let p = Props(node.props());
	let variant: &'static str = match p.str("variant") {
		Some("pulse") => "pulse",
		Some("wire") => "wire",
		_ => "shimmer",
	};
	let shape: &'static str = match p.str("shape") {
		Some("avatar") => "avatar",
		Some("rows") => "rows",
		Some("card") => "card",
		Some("block") => "block",
		_ => "text",
	};
	let count = match shape {
		"text" => clamp(p.count("lines"), LINES),
		"rows" => clamp(p.count("rows"), ROWS),
		"card" => clamp(p.count("tiles"), TILES),
		_ => 1,
	};
	let ui = &mut *cx.ui;
	let el = m.el;
	if pass.first {
		// The sweep's run and offsets come from the layout ([`fit`]).
		m.fit = Some(FitWhen::default());
	}
	ui.set_attr(el, "data-variant", variant);
	ui.set_attr(el, "data-shape", shape);
	// The common `aria` prop names it; otherwise it says what it stands for.
	if p.str("aria").is_none() {
		ui.set_attr(el, "aria-label", tr!("skeleton.loading"));
	}
	let d = m.state::<Drawn>();
	d.sweep = variant == "shimmer";
	if d.inner.is_some() && d.shape == (shape, count) {
		return;
	}
	if let Some(inner) = d.inner.take() {
		ui.remove(inner);
	}
	let mut hasher = aiden_hash::hasher();
	node.id().hash(&mut hasher);
	let placeholder = match shape {
		"avatar" => PlaceholderShape::Avatar,
		"rows" => PlaceholderShape::Rows(count),
		"card" => PlaceholderShape::Card(count),
		"block" => PlaceholderShape::Block,
		_ => PlaceholderShape::Text(count),
	};
	let handle = Empty::placeholder(ui, el, placeholder, hasher.finish());
	d.inner = Some(handle.inner);
	d.shape = (shape, count);
	d.shapes = handle.shapes;
}

/// Places the shimmer's band: the run and band width on `div.sk-in`, each
/// shape's offset in it (see the module docs). Other variants keep the
/// sheet's fallbacks.
pub fn fit(cx: &mut Cx<'_>, _node: &Node, m: &mut Mounted) {
	let Some(d) = m.get::<Drawn>() else {
		return;
	};
	let Some(inner) = d.inner.filter(|_| d.sweep) else {
		return;
	};
	let ui = &mut *cx.ui;
	// Box sizes and offsets are window px; px written into a style are
	// multiplied by the zoom.
	let zoom = ui.current_zoom(inner).max(f32::EPSILON);
	let width = ui.box_size(inner).w / zoom;
	let band = (width * BAND.0).clamp(BAND.1, BAND.2);
	ui.style(inner)
		.var("--sk-run", Length::Px(round(width + band)))
		.var("--sk-band", Length::Px(round(band)));
	for &shape in &d.shapes {
		let x = ui.offset_in(shape, inner)[0] / zoom;
		ui.style(shape).var("--sk-x", Length::Px(round(x)));
	}
}

/// A count prop within `1..=max`, `default` when absent.
fn clamp(count: Option<usize>, (default, max): (usize, usize)) -> usize {
	count.unwrap_or(default).clamp(1, max)
}

/// Rounds to the half px.
fn round(px: f32) -> f32 {
	(px * 2.0).round() / 2.0
}
