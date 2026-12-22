//! A deck of cards stacked in depth (`.kit-stack`).
//!
//! One card stands in front, in flow, at the deck's card width
//! (`--kit-stack-w`, the deck's full width by default) and centered; the
//! cards after it spread out to the right and those before it to the left,
//! each further back (smaller, as the eye sees it), turned toward the middle
//! and darker. Each step out is a fixed share of the one before, so the
//! cards bunch toward a limit however many there are, and those past the
//! third fade out. Moving the front glides every card to its new place on
//! the smooth spring, so the card leaving the front sinks back on its side
//! as the next comes forward, and a move mid-flight retargets from where the
//! cards are.
//!
//! ```text
//! <div class="kit-stack" style="perspective:…">    the deck: its front card's height
//!   <div class="kit-stack-card" data-at="-1"/>     back, on the left
//!   <div class="kit-stack-card" data-at="0"/>      in front, in flow
//!   <div class="kit-stack-card" data-at="1"/>      back, on the right
//!   <div class="kit-stack-card" data-at="2"/>      further back and out
//! </div>
//! ```
//!
//! [`arrange`] gives them their places (each card's transform, filter,
//! opacity and stacking order, inline), the app their faces (background,
//! radius, padding, shadow) and the card width. The cards behind take the front
//! card's box, clipped, ignore the pointer inside (a click lands on the card
//! itself, [`card_at`], to bring it forward) and are hidden from assistive
//! technology.
//!
//! ```ignore
//! card_stack::arrange(doc, deck, &cards, front);
//! doc.on_event(deck, EventKind::Click, move |doc, ev| {
//! 	if let Some(i) = card_stack::card_at(doc, deck, ev.target) {
//! 		// update front and arrange again
//! 	}
//! });
//! ```

use std::convert::Infallible;

use aiden_ui::{
	Document, NodeId, RetainedComponent, Sheet, Tag,
	css::{Length, Property as P, Transform},
	sheet,
};

/// The `data-component` identity of a [`CardStack`] deck.
pub const CARD_STACK_HOST: &str = "card-stack";

/// The [`CardStack`] component sheet (`:host`/`::part`).
pub const CARD_STACK_SHEET: Sheet = sheet!("kit-card-stack.css", "../../styles/kit-card-stack.css");

/// Retained host and props for a [`card_stack`](self) deck.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardStack {
	/// Index of the front card among the deck's children.
	pub front: usize,
}

impl CardStack {
	/// Selects which child card stands in front.
	#[must_use]
	pub const fn front(mut self, front: usize) -> Self {
		self.front = front;
		self
	}
}

impl RetainedComponent for CardStack {
	type Action = Infallible;
	type Props<'a> = Self;
	type State = usize;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some((CARD_STACK_HOST, &CARD_STACK_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, usize) {
		let deck = doc.create(Tag::Div);
		doc.add_class(deck, DECK);
		#[expect(clippy::cast_possible_truncation, reason = "a CSS length")]
		doc.style(deck).set(P::Perspective, PERSPECTIVE as f32);
		doc.append(parent, deck);
		(deck, props.front)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut usize, props: Self) {
		*state = props.front;
		let cards: Vec<NodeId> = doc
			.children(root)
			.iter()
			.copied()
			.filter(|&c| doc.has_class(c, CARD))
			.collect();
		arrange(doc, root, &cards, props.front);
	}
}

/// The deck's class.
const DECK: &str = "kit-stack";
/// A card's class.
const CARD: &str = "kit-stack-card";
/// `data-at` by place, -4 (out of sight on the left) to 4.
const AT: [&str; 9] = ["-4", "-3", "-2", "-1", "0", "1", "2", "3", "4"];

/// The deck's perspective distance (px).
const PERSPECTIVE: f64 = 1200.0;
/// How far back the first card out sits (px).
const DEPTH: f64 = 280.0;
/// Where the first card out centers as the eye sees it, in card widths from
/// the front's center: its near edge at the front card's.
const REACH: f64 = 0.9;
/// Each step out, in depth and across, is this share of the one before.
const RATIO: f64 = 0.55;
/// How far a card out turns toward the middle (deg).
const TURN: f64 = 12.0;
/// How much the farthest cards darken.
const DIM: f64 = 0.55;
/// How many cards out on each side show; the rest fade out.
const SHOWN: usize = 3;

/// Where a card `n` places out from the front sits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
	/// Across, in card widths, before perspective.
	x:      f64,
	/// Back, in px.
	z:      f64,
	/// Its brightness.
	bright: f64,
	/// Whether it shows.
	shown:  bool,
}

impl Place {
	/// Card `n` out (0: the front).
	fn of(n: usize) -> Self {
		// The steps out so far, each a share of the one before.
		let reach = (1.0 - RATIO.powi(i32::try_from(n).unwrap_or(i32::MAX))) / (1.0 - RATIO);
		let z = DEPTH * reach;
		// Seen through the perspective a card shrinks toward the middle:
		// place it so its center lands `REACH * reach` card widths out.
		let x = REACH * reach * (PERSPECTIVE + z) / PERSPECTIVE;
		Self { x, z, bright: 1.0 - DIM * (reach * (1.0 - RATIO)), shown: n <= SHOWN }
	}

	/// Its center across as the eye sees it, in card widths.
	#[cfg(test)]
	fn seen(self) -> f64 {
		self.x * PERSPECTIVE / (PERSPECTIVE + self.z)
	}
}

