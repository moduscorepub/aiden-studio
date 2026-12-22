//! Tooltips: the hovered element's `title` (or an icon-only control's
//! `aria-label`) once the pointer rests on it, timed like AppKit's and
//! Chrome's.
//!
//! Only a real pointer move arms the rest timer, so content moving under a
//! still pointer shows nothing. Once one tooltip is visible the next element
//! shows its own at once ("warm"), and stays warm for
//! [`InputTuning::tooltip_warm_ms`](crate::InputTuning::tooltip_warm_ms) after
//! the pointer leaves tooltipped elements; the first waits
//! [`InputTuning::tooltip_delay_ms`](crate::InputTuning::tooltip_delay_ms). A
//! press, key, scroll, window
//! blur or drag hides it and silences that element until the pointer moves
//! onto another one; removing the element hides it.
//!
//! The document only decides *what* shows *when*
//! ([`super::InputState::tooltip`]); drivers draw it (`aiden-kit`'s
//! `chrome::Chrome` with its `TooltipLayer`) and wake for
//! [`super::InputState::tooltip_due`].
//!
//! [`HoverWatch`] shares host tracking, rest, warm, grace and dismissal
//! bookkeeping with card renderers. Each renderer supplies its own timing.

use std::borrow::Cow;

use crate::{Atom, AttrValue, Document, NodeId, Tag, gfx};

/// A tooltip the document wants shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip {
	/// Its text: the anchor's `title` or `aria-label`, verbatim (kit renders
	/// the house `"Label  ⌘B"` shortcut suffix as keycaps).
	pub text:    String,
	/// The element carrying the text.
	pub anchor:  NodeId,
	/// The anchor's border box in viewport CSS px when it showed.
	pub rect:    gfx::Rect,
	/// The pointer in viewport CSS px when it showed.
	pub pointer: gfx::Vec2,
}

/// Timing policy for a hover reveal, in document milliseconds.
#[derive(Clone, Copy, Debug)]
pub struct HoverTiming {
	/// Rest before opening a cold host.
	pub delay: f64,
	/// Time after closing during which a new host opens immediately.
	pub warm:  f64,
	/// Time allowed to cross from host to content.
	pub grace: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum HoverPhase<K> {
	Idle,
	Resting { host: K, due: f64 },
	Open { host: K },
	Leaving { host: K, due: f64 },
}

/// Host tracking, timing and dismissal for a hover-revealed overlay.
#[derive(Clone, Copy, Debug)]
pub struct HoverWatch<K> {
	phase:      HoverPhase<K>,
	silenced:   Option<K>,
	warm_until: f64,
}

impl<K> Default for HoverWatch<K> {
	fn default() -> Self {
		Self { phase: HoverPhase::Idle, silenced: None, warm_until: 0.0 }
	}
}

impl<K: Clone + PartialEq> HoverWatch<K> {
	/// The currently revealed host, including during its grace period.
	pub const fn shown(&self) -> Option<&K> {
		match &self.phase {
			HoverPhase::Open { host } | HoverPhase::Leaving { host, .. } => Some(host),
			_ => None,
		}
	}

	/// The pending host, if one is resting.
	pub const fn pending(&self) -> Option<&K> {
		match &self.phase {
			HoverPhase::Resting { host, .. } => Some(host),
			_ => None,
		}
	}

	/// The next time the watch must be advanced.
	pub const fn due(&self) -> Option<f64> {
		match &self.phase {
			HoverPhase::Resting { due, .. } | HoverPhase::Leaving { due, .. } => Some(*due),
			_ => None,
		}
	}

	/// End of the warm window after a reveal closed.
	pub const fn warm_until(&self) -> f64 {
		self.warm_until
	}

