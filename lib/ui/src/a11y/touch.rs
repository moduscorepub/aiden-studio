//! Touch audit of a laid out document: what a finger can't use on a small
//! touch screen.
//!
//! [`audit`] checks the document's controls (the interactive roles of the
//! exposed tree, [`super::audit::interactive`], and elements with a press or
//! click handler of their own) and its visible text, as [`super::audit`]
//! checks names. Lengths are window px, a phone's points:
//!
//! - **Reach**: a control's box, cut to its clipping ancestors and the screen,
//!   is sampled on a [`GRID`]×[`GRID`] lattice and every point hit-tested. A
//!   point under an opaque box painted above the control doesn't show it, and
//!   one taken by a layer over most of the screen (a modal's backdrop, a
//!   surface over a terminal) leaves it behind that layer by design: a control
//!   mostly buried either way is no finding. One whose other points mostly land
//!   on something else is [`Kind::Covered`]; mostly cut off by the screen's
//!   edge (with no scrolling ancestor left the range to bring it in) or an
//!   ancestor that clips without scrolling, [`Kind::Cut`].
//! - **Size**: what shows of a reachable control under [`TINY`] px across is
//!   [`Kind::Tiny`] (WCAG 2.5.8's minimum), under [`SMALL`] px [`Kind::Small`].
//! - **Visibility**: a control drawn fully transparent (`opacity`) is
//!   [`Kind::Hidden`]: a hover or focus would reveal it, and a finger does
//!   neither; [`Kind::Ghost`] when a tap still lands on it.
//! - **Text**: under [`MIN_TEXT`] px at its zoom is [`Kind::TinyText`]; drawn
//!   over other text with nothing opaque painted between them,
//!   [`Kind::Overlap`]; cut off without an ellipsis, [`Kind::Cut`].
//! - **Pointer leftovers**: a keycap on screen ([`Kind::KeyHint`]) and a resize
//!   handle a tap reaches ([`Kind::Grip`]).
//!
//! The harness plays scenarios under a phone's viewport and reports these
//! per shot (`<app> audit`).

use std::{borrow::Cow, collections::HashSet};

use aiden_hash::HashMap;

use super::audit::interactive;
use crate::{
	ComputedStyle, Document, NodeId, NodeKind, Tag,
	css::{Keyword, Property},
	gfx::{Rect, Vec2},
	paint,
};

/// Sample points per side of a control's lattice.
const GRID: usize = 5;
/// WCAG 2.5.8's minimum target (px): under it a control is [`Kind::Tiny`].
pub const TINY: f32 = 24.0;
/// Under it a control is [`Kind::Small`] (px): a fingertip's pad is about
/// 10 mm, and misses a target this narrow with its neighbors close.
pub const SMALL: f32 = 32.0;
/// Apple's minimum hit target (px), the last of [`Report::under`]'s buckets.
pub const COMFORT: f32 = 44.0;
/// Smallest readable text (px at its zoom): iOS's smallest text style.
pub const MIN_TEXT: f32 = 11.0;
/// Under this effective opacity an element counts as invisible.
const INVISIBLE: f32 = 0.05;
/// Under this effective opacity text is too faint to collide with other text.
const FAINT: f32 = 0.3;
/// A box losing more than this share of its area to clipping is cut.
const CUT: f32 = 0.25;
/// Two texts overlapping by more than this share of the smaller one collide.
const OVERLAP: f32 = 0.25;
/// A background at least this opaque hides what it covers.
const OPAQUE: f32 = 0.85;
/// A handler on a box over this share of the screen makes a surface (a pane,
/// a scrim), not a target.
const SURFACE: f32 = 0.25;
/// A box over this share of the screen taking a control's taps is a layer
/// over it (a modal's backdrop, a surface), not a bar drawn across it.
const LAYER: f32 = 0.5;

