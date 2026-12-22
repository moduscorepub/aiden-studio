//! Sticky-end follow for one scroll container of an instance (a log, a chat,
//! a stream of output): while the user rests at the end, the end stays in
//! sight as content grows and the scrollport resizes; once the user scrolls
//! back from it, growth leaves their place alone (the engine's scroll
//! anchoring holds what they read); reaching the end again resumes. Changes
//! arrive as one `follow` event each, never per frame.

use std::{cell::Cell, rc::Rc};

use aiden_ui::{Document, EventKind, NodeId, ScrollBehavior};

use super::{Events, Listener, UiEvent, emit};

/// How near the end, in CSS px, still counts as at it (sub-pixel layout and
/// snapped offsets).
const SLACK: f32 = 2.0;

pub(super) struct Follow {
	node:     NodeId,
	key:      Rc<str>,
	events:   Events,
	listener: Option<Listener>,
	/// The script asks for following.
	on:       Cell<bool>,
	/// The user rests at the end.
	pinned:   Cell<bool>,
	/// A pin waits for the next layout.
	queued:   Cell<bool>,
}

impl Follow {
	/// Start following `node`, pinned at its end.
	pub(super) fn bind(
		doc: &mut Document,
		node: NodeId,
		key: &str,
		events: &Events,
		listener: &Option<Listener>,
	) -> Rc<Self> {
		let f = Rc::new(Self {
			node,
			key: Rc::from(key),
			events: events.clone(),
			listener: listener.clone(),
			on: Cell::new(true),
			pinned: Cell::new(true),
			queued: Cell::new(false),
		});
		// Where the user left the container decides: at the end follows, away
		// from it stays put. Anchoring's own adjustments are not the user's.
		let me = f.clone();
		doc.on_event(node, EventKind::Scroll, move |doc, ev| {
			if !me.on.get() || ev.anchored || ev.target != node {
				return;
			}
			let at_end = doc.max_scroll(node).y - doc.node(node).scroll.y <= SLACK;
			me.set_pinned(doc, at_end);
		});
		// A wheel toward the start lets go at once, before growth landing in
		// the same frame could pull the view back; an inner scroller that
		// takes the wheel itself leaves this one pinned.
		let me = f.clone();
		doc.on_event(node, EventKind::Wheel, move |doc, ev| {
			if !me.on.get() || !me.pinned.get() || ev.delta.y >= 0.0 || !doc.user_scrollable(node)[1] {
				return;
			}
			let inner = doc
				.inclusive_ancestors(ev.target)
				.take_while(|&a| a != node)
				.any(|a| doc.user_scrollable(a)[1] && doc.node(a).scroll.y > 0.0);
			if !inner {
				me.set_pinned(doc, false);
			}
		});
		let me = f.clone();
		doc.observe_size(node, move |doc, _, _| me.pin(doc));
		f.queue(doc);
		f
	}

	/// Its container is still in the document.
	pub(super) fn live(&self, doc: &Document) -> bool {
		doc.contains(self.node)
	}

	/// Turn following on or off; turning it on again keeps where the user is.
	pub(super) fn set(self: &Rc<Self>, doc: &mut Document, on: bool) {
		if self.on.replace(on) != on && on {
			self.queue(doc);
		}
	}

	/// Pin after the next layout, once per layout however many patches led
	/// to it.
	pub(super) fn queue(self: &Rc<Self>, doc: &mut Document) {
		if !self.on.get() || !self.pinned.get() || self.queued.replace(true) {
			return;
		}
		let me = self.clone();
		doc.after_layout(self.node, move |doc| {
			me.queued.set(false);
			me.pin(doc);
		});
	}

	fn pin(&self, doc: &mut Document) {
		if !self.on.get() || !self.pinned.get() {
			return;
		}
		let (now, max) = (doc.node(self.node).scroll, doc.max_scroll(self.node));
		if max.y - now.y > 0.5 {
			doc.scroll_to(self.node, now.x, max.y, ScrollBehavior::Instant);
		}
	}

	fn set_pinned(&self, doc: &mut Document, pinned: bool) {
		if self.pinned.replace(pinned) != pinned {
			let ev = UiEvent::named(&self.key, "follow", if pinned { "1" } else { "0" });
			emit(doc, &self.events, &self.listener, &ev);
		}
	}
}