/// Makes `deck` a deck of `cards` (its children, in order) with card `front`
/// in front. Call it again whenever the cards or the front change: each card
/// glides to its new place.
pub fn arrange(doc: &mut Document, deck: NodeId, cards: &[NodeId], front: usize) {
	doc.attach_component::<CardStack>(deck, front);
	doc.add_class(deck, DECK);
	#[expect(clippy::cast_possible_truncation, reason = "a CSS length")]
	doc.style(deck).set(P::Perspective, PERSPECTIVE as f32);
	for (i, &card) in cards.iter().enumerate() {
		let at = i.cast_signed() - front.cast_signed();
		let n = at.unsigned_abs();
		doc.add_class(card, CARD);
		doc.set_attr(card, "part", "card");
		doc.set_attr(card, "data-at", AT[(at.clamp(-4, 4) + 4).cast_unsigned()]);
		let order = i32::try_from(1000 - n.min(1000)).unwrap_or_default();
		if at == 0 {
			doc.remove_attr(card, "aria-hidden");
			doc.style(card)
				.set(P::Transform, Transform::default())
				.text(P::Filter, "none")
				.set(P::Opacity, 1.0)
				.set(P::ZIndex, order);
			continue;
		}
		doc.set_attr(card, "aria-hidden", "true");
		let side = if at < 0 { -1.0 } else { 1.0 };
		let place = Place::of(n);
		let transform = [
			Transform::translate_x(Length::Percent((side * place.x * 100.0) as f32)),
			Transform::translate3d(Length::ZERO, Length::ZERO, -place.z),
			Transform::rotate_y((-side * TURN) as f32),
		];
		let filter = format!("brightness({:.3}) saturate({:.3})", place.bright, place.bright);
		doc.style(card)
			.set(P::Transform, transform)
			.text(P::Filter, &filter)
			.set(P::Opacity, if place.shown { 1.0 } else { 0.0 })
			.set(P::ZIndex, order);
	}
}

/// The index among `deck`'s cards of the card holding `node` (an event's
/// target), if any.
pub fn card_at(doc: &Document, deck: NodeId, node: NodeId) -> Option<usize> {
	let mut card = node;
	while doc.parent(card)? != deck {
		card = doc.parent(card)?;
	}
	doc.has_class(card, CARD).then(|| {
		doc.children(deck)
			.iter()
			.filter(|&&c| doc.has_class(c, CARD))
			.position(|&c| c == card)
	})?
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, NodeId, Tag};

	use super::{Place, RATIO, REACH, SHOWN, arrange, card_at};

	/// `node`'s attribute `name` as text.
	fn attr(doc: &Document, node: NodeId, name: &str) -> Option<String> {
		doc.attr(node, name)
			.and_then(|v| v.text())
			.map(|t| t.into_owned())
	}

	#[test]
	fn cards_out_spread_past_the_front_then_bunch_toward_a_limit_however_many() {
		let seen: Vec<f64> = (0..40).map(|n| Place::of(n).seen()).collect();
		assert!(seen[0].abs() < f64::EPSILON, "the front stays put");
		// The first card out centers past the front card's edge.
		assert!(seen[1] > 0.5, "{}", seen[1]);
		for &[a, b, c] in seen.array_windows() {
			assert!(c - b > 0.0 && c - b < b - a, "each step out is smaller than the last: {seen:?}");
		}
		let limit = REACH / (1.0 - RATIO);
		assert!(seen.iter().all(|&c| c < limit), "no card passes the limit");
		assert!(Place::of(SHOWN).shown && !Place::of(SHOWN + 1).shown);
		assert!(Place::of(2).bright < Place::of(1).bright, "further cards are darker");
	}

	#[test]
	fn cards_take_their_place_from_the_front_and_far_ones_share_the_last() {
		let mut doc = Document::new();
		let deck = doc.create(Tag::Div);
		let cards: Vec<_> = (0..7)
			.map(|_| {
				let c = doc.create(Tag::Div);
				doc.append(deck, c);
				c
			})
			.collect();
		arrange(&mut doc, deck, &cards, 1);
		let at = |doc: &Document| -> Vec<String> {
			cards
				.iter()
				.map(|&c| attr(doc, c, "data-at").unwrap_or_default())
				.collect()
		};
		assert_eq!(at(&doc), ["-1", "0", "1", "2", "3", "4", "4"]);
		assert_eq!(attr(&doc, cards[1], "aria-hidden"), None, "the front card is read");
		assert_eq!(attr(&doc, cards[0], "aria-hidden").as_deref(), Some("true"));
		// Sliding the front moves every card, and hands the front's reading on.
		arrange(&mut doc, deck, &cards, 6);
		assert_eq!(at(&doc), ["-4", "-4", "-4", "-3", "-2", "-1", "0"]);
		assert_eq!(attr(&doc, cards[1], "aria-hidden").as_deref(), Some("true"));
		assert_eq!(attr(&doc, cards[6], "aria-hidden"), None);
	}

	#[test]
	fn a_click_inside_a_card_finds_its_index_and_one_outside_finds_none() {
		let mut doc = Document::new();
		let deck = doc.create(Tag::Div);
		// A child of the deck that is no card (a header) is not counted.
		let head = doc.create(Tag::Div);
		doc.append(deck, head);
		let cards: Vec<_> = (0..3)
			.map(|_| {
				let c = doc.create(Tag::Div);
				doc.append(deck, c);
				c
			})
			.collect();
		let deep = doc.create(Tag::Span);
		doc.append(cards[2], deep);
		arrange(&mut doc, deck, &cards, 0);
		assert_eq!(card_at(&doc, deck, deep), Some(2));
		assert_eq!(card_at(&doc, deck, cards[1]), Some(1));
		assert_eq!(card_at(&doc, deck, head), None);
		assert_eq!(card_at(&doc, deck, deck), None);
	}
}
