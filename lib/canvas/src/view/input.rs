//! `aiden-ui` events as editor input: pure conversions, so they are
//! tested without a window.

use aiden_math::Vec2;
use aiden_ui::{Event, PencilAction, PencilGesture, PointerButton, PointerType, ScrollPhase};

use crate::editor::{Button, Pencil, Phase, Pointer, Predicted};

/// The button a press or release is about.
///
/// A pen's eraser end is [`Button::Eraser`] (its press is still primary
/// for the DOM), a ⌃-click on Apple platforms is secondary,
/// the side buttons are nothing the canvas uses.
#[must_use]
pub fn button(ev: &Event) -> Option<Button> {
	if ev.pointer.eraser {
		return Some(Button::Eraser);
	}
	match ev.button {
		PointerButton::Primary
			if cfg!(any(target_os = "macos", target_os = "ios"))
				&& ev.mods.secondary
				&& ev.pointer.kind == PointerType::Mouse =>
		{
			Some(Button::Secondary)
		},
		PointerButton::Primary => Some(Button::Primary),
		PointerButton::Secondary => Some(Button::Secondary),
		PointerButton::Auxiliary => Some(Button::Middle),
		PointerButton::Back | PointerButton::Forward => None,
	}
}

/// `ev` as an editor pointer about `button`, in view px from `origin`
/// (the canvas surface's top-left in viewport px), predicted samples
/// included.
#[must_use]
pub fn pointer(ev: &Event, origin: Vec2, button: Button) -> Pointer {
	let local = |x: f32, y: f32| (Vec2::new(x, y) - origin).as_dvec2();
	Pointer {
		id: ev.pointer.id,
		device: ev.pointer.kind,
		button,
		pos: local(ev.x, ev.y),
		pressure: ev.pointer.pressure,
		tilt: ev.pointer.tilt,
		mods: ev.mods,
		time: ev.time,
		clicks: ev.clicks,
		primary: ev.pointer.primary,
		predicted: ev
			.predicted
			.iter()
			.map(|s| Predicted { pos: local(s.x, s.y), pressure: s.pressure })
			.collect(),
	}
}

/// A trackpad phase as the editor's: no phase is a lone step (a wheel
/// pinch), a cancel ends.
#[must_use]
pub const fn phase(phase: ScrollPhase) -> Phase {
	match phase {
		ScrollPhase::Began => Phase::Began,
		ScrollPhase::None => Phase::Step,
		ScrollPhase::Changed => Phase::Changed,
		ScrollPhase::Ended | ScrollPhase::Canceled => Phase::Ended,
	}
}

/// What an Apple Pencil gesture asks of the canvas.
///
/// It honors the user's preferred action (the old host's mapping): a
/// squeeze shows the palette
/// once it ends; a double tap shows it when the user prefers a palette,
/// does nothing when they prefer nothing or a system shortcut, else
/// toggles the eraser.
#[must_use]
pub fn pencil(ev: &Event) -> Option<Pencil> {
	let p = ev.pencil?;
	match p.gesture {
		PencilGesture::Squeeze => (matches!(ev.phase, ScrollPhase::Ended | ScrollPhase::None)
			&& p.preferred != PencilAction::Ignore)
			.then_some(Pencil::Squeeze),
		PencilGesture::DoubleTap => match p.preferred {
			PencilAction::Ignore | PencilAction::RunSystemShortcut => None,
			PencilAction::ShowColorPalette
			| PencilAction::ShowInkAttributes
			| PencilAction::ShowContextualPalette => Some(Pencil::Squeeze),
			PencilAction::SwitchEraser | PencilAction::SwitchPrevious => Some(Pencil::DoubleTap),
		},
	}
}

#[cfg(test)]
mod tests {
	use aiden_math::DVec2;
	use aiden_ui::{EventKind, NodeId, Pencil as UiPencil, PointerSample};

	use super::*;

	fn event(kind: EventKind) -> Event {
		Event::new(kind, NodeId::default())
	}

