//! Stacked banners: cards announced in a corner, newest on top, each up
//! until its clock runs out, a hand swipes it off or the host takes it down.
//!
//! The host builds each card's DOM under the stack's root (a slot holding
//! the card) and its content; [`push`] puts the slot on top and wires the
//! mechanics, reading [`BannerPolicy`] via [`Document::context`] and emitting
//! [`BannerAction`] via [`Document::emit`] on the stack root:
//! - **Hold while hovered**: a card's clock ([`BannerPolicy::stay`], started by
//!   [`arm`]) waits while the pointer rests on it or a hand holds it;
//!   [`BannerAction::Expire`] fires once it runs out.
//! - **Swipe to dismiss**: two or three fingers swiping right over it
//!   ([`SwipeFollow`]), or a press the engine's gesture arena gives the card
//!   (`data-gesture-drag="x"`, past the slop sideways, any pointer; an app that
//!   also takes the card up or down declares `both` and reads the way from its
//!   own handlers), take it along (`.held`), fading as it goes; let go past the
//!   swipe's commit threshold ([`SwipeTuning`](aiden_ui::SwipeTuning)) and it
//!   slides off ([`dismiss`]: `.go`, [`BannerAction::Dismissed`]), short of
//!   that it springs back (`.back`). Its close button and a discrete
//!   three-finger swipe right dismiss it at once.
//! - **Leaving**: dismissed, faded ([`fade`]: `.out`) or taken down by the host
//!   ([`take_down`]), its slot closes ([`close`]: `.gone`) so the cards below
//!   glide, and it is dropped ([`remove`]).
//! - A click on it that was no drag emits [`BannerAction::Activate`].
//!
//! The host's sheet styles the stack and the state classes; [`BannerTimes`]
//! says how long its transitions take.

use std::rc::Rc;

use aiden_ui::{
	Document, Event, EventKind, NodeId, PointerButton, RetainedComponent, Sheet, SwipeDirection,
	SwipeKind, Tag, TimerId,
	css::{Property as P, Transform},
	sheet,
};

use crate::gesture::{SwipeFollow, SwipeStep};

/// The `data-component` identity of a [`Banners`] stack root.
pub const BANNERS_HOST: &str = "banners";

/// The [`Banners`] component sheet (`:host`/`::part`).
pub const BANNERS_SHEET: Sheet = sheet!("kit-banners.css", "../../styles/banners.css");

/// How far past its own width a dismissed card slides off (px).
const GO_PAST: f32 = 48.0;

/// Closure computing how long a card stays up from now (ms), or `None` to
/// pause its clock.
pub type BannerStay = Rc<dyn Fn(&Document, NodeId) -> Option<f64>>;

/// Ambient policy provided on a [`Banners`] stack root via
/// [`Document::provide`].
#[derive(Clone)]
pub struct BannerPolicy {
	/// How long card `slot` stays up from now; `None` stops its clock (the
	/// window in the background).
	pub stay: BannerStay,
}

impl PartialEq for BannerPolicy {
	fn eq(&self, other: &Self) -> bool {
		Rc::ptr_eq(&self.stay, &other.stay)
	}
}

/// Typed actions emitted on a [`Banners`] stack root via [`Document::emit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerAction {
	/// Card `slot`'s clock ran out.
	Expire(NodeId),
	/// A click on card `slot` that was not a drag.
	Activate(NodeId),
	/// Card `slot` was dismissed (swiped off or close button clicked).
	Dismissed(NodeId),
}

/// Props and retained host for a [`Banners`] stack.
#[derive(Clone, Default)]
pub struct Banners {
	/// The sheet's transition times.
	pub times: BannerTimes,
	/// Optional clock duration policy (`BannerPolicy::stay`).
	pub stay:  Option<BannerStay>,
}

impl Banners {
	/// Creates a banners host with `times`.
	pub const fn new(times: BannerTimes) -> Self {
		Self { times, stay: None }
	}

	/// Sets the clock duration policy (`BannerPolicy::stay`).
	#[must_use]
	pub fn stay(mut self, stay: impl Fn(&Document, NodeId) -> Option<f64> + 'static) -> Self {
		self.stay = Some(Rc::new(stay));
		self
	}
}

impl RetainedComponent for Banners {
	type Action = BannerAction;
	type Props<'a> = Self;
	type State = BannerTimes;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some((BANNERS_HOST, &BANNERS_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, BannerTimes) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		if let Some(stay) = props.stay {
			doc.provide(root, BannerPolicy { stay });
		}
		(root, props.times)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut BannerTimes, props: Self) {
		*state = props.times;
		if let Some(stay) = props.stay {
			doc.provide(root, BannerPolicy { stay });
		}
	}
}