	/// Follows a host; `arm` permits a new rest and `restart` restarts it on
	/// movement.
	pub fn follow(
		&mut self,
		host: Option<K>,
		now: f64,
		timing: HoverTiming,
		arm: bool,
		restart: bool,
	) {
		if self.silenced.is_some() && self.silenced != host {
			self.silenced = None;
		}
		let host = host.filter(|h| self.silenced.as_ref() != Some(h));
		let old = std::mem::replace(&mut self.phase, HoverPhase::Idle);
		self.phase = match (old, host) {
			(HoverPhase::Open { host: old } | HoverPhase::Leaving { host: old, .. }, Some(host))
				if arm || old == host =>
			{
				HoverPhase::Open { host }
			},
			(HoverPhase::Open { .. } | HoverPhase::Leaving { .. }, Some(_)) => {
				self.warm_until = now + timing.warm;
				HoverPhase::Idle
			},
			(HoverPhase::Open { host }, None) if timing.grace > 0.0 => {
				HoverPhase::Leaving { host, due: now + timing.grace }
			},
			(HoverPhase::Leaving { host, due }, None) if now < due => {
				HoverPhase::Leaving { host, due }
			},
			(HoverPhase::Open { .. } | HoverPhase::Leaving { .. }, None) => {
				self.warm_until = now + timing.warm;
				HoverPhase::Idle
			},
			(HoverPhase::Resting { host, due }, Some(over)) if host == over && !restart => {
				if now >= due {
					HoverPhase::Open { host }
				} else {
					HoverPhase::Resting { host, due }
				}
			},
			(_, Some(host)) if arm => {
				if now < self.warm_until || timing.delay <= 0.0 {
					HoverPhase::Open { host }
				} else {
					HoverPhase::Resting { host, due: now + timing.delay }
				}
			},
			_ => HoverPhase::Idle,
		};
	}

	/// Dismisses and silences a host until the pointer leaves it.
	pub fn dismiss(&mut self, host: Option<K>, now: f64, warm: f64) {
		self.phase = HoverPhase::Idle;
		self.silenced = host;
		self.warm_until = now + warm;
	}

	/// Suppresses text tooltips under a host or revealed content while it is
	/// open.
	pub fn suppress_tooltip(doc: &mut Document, node: NodeId, suppress: bool) {
		if suppress {
			doc.set_attr(node, "data-hover-reveal-open", "");
		} else if doc.contains(node) {
			doc.remove_attr(node, "data-hover-reveal-open");
		}
	}