/// What makes a control or text hard to use by touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
	/// Most of a control's taps land on something drawn over it.
	Covered,
	/// A control or text runs past the screen's edge or an ancestor that
	/// clips without scrolling.
	Cut,
	/// A reachable control under [`TINY`] px across.
	Tiny,
	/// A reachable control under [`SMALL`] px across.
	Small,
	/// An invisible control a tap misses: shown by hover or focus only.
	Hidden,
	/// An invisible control a tap still lands on.
	Ghost,
	/// Text drawn over other text.
	Overlap,
	/// Text under [`MIN_TEXT`] px.
	TinyText,
	/// A keycap on screen.
	KeyHint,
	/// A resize handle a tap reaches.
	Grip,
}

impl Kind {
	/// Its name in reports (`covered`, `tiny-text`).
	pub const fn name(self) -> &'static str {
		match self {
			Self::Covered => "covered",
			Self::Cut => "cut",
			Self::Tiny => "tiny",
			Self::Small => "small",
			Self::Hidden => "hidden",
			Self::Ghost => "ghost",
			Self::Overlap => "overlap",
			Self::TinyText => "tiny-text",
			Self::KeyHint => "key-hint",
			Self::Grip => "grip",
		}
	}

	/// What the finding means for a finger, in words.
	pub fn describe(self) -> Cow<'static, str> {
		let key = match self {
			Self::Covered => "touch.covered",
			Self::Cut => "touch.cut",
			Self::Tiny => "touch.tiny",
			Self::Small => "touch.small",
			Self::Hidden => "touch.hidden",
			Self::Ghost => "touch.ghost",
			Self::Overlap => "touch.overlap",
			Self::TinyText => "touch.tiny_text",
			Self::KeyHint => "touch.key_hint",
			Self::Grip => "touch.grip",
		};
		aiden_i18n::tr!(key)
	}
}

/// One control or text [`audit`] flagged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finding {
	/// What is wrong.
	pub kind:    Kind,
	/// The element.
	pub node:    NodeId,
	/// Its border box (window px).
	pub rect:    Rect,
	/// The other element involved: what covers it ([`Kind::Covered`]), the
	/// text it collides with ([`Kind::Overlap`]), the ancestor cutting it
	/// ([`Kind::Cut`]; `None`: the screen's edge).
	pub other:   Option<NodeId>,
	/// The number behind the finding: the shown part's narrower side
	/// ([`Kind::Tiny`], [`Kind::Small`]), the text's px
	/// ([`Kind::TinyText`]), the share left on screen ([`Kind::Cut`]), of
	/// taps landing on it ([`Kind::Covered`]) or of the smaller text
	/// overlapped ([`Kind::Overlap`]); `0` otherwise.
	pub measure: f32,
}

/// A document's touch audit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
	/// The findings, controls first, each kind in document order.
	pub findings: Vec<Finding>,
	/// Controls a finger can see and reach.
	pub targets:  usize,
	/// How many of them are narrower than [`TINY`], [`SMALL`] and
	/// [`COMFORT`] px.
	pub under:    [usize; 3],
}

/// The touch audit of `doc` as laid out now. Resolves styles and flushes
/// layout first.
pub fn audit(doc: &mut Document) -> Report {
	let body = doc.body();
	doc.resolve_styles(body);
	doc.flush();
	let doc = &*doc;
	let screen = Rect::from_origin_size(Vec2::ZERO, doc.viewport);
	let elements = elements(doc);
	let paint = Paint::new(doc, screen);
	let mut report = Report::default();
	for node in targets(doc, &elements, screen) {
		check_target(doc, &paint, node, screen, &mut report);
	}
	let texts = check_texts(doc, &paint, &elements, screen, &mut report);
	overlaps(doc, &paint, &texts, &mut report);
	pointer_leftovers(doc, &elements, screen, &mut report);
	report
}

/// What the paint order says about the screen: every box bottom to top and
/// the opaque ones (a fill or frosted glass that hides what lies under it).
struct Paint {
	/// Each box's place in the paint order, bottom to top.
	index:  HashMap<NodeId, usize>,
	/// The opaque boxes on screen: place, element and border box.
	opaque: Vec<(usize, NodeId, Rect)>,
}

