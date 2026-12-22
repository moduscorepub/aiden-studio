//! Event propagation: the capture phase root → target, then target →
//! ancestors, with the document borrowed mutably by each handler, and the queue
//! of events raised by default actions and document-level calls (Focus,
//! Blur, Input, Scroll).

use smallvec::SmallVec;

use super::{Event, EventKind};
use crate::{Document, NodeId, tree::Handler};

/// Picks the handlers one phase runs on a node ([`Document::capture_handlers`]
/// or [`Document::handlers`]).
type HandlersOf = fn(&Document, NodeId, EventKind) -> SmallVec<[Handler; 2]>;

/// At most this many queued events are delivered per flush (handlers that
/// keep queueing events cannot loop forever).
const MAX_PENDING: usize = 256;

/// The element events about `node` target: text and generated pseudo-element
/// nodes map to their element.
pub(super) fn element_of(doc: &Document, mut node: NodeId) -> Option<NodeId> {
	loop {
		let n = doc.nodes.get(node)?;
		if !n.is_text() && n.pseudo.is_none() {
			return Some(node);
		}
		node = n.parent?;
	}
}

/// Whether events of `kind` bubble to ancestors.
pub(super) const fn bubbles(kind: EventKind) -> bool {
	!matches!(
		kind,
		EventKind::PointerEnter
			| EventKind::PointerLeave
			| EventKind::Focus
			| EventKind::Blur
			| EventKind::Scroll
	)
}

/// Runs the handlers of `event.kind` along the target's path: the
/// capture-phase ones ([`Document::on_capture`]) from the root down to the
/// target, then the target's own and (for bubbling kinds) each ancestor's,
/// until one stops propagation. All handlers of one node run even when an
/// earlier one stops (DOM `stopPropagation`). Nodes removed by an earlier
/// handler are skipped. Returns whether any handler ran.
pub fn dispatch(doc: &mut Document, event: &mut Event) -> bool {
	dispatch_below(doc, event, None)
}

/// Cancel a losing gesture path without canceling the winning ancestor's
/// recognizer. Other event dispatch uses the complete path.
pub(super) fn dispatch_below(doc: &mut Document, event: &mut Event, stop: Option<NodeId>) -> bool {
	let _span = tracing::trace_span!("event_dispatch", kind = ?event.kind).entered();
	if !doc.contains(event.target) {
		tracing::debug!(id = ?event.target, kind = ?event.kind, "event target was removed");
		return false;
	}
	event.time = doc.input.time.unwrap_or(doc.now);
	if event.kind == EventKind::PointerMove && event.predicted.is_empty() {
		event.predicted.clone_from(&doc.input.predicted);
	}
	let capture = doc.captures(event.kind);
	let path: SmallVec<[NodeId; 32]> = if capture || bubbles(event.kind) {
		let mut path = SmallVec::new();
		let key = matches!(event.kind, EventKind::KeyDown | EventKind::KeyUp);
		let confined = key && doc.modal_root().is_some();
		// A focus boundary owns sequential navigation: its plain Tab
		// never reaches what holds it (a terminal grid taking Tab).
		let m = event.mods;
		let tab = key && event.key == Some(crate::Key::Tab) && !m.primary && !m.secondary && !m.alt;
		for n in doc.inclusive_ancestors(event.target) {
			if stop == Some(n) {
				break;
			}
			path.push(n);
			if (confined && doc.key_boundary(n)) || (tab && doc.focus_boundary(n)) {
				break;
			}
		}
		path
	} else {
		smallvec::smallvec![event.target]
	};
	let mut ran = false;
	if capture {
		for &node in path.iter().rev() {
			ran |= run(doc, event, node, Document::capture_handlers);
			if event.is_stopped() {
				crate::component::deliver_actions(doc);
				return ran;
			}
		}
	}
	let bubble = if bubbles(event.kind) { path.len() } else { 1 };
	for &node in &path[..bubble] {
		ran |= run(doc, event, node, Document::handlers);
		if event.is_stopped() {
			break;
		}
	}
	crate::component::deliver_actions(doc);
	ran
}

/// Runs `node`'s handlers of `event.kind` that `of` picks; whether any ran
/// (none on a node an earlier handler removed).
fn run(doc: &mut Document, event: &mut Event, node: NodeId, of: HandlersOf) -> bool {
	if !doc.contains(node) {
		return false;
	}
	let handlers = of(doc, node, event.kind);
	if handlers.is_empty() {
		return false;
	}
	event.current = node;
	for handler in handlers {
		handler(doc, event);
	}
	true
}

/// Queues a detail-free event of `kind` at `target` for the next flush.
pub(crate) fn queue(doc: &mut Document, kind: EventKind, target: NodeId) {
	doc.input.pending.push_back(Event::new(kind, target));
}

/// Delivers queued events in order (including ones their handlers queue),
/// then the CSS transition and animation ends the animation stage recorded
/// ([`queue_motion`]). Returns whether any handler ran.
pub(super) fn flush_pending(doc: &mut Document) -> bool {
	let mut ran = false;
	for _ in 0..MAX_PENDING {
		if doc.input.pending.is_empty() && doc.anim.motion.pending() {
			queue_motion(doc);
		}
		let Some(mut event) = doc.input.pending.pop_front() else {
			break;
		};
		ran |= dispatch(doc, &mut event);
	}
	ran
}

/// Queues `TransitionEnd`, `TransitionCancel`, `AnimationEnd` and
/// `AnimationCancel` events for the ends the animation stage recorded, at
/// their elements (a generated pseudo-element's at its element). Recorded
/// only while some handler listens for their kind ([`crate::anim::Motion`]).
fn queue_motion(doc: &mut Document) {
	let mut ended = doc.anim.motion.take();
	#[expect(clippy::iter_with_drain, reason = "the emptied buffer is recycled below")]
	for end in ended.drain(..) {
		let Some(target) = element_of(doc, end.node) else {
			continue;
		};
		let mut event = Event::new(end.kind, target);
		event.property = end.property;
		event.animation = end.animation;
		doc.input.pending.push_back(event);
	}
	doc.anim.motion.recycle(ended);
}
