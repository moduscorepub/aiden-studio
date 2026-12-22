//! Pagers (`docs/src/elements/lists.md`): `pager`, the control under a
//! paged list or table, in three looks picked by `variant`:
//!
//! - `range` (default): "12–24 of 312" in tabular figures with ‹ › steps joined
//!   in one capsule, each disabled at its bound;
//! - `pages`: ‹ 1 2 [3] 4 5 … 26 › with the current page an accent-tinted pill.
//!   Past seven pages the window is always seven slots (first and last page,
//!   the current one with its neighbors, gaps), so the strip never changes
//!   length while paging;
//! - `more`: a quiet "Show 50 more · 262 left" row that closes a list or table
//!   loaded page by page (`page` = pages loaded so far), "All 312 shown" once
//!   nothing is left.
//!
//! The page count is `pages`, else `total` over `size`; the page is clamped
//! into it. `loading` puts a spinner in: after the range, in the current
//! pill, in place of the more row's chevron (whose row then sends nothing).
//!
//! The kind is a wire adapter: it reads the props, computes the range text,
//! the seven-slot window and the more row, and mounts/patches the canonical
//! retained kit [`Pager`](aiden_kit::Pager) with a
//! [`PagerFace`](aiden_kit::PagerFace) carrying its own `sf-*`
//! [`PagerSkin`](aiden_kit::PagerSkin). The kit's one shared pager renderer
//! draws every button, page pill and step — the kind draws none of its own —
//! and the kind maps the canonical [`PageAction`](aiden_kit::PageAction) at
//! its event/state boundary. The renderer stamps the TSP pager's DOM:
//!
//! `div.sf.sf-pager[data-variant](role=navigation, aria-label, aria-busy)`
//! holding:
//!
//! - for `range`: `span.sf-pager-range > [span.pre, span.cur, span.of,
//!   span.sf-orbit]` and `span.sf-pager-steps > [span.sf-pager-step.prev,
//!   span.sf-pager-sep, span.sf-pager-step.next]`;
//! - for `pages`: `span.sf-pager-step.prev`, then `span.sf-pager-list[data-w] >
//!   span.sf-pager-pg[.on][.gap][.busy] > span.n`, then
//!   `span.sf-pager-step.next`;
//! - for `more`: `span.sf-pager-more[.busy](role=button) > [span.sf-pager-ic,
//!   span.t]` and `span.sf-pager-left`, or `span.sf-pager-done`.
//!
//! Steps and pills are
//! `role=button` spans (`aria-label`, `aria-disabled`, `aria-current=page`);
//! an enabled one carries the page it goes to as `data-go`, the more button
//! `data-act=more`. Nothing takes focus: keys stay with the program, which
//! drives `page`.
//!
//! A click on a step or pill shows that page at once (kept in the node's
//! kind state while it stays mounted) and sends `change` with `value` = the
//! page; a change of the program's `page` prop wins over it. The more row
//! sends `action` with `act: "more"`. A surface closed or opened with
//! `listen: false` draws but sends nothing and does not page.

use serde_json::json;
use aiden_i18n::tr;
use aiden_kit::{
	PageAction, Pager as KitPager, PagerFace, PagerMore, PagerSkin, PagerSlot, PagerStep,
	PagerVariant,
};
use aiden_term::Node;
use aiden_ui::{Document, EventKind, NodeId, PointerButton};
use aiden_studio_icons::Icon;

use crate::{
	props::Props,
	view::{Cx, Mounted, Pass, State},
};

/// The look (`variant`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Variant {
	/// "12–24 of 312" with ‹ › steps.
	#[default]
	Range,
	/// Numbered pages with gaps.
	Pages,
	/// A "Show 50 more" row.
	More,
}

impl Variant {
	/// The `data-variant` value.
	const fn name(self) -> &'static str {
		match self {
			Self::Range => "range",
			Self::Pages => "pages",
			Self::More => "more",
		}
	}
}

/// A pager's props.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Model {
	/// The look.
	variant: Variant,
	/// The program's `page` (1-based, at least 1, not yet clamped).
	page:    usize,
	/// The page count, when known (`pages`, else `total` over `size`).
	pages:   Option<usize>,
	/// The item count.
	total:   Option<usize>,
	/// Items per page.
	size:    Option<usize>,
	/// Loading: a spinner, and the more row sends nothing.
	loading: bool,
	/// What the items are ("rows"), after the counts.
	label:   String,
}

