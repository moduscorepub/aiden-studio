//! Touch emulation: the mouse as fingers on the inspected document, as in
//! Chrome's device mode and the iOS Simulator.
//!
//! While it is on (a phone or tablet preset, or the Device toolbar's touch
//! toggle), the mouse's input reaches the document as a touch screen's,
//! which the engine's touch rules take from there:
//!
//! - A primary press is a finger: a drag pans (momentum, rubber banding), a
//!   still hold long-presses (the context menu, or a word selection over text),
//!   a release taps, a double click double-taps.
//! - ⌥ adds a second finger mirrored about the viewport's center, so a drag
//!   pinches and rotates; ⌥⇧ keeps the two as far apart as they landed, so they
//!   move together (two-finger pans and swipes).
//! - Moves without a press hover nothing; other buttons and Force Touch
//!   pressure reach nothing. The wheel, trackpad gestures, keys and real pens
//!   and touches pass as they are.
//! - The cursor becomes a fingertip, as in Chrome: a translucent circle, darker
//!   while pressed. With ⌥ held, a circle in the overlay shows where the second
//!   finger lands and follows it.

use std::{borrow::Cow, sync::LazyLock};

use aiden_ui::{
	Cursor, CursorId, CursorImage, Document, HostCaps, HostConfig, InputEvent, Modifiers, Pointer,
	PointerButton, PointerType, SelectionHandles,
	gfx::{Rect, Size, Vec2},
	register_cursor,
};
use aiden_window::Driver;

use crate::overlay::Mark;

/// The overlay layer of the second finger's circle.
pub(super) const LAYER: &str = "touch";

/// The fingers' pointer ids, the first first (the mouse's is 1).
const IDS: [u32; 2] = [2, 3];

/// A fingertip's diameter (CSS px): the cursor's circle and the second
/// finger's.
const DIAMETER: f32 = 22.0;

/// The fingertip cursor, lifted and pressed (the arrow where a host draws
/// no custom cursors): a gray disc in a dark ring, a faint white ring outside
/// it to show on dark pages, on a 28-point square centered on the hotspot.
static FINGERTIP: LazyLock<[CursorId; 2]> = LazyLock::new(|| {
	[
		"<circle cx='14' cy='14' r='12' fill='none' stroke='white' stroke-opacity='.6'/><circle \
		 cx='14' cy='14' r='11' fill='#808080' fill-opacity='.3' stroke='#404040' \
		 stroke-opacity='.7'/>",
		"<circle cx='14' cy='14' r='12' fill='none' stroke='white' stroke-opacity='.6'/><circle \
		 cx='14' cy='14' r='11' fill='#808080' fill-opacity='.6' stroke='#404040' \
		 stroke-opacity='.8'/>",
	]
	.map(|svg| {
		register_cursor(CursorImage {
			svg,
			hotspot: aiden_ui::gfx::Vec2::new(14.0, 14.0),
			size: 28,
			shadow: false,
			fallback: Cursor::Default,
		})
	})
});

/// The fingertip cursor, filled darker while it touches.
fn fingertip(down: bool) -> Cursor {
	Cursor::Custom { id: FINGERTIP[usize::from(down)], angle: 0 }
}

/// Where a press's second finger goes, from the first's position.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Second {
	/// Mirrored about this point (⌥: pinch and rotate).
	Mirror(Vec2),
	/// This far off (⌥⇧: the two move together).
	Offset(Vec2),
}

impl Second {
	/// The second finger of a press at `at` with `mods` held in `viewport`:
	/// mirrored about its center with ⌥, at that mirror's distance with ⌥⇧;
	/// none without ⌥.
	fn of(at: Vec2, mods: Modifiers, viewport: Size) -> Option<Self> {
		if !mods.alt {
			return None;
		}
		let mirror = Self::Mirror(Vec2::from(viewport) * 0.5);
		Some(if mods.shift {
			let p = mirror.at(at);
			Self::Offset(p - at)
		} else {
			mirror
		})
	}

	/// Its position with the first finger at `at`.
	fn at(self, at: Vec2) -> Vec2 {
		match self {
			Self::Mirror(c) => 2.0 * c - at,
			Self::Offset(d) => at + d,
		}
	}
}

/// The fingers of a mouse press.
#[derive(Clone, Copy, Debug)]
struct Press {
	/// The first finger's position (the pointer's).
	at:     Vec2,
	/// The second finger, when ⌥ was held.
	second: Option<Second>,
	/// The modifiers the fingers carry: the press's, less the ⌥ and ⇧ that
	/// placed a second finger.
	mods:   Modifiers,
}

impl Press {
	/// Each finger's pointer id and position, the first first.
	fn fingers(self) -> impl DoubleEndedIterator<Item = (u32, Vec2)> {
		let second = self.second.map(|s| (IDS[1], s.at(self.at)));
		std::iter::once((IDS[0], self.at)).chain(second)
	}
}

/// Touch emulation on one document ([`super::State`]): on while it lives.
#[derive(Debug)]
pub(super) struct Emulation {
	/// The document's own selection handles, which [`Emulation::stop`] puts
	/// back.
	own:   SelectionHandles,
	/// The fingers down while the mouse is pressed.
	press: Option<Press>,
	/// The pointer and its modifiers while it is over the document.
	hover: Option<(Vec2, Modifiers)>,
	/// The second finger's circle changed since [`Emulation::marks`] last
	/// gave it.
	dirty: bool,
}