/// How long the app's sheet takes for each of a card's transitions (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BannerTimes {
	/// A card fading where it is (`.out`).
	pub fade:  f64,
	/// A dismissed card sliding off (`.go`).
	pub go:    f64,
	/// A card springing back to its place (`.back`).
	pub back:  f64,
	/// A slot closing once its card left (`.gone`).
	pub close: f64,
}

/// A stack of banners: its root and cards, the newest (top) first, each
/// carrying the app's `T`.
#[derive(Debug)]
pub struct Stack<T> {
	/// The stack's element, holding the slots.
	root:  NodeId,
	/// The sheet's transition times.
	times: BannerTimes,
	/// The cards, top first.
	cards: Vec<Banner<T>>,
}

impl<T> Default for Stack<T> {
	fn default() -> Self {
		Self { root: NodeId::default(), times: BannerTimes::default(), cards: Vec::new() }
	}
}

impl<T> Stack<T> {
	/// An empty stack in `root`, whose sheet takes `times`.
	pub const fn new(root: NodeId, times: BannerTimes) -> Self {
		Self { root, times, cards: Vec::new() }
	}

	/// The stack's element.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// The sheet's transition times.
	pub const fn times(&self) -> BannerTimes {
		self.times
	}

	/// The cards, top first (up or leaving).
	pub fn cards(&self) -> &[Banner<T>] {
		&self.cards
	}

	/// The cards, top first, to change their data.
	pub fn cards_mut(&mut self) -> &mut [Banner<T>] {
		&mut self.cards
	}

	/// The card in slot `slot`.
	pub fn get(&self, slot: NodeId) -> Option<&Banner<T>> {
		self.cards.iter().find(|b| b.slot == slot)
	}

	/// The card in slot `slot`, to change.
	pub fn get_mut(&mut self, slot: NodeId) -> Option<&mut Banner<T>> {
		self.cards.iter_mut().find(|b| b.slot == slot)
	}
}

/// One card of a [`Stack`] and the app's data for it.
#[derive(Debug)]
pub struct Banner<T> {
	/// The app's data.
	pub data: T,
	/// Its slot in the stack.
	slot:     NodeId,
	/// The card in the slot: what moves, fades and takes the hand.
	card:     NodeId,
	/// Its close button.
	close:    Option<NodeId>,
	/// Up, not leaving.
	up:       bool,
	/// Its clock.
	timer:    Option<TimerId>,
	/// The pointer rests on it.
	hover:    bool,
	/// A two- or three-finger swipe it claimed.
	swipe:    SwipeFollow<()>,
	/// A press on it.
	press:    Option<Press>,
	/// A drag just let go of it: the click its release makes is no click.
	dragged:  bool,
}

impl<T> Banner<T> {
	/// Its slot in the stack (the card's key).
	pub const fn slot(&self) -> NodeId {
		self.slot
	}

	/// The card in the slot.
	pub const fn card(&self) -> NodeId {
		self.card
	}

	/// Whether it is up (not leaving).
	pub const fn is_up(&self) -> bool {
		self.up
	}

	/// Whether a hand holds it: a press or a swipe on it not yet let go.
	pub const fn is_held(&self) -> bool {
		self.swipe.is_held() || self.press.is_some()
	}
}

/// A press on a card.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Press {
	/// Where it went down (window px).
	x0:       f32,
	/// Where it went down (window px).
	y0:       f32,
	/// Once the arena gave the card the press: whether it went sideways (the
	/// card follows it) or up or down (the app's).
	sideways: Option<bool>,
}

/// Attaches [`Banners`] and initializes a [`Stack<T>`] on an existing stack
/// root node `root`.
pub fn init<T: 'static>(
	doc: &mut Document,
	root: NodeId,
	times: BannerTimes,
	stay: Option<BannerStay>,
) {
	doc.attach_component::<Banners>(root, times);
	if let Some(stay) = stay {
		doc.provide(root, BannerPolicy { stay });
	}
	doc.set_state(root, Stack::<T>::new(root, times));
}

/// Returns the [`Stack<T>`] attached to `root`, if initialized.
pub fn stack<T: 'static>(doc: &Document, root: NodeId) -> Option<&Stack<T>> {
	doc.state::<Stack<T>>(root)
}

/// Returns a mutable reference to the [`Stack<T>`] attached to `root`, if
/// initialized.
pub fn stack_mut<T: 'static>(doc: &mut Document, root: NodeId) -> Option<&mut Stack<T>> {
	doc.state_mut::<Stack<T>>(root)
}