impl Model {
	/// Reads a pager's props.
	fn read(p: Props<'_>) -> Self {
		let variant = match p.str("variant") {
			Some("pages") => Variant::Pages,
			Some("more") => Variant::More,
			_ => Variant::Range,
		};
		let total = p.count("total");
		let size = p.count("size").filter(|&n| n > 0);
		let pages = p
			.count("pages")
			.filter(|&n| n > 0)
			.or_else(|| Some(total?.div_ceil(size?).max(1)));
		Self {
			variant,
			page: p.count("page").unwrap_or(1).max(1),
			pages,
			total,
			size,
			loading: p.flag("loading"),
			label: p.str("label").unwrap_or_default().trim().to_owned(),
		}
	}

	/// The last page a step or pill can go to (1 while the count is
	/// unknown).
	fn last(&self) -> usize {
		self.pages.unwrap_or(1)
	}

	/// `page` clamped to the pages there are; the more row, which only
	/// counts what is loaded, needs no known count.
	fn clamp(&self, page: usize) -> usize {
		match self.variant {
			Variant::More => page.clamp(1, self.pages.unwrap_or(usize::MAX)),
			_ => page.clamp(1, self.last()),
		}
	}

	/// Items per page: `size`, else the total spread over the pages.
	fn per(&self) -> Option<usize> {
		self
			.size
			.or_else(|| Some(self.total?.div_ceil(self.pages?)))
			.filter(|&n| n > 0)
	}

	/// The label after a count, with its leading space (empty without one).
	fn noun(&self) -> String {
		if self.label.is_empty() {
			String::new()
		} else {
			format!(" {}", self.label)
		}
	}
}

/// What a `pages` slot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
	/// A page number.
	Page(usize),
	/// Pages left out ("…").
	Gap,
}

/// The slots of the `pages` strip at `page` of `last`: every page up to
/// seven, else always seven slots: the first and last page, the current
/// one with its neighbors, and a gap for each run left out.
fn window(page: usize, last: usize) -> Vec<Slot> {
	if last <= 7 {
		return (1..=last).map(Slot::Page).collect();
	}
	let mut out = vec![Slot::Page(1)];
	if page <= 4 {
		out.extend((2..=5).map(Slot::Page));
		out.push(Slot::Gap);
	} else if page >= last - 3 {
		out.push(Slot::Gap);
		out.extend((last - 4..last).map(Slot::Page));
	} else {
		out.push(Slot::Gap);
		out.extend((page - 1..=page + 1).map(Slot::Page));
		out.push(Slot::Gap);
	}
	out.push(Slot::Page(last));
	out
}

/// `n` with thousands separators (`1,048,576`).
fn group(n: usize) -> String {
	let digits = n.to_string();
	let mut out = String::with_capacity(digits.len() + digits.len() / 3);
	for (i, c) in digits.chars().enumerate() {
		if i > 0 && (digits.len() - i).is_multiple_of(3) {
			out.push(',');
		}
		out.push(c);
	}
	out
}

/// The range text at `page`: a dim lead, the strong part and a dim tail
/// (`("", "12–24", "of 312 rows")`, `("Page", "3", "of 26")`).
fn range_text(m: &Model, page: usize) -> (std::borrow::Cow<'static, str>, String, String) {
	let noun = m.noun();
	match (m.total, m.per()) {
		(Some(0), _) => (
			std::borrow::Cow::Borrowed(""),
			"0".to_owned(),
			tr!("pager.of_count", digits = "0", noun = noun.as_str()),
		),
		(Some(total), Some(per)) => {
			let start = page
				.saturating_sub(1)
				.saturating_mul(per)
				.saturating_add(1)
				.min(total);
			let end = page.saturating_mul(per).min(total);
			let cur = if start == end {
				group(start)
			} else {
				format!("{}–{}", group(start), group(end))
			};
			(
				std::borrow::Cow::Borrowed(""),
				cur,
				tr!("pager.of_count", digits = group(total), noun = noun.as_str()),
			)
		},
		_ => match m.pages {
			Some(pages) => (
				tr!("pager.page"),
				group(page),
				tr!("pager.of_count", digits = group(pages), noun = noun.as_str()),
			),
			None => (tr!("pager.page"), group(page), noun.trim_start().to_owned()),
		},
	}
}