impl Paint {
	/// Reads `doc`'s paint order.
	fn new(doc: &Document, screen: Rect) -> Self {
		let order = paint::paint_order(doc);
		let index: HashMap<NodeId, usize> = order.iter().enumerate().map(|(i, &n)| (n, i)).collect();
		let opaque = order
			.iter()
			.enumerate()
			.filter_map(|(i, &n)| {
				let s = style(doc, n);
				let fill = if paint::has_backdrop(s) {
					1.0
				} else {
					s.color(Property::BackgroundColor).0[3]
				};
				if fill < OPAQUE {
					return None;
				}
				let r = doc.rect_now(n).raw();
				(fill * opacity(doc, n) >= OPAQUE && r.intersects(&screen)).then_some((i, n, r))
			})
			.collect();
		Self { index, opaque }
	}

	/// The place in the paint order of `node`'s box, or of the nearest
	/// ancestor's that paints it (inline content paints with its block).
	fn place(&self, doc: &Document, node: NodeId) -> Option<usize> {
		std::iter::once(node)
			.chain(doc.ancestors(node))
			.find_map(|n| self.index.get(&n).copied())
	}

	/// Whether an opaque box painted after place `above` (none of `except`'s
	/// subtree) covers point `(x, y)`.
	fn veiled(&self, doc: &Document, above: usize, except: NodeId, x: f32, y: f32) -> bool {
		self.opaque.iter().any(|&(i, n, r)| {
			i > above
				&& x >= r.x
				&& y >= r.y
				&& x < r.right()
				&& y < r.bottom()
				&& !within(doc, n, except)
		})
	}
}

/// Every element under `<body>` in document order (no pseudo-elements).
fn elements(doc: &Document) -> Vec<NodeId> {
	let mut out = Vec::new();
	let mut stack = vec![doc.body()];
	while let Some(node) = stack.pop() {
		let n = doc.node(node);
		if n.tag().is_none() || n.pseudo.is_some() {
			continue;
		}
		if node != doc.body() {
			out.push(node);
		}
		stack.extend(n.children.iter().rev());
	}
	out
}

/// The controls to check: the exposed tree's interactive elements, then
/// elements with a press or click handler (as the tree records them) that
/// neither hold one nor sit inside one, outside `aria-hidden` and `inert`
/// subtrees and smaller than a surface.
fn targets(doc: &Document, elements: &[NodeId], screen: Rect) -> Vec<NodeId> {
	let tree = doc.accessibility_tree(None);
	let mut out: Vec<NodeId> = tree
		.nodes
		.iter()
		.filter(|(_, node)| interactive(node.role()))
		.filter_map(|(id, _)| super::element(doc, *id))
		.collect();
	let mut seen: HashSet<NodeId> = out.iter().copied().collect();
	let holders: HashSet<NodeId> = out.iter().flat_map(|&t| doc.ancestors(t)).collect();
	let surface = screen.w * screen.h * SURFACE;
	for &node in elements {
		let listeners = doc.a11y.listeners(node);
		let handled = listeners.click() || listeners.pointer_down();
		if !handled || holders.contains(&node) || seen.contains(&node) {
			continue;
		}
		if doc.ancestors(node).any(|a| seen.contains(&a)) || hidden_from_users(doc, node) {
			continue;
		}
		let r = doc.rect_now(node).raw();
		if r.w * r.h > surface {
			continue;
		}
		seen.insert(node);
		out.push(node);
	}
	out
}

/// Whether `node` or an ancestor is `aria-hidden="true"` or `inert`.
fn hidden_from_users(doc: &Document, node: NodeId) -> bool {
	std::iter::once(node).chain(doc.ancestors(node)).any(|n| {
		doc.attr(n, "inert").and_then(|v| v.text()).is_some()
			|| doc
				.attr(n, "aria-hidden")
				.and_then(|v| v.text())
				.is_some_and(|v| v == "true")
	})
}

/// `node`'s computed style.
fn style(doc: &Document, node: NodeId) -> &ComputedStyle {
	&doc.node(node).style.computed
}

/// `node`'s opacity times its ancestors'; `0` when `visibility` hides it.
fn opacity(doc: &Document, node: NodeId) -> f32 {
	let s = style(doc, node);
	if s.is(Property::Visibility, Keyword::Hidden) || s.is(Property::Visibility, Keyword::Collapse) {
		return 0.0;
	}
	std::iter::once(node)
		.chain(doc.ancestors(node))
		.map(|n| style(doc, n).number(Property::Opacity).unwrap_or(1.0))
		.product()
}