impl Emulation {
	/// Starts it on `target`'s document, touch selections showing `handles`
	/// (`None`: its own). The pointer stops hovering, as fingers do not
	/// hover, and becomes a fingertip.
	pub(super) fn start(target: &mut dyn Driver, handles: Option<SelectionHandles>) -> Self {
		let doc = target.document();
		let own = doc.host_config().caps.selection_handles;
		let touch = Self { own, press: None, hover: None, dirty: false };
		touch.handles(doc, handles);
		doc.override_cursor(Some(fingertip(false)));
		target.input(InputEvent::PointerLeave);
		touch
	}

	/// Shows `handles` at the ends of touch selections (`None`: the
	/// document's own).
	pub(super) fn handles(&self, doc: &mut Document, handles: Option<SelectionHandles>) {
		set_handles(doc, handles.unwrap_or(self.own));
	}

	/// Ends it: fingers still down are canceled, and the document's own
	/// selection handles and cursors come back.
	pub(super) fn stop(self, target: &mut dyn Driver) {
		if let Some(press) = self.press {
			for (id, _) in press.fingers().rev() {
				target.input(InputEvent::PointerCancel { id });
			}
		}
		let doc = target.document();
		set_handles(doc, self.own);
		doc.override_cursor(None);
	}

	/// Input about to reach `target`'s document: the mouse's goes to it as
	/// fingers instead (see the [module docs](self)). Returns whether it was
	/// taken.
	pub(super) fn input(&mut self, target: &mut dyn Driver, event: &InputEvent) -> bool {
		match *event {
			InputEvent::PointerMove { x, y, pointer, mods } if pointer.kind == PointerType::Mouse => {
				self.hover = Some((Vec2::new(x, y), mods));
				if let Some(press) = &mut self.press {
					press.at = Vec2::new(x, y);
					let press = *press;
					for (id, at) in press.fingers() {
						let pointer = finger(id);
						target.input(InputEvent::PointerMove {
							x: at.x,
							y: at.y,
							pointer,
							mods: press.mods,
						});
					}
				}
			},
			InputEvent::PointerDown { x, y, button, clicks, pointer, mods }
				if pointer.kind == PointerType::Mouse =>
			{
				if button == PointerButton::Primary && self.press.is_none() {
					let second = Second::of(Vec2::new(x, y), mods, target.document().viewport);
					let mods = if second.is_some() {
						Modifiers { alt: false, shift: false, ..mods }
					} else {
						mods
					};
					let press = Press { at: Vec2::new(x, y), second, mods };
					self.press = Some(press);
					target.document().override_cursor(Some(fingertip(true)));
					for (id, at) in press.fingers() {
						// The mouse's click count makes a double click a double tap.
						let clicks = if id == IDS[0] { clicks } else { 1 };
						let pointer = finger(id);
						target.input(InputEvent::PointerDown {
							x: at.x,
							y: at.y,
							button,
							clicks,
							pointer,
							mods,
						});
					}
				}
			},
			InputEvent::PointerUp { x, y, button, pointer, mods }
				if pointer.kind == PointerType::Mouse =>
			{
				self.hover = Some((Vec2::new(x, y), mods));
				if button == PointerButton::Primary
					&& let Some(mut press) = self.press.take()
				{
					press.at = Vec2::new(x, y);
					target.document().override_cursor(Some(fingertip(false)));
					for (id, at) in press.fingers().rev() {
						let pointer = finger(id);
						target.input(InputEvent::PointerUp {
							x: at.x,
							y: at.y,
							button,
							pointer,
							mods: press.mods,
						});
					}
				}
			},
			InputEvent::Pressure { .. } => return true,
			InputEvent::PointerLeave => {
				self.hover = None;
				self.dirty = true;
				return false;
			},
			_ => return false,
		}
		self.dirty = true;
		true
	}

	/// The circle to draw in [`LAYER`] when it changed since the last call:
	/// the second finger (the cursor is the first) while pressed, else where
	/// a press would put it.
	pub(super) fn marks(&mut self, viewport: Size) -> Option<Vec<Mark>> {
		if !std::mem::take(&mut self.dirty) {
			return None;
		}
		let (press, down) = match (self.press, self.hover) {
			(Some(press), _) => (press, true),
			(None, Some((at, mods))) => {
				(Press { at, second: Second::of(at, mods, viewport), mods }, false)
			},
			(None, None) => return Some(Vec::new()),
		};
		Some(
			press
				.fingers()
				.skip(1)
				.map(|(_, at)| circle(at, down))
				.collect(),
		)
	}
}

/// Finger `id`'s pointer.
const fn finger(id: u32) -> Pointer {
	Pointer { kind: PointerType::Touch, id, pressure: 0.5, primary: id == IDS[0], ..Pointer::MOUSE }
}

/// Sets the handles at the ends of `doc`'s touch selections.
fn set_handles(doc: &mut Document, handles: SelectionHandles) {
	let config = *doc.host_config();
	if config.caps.selection_handles != handles {
		let caps = HostCaps { selection_handles: handles, ..config.caps };
		doc.set_host_config(HostConfig { caps, ..config });
	}
}

/// A fingertip centered at `at` as the cursor draws it, filled darker
/// while it touches.
fn circle(at: Vec2, down: bool) -> Mark {
	let r = DIAMETER / 2.0;
	let fill = if down {
		"rgba(128,128,128,.6)"
	} else {
		"rgba(128,128,128,.3)"
	};
	Mark {
		rect:    Rect::from_origin_size(at - r, Size::new(DIAMETER, DIAMETER)),
		fill:    Some(Cow::Borrowed(fill)),
		outline: Some(Cow::Borrowed("rgba(64,64,64,.7)")),
		dashed:  false,
		label:   None,
		round:   true,
	}
}