	#[test]
	fn positions_are_surface_local_with_every_detail() {
		let mut ev = event(EventKind::PointerMove);
		ev.x = 130.5;
		ev.y = 90.0;
		ev.time = 1234.5;
		ev.clicks = 2;
		ev.pointer.kind = PointerType::Pen;
		ev.pointer.id = 7;
		ev.pointer.pressure = 0.8;
		ev.pointer.tilt = Vec2::new(10.0, -5.0);
		ev.pointer.primary = false;
		ev.mods.shift = true;
		ev.predicted = vec![PointerSample {
			x:        140.0,
			y:        95.0,
			pressure: 0.6,
			tilt:     Vec2::ZERO,
			time:     1240.0,
		}];
		let p = pointer(&ev, Vec2::new(30.0, 40.0), Button::Primary);
		assert_eq!(p.pos, DVec2::new(100.5, 50.0));
		assert_eq!(
			(p.id, p.device, p.pressure, p.tilt),
			(7, PointerType::Pen, 0.8, Vec2::new(10.0, -5.0))
		);
		assert_eq!((p.time, p.clicks, p.primary, p.mods.shift), (1234.5, 2, false, true));
		assert_eq!(p.predicted, [Predicted { pos: DVec2::new(110.0, 55.0), pressure: 0.6 }]);
	}

	#[test]
	fn the_pen_eraser_end_is_the_eraser_button_hand_a9() {
		let mut ev = event(EventKind::PointerDown);
		ev.pointer.kind = PointerType::Pen;
		ev.pointer.eraser = true;
		assert_eq!(button(&ev), Some(Button::Eraser));
		ev.pointer.eraser = false;
		assert_eq!(button(&ev), Some(Button::Primary));
	}

	#[test]
	fn buttons_map_and_side_buttons_are_ignored() {
		let mut ev = event(EventKind::PointerDown);
		ev.button = PointerButton::Secondary;
		assert_eq!(button(&ev), Some(Button::Secondary));
		ev.button = PointerButton::Auxiliary;
		assert_eq!(button(&ev), Some(Button::Middle));
		ev.button = PointerButton::Back;
		assert_eq!(button(&ev), None);
		ev.button = PointerButton::Primary;
		ev.mods.secondary = true;
		let expect = if cfg!(any(target_os = "macos", target_os = "ios")) {
			Button::Secondary
		} else {
			Button::Primary
		};
		assert_eq!(button(&ev), Some(expect), "⌃-click opens the menu on Apple platforms");
		ev.pointer.kind = PointerType::Pen;
		assert_eq!(button(&ev), Some(Button::Primary), "a pen with ⌃ held still draws");
	}

	#[test]
	fn pencil_gestures_follow_the_preferred_action() {
		let mut ev = event(EventKind::Pencil);
		let mut set = |gesture, preferred, phase| {
			ev.pencil = Some(UiPencil { gesture, preferred, hover: None });
			ev.phase = phase;
			pencil(&ev)
		};
		let tap = PencilGesture::DoubleTap;
		let none = ScrollPhase::None;
		assert_eq!(set(tap, PencilAction::SwitchEraser, none), Some(Pencil::DoubleTap));
		assert_eq!(set(tap, PencilAction::ShowColorPalette, none), Some(Pencil::Squeeze));
		assert_eq!(set(tap, PencilAction::Ignore, none), None);
		assert_eq!(set(tap, PencilAction::RunSystemShortcut, none), None);
		let squeeze = PencilGesture::Squeeze;
		let palette = PencilAction::ShowContextualPalette;
		assert_eq!(set(squeeze, palette, ScrollPhase::Changed), None, "only its end counts");
		assert_eq!(set(squeeze, palette, ScrollPhase::Ended), Some(Pencil::Squeeze));
	}

	#[test]
	fn phases_end_on_cancel() {
		assert_eq!(phase(ScrollPhase::None), Phase::Step, "a wheel pinch has no gesture to end");
		assert_eq!(phase(ScrollPhase::Began), Phase::Began);
		assert_eq!(phase(ScrollPhase::Canceled), Phase::Ended);
	}
}