/// What shows of a box: its border box cut to its clipping ancestors and the
/// screen.
struct Shown {
	/// The part left (window px).
	part:    Rect,
	/// The share of the box's area left.
	share:   f32,
	/// The ancestor that cut the most (`None`: the screen's edge, or
	/// nothing cut).
	cut_by:  Option<NodeId>,
	/// Every ancestor that cut something scrolls on that axis, and what
	/// sticks past the screen's edge an ancestor scrolling on that axis has
	/// the range left to bring in: what is cut can scroll into view.
	scrolls: bool,
}

/// What shows of `node`, whose border box is `rect`.
fn shown(doc: &Document, node: NodeId, rect: Rect, screen: Rect) -> Shown {
	let area = |r: Rect| r.w.max(0.0) * r.h.max(0.0);
	let full = area(rect);
	let mut part = rect.intersect(&screen);
	let mut worst = full - area(part);
	let mut cut_by = None;
	let mut scrolls = true;
	// How far the box sticks past the screen's edges, per axis
	// `[before, after]` (left/right, top/bottom); an axis is settled once
	// nothing sticks out or a scrolling ancestor can bring it in.
	let past = [
		((screen.x - rect.x).max(0.0), (rect.right() - screen.right()).max(0.0)),
		((screen.y - rect.y).max(0.0), (rect.bottom() - screen.bottom()).max(0.0)),
	];
	let mut settled = past.map(|(before, after)| before <= 0.0 && after <= 0.0);
	let scroll = |k| matches!(k, Keyword::Auto | Keyword::Scroll);
	for a in doc.ancestors(node) {
		let s = style(doc, a);
		let x = s.keyword(Property::OverflowX).unwrap_or(Keyword::Visible);
		let y = s.keyword(Property::OverflowY).unwrap_or(Keyword::Visible);
		if x == Keyword::Visible && y == Keyword::Visible {
			continue;
		}
		// A scroller with the range left to move the box in by as much as
		// it sticks past the screen: scrolled there, it shows.
		let (offset, max) = (doc.node(a).scroll, doc.max_scroll(a));
		for (axis, overflow) in [x, y].into_iter().enumerate() {
			let (before, after) = past[axis];
			if scroll(overflow) && offset[axis] >= before && max[axis] - offset[axis] >= after {
				settled[axis] = true;
			}
		}
		if part.is_empty() {
			continue;
		}
		let r = doc.rect_now(a).raw();
		let clip = Rect::new(
			if x == Keyword::Visible {
				f32::MIN / 4.0
			} else {
				r.x
			},
			if y == Keyword::Visible {
				f32::MIN / 4.0
			} else {
				r.y
			},
			if x == Keyword::Visible {
				f32::MAX / 2.0
			} else {
				r.w
			},
			if y == Keyword::Visible {
				f32::MAX / 2.0
			} else {
				r.h
			},
		);
		let next = part.intersect(&clip);
		let lost = area(part) - area(next);
		if lost > 0.0 {
			let across = next.w < part.w;
			let down = next.h < part.h;
			scrolls = scrolls && (!across || scroll(x)) && (!down || scroll(y));
			if lost > worst {
				worst = lost;
				cut_by = Some(a);
			}
		}
		part = next;
	}
	let share = if full > 0.0 { area(part) / full } else { 0.0 };
	Shown { part, share, cut_by, scrolls: scrolls && settled == [true; 2] }
}

/// Whether `node` is `of` or inside it.
fn within(doc: &Document, node: NodeId, of: NodeId) -> bool {
	node == of || doc.ancestors(node).any(|a| a == of)
}