/// The `more` row at `page` pages loaded: the button and what is left, or
/// the end.
fn more(m: &Model, page: usize) -> PagerMore {
	let noun = m.noun();
	let per = m.per();
	let left_items = m
		.total
		.zip(per)
		.map(|(total, per)| total.saturating_sub(page.saturating_mul(per)));
	let left_pages = m.pages.map(|pages| pages.saturating_sub(page));
	if left_items.or(left_pages) == Some(0) {
		return PagerMore::Done(match m.total {
			Some(total) => {
				tr!("pager.all_noun_shown", count = total, digits = group(total), noun = noun.as_str())
			},
			None => tr!("pager.all_shown").into_owned(),
		});
	}
	let text = if m.loading {
		tr!("pager.loading").into_owned()
	} else {
		per.map_or_else(
			|| tr!("pager.show_more", noun = noun.as_str()),
			|per| {
				let n = left_items.map_or(per, |left| per.min(left));
				tr!("pager.show_count", count = n, digits = group(n), noun = noun.as_str())
			},
		)
	};
	let left = left_items
		.map(|n| tr!("pager.items_left", count = n, digits = group(n)))
		.or_else(|| left_pages.map(|n| tr!("pager.pages_left", count = n, digits = group(n))));
	PagerMore::More { text, left, loading: m.loading, icon: Icon::Chev.any() }
}

/// The TSP pager's classes for the canonical pager's strip parts: the kind
/// is the source of its own `sf-*` skin.
fn skin() -> PagerSkin {
	PagerSkin {
		range: "sf-pager-range",
		pre:   "pre",
		cur:   "cur",
		of:    "of",
		steps: "sf-pager-steps",
		step:  "sf-pager-step",
		prev:  "prev",
		next:  "next",
		sep:   "sf-pager-sep",
		list:  "sf-pager-list",
		slot:  "sf-pager-pg",
		num:   "n",
		gap:   "gap",
		on:    "on",
		busy:  "busy",
		off:   "off",
		orbit: "sf-orbit",
		more:  "sf-pager-more",
		ic:    "sf-pager-ic",
		t:     "t",
		left:  "sf-pager-left",
		done:  "sf-pager-done",
		dot:   "dot",
	}
}

/// A pager's kind state: the props last drawn and the page shown (the
/// program's, or the user's click since).
#[derive(Default)]
struct Pager {
	/// The props last drawn.
	model: Model,
	/// The page shown.
	page:  usize,
}

impl Pager {
	/// The strip face of the page shown, for the canonical kit pager to draw.
	fn face(&self) -> PagerFace {
		let m = &self.model;
		let page = self.page;
		let last = m.last();
		let prev = PagerStep {
			label: tr!("pager.previous_page").into_owned(),
			go:    (page > 1).then(|| page - 1),
			icon:  Icon::ChevR.any(),
		};
		let next = PagerStep {
			label: tr!("pager.next_page").into_owned(),
			go:    (page < last).then(|| page + 1),
			icon:  Icon::ChevR.any(),
		};
		match m.variant {
			Variant::Range => {
				let (pre, cur, of) = range_text(m, page);
				PagerFace {
					variant: PagerVariant::Range,
					skin: skin(),
					range: (pre.into_owned(), cur, of),
					prev: Some(prev),
					next: Some(next),
					slots: Vec::new(),
					width: 0,
					page,
					loading: m.loading,
					more: None,
				}
			},
			Variant::Pages => {
				let slots = window(page, last)
					.into_iter()
					.map(|slot| match slot {
						Slot::Page(n) => PagerSlot::Page {
							n,
							text: group(n),
							label: tr!("pager.page_number", number = n),
						},
						Slot::Gap => PagerSlot::Gap,
					})
					.collect();
				PagerFace {
					variant: PagerVariant::Pages,
					skin: skin(),
					range: (String::new(), String::new(), String::new()),
					prev: Some(prev),
					next: Some(next),
					slots,
					width: group(last).len(),
					page,
					loading: m.loading,
					more: None,
				}
			},
			Variant::More => PagerFace {
				variant: PagerVariant::More,
				skin: skin(),
				range: (String::new(), String::new(), String::new()),
				prev: None,
				next: None,
				slots: Vec::new(),
				width: 0,
				page,
				loading: m.loading,
				more: Some(more(m, page)),
			},
		}
	}
}

