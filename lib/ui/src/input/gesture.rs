//! Trackpad gestures without a default action — pinch
//! ([`EventKind::Magnify`]), rotation ([`EventKind::Rotate`]), smart zoom
//! ([`EventKind::SmartMagnify`]) — Force Touch ([`EventKind::ForceClick`])
//! and Apple Pencil gestures ([`EventKind::Pencil`], at the focused element).
//!
//! Magnify and rotate go to the element under their anchor and bubble. A
//! phased gesture latches onto the element its `Began` hit and stays there
//! through `Changed` until `Ended` / `Canceled`, wherever the anchor moves
//! (like a trackpad scroll's latch); phaseless steps (Ctrl+wheel pinches on
//! hosts that report them as magnification) hit test each time. The two
//! latch independently, since a trackpad reports both at once.

use super::{Event, EventKind, Pencil, PointerButton, ScrollPhase, dispatch::dispatch};
use crate::{Document, NodeId, gfx::Vec2};

/// The elements holding the phased gestures in progress.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Latches {
	/// The phased pinch's element.
	magnify: Option<NodeId>,
	/// The phased rotation's element.
	rotate:  Option<NodeId>,
}

/// A gesture event of `kind` at `target` anchored at `pos`.
pub(super) const fn event(kind: EventKind, target: NodeId, pos: Vec2, phase: ScrollPhase) -> Event {
	let mut event = Event::new(kind, target);
	event.x = pos.x;
	event.y = pos.y;
	event.phase = phase;
	event
}

/// The element a step of the phased gesture in `latch` goes to: `Began`
/// latches onto `hit`, later phases stay with the latch (the element under
/// the anchor once it went away), `Ended` / `Canceled` release it; a
/// phaseless step goes to `hit`.
fn latched(
	doc: &Document,
	latch: &mut Option<NodeId>,
	hit: Option<NodeId>,
	phase: ScrollPhase,
) -> NodeId {
	let hit = hit.unwrap_or_else(|| doc.root());
	match phase {
		ScrollPhase::None => hit,
		ScrollPhase::Began => *latch.insert(hit),
		ScrollPhase::Changed => latch.filter(|&n| doc.contains(n)).unwrap_or(hit),
		ScrollPhase::Ended | ScrollPhase::Canceled => {
			latch.take().filter(|&n| doc.contains(n)).unwrap_or(hit)
		},
	}
}

/// A pinch step zooming by `scale` about `pos` over `hit`.
pub(super) fn magnify(
	doc: &mut Document,
	hit: Option<NodeId>,
	pos: Vec2,
	scale: f32,
	phase: ScrollPhase,
) -> bool {
	let mut latch = doc.input.gestures.magnify;
	let target = latched(doc, &mut latch, hit, phase);
	doc.input.gestures.magnify = latch;
	let mut event = event(EventKind::Magnify, target, pos, phase);
	event.scale = scale;
	dispatch(doc, &mut event)
}

/// A rotation step of `degrees` (clockwise) about `pos` over `hit`.
pub(super) fn rotate(
	doc: &mut Document,
	hit: Option<NodeId>,
	pos: Vec2,
	degrees: f32,
	phase: ScrollPhase,
) -> bool {
	let mut latch = doc.input.gestures.rotate;
	let target = latched(doc, &mut latch, hit, phase);
	doc.input.gestures.rotate = latch;
	let mut event = event(EventKind::Rotate, target, pos, phase);
	event.rotation = degrees;
	dispatch(doc, &mut event)
}

/// A two-finger double tap at `pos` over `hit`.
pub(super) fn smart_magnify(doc: &mut Document, hit: Option<NodeId>, pos: Vec2) -> bool {
	let target = hit.unwrap_or_else(|| doc.root());
	dispatch(doc, &mut event(EventKind::SmartMagnify, target, pos, ScrollPhase::None))
}

/// An Apple Pencil gesture: `Pencil` at the focused element (the root
/// without one), anchored where the Pencil hovered when the host knows.
pub(super) fn pencil(doc: &mut Document, pencil: Pencil, phase: ScrollPhase) -> bool {
	let target = doc.focused().unwrap_or_else(|| doc.root());
	let mut event = event(EventKind::Pencil, target, pencil.hover.unwrap_or_default(), phase);
	event.pencil = Some(pencil);
	dispatch(doc, &mut event)
}

/// Force Touch pressure during a press: the first time `stage` reaches 2
/// while the primary button is down, `ForceClick` at the press target
/// (its [`Event::pointer`] carries `pressure`); preventing it takes the
/// release's `Click` away. Other stages and presses report nothing.
pub(super) fn pressure(doc: &mut Document, pos: Vec2, stage: u8, pressure: f32) -> bool {
	let Some(press) = &mut doc.input.press else {
		return false;
	};
	if stage < 2 || press.forced || press.button != PointerButton::Primary {
		return false;
	}
	press.forced = true;
	let press = *press;
	if !doc.contains(press.target) {
		return false;
	}
	let mut event = event(EventKind::ForceClick, press.target, pos, ScrollPhase::None);
	event.clicks = press.clicks;
	event.pointer = press.pointer;
	event.pointer.pressure = pressure;
	let ran = dispatch(doc, &mut event);
	if event.is_prevented()
		&& let Some(press) = &mut doc.input.press
	{
		press.no_click = true;
	}
	ran
}