/// Checks control `node`: hidden, cut, covered, or too small.
fn check_target(doc: &Document, paint: &Paint, node: NodeId, screen: Rect, report: &mut Report) {
	let rect = doc.rect_now(node).raw();
	if rect.w < 1.0 || rect.h < 1.0 || style(doc, node).is(Property::PointerEvents, Keyword::None) {
		return;
	}
	// A terminal's grid or a canvas is a surface, not a target to hit.
	if rect.w * rect.h > screen.w * screen.h * SURFACE {
		return;
	}
	let shown = shown(doc, node, rect, screen);
	if shown.part.is_empty() {
		return;
	}
	let mut find = |kind, other, measure| {
		report
			.findings
			.push(Finding { kind, node, rect, other, measure });
	};
	let Some(lattice) = sample(doc, paint, node, shown.part, screen) else {
		return;
	};
	let Lattice { own, others } = lattice;
	if opacity(doc, node) < INVISIBLE {
		let kind = if own > 0 { Kind::Ghost } else { Kind::Hidden };
		find(kind, None, 0.0);
		return;
	}
	if shown.share < 1.0 - CUT && !shown.scrolls {
		find(Kind::Cut, shown.cut_by, shown.share);
	}
	// A sliver under a pixel (a row just past the screen's edge) takes no
	// taps worth sampling; whatever it's cut by is reported above.
	if shown.part.w < 1.0 || shown.part.h < 1.0 {
		return;
	}
	let other: usize = others.values().sum();
	if other > own {
		let top = others.iter().max_by_key(|&(_, n)| *n).map(|(&b, _)| b);
		let reach = own as f32 / (own + other) as f32;
		find(Kind::Covered, top, reach);
		return;
	}
	if own == 0 {
		return;
	}
	// Cut where scrolling brings it into view, it is as big as it is there.
	let size = if shown.scrolls { rect } else { shown.part };
	let side = size.w.min(size.h);
	if side < TINY {
		find(Kind::Tiny, None, side);
	} else if side < SMALL {
		find(Kind::Small, None, side);
	}
	report.targets += 1;
	for (i, limit) in [TINY, SMALL, COMFORT].into_iter().enumerate() {
		if side < limit {
			report.under[i] += 1;
		}
	}
}

/// Where a control's lattice points land.
struct Lattice {
	/// On the control.
	own:    usize,
	/// On each other element, where the control shows.
	others: HashMap<NodeId, usize>,
}

/// Hit-tests a [`GRID`]×[`GRID`] lattice over `part` of control `node`:
/// how many points land on it, and how many on each other element where
/// it shows (an ancestor taking a point, as a rounded corner's outside does,
/// counts for neither). `None` when more points lie under an opaque box
/// painted over it or land on a layer over it ([`layer`]) than elsewhere:
/// it is out of reach by design.
fn sample(
	doc: &Document,
	paint: &Paint,
	node: NodeId,
	part: Rect,
	screen: Rect,
) -> Option<Lattice> {
	let place = paint.place(doc, node).unwrap_or(0);
	let mut lattice = Lattice { own: 0, others: HashMap::default() };
	let mut veiled = 0;
	for i in 0..GRID {
		for j in 0..GRID {
			let x = part.x + (i as f32 + 0.5) * part.w / GRID as f32;
			let y = part.y + (j as f32 + 0.5) * part.h / GRID as f32;
			let Some(hit) = doc.hit_test(x, y) else {
				continue;
			};
			if within(doc, hit, node) {
				lattice.own += 1;
			} else if within(doc, node, hit) {
				// An ancestor took it: neither.
			} else if paint.veiled(doc, place, node, x, y) || layer(doc, hit, part, screen) {
				veiled += 1;
			} else {
				*lattice.others.entry(hit).or_default() += 1;
			}
		}
	}
	let shows = lattice.own + lattice.others.values().sum::<usize>();
	(veiled <= shows).then_some(lattice)
}

/// Whether `hit` itself is a box over [`LAYER`] of the screen holding all of
/// `part`: a layer over the control (a backdrop takes taps across it; a bar
/// or a button drawn over a control is no layer, even inside one).
fn layer(doc: &Document, hit: NodeId, part: Rect, screen: Rect) -> bool {
	let r = doc.rect_now(hit).raw();
	r.w * r.h >= screen.w * screen.h * LAYER
		&& r.x <= part.x
		&& r.y <= part.y
		&& r.right() >= part.right()
		&& r.bottom() >= part.bottom()
}

