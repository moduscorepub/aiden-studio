//! Trusted input for driven pages ([`WebCall::Input`](crate::WebCall::Input)):
//! the engine input the seat's events go through (libwpe events, synthesized
//! `GdkEvent`s), played straight into the page without touching the seat or
//! the app's keyboard focus.
//!
//! Positions are page CSS px, the page's device px over its layout scale.
//! `WebKit` queues mouse and key events and sends the next only once the page
//! handled the last, while scripts go out at once: each step is followed by
//! a script round trip, which comes back only after the page handled it, so
//! steps reach the page in order; the call answers once the page drew the
//! result (two animation frames). A page that blocks (a held dialog) delays
//! each wait at most [`PATIENCE`] ms. Text goes in as the `InsertText`
//! editing command (an input method's commit: `beforeinput` and `input`
//! events, no key events).
//!
//! A page without keyboard focus still takes played keys: it is focused for
//! the call (the window's keyboard stays with the app) and blurred again.

use std::{
	cell::{Cell, RefCell},
	collections::VecDeque,
	rc::{Rc, Weak},
};

use aiden_input::Held;

use super::{
	drive::{Inner, SETTLE},
	engine::{Buttons, Input, WheelStep},
	glib, keys,
};
use crate::{Modifiers, PointerAction, PointerButton, WebAnswer, WebInput, WebWorld};

/// The longest one wait for the page lasts (ms).
const PATIENCE: u32 = 500;

/// One step, its key resolved.
enum Step {
	/// Engine input.
	Input(Input),
	/// Text to insert.
	Text(String),
}

/// Input being played.
struct Player {
	/// The driver.
	inner: Weak<Inner>,
	/// The steps left.
	steps: RefCell<VecDeque<Step>>,
	/// The page lacked keyboard focus: it is blurred again once done.
	blur:  Cell<bool>,
	/// The call's id.
	call:  u64,
}

/// `mods` as the engines' held modifiers (⌘ is the Super key here).
const fn held(mods: Modifiers) -> Held {
	Held { shift: mods.shift, ctrl: mods.secondary, alt: mods.alt, meta: mods.primary }
}

/// The [`Buttons`] bit of `button`.
const fn bit(button: PointerButton) -> Buttons {
	match button {
		PointerButton::Primary => 1,
		PointerButton::Secondary => 2,
		PointerButton::Auxiliary => 4,
		PointerButton::Back => 8,
		PointerButton::Forward => 16,
	}
}

/// Plays `input` into the driven page, answered as call `call` once the
/// page drew it; a key no keysym stands for answers at once.
pub fn play(
	inner: &Rc<Inner>,
	input: Vec<WebInput>,
	call: u64,
) -> Option<Result<WebAnswer, String>> {
	let _span = tracing::debug_span!("web_play", steps = input.len()).entered();
	let Some(web) = inner.web.upgrade() else {
		tracing::debug!("input refused: the page is gone");
		return Some(Err(String::from("input: the page is gone")));
	};
	let scale = web.layout.get().2;
	let scale = if scale > 0.0 { scale } else { 1.0 };
	let mut buttons = inner.buttons.get();
	let mut steps = VecDeque::new();
	let mut keys = false;
	for step in input {
		steps.push_back(match step {
			WebInput::Mouse { action, x, y, button, clicks, mods } => {
				let (x, y, held) = (x * scale, y * scale, held(mods));
				match action {
					PointerAction::Move => Step::Input(Input::Motion { x, y, buttons, held }),
					PointerAction::Down | PointerAction::Up => {
						let pressed = action == PointerAction::Down;
						if pressed {
							buttons |= bit(button);
						} else {
							buttons &= !bit(button);
						}
						let clicks = clicks.max(1);
						Step::Input(Input::Button { x, y, button, pressed, buttons, clicks, held })
					},
				}
			},
			WebInput::Wheel { x, y, dx, dy, mods } => Step::Input(Input::Scroll {
				x:    x * scale,
				y:    y * scale,
				dx:   dx * scale,
				dy:   dy * scale,
				held: held(mods),
				step: WheelStep::Gesture,
			}),
			WebInput::Key { down, key, code, text, mods } => {
				let stroke = match keys::stroke(&key, code.as_deref(), text.as_deref()) {
					Ok(stroke) => stroke,
					Err(why) => {
						tracing::debug!("input refused: a key has no keysym");
						return Some(Err(format!("input: {why}")));
					},
				};
				keys = true;
				Step::Input(Input::Key {
					code:    stroke.code,
					sym:     stroke.sym,
					pressed: down,
					text:    stroke.text.filter(|_| down),
					held:    held(mods),
				})
			},
			WebInput::Text(text) => Step::Text(text),
		});
	}
	inner.buttons.set(buttons);
	let focused = web.focused.get();
	let blur = keys && !focused;
	if blur {
		web.with_page(|page| page.set_focused(true));
	}
	let player = Rc::new(Player {
		inner: Rc::downgrade(inner),
		steps: RefCell::new(steps),
		blur: Cell::new(blur),
		call,
	});
	player.advance();
	None
}

impl Player {
	/// Sends the next step, then waits for the page to have handled it;
	/// with none left, waits for it to draw and answers.
	fn advance(self: Rc<Self>) {
		let Some(inner) = self.inner.upgrade() else {
			return;
		};
		let step = self.steps.borrow_mut().pop_front();
		let Some(step) = step else {
			let me = Rc::clone(&self);
			inner.run_patiently(SETTLE, WebWorld::Isolated, PATIENCE, move || me.finish());
			return;
		};
		match step {
			Step::Input(input) => {
				if let Some(web) = inner.web.upgrade() {
					web.with_page(|page| page.input(&input));
				}
			},
			Step::Text(text) => {
				let (command, text) = (c"InsertText", glib::c_string(&text));
				// SAFETY: a live view; WebKit copies the command and text.
				unsafe {
					(inner
						.api
						.webkit_web_view_execute_editing_command_with_argument)(
						inner.view,
						command.as_ptr(),
						text.as_ptr(),
					);
				}
			},
		}
		let me = Rc::clone(&self);
		inner.run_patiently("", WebWorld::Isolated, PATIENCE, move || me.advance());
	}

	/// Blurs a page focused for the keys, and answers.
	fn finish(&self) {
		let Some(inner) = self.inner.upgrade() else {
			return;
		};
		if self.blur.get()
			&& let Some(web) = inner.web.upgrade()
			&& !web.focused.get()
		{
			web.with_page(|page| page.set_focused(false));
		}
		inner.answer(self.call, Ok(WebAnswer::Done));
	}
}