/// Ensures `root` has a [`Stack<T>`] and [`Banners`] sheet attached.
fn ensure_stack<T: 'static>(doc: &mut Document, root: NodeId) {
	if doc.state::<Stack<T>>(root).is_none() {
		let times = doc
			.component_state::<Banners>(root)
			.copied()
			.unwrap_or_default();
		doc.attach_component::<Banners>(root, times);
		doc.set_state(root, Stack::<T>::new(root, times));
	}
}

/// Puts `slot` (mounted under the stack's `root`, holding `card`, with an
/// optional `close` button inside) on top of the stack with `data` and
/// wires its mechanics. Its clock waits for [`arm`].
pub fn push<T: 'static>(
	doc: &mut Document,
	root: NodeId,
	slot: NodeId,
	card: NodeId,
	close: Option<NodeId>,
	data: T,
) {
	ensure_stack::<T>(doc, root);
	if let Some(top) = doc.children(root).first().copied()
		&& top != slot
	{
		doc.insert_before(root, slot, Some(top));
	}
	doc.set_attr(slot, "part", "slot");
	doc.set_attr(card, "part", "card");
	// The arena gives the card a press that goes sideways past the slop,
	// over a scroller's pan and the tap of what it holds.
	if doc.attr(card, "data-gesture-drag").is_none() {
		doc.set_attr(card, "data-gesture-drag", "x");
	}
	doc.on_event(card, EventKind::Click, move |doc, _| click::<T>(doc, root, slot));
	if let Some(x) = close {
		doc.set_attr(x, "part", "close");
		doc.on_event(x, EventKind::Click, move |doc, ev| {
			ev.stop();
			dismiss::<T>(doc, root, slot);
		});
	}
	doc.on_event(card, EventKind::PointerEnter, move |doc, _| hover::<T>(doc, root, slot, true));
	doc.on_event(card, EventKind::PointerLeave, move |doc, _| hover::<T>(doc, root, slot, false));
	doc.on_event(card, EventKind::PointerDown, move |doc, ev| press::<T>(doc, root, slot, ev));
	doc.on_event(card, EventKind::PointerMove, move |doc, ev| drag::<T>(doc, root, slot, ev));
	doc.on_event(card, EventKind::PointerUp, move |doc, ev| release::<T>(doc, root, slot, ev));
	doc.on_event(card, EventKind::PointerCancel, move |doc, _| let_go::<T>(doc, root, slot));
	doc.on_event(card, EventKind::Swipe, move |doc, ev| swipe::<T>(doc, root, slot, ev));
	if let Some(s) = doc.state_mut::<Stack<T>>(root) {
		s.cards.insert(0, Banner {
			data,
			slot,
			card,
			close,
			up: true,
			timer: None,
			hover: false,
			swipe: SwipeFollow::new(),
			press: None,
			dragged: false,
		});
	}
}

/// Starts card `slot`'s clock over ([`BannerPolicy::stay`]), unless the
/// pointer rests on it or a hand holds it.
pub fn arm<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	disarm::<T>(doc, root, slot);
	let ready = doc
		.state::<Stack<T>>(root)
		.and_then(|s| s.get(slot))
		.is_some_and(|b| b.up && !b.hover && !b.is_held());
	if !ready {
		return;
	}
	let stay = doc
		.context::<BannerPolicy>(root)
		.map(|p| Rc::clone(&p.stay));
	let Some(ms) = stay.and_then(|f| f(doc, slot)) else {
		return;
	};
	let timer = doc.after_for(slot, ms, move |doc| {
		if let Some(b) = doc
			.state_mut::<Stack<T>>(root)
			.and_then(|s| s.get_mut(slot))
		{
			b.timer = None;
		}
		doc.emit(root, BannerAction::Expire(slot));
	});
	if let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	{
		b.timer = Some(timer);
	}
}

/// Stops card `slot`'s clock.
fn disarm<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	if let Some(timer) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
		.and_then(|b| b.timer.take())
	{
		doc.cancel_timer_for(slot, timer);
	}
}

/// Takes card `slot` down: its clock stops, a hand on it lets go and it is
/// no longer up. Returns its card; `None` when it was not up.
pub fn take_down<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) -> Option<NodeId> {
	disarm::<T>(doc, root, slot);
	let b = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
		.filter(|b| b.up)?;
	b.up = false;
	b.swipe.take();
	b.press = None;
	Some(b.card)
}

/// Card `slot` goes where it is: it fades (`.out`), then its slot closes.
pub fn fade<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	let Some(card) = take_down::<T>(doc, root, slot) else {
		return;
	};
	doc.add_class(card, "out");
	let ms = doc.state::<Stack<T>>(root).map_or(0.0, |s| s.times.fade);
	leave::<T>(doc, root, slot, ms);
}