/// A text element that shows: what of it shows and the box painting it.
struct Text {
	/// The element.
	node:  NodeId,
	/// What shows of it.
	part:  Rect,
	/// Its place in the paint order ([`Paint::place`]).
	place: usize,
}

/// Checks the elements holding text of their own: too small or cut off;
/// returns those that show, for [`overlaps`].
fn check_texts(
	doc: &Document,
	paint: &Paint,
	elements: &[NodeId],
	screen: Rect,
	report: &mut Report,
) -> Vec<Text> {
	let mut out = Vec::new();
	for &node in elements {
		let n = doc.node(node);
		let has_text = n
			.children
			.iter()
			.any(|&c| matches!(&doc.node(c).kind, NodeKind::Text(t) if !t.trim().is_empty()));
		if !has_text {
			continue;
		}
		let rect = doc.rect_now(node).raw();
		if rect.w < 1.0 || rect.h < 1.0 || opacity(doc, node) < FAINT {
			continue;
		}
		let shown = shown(doc, node, rect, screen);
		if shown.part.is_empty() {
			continue;
		}
		let Some(place) = paint.place(doc, node) else {
			continue;
		};
		let center = shown.part.center();
		let (cx, cy) = (center.x, center.y);
		if paint.veiled(doc, place, node, cx, cy) {
			continue;
		}
		let s = style(doc, node);
		let px = s.font_size() * s.zoom();
		if px < 1.0 {
			// `font-size: 0`: text kept out of sight.
			continue;
		}
		if px < MIN_TEXT {
			report.findings.push(Finding {
				kind: Kind::TinyText,
				node,
				rect,
				other: None,
				measure: px,
			});
		}
		let ellipsized = std::iter::once(node)
			.chain(shown.cut_by)
			.any(|n| style(doc, n).is(Property::TextOverflow, Keyword::Ellipsis));
		if shown.share < 1.0 - CUT && !shown.scrolls && !ellipsized {
			report.findings.push(Finding {
				kind: Kind::Cut,
				node,
				rect,
				other: shown.cut_by,
				measure: shown.share,
			});
		}
		out.push(Text { node, part: shown.part, place });
	}
	out
}

/// Finds texts drawn over other texts: overlapping by over [`OVERLAP`] of
/// the smaller, in different boxes, with no opaque box or frosted glass
/// painted between them at the overlap's center.
fn overlaps(doc: &Document, paint: &Paint, texts: &[Text], report: &mut Report) {
	let mut by_x: Vec<&Text> = texts.iter().collect();
	by_x.sort_by(|a, b| a.part.x.total_cmp(&b.part.x));
	for (i, a) in by_x.iter().enumerate() {
		for b in &by_x[i + 1..] {
			if b.part.x >= a.part.right() {
				break;
			}
			let meet = a.part.intersect(&b.part);
			let smaller = (a.part.w * a.part.h).min(b.part.w * b.part.h);
			if meet.is_empty() || meet.w * meet.h <= smaller * OVERLAP || a.place == b.place {
				continue;
			}
			if within(doc, a.node, b.node) || within(doc, b.node, a.node) {
				continue;
			}
			let (upper, lower) = if a.place > b.place { (a, b) } else { (b, a) };
			let center = meet.center();
			let (cx, cy) = (center.x, center.y);
			// An opaque box between them (the upper one's own fill
			// included) hides the lower text.
			let hidden = paint.opaque.iter().any(|&(i, _, r)| {
				i > lower.place
					&& i <= upper.place
					&& cx >= r.x
					&& cy >= r.y
					&& cx < r.right()
					&& cy < r.bottom()
			});
			if hidden {
				continue;
			}
			report.findings.push(Finding {
				kind:    Kind::Overlap,
				node:    upper.node,
				rect:    doc.rect_now(upper.node).raw(),
				other:   Some(lower.node),
				measure: meet.w * meet.h / smaller,
			});
		}
	}
}

