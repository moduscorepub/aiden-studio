//! `transitionend`, `transitioncancel`, `animationend` and
//! `animationcancel`: the CSS effects that ended or were canceled, recorded
//! for dispatch only while some handler listens for their kind, so a
//! document without such handlers pays one counter check per end and
//! allocates nothing.

use std::rc::Rc;

use super::effect::{Effect, Kind};
use crate::{EventKind, NodeId, css::Property};

/// A CSS transition or animation that ended or was canceled, awaiting
/// dispatch.
#[derive(Debug)]
pub struct Ended {
	/// `TransitionEnd`, `TransitionCancel`, `AnimationEnd` or
	/// `AnimationCancel`.
	pub kind:      EventKind,
	/// The element or generated pseudo-element it ran on.
	pub node:      NodeId,
	/// The transitioned longhand.
	pub property:  Option<Property>,
	/// The `animation-name`.
	pub animation: Option<Rc<str>>,
}

/// The ended effects awaiting dispatch and how many handlers listen for
/// them.
#[derive(Debug, Default)]
pub struct Motion {
	/// Handlers of either phase per kind, in [`slot`] order.
	listeners: [u32; 4],
	/// Recorded ends, oldest first.
	queue:     Vec<Ended>,
}

/// `kind`'s index in [`Motion::listeners`].
const fn slot(kind: EventKind) -> Option<usize> {
	match kind {
		EventKind::TransitionEnd => Some(0),
		EventKind::TransitionCancel => Some(1),
		EventKind::AnimationEnd => Some(2),
		EventKind::AnimationCancel => Some(3),
		_ => None,
	}
}

impl Motion {
	/// A handler of `kind` was added.
	pub(crate) const fn listen(&mut self, kind: EventKind) {
		if let Some(i) = slot(kind) {
			self.listeners[i] += 1;
		}
	}

	/// `n` handlers of `kind` were removed.
	pub(crate) const fn unlisten(&mut self, kind: EventKind, n: usize) {
		if let Some(i) = slot(kind) {
			self.listeners[i] = self.listeners[i].saturating_sub(n as u32);
		}
	}

	/// Whether some handler listens for `kind`.
	const fn listens(&self, kind: EventKind) -> bool {
		match slot(kind) {
			Some(i) => self.listeners[i] != 0,
			None => false,
		}
	}

	/// Records `kind` for CSS `effect` on `node` while some handler listens.
	fn record(&mut self, kind: EventKind, node: NodeId, effect: &Effect) {
		if !self.listens(kind) {
			return;
		}
		let (property, animation) = match &effect.kind {
			Kind::Transition { property, .. } => (Some(*property), None),
			Kind::Css { name, .. } => (None, Some(Rc::from(name.as_str()))),
			Kind::Waapi => return,
		};
		self.queue.push(Ended { kind, node, property, animation });
	}

	/// CSS `effect` on `node` ran to its end: `TransitionEnd` or
	/// `AnimationEnd` (WAAPI effects are ignored).
	pub(super) fn ended(&mut self, node: NodeId, effect: &Effect) {
		let kind = match effect.kind {
			Kind::Transition { .. } => EventKind::TransitionEnd,
			Kind::Css { .. } => EventKind::AnimationEnd,
			Kind::Waapi => return,
		};
		self.record(kind, node, effect);
	}

	/// CSS `effect` on `node` stopped short of its end: `TransitionCancel`,
	/// or `AnimationCancel` unless the animation had finished or was
	/// already canceled (WAAPI effects are ignored).
	pub(super) fn canceled(&mut self, node: NodeId, effect: &Effect) {
		let kind = match effect.kind {
			Kind::Transition { .. } => EventKind::TransitionCancel,
			Kind::Css { .. } if !effect.finished && !effect.canceled => EventKind::AnimationCancel,
			Kind::Css { .. } | Kind::Waapi => return,
		};
		self.record(kind, node, effect);
	}

	/// Drops `node`'s CSS transitions and animations from `effects`, keeping
	/// its WAAPI ones; each counts as canceled.
	pub(super) fn drop_css(&mut self, node: NodeId, effects: &mut Vec<Effect>) {
		if self.listens(EventKind::TransitionCancel) || self.listens(EventKind::AnimationCancel) {
			for effect in effects.iter() {
				self.canceled(node, effect);
			}
		}
		effects.retain(|e| matches!(e.kind, Kind::Waapi));
	}

	/// Whether ends await dispatch.
	pub(crate) const fn pending(&self) -> bool {
		!self.queue.is_empty()
	}

	/// Takes the recorded ends; hand the drained list back with
	/// [`Self::recycle`] to keep its allocation.
	pub(crate) fn take(&mut self) -> Vec<Ended> {
		std::mem::take(&mut self.queue)
	}

	/// Reuses `drained`'s allocation unless ends were recorded meanwhile.
	pub(crate) fn recycle(&mut self, drained: Vec<Ended>) {
		debug_assert!(drained.is_empty(), "recycled ends must be drained");
		if self.queue.is_empty() {
			self.queue = drained;
		}
	}
}