/// Card `slot` is dismissed: it slides out to the right from wherever the
/// hand left it (`.go`), its slot closes and [`BannerAction::Dismissed`]
/// is emitted.
pub fn dismiss<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	if slide_off::<T>(doc, root, slot).is_some() {
		doc.emit(root, BannerAction::Dismissed(slot));
	}
}

/// Card `slot` slides out to the right from wherever it is (`.go`) and its
/// slot closes, without dismissing its contents. Returns its card; `None`
/// when it was not up.
pub fn slide_off<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) -> Option<NodeId> {
	let card = take_down::<T>(doc, root, slot)?;
	let w = doc.local_rect(card).raw().w;
	doc.remove_class(card, "held");
	doc.add_class(card, "go");
	doc.style(card)
		.set(P::Transform, Transform::translate_x(w + GO_PAST))
		.set(P::Opacity, 0.0);
	let ms = doc.state::<Stack<T>>(root).map_or(0.0, |s| s.times.go);
	leave::<T>(doc, root, slot, ms);
	Some(card)
}

/// Closes card `slot`'s slot `after` ms (its card gone by then) and drops
/// the card once it closed.
pub fn leave<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, after: f64) {
	close(doc, root, slot, after);
	let ms = after + doc.state::<Stack<T>>(root).map_or(0.0, |s| s.times.close);
	doc.after_for(root, ms, move |doc| remove::<T>(doc, root, slot));
}

/// Closes slot `slot` in `after` ms (`.gone`): the cards below glide.
pub fn close(doc: &mut Document, root: NodeId, slot: NodeId, after: f64) {
	doc.after_for(root, after, move |doc| {
		if doc.contains(slot) {
			doc.add_class(slot, "gone");
		}
	});
}

/// Drops card `slot` and its slot.
pub fn remove<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	if let Some(s) = doc.state_mut::<Stack<T>>(root) {
		s.cards.retain(|b| b.slot != slot);
	}
	if doc.contains(slot) {
		doc.remove(slot);
	}
}

/// A click on card `slot`: the click a drag's release makes goes nowhere.
fn click<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	else {
		return;
	};
	if std::mem::take(&mut b.dragged) || !b.up {
		return;
	}
	doc.emit(root, BannerAction::Activate(slot));
}

/// The pointer came to rest on card `slot` (`on`), stopping its clock, or
/// left it, starting it over.
fn hover<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, on: bool) {
	if let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	{
		b.hover = on;
	}
	if on {
		disarm::<T>(doc, root, slot);
	} else {
		arm::<T>(doc, root, slot);
	}
}

/// A hand took card `slot`: it follows without easing, its clock stopped.
fn hold<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	disarm::<T>(doc, root, slot);
	let Some(card) = doc
		.state::<Stack<T>>(root)
		.and_then(|s| s.get(slot))
		.map(|b| b.card)
	else {
		return;
	};
	doc.remove_class(card, "back");
	doc.add_class(card, "held");
}

/// Moves card `slot` `dx` window px right of its place (left only a
/// little, resisting), fading as it goes.
fn follow<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, dx: f32) {
	let Some(card) = doc
		.state::<Stack<T>>(root)
		.and_then(|s| s.get(slot))
		.map(|b| b.card)
	else {
		return;
	};
	let (w, zoom) = (doc.rect(card).raw().w.max(1.0), doc.current_zoom(card));
	let x = if dx < 0.0 { dx * 0.2 } else { dx };
	let gone = (x / w).clamp(0.0, 1.0);
	doc.style(card)
		.set(P::Transform, Transform::translate_x(x / zoom))
		.set(P::Opacity, gone.mul_add(-0.7, 1.0));
}

/// The hand on card `slot` let go short of dismissing it: it springs back
/// (`.back`) and its clock starts over.
pub fn spring<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
		.filter(|b| b.up)
	else {
		return;
	};
	b.swipe.take();
	b.press = None;
	let card = b.card;
	let ms = doc.state::<Stack<T>>(root).map_or(0.0, |s| s.times.back);
	doc.remove_class(card, "held");
	doc.add_class(card, "back");
	doc.style(card).clear(P::Transform).clear(P::Opacity);
	doc.after_for(card, ms, move |doc| {
		if doc.contains(card) {
			doc.remove_class(card, "back");
		}
	});
	arm::<T>(doc, root, slot);
}