/// Builds or patches a `pager` node on the kit's retained pager strip.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let el = m.el;
	if pass.first {
		// Pointer-only: a press leaves the keys with the program.
		cx.on(el, EventKind::PointerDown, |_: &mut State, _ui, ev| {
			if ev.button == PointerButton::Primary {
				ev.keep_focus();
			}
		});
		// The canonical pager's typed actions reach the kind's boundary here.
		let id = node.id().to_owned();
		cx.on_action::<PageAction>(el, move |st, ui, action| actioned(st, ui, &id, el, action));
	}
	let p = Props(node.props());
	let model = Model::read(p);
	let ui = &mut *cx.ui;
	ui.set_attr(el, "data-variant", model.variant.name());
	if model.variant == Variant::More {
		ui.remove_attr(el, "role");
	} else {
		ui.set_attr(el, "role", "navigation");
	}
	// The common `aria` prop names it when given (set before kinds render).
	if p.str("aria").is_none() {
		if model.variant == Variant::More {
			ui.remove_attr(el, "aria-label");
		} else {
			ui.set_attr(el, "aria-label", tr!("pager.pagination"));
		}
	}
	if model.loading {
		ui.set_attr(el, "aria-busy", "true");
	} else {
		ui.remove_attr(el, "aria-busy");
	}
	let pg = m.state::<Pager>();
	// The program's page wins when it changes; the user's click holds until.
	if pass.first || model.page != pg.model.page {
		pg.page = model.page;
	}
	pg.page = model.clamp(pg.page);
	pg.model = model;
	let props = KitPager::<()>::default().face(Some(pg.face()));
	if pass.first {
		props.mount_into(ui, el);
	} else {
		ui.patch_component::<KitPager<()>>(el, props);
	}
}

/// The kind's page boundary: a step or pill pages at once (the shown page
/// holds until the program moves its own) and the more row asks for more.
fn actioned(st: &mut State, ui: &mut Document, id: &str, el: NodeId, action: &PageAction) -> bool {
	if !st.host.listens {
		return true;
	}
	match action {
		PageAction::More => {
			st.event(json!({ "ev": "action", "id": id, "act": "more" }));
		},
		PageAction::Page(to) => {
			let Some(m) = st.nodes.get_mut(id) else {
				return false;
			};
			let pg = m.state::<Pager>();
			let to = pg.model.clamp(*to);
			if to == pg.page {
				return true;
			}
			pg.page = to;
			let props = KitPager::<()>::default().face(Some(pg.face()));
			ui.patch_component::<KitPager<()>>(el, props);
			st.event(json!({ "ev": "change", "id": id, "value": to }));
			st.dirty = true;
		},
		_ => return false,
	}
	true
}

#[cfg(test)]
mod tests {
	use super::*;

	/// `window` as text, gaps as `…`.
	fn shown(page: usize, last: usize) -> String {
		window(page, last)
			.iter()
			.map(|s| match s {
				Slot::Page(n) => n.to_string(),
				Slot::Gap => "…".to_owned(),
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	#[test]
	fn the_window_keeps_seven_slots() {
		assert_eq!(shown(1, 1), "1");
		assert_eq!(shown(3, 7), "1 2 3 4 5 6 7");
		assert_eq!(shown(3, 26), "1 2 3 4 5 … 26");
		assert_eq!(shown(5, 26), "1 … 4 5 6 … 26");
		assert_eq!(shown(23, 26), "1 … 22 23 24 25 26");
		assert_eq!(shown(26, 26), "1 … 22 23 24 25 26");
		assert_eq!(shown(5, 8), "1 … 4 5 6 7 8");
	}

	#[test]
	fn counts_group_by_thousands() {
		assert_eq!(group(0), "0");
		assert_eq!(group(312), "312");
		assert_eq!(group(1_048_576), "1,048,576");
	}
}