	/// Clears the watch without silencing or retaining warmth.
	pub fn clear(&mut self) {
		*self = Self::default();
	}
}

pub(super) type TooltipTimer = HoverWatch<NodeId>;

/// ARIA roles of controls whose `aria-label` doubles as their tooltip when
/// they show no text.
const CONTROL_ROLES: [&str; 11] = [
	"button",
	"link",
	"tab",
	"switch",
	"checkbox",
	"radio",
	"option",
	"menuitem",
	"menuitemcheckbox",
	"menuitemradio",
	"treeitem",
];

/// Whether `node` is a control: `button`, `a`, or a control ARIA role.
fn is_control(doc: &Document, node: NodeId) -> bool {
	matches!(doc.node(node).tag(), Some(Tag::Button | Tag::A))
		|| doc
			.attr(node, "role")
			.and_then(AttrValue::text)
			.is_some_and(|role| CONTROL_ROLES.contains(&role.trim()))
}

/// Whether any text node under `node` has non-whitespace text.
fn shows_text(doc: &Document, node: NodeId) -> bool {
	let mut stack = vec![node];
	while let Some(n) = stack.pop() {
		let n = doc.node(n);
		if let crate::NodeKind::Text(text) = &n.kind
			&& !text.trim().is_empty()
		{
			return true;
		}
		stack.extend_from_slice(&n.children);
	}
	false
}

/// The element whose tooltip `node` shows and its text: the nearest
/// non-empty `title` of `node` or an ancestor (an empty `title` silences
/// ancestors, like the DOM), else the `aria-label` of the nearest icon-only
/// control on the way.
pub(super) fn source(doc: &Document, node: NodeId) -> Option<(NodeId, Cow<'_, str>)> {
	if doc
		.inclusive_ancestors(node)
		.any(|n| doc.attr(n, "data-hover-reveal-open").is_some())
	{
		return None;
	}
	let (title, label) = (Atom::new("title"), Atom::new("aria-label"));
	for n in doc.inclusive_ancestors(node) {
		let el = doc.node(n);
		if let Some(text) = el.attr(title).and_then(AttrValue::text) {
			return (!text.is_empty()).then_some((n, text));
		}
		if let Some(text) = el.attr(label).and_then(AttrValue::text)
			&& !text.trim().is_empty()
			&& is_control(doc, n)
			&& !shows_text(doc, n)
		{
			return Some((n, text));
		}
	}
	None
}

/// The element whose tooltip the hovered element shows.
fn hovered_source(doc: &Document) -> Option<NodeId> {
	doc.input
		.hovered
		.filter(|&n| doc.contains(n) && doc.is_attached(n))
		.and_then(|n| source(doc, n))
		.map(|(n, _)| n)
}

/// Timing of the document's text tooltip.
const fn timing(doc: &Document) -> HoverTiming {
	HoverTiming {
		delay: doc.host.tuning.tooltip_delay_ms,
		warm:  doc.host.tuning.tooltip_warm_ms,
		grace: 0.0,
	}
}

/// The pointer moved (hover updated): (re)starts the rest timer for the
/// element under it, or switches at once while warm. Moves with a button
/// down arm nothing.
pub(super) fn moved(doc: &mut Document) {
	if doc.input.press.is_some() {
		return;
	}
	let owner = hovered_source(doc);
	let timing = timing(doc);
	doc.input.tip.follow(owner, doc.now, timing, true, true);
	if doc.input.tip.shown().is_none() {
		doc.input.tooltip = None;
	}
}

/// A press, key, scroll, window blur or drag: hides the tooltip, cools the
/// warm state and silences the element under the pointer until the pointer
/// moves onto another one.
pub(super) fn dismiss(doc: &mut Document) {
	let owner = doc
		.input
		.tooltip
		.take()
		.map(|tip| tip.anchor)
		.or_else(|| doc.input.tip.pending().copied())
		.or_else(|| hovered_source(doc));
	doc.input.tip.dismiss(owner, doc.now, 0.0);
	doc.input.dismissals += 1;
}

/// The pointer left the window: nothing shows, nothing is warm.
pub(super) fn clear(doc: &mut Document) {
	doc.input.tooltip = None;
	doc.input.tip = TooltipTimer::default();
}

/// Per frame: shows the pending tooltip once due, follows the visible one's
/// text, and hides it when its element went away or is no longer under the
/// pointer.
pub(super) fn tick(doc: &mut Document) {
	let owner = hovered_source(doc);
	let timing = timing(doc);
	doc.input.tip.follow(owner, doc.now, timing, false, false);
	let Some(anchor) = doc.input.tip.shown().copied() else {
		doc.input.tooltip = None;
		return;
	};
	let Some((_, text)) = source(doc, anchor) else {
		doc.input.tooltip = None;
		return;
	};
	// The same text stays put; new text on the same element (a terminal's
	// next link under the pointer) moves to where the pointer is now. Only
	// a new or moved tooltip reads where its element is (which lays out).
	if doc
		.input
		.tooltip
		.as_ref()
		.is_some_and(|tip| tip.anchor == anchor && tip.text == *text)
	{
		return;
	}
	let text = text.into_owned();
	let rect = doc.rect(anchor).raw();
	let pointer = doc.input.pointer.unwrap_or_else(|| rect.center());
	doc.input.tooltip = Some(Tooltip { text, anchor, rect, pointer });
}

#[cfg(test)]
mod hover_tests {
	use super::{HoverTiming, HoverWatch};

	#[test]
	fn rest_switch_grace_warm_and_dismiss() {
		let timing = HoverTiming { delay: 350.0, warm: 200.0, grace: 150.0 };
		let mut watch = HoverWatch::default();
		watch.follow(Some(1), 10.0, timing, true, false);
		assert_eq!(watch.due(), Some(360.0));
		watch.follow(Some(1), 360.0, timing, true, false);
		assert_eq!(watch.shown(), Some(&1));
		watch.follow(Some(2), 361.0, timing, true, false);
		assert_eq!(watch.shown(), Some(&2));
		watch.follow(None, 370.0, timing, true, false);
		assert_eq!(watch.due(), Some(520.0));
		watch.follow(None, 520.0, timing, true, false);
		assert_eq!(watch.shown(), None);
		watch.follow(Some(3), 521.0, timing, true, false);
		assert_eq!(watch.shown(), Some(&3));
		watch.dismiss(Some(3), 522.0, 0.0);
		watch.follow(Some(3), 523.0, timing, true, false);
		assert_eq!(watch.due(), None);
		watch.follow(None, 524.0, timing, true, false);
		watch.follow(Some(3), 525.0, timing, true, false);
		assert_eq!(watch.due(), Some(875.0));
	}
}