/// Finds keycaps that show and resize handles a tap reaches.
fn pointer_leftovers(doc: &Document, elements: &[NodeId], screen: Rect, report: &mut Report) {
	let mut keycaps: HashSet<NodeId> = HashSet::default();
	for &node in elements {
		let n = doc.node(node);
		let rect = doc.rect_now(node).raw();
		if rect.w < 1.0 || rect.h < 1.0 {
			continue;
		}
		let keycap = n.tag() == Some(Tag::Kbd) || doc.has_class(node, "kbd");
		if keycap
			&& !doc.ancestors(node).any(|a| keycaps.contains(&a))
			&& opacity(doc, node) >= FAINT
			&& !shown(doc, node, rect, screen).part.is_empty()
		{
			keycaps.insert(node);
			report.findings.push(Finding {
				kind: Kind::KeyHint,
				node,
				rect,
				other: None,
				measure: 0.0,
			});
			continue;
		}
		let cursor = style(doc, node).keyword(Property::Cursor);
		let resize = cursor.is_some_and(is_resize);
		let declared = doc
			.parent(node)
			.is_none_or(|p| style(doc, p).keyword(Property::Cursor) != cursor);
		if resize && declared {
			let part = shown(doc, node, rect, screen).part;
			let center = part.center();
			let (cx, cy) = (center.x, center.y);
			if !part.is_empty() && doc.hit_test(cx, cy).is_some_and(|h| within(doc, h, node)) {
				report.findings.push(Finding {
					kind: Kind::Grip,
					node,
					rect,
					other: None,
					measure: 0.0,
				});
			}
		}
	}
}

/// Whether cursor `k` resizes something.
const fn is_resize(k: Keyword) -> bool {
	matches!(
		k,
		Keyword::ColResize
			| Keyword::RowResize
			| Keyword::NResize
			| Keyword::EResize
			| Keyword::SResize
			| Keyword::WResize
			| Keyword::NeResize
			| Keyword::NwResize
			| Keyword::SeResize
			| Keyword::SwResize
			| Keyword::EwResize
			| Keyword::NsResize
			| Keyword::NeswResize
			| Keyword::NwseResize
	)
}

#[cfg(test)]
mod tests {
	use super::{Kind, audit};
	use crate::{Document, NodeId, Tag};

	/// A 390×844 screen with `css` and one element per `(tag, class)` in
	/// `<body>`, laid out.
	fn screen(css: &str, els: &[(Tag, &str)]) -> (Document, Vec<NodeId>) {
		let mut doc = Document::new();
		doc.set_viewport(390.0, 844.0, 1.0);
		let _ = doc.add_sheet("t.css", css);
		let body = doc.body();
		let nodes = els
			.iter()
			.map(|&(tag, class)| {
				let n = doc.create(tag);
				doc.add_class(n, class);
				doc.append_text(n, "Go");
				doc.append(body, n);
				n
			})
			.collect();
		doc.update(0.0);
		(doc, nodes)
	}

	/// The kinds `audit` found on `node`.
	fn kinds(doc: &mut Document, node: NodeId) -> Vec<Kind> {
		audit(doc)
			.findings
			.iter()
			.filter(|f| f.node == node)
			.map(|f| f.kind)
			.collect()
	}