/// Two or three fingers swiping right over card `slot` take it along; the
/// engine's verdict when they lift dismisses it or springs it back. A
/// discrete three-finger swipe right (a lone `Ended`) dismisses it at once.
/// A swipe the card claims goes no further.
fn swipe<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, ev: &mut Event) {
	let tuning = doc.host_config().tuning.swipe;
	let right = ev.swipe == Some(SwipeDirection::Right);
	let step = {
		let Some(b) = doc
			.state_mut::<Stack<T>>(root)
			.and_then(|s| s.get_mut(slot))
		else {
			return;
		};
		let (up, free) = (b.up, !b.is_held());
		let s = b.swipe.step(ev, tuning);
		if matches!(s, SwipeStep::Begin) && up && free && right {
			b.swipe.claim(());
		}
		(s, up, free)
	};
	match step.0 {
		SwipeStep::Begin if step.1 && step.2 && right => hold::<T>(doc, root, slot),
		SwipeStep::Follow((), reach) => follow::<T>(doc, root, slot, reach.travel),
		SwipeStep::Commit(()) => dismiss::<T>(doc, root, slot),
		SwipeStep::Cancel(()) => spring::<T>(doc, root, slot),
		SwipeStep::Discrete if step.1 && step.2 && right && ev.swipe_kind == SwipeKind::Fingers => {
			dismiss::<T>(doc, root, slot);
		},
		_ => return,
	}
	ev.prevent();
	ev.stop();
}

/// A primary press on card `slot` (not on its close button) may become a
/// drag; its clock waits while it is down (a finger never hovers) and the
/// keyboard stays where it was.
fn press<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, ev: &mut Event) {
	ev.keep_focus();
	if ev.button != PointerButton::Primary {
		return;
	}
	let Some(close) = doc
		.state::<Stack<T>>(root)
		.and_then(|s| s.get(slot))
		.map(|b| b.close)
	else {
		return;
	};
	if let Some(x) = close {
		if ev.target == x || doc.ancestors(ev.target).any(|n| n == x) {
			return;
		}
	}
	let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	else {
		return;
	};
	b.dragged = false;
	if !b.up || b.is_held() {
		return;
	}
	b.press = Some(Press { x0: ev.x, y0: ev.y, sideways: None });
	disarm::<T>(doc, root, slot);
}

/// The pointer moving with a press on card `slot`: once the gesture arena
/// gave the card the press ([`aiden_ui::Document::gesture_won`]) going
/// sideways, the card follows it; up or down is the host's.
fn drag<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, ev: &Event) {
	let Some((Press { x0, y0, sideways: locked }, card)) = doc
		.state::<Stack<T>>(root)
		.and_then(|s| s.get(slot))
		.and_then(|b| Some((b.press?, b.card)))
	else {
		return;
	};
	if !doc.gesture_won(card) {
		return;
	}
	let dx = ev.x - x0;
	let way = locked.unwrap_or_else(|| dx.abs() > (ev.y - y0).abs());
	if locked.is_none() {
		if let Some(b) = doc
			.state_mut::<Stack<T>>(root)
			.and_then(|s| s.get_mut(slot))
		{
			b.press = Some(Press { x0, y0, sideways: Some(way) });
		}
		if way {
			hold::<T>(doc, root, slot);
		}
	}
	if way {
		follow::<T>(doc, root, slot, dx);
	}
}

/// The press on card `slot` let go: dragged past the swipe's commit
/// threshold it dismisses the card, shorter it springs back; otherwise its
/// clock starts over and it stays a click (unmoved) or the host's swipe.
fn release<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId, ev: &Event) {
	// A touch's long press dispatches a secondary press and release of its
	// own: the finger is still down.
	if ev.button != PointerButton::Primary {
		return;
	}
	let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	else {
		return;
	};
	let Some(Press { x0, sideways, .. }) = b.press.take() else {
		return;
	};
	if sideways != Some(true) {
		arm::<T>(doc, root, slot);
		return;
	}
	b.dragged = true;
	let swipe = doc.host_config().tuning.swipe;
	if ev.x - x0 >= swipe.commit * swipe.distance {
		dismiss::<T>(doc, root, slot);
	} else {
		spring::<T>(doc, root, slot);
	}
}

/// The host took the press on card `slot` away: a dragged card springs
/// back, any other's clock starts over.
fn let_go<T: 'static>(doc: &mut Document, root: NodeId, slot: NodeId) {
	let Some(b) = doc
		.state_mut::<Stack<T>>(root)
		.and_then(|s| s.get_mut(slot))
	else {
		return;
	};
	match b.press.take() {
		Some(Press { sideways: Some(true), .. }) => spring::<T>(doc, root, slot),
		Some(_) => arm::<T>(doc, root, slot),
		None => {},
	}
}