	#[test]
	fn a_control_under_a_bar_is_covered_unless_hidden_or_behind_a_backdrop() {
		let css = "body{margin:0}
			button{position:absolute;left:10px;top:10px;width:60px;height:44px}
			.bar{position:absolute;left:0;top:0;width:390px;height:60px}
			.solid{position:absolute;left:0;top:0;width:390px;height:60px;background:#000}
			.dim{position:absolute;inset:0;background:rgba(0,0,0,.3)}";
		// A transparent bar drawn across it: it shows, taps miss it.
		let (mut doc, n) = screen(css, &[(Tag::Button, "b"), (Tag::Div, "bar")]);
		assert_eq!(kinds(&mut doc, n[0]), [Kind::Covered]);
		// Under an opaque bar nobody sees it to tap it.
		let (mut doc, n) = screen(css, &[(Tag::Button, "b"), (Tag::Div, "solid")]);
		assert_eq!(kinds(&mut doc, n[0]), []);
		// A modal's backdrop over the whole screen leaves it behind by design.
		let (mut doc, n) = screen(css, &[(Tag::Button, "b"), (Tag::Div, "dim")]);
		assert_eq!(kinds(&mut doc, n[0]), []);
	}

	#[test]
	fn a_sliver_past_the_screens_edge_is_not_judged_covered() {
		// Half a pixel of a row shows above the screen's bottom edge.
		let css = "body{margin:0}
			button{position:absolute;left:10px;top:843.5px;width:300px;height:56px}
			.bar{position:absolute;left:0;top:800px;width:390px;height:60px}";
		let (mut doc, n) = screen(css, &[(Tag::Button, "b"), (Tag::Div, "bar")]);
		assert!(!kinds(&mut doc, n[0]).contains(&Kind::Covered));
	}

	#[test]
	fn size_visibility_and_edges() {
		let css = "body{margin:0}
			button{position:absolute;top:100px;height:44px;width:44px;padding:0;border:0}
			.tiny{left:0;width:20px;height:20px}
			.small{left:60px;width:28px;height:28px}
			.ok{left:120px}
			.ghost{left:180px;opacity:0}
			.edge{left:360px;width:120px}
			.box{position:absolute;top:300px;left:0;width:100px;height:60px}
			.scroller{overflow:auto}
			.clipper{overflow:hidden}
			.box button{top:0;left:60px;width:120px}";
		let (mut doc, n) = screen(css, &[
			(Tag::Button, "tiny"),
			(Tag::Button, "small"),
			(Tag::Button, "ok"),
			(Tag::Button, "ghost"),
			(Tag::Button, "edge"),
		]);
		assert_eq!(kinds(&mut doc, n[0]), [Kind::Tiny]);
		assert_eq!(kinds(&mut doc, n[1]), [Kind::Small]);
		assert_eq!(kinds(&mut doc, n[2]), []);
		assert_eq!(kinds(&mut doc, n[3]), [Kind::Ghost]);
		// Three quarters past the screen's edge, nothing scrolls it back.
		assert!(kinds(&mut doc, n[4]).contains(&Kind::Cut));
		// Two thirds past a box that scrolls: it scrolls into view; past one
		// that only clips, it is cut.
		for (class, cut) in [("scroller", false), ("clipper", true)] {
			let (mut doc, n) = screen(css, &[(Tag::Div, "box")]);
			doc.add_class(n[0], class);
			let inner = doc.create(Tag::Button);
			doc.append_text(inner, "Go");
			doc.append(n[0], inner);
			doc.update(0.0);
			assert_eq!(kinds(&mut doc, inner).contains(&Kind::Cut), cut, "{class}");
		}
	}

	#[test]
	fn a_row_past_the_screens_edge_is_cut_unless_its_scroller_can_bring_it_in() {
		let css = "body{margin:0}
			.page{position:absolute;left:0;top:0;width:390px;height:844px;overflow:auto}
			.page.past{height:900px}
			.page div{height:820px}
			.page button{display:block;width:358px;height:64px;padding:0;border:0}
			.page .tail{height:400px}";
		// A scrolling page with a row 820 px down; `past`: the page itself
		// runs 56 px past the screen's foot; `tail`: more under the row.
		let row = |past: bool, tail: bool| {
			let (mut doc, _) = screen(css, &[]);
			let page = doc.create(Tag::Div);
			doc.add_class(page, "page");
			doc.toggle_class(page, "past", past);
			let body = doc.body();
			doc.append(body, page);
			let gap = doc.create(Tag::Div);
			doc.append(page, gap);
			let row = doc.create(Tag::Button);
			doc.append_text(row, "Go");
			doc.append(page, row);
			if tail {
				let more = doc.create(Tag::Div);
				doc.add_class(more, "tail");
				doc.append(page, more);
			}
			doc.update(0.0);
			(doc, row)
		};
		// 40 px of the row under the screen's foot, a page scrolling well past
		// it: it scrolls in whole, at its own size.
		let (mut doc, r) = row(false, true);
		assert_eq!(kinds(&mut doc, r), []);
		// A page running past the screen with nothing left to scroll (rows
		// under a home indicator): the row stays cut, and as small as it
		// shows.
		let (mut doc, r) = row(true, false);
		let found = kinds(&mut doc, r);
		assert!(found.contains(&Kind::Cut), "{found:?}");
		assert!(found.contains(&Kind::Small), "{found:?}");
	}
}
