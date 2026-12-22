//! Trusted input for driven pages ([`WebCall::Input`](crate::WebCall::Input)):
//! synthesized `NSEvent`s handed straight to the `WKWebView`'s responder
//! methods, never through the window, so the app keeps keyboard focus (a
//! played click focusing a field leaves the first responder alone,
//! [`super::webview`]) and the real pointer and keyboard are untouched.
//!
//! Positions are page CSS px. Under a page zoom (`pageZoom`) a CSS px spans
//! that many of the web view's own coordinates, so positions and wheel
//! distances are multiplied by it ([`Step::new`]); they then reach the
//! window through the view's coordinate conversion, which `WebKit` inverts
//! for the page, so a scaled or tilted page gets the point asked for. The
//! wheel is a pixel `CGEvent` made an `NSEvent`: such an event
//! has no window, so its screen location is placed where `WebKit` reads the
//! window point.
//!
//! `WebKit` queues mouse and key events per kind and sends the next only once
//! the page handled the last, so steps of one kind go out together and a
//! change of kind waits for the queue to drain (`WebKit`'s test hooks
//! `_doAfterProcessingAllPending{Mouse,Key}Events:`, else a short delay);
//! the call answers once the page presented the result. A page that blocks
//! (a held dialog) delays each wait at most [`PATIENCE`].
//!
//! Key-downs the page leaves unhandled come back to the app (`WebKit` re-sends
//! them with `-[NSApplication sendEvent:]`); the played ones are recognized
//! by their timestamps ([`stray`]), each kept until `WebKit`'s key queue
//! drained past it, and go no further. The ⌘ chords of the standard Edit
//! menu (⌘A, ⌘C, ⌘X, ⌘V, ⌘Z, ⇧⌘Z) act on the page as the menu would when the
//! main frame's document got their `keydown` and left its default alone: an
//! isolated world listener keeps it, and is asked once the key queue
//! drained (a focused frame's handling is unknown, so nothing runs then). A
//! played secondary click shows no native context menu: the page asking
//! for one while `WebKit` handles the click gets none.

use std::{
	cell::{Cell, RefCell},
	collections::VecDeque,
	rc::Rc,
	time::Duration,
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime, MainThreadBound};
use objc2::{MainThreadOnly, Message, msg_send, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSScreen};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventType, CGScrollEventUnit};
use objc2_foundation::{NSNotFound, NSObjectProtocol, NSPoint, NSProcessInfo, NSRange, NSString};
use objc2_web_kit::WKWebView;

use super::{
	Post as _,
	keys::{self, Modifier, Stroke},
	webview::{Target, WebView},
};
use crate::{Modifiers, PointerAction, PointerButton, WebAnswer, WebEdit, WebInput, WebViewEvent};

/// The longest one wait for the page lasts.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a wait lasts without `WebKit`'s test hooks.
const FALLBACK: Duration = Duration::from_millis(30);

/// Forgets the main frame's last `keydown` and keeps the next one (isolated
/// world), for [`PREVENTED`].
const KEEP_KEYDOWN: &str = "if (!window.__stencilKeys) { window.__stencilKeys = true; \
                            addEventListener('keydown', (e) => { window.__stencilKeydown = e; }, \
                            true); } window.__stencilKeydown = null;";
/// Whether the main frame's document got the chord's `keydown` and left
/// its default alone (`"0"`), prevented it (`"1"`), or never got it (`""`:
/// a frame had focus, whose handling is unknown).
const PREVENTED: &str =
	"!window.__stencilKeydown ? '' : window.__stencilKeydown.defaultPrevented ? '1' : '0'";

thread_local! {
	/// The timestamps' bits of the played key events `WebKit` has not
	/// finished handling (it may still send them back to the app).
	static PLAYED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
	/// A played event is being handed to its page.
	static DELIVERING: Cell<bool> = const { Cell::new(false) };
	/// The pages, by address, handling a played secondary click: the
	/// context menu they ask for meanwhile is its.
	static MENU_CLICKS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// The address a page's view is known by in this module's registries.
fn address<T>(web: &T) -> usize {
	std::ptr::from_ref(web).addr()
}

/// Whether the context menu `web`'s page asks for now comes from a played
/// secondary click it is handling (which shows none: the page got its
/// `contextmenu` event, and a native menu would hold the app until
/// dismissed on screen).
pub fn played_menu_click(web: &WKWebView) -> bool {
	let at = address(web);
	MENU_CLICKS.with_borrow(|clicks| clicks.contains(&at))
}

/// Whether `event` is a key event a driver played that came back to the app
/// (the page left it unhandled): it must go no further.
pub fn stray(event: &NSEvent) -> bool {
	!DELIVERING.get() && PLAYED.with_borrow(|played| played.contains(&event.timestamp().to_bits()))
}

/// Whether a played key event is being handed to its page right now: it is
/// the page's, whatever keys the app asks for first.
pub fn playing() -> bool {
	DELIVERING.get()
}

/// `WebKit` finished handling the played key events of `stamps`.
fn handled_keys(stamps: &[u64]) {
	PLAYED.with_borrow_mut(|played| played.retain(|stamp| !stamps.contains(stamp)));
}

/// The Edit menu command ⌘ chord `stroke` with `mods` stands for.
fn menu_edit(stroke: &Stroke, mods: Modifiers) -> Option<WebEdit> {
	if !mods.primary || mods.secondary || mods.alt {
		return None;
	}
	Some(match (stroke.bare.to_lowercase().as_str(), mods.shift) {
		("a", false) => WebEdit::SelectAll,
		("c", false) => WebEdit::Copy,
		("x", false) => WebEdit::Cut,
		("v", false) => WebEdit::Paste,
		("z", false) => WebEdit::Undo,
		("z", true) => WebEdit::Redo,
		_ => return None,
	})
}

/// Runs editing command `edit` on `web`'s page, as its Edit menu item does.
pub fn edit_page(web: &WKWebView, edit: WebEdit) {
	let none = std::ptr::null::<AnyObject>();
	// SAFETY: `WKWebView` implements these action methods; a nil sender.
	unsafe {
		match edit {
			WebEdit::Copy => msg_send![web, copy: none],
			WebEdit::Cut => msg_send![web, cut: none],
			WebEdit::Paste => msg_send![web, paste: none],
			WebEdit::SelectAll => msg_send![web, selectAll: none],
			WebEdit::Undo | WebEdit::Redo => {
				// `WebKit` registers the page's edits with the view's undo
				// manager (its window's).
				if let Some(undo) = web.undoManager() {
					if edit == WebEdit::Undo && undo.canUndo() {
						undo.undo();
					} else if edit == WebEdit::Redo && undo.canRedo() {
						undo.redo();
					}
				}
			},
		}
	}
}

/// Hands played key event `event` to its page through `send`, keeping it
/// recognizable until `WebKit` handled it; returns its stamp.
fn deliver_key(event: &NSEvent, send: impl FnOnce()) -> u64 {
	let stamp = event.timestamp().to_bits();
	PLAYED.with_borrow_mut(|played| played.push(stamp));
	DELIVERING.set(true);
	send();
	DELIVERING.set(false);
	stamp
}

/// Which of `WebKit`'s queues a step waits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queue {
	/// Mouse events.
	Mouse,
	/// Key events.
	Key,
	/// Anything else: the page's next presentation.
	Page,
}

/// One step, its key resolved.
enum Step {
	/// [`WebInput::Mouse`].
	Mouse {
		/// Move, press or release.
		action: PointerAction,
		/// Where (the web view's coordinates).
		at:     NSPoint,
		/// The button.
		button: PointerButton,
		/// The press's click count.
		clicks: u32,
		/// The modifiers held.
		mods:   Modifiers,
	},
	/// [`WebInput::Wheel`].
	Wheel {
		/// Where (the web view's coordinates).
		at:   NSPoint,
		/// Horizontal distance (view points, positive: right).
		dx:   f64,
		/// Vertical distance (view points, positive: down).
		dy:   f64,
		/// The modifiers held.
		mods: Modifiers,
	},
	/// [`WebInput::Key`].
	Key {
		/// The key.
		stroke: Stroke,
		/// Down rather than up.
		down:   bool,
		/// The modifiers held.
		mods:   Modifiers,
	},
	/// [`WebInput::Text`].
	Text(String),
}

impl Step {
	/// The step for `input`, its CSS px multiplied by the page's `zoom` into
	/// the web view's coordinates (`WebKit` lays a zoomed page out at its
	/// bounds over the zoom).
	fn new(input: WebInput, zoom: f64) -> Result<Self, String> {
		Ok(match input {
			WebInput::Mouse { action, x, y, button, clicks, mods } => {
				Self::Mouse { action, at: NSPoint::new(x * zoom, y * zoom), button, clicks, mods }
			},
			WebInput::Wheel { x, y, dx, dy, mods } => {
				Self::Wheel { at: NSPoint::new(x * zoom, y * zoom), dx: dx * zoom, dy: dy * zoom, mods }
			},
			WebInput::Key { down, key, code, text, mods } => {
				Self::Key { stroke: keys::stroke(&key, code.as_deref(), text.as_deref())?, down, mods }
			},
			WebInput::Text(text) => Self::Text(text),
		})
	}

	/// The queue it waits on.
	const fn queue(&self) -> Queue {
		match self {
			Self::Mouse { .. } => Queue::Mouse,
			Self::Key { .. } => Queue::Key,
			Self::Wheel { .. } | Self::Text(_) => Queue::Page,
		}
	}
}

/// A page's pointer between calls: the button a press left down, which
/// makes moves drags.
pub type Pressed = Rc<Cell<Option<PointerButton>>>;

/// Plays `input` into `web`'s page, answered to `target` as call `call` once
/// the page presented it; a key macOS has no key for answers at once.
pub fn play(
	web: &WebView,
	input: Vec<WebInput>,
	pressed: Pressed,
	target: Target,
	call: u64,
) -> Option<Result<WebAnswer, String>> {
	let _span = tracing::trace_span!("web_input", steps = input.len(), call).entered();
	// SAFETY: a plain property read on the main thread.
	let zoom = unsafe { web.pageZoom() };
	let zoom = if zoom > 0.0 { zoom } else { 1.0 };
	let steps = match input
		.into_iter()
		.map(|step| Step::new(step, zoom))
		.collect::<Result<VecDeque<_>, _>>()
	{
		Ok(steps) => steps,
		Err(message) => {
			tracing::debug!(call, "input refused: a step is not playable");
			return Some(Err(format!("input: {message}")));
		},
	};
	if web.window().is_none() {
		tracing::debug!(call, "input refused: the page is in no window");
		return Some(Err(String::from("input: the page is in no window")));
	}
	let player = Rc::new(Player {
		web: web.retain(),
		steps: RefCell::new(steps),
		pressed,
		edit: Cell::new(None),
		keys: RefCell::new(Vec::new()),
		menu: Cell::new(false),
		target,
		call,
	});
	player.advance();
	None
}

/// Input being played.
struct Player {
	/// The page's view.
	web:     Retained<WebView>,
	/// The steps left.
	steps:   RefCell<VecDeque<Step>>,
	/// The button held.
	pressed: Pressed,
	/// The Edit menu command of the ⌘ chord just played, unless the page
	/// prevents it.
	edit:    Cell<Option<WebEdit>>,
	/// The stamps of the key events played since the key queue last
	/// drained.
	keys:    RefCell<Vec<u64>>,
	/// A secondary click was played since the mouse queue last drained.
	menu:    Cell<bool>,
	/// Where the answer goes.
	target:  Target,
	/// The call's id.
	call:    u64,
}

impl Player {
	/// Sends the steps of one queue, then waits for it before the next.
	fn advance(self: Rc<Self>) {
		loop {
			let Some(step) = self.steps.borrow_mut().pop_front() else {
				let me = Rc::clone(&self);
				after(&self.web, Queue::Page, self.settling(Queue::Page), move || {
					me.answer(Ok(WebAnswer::Done));
				});
				return;
			};
			let queue = step.queue();
			if let Err(message) = self.send(step) {
				tracing::debug!(call = self.call, "input stopped: a step could not be sent");
				// What was played still settles.
				after(&self.web, Queue::Mouse, self.settling(Queue::Mouse), || {});
				after(&self.web, Queue::Key, self.settling(Queue::Key), || {});
				self.answer(Err(format!("input: {message}")));
				return;
			}
			if let Some(edit) = self.edit.take() {
				let me = Rc::clone(&self);
				after(&self.web, queue, self.settling(queue), move || me.edit_unless_prevented(edit));
				return;
			}
			if self.steps.borrow().front().map(Step::queue) != Some(queue) {
				let me = Rc::clone(&self);
				after(&self.web, queue, self.settling(queue), move || me.advance());
				return;
			}
		}
	}

	/// What `WebKit` having drained `queue` settles: the played key events
	/// it can no longer send back, the secondary click whose menu it can no
	/// longer ask for.
	fn settling(&self, queue: Queue) -> Box<dyn FnOnce()> {
		match queue {
			Queue::Key => {
				let stamps = self.keys.take();
				Box::new(move || handled_keys(&stamps))
			},
			Queue::Mouse if self.menu.replace(false) => {
				let at = address(&*self.web);
				Box::new(move || {
					MENU_CLICKS.with_borrow_mut(|clicks| {
						if let Some(i) = clicks.iter().position(|c| *c == at) {
							clicks.swap_remove(i);
						}
					});
				})
			},
			Queue::Mouse | Queue::Page => Box::new(|| {}),
		}
	}

	/// Runs `edit` on the page if the main frame's document got the chord's
	/// `keydown` and left its default alone (a focused frame's handling is
	/// unknown: nothing runs), then goes on.
	fn edit_unless_prevented(self: Rc<Self>, edit: WebEdit) {
		let me = Rc::clone(&self);
		let done =
			RcBlock::new(move |prevented: *mut AnyObject, _error: *mut objc2_foundation::NSError| {
				// SAFETY: WebKit hands a valid object or null.
				let unprevented = unsafe { prevented.as_ref() }
					.and_then(|p| p.downcast_ref::<NSString>())
					.is_some_and(|p| p.to_string() == "0");
				if unprevented {
					edit_page(&me.web, edit);
				}
				Rc::clone(&me).advance();
			});
		self.evaluate(PREVENTED, Some(&done));
	}

	/// Runs `source` in the page's main frame, in the isolated world.
	fn evaluate(
		&self,
		source: &str,
		done: Option<&block2::DynBlock<dyn Fn(*mut AnyObject, *mut objc2_foundation::NSError)>>,
	) {
		// SAFETY: WebKit copies the block and calls it on the main thread.
		unsafe {
			self
				.web
				.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
					&NSString::from_str(source),
					None,
					&super::webview::isolated_world(self.web.mtm()),
					done,
				);
		}
	}

	/// Answers `result`.
	fn answer(&self, result: Result<WebAnswer, String>) {
		self
			.target
			.report(WebViewEvent::Answer { call: self.call, result });
	}

	/// Sends one step's event to the page.
	fn send(&self, step: Step) -> Result<(), String> {
		let web = &*self.web;
		let window = web.window().ok_or("the page left its window")?;
		let number = window.windowNumber();
		let time = NSProcessInfo::processInfo().systemUptime();
		match step {
			Step::Mouse { action, at, button, clicks, mods } => {
				let kind = match action {
					PointerAction::Down => {
						self.pressed.set(Some(button));
						pick(button, [
							NSEventType::LeftMouseDown,
							NSEventType::RightMouseDown,
							NSEventType::OtherMouseDown,
						])
					},
					PointerAction::Up => {
						self.pressed.set(None);
						pick(button, [
							NSEventType::LeftMouseUp,
							NSEventType::RightMouseUp,
							NSEventType::OtherMouseUp,
						])
					},
					PointerAction::Move => match self.pressed.get() {
						Some(held) => pick(held, [
							NSEventType::LeftMouseDragged,
							NSEventType::RightMouseDragged,
							NSEventType::OtherMouseDragged,
						]),
						None => NSEventType::MouseMoved,
					},
				};
				let pressure = if self.pressed.get().is_some() {
					1.0
				} else {
					0.0
				};
				let secondary = kind == NSEventType::RightMouseDown
					|| (kind == NSEventType::LeftMouseDown && mods.secondary);
				if secondary && !self.menu.replace(true) {
					MENU_CLICKS.with_borrow_mut(|clicks| clicks.push(address(web)));
				}
				let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
					kind,
					web.convertPoint_toView(at, None),
					flags(mods),
					time,
					number,
					None,
					0,
					clicks as isize,
					pressure,
				)
				.ok_or("AppKit refused a mouse event")?;
				match kind {
					NSEventType::LeftMouseDown => web.mouseDown(&event),
					NSEventType::LeftMouseUp => web.mouseUp(&event),
					NSEventType::LeftMouseDragged => web.mouseDragged(&event),
					NSEventType::RightMouseDown => web.rightMouseDown(&event),
					NSEventType::RightMouseUp => web.rightMouseUp(&event),
					NSEventType::RightMouseDragged => web.rightMouseDragged(&event),
					NSEventType::OtherMouseDown => web.otherMouseDown(&event),
					NSEventType::OtherMouseUp => web.otherMouseUp(&event),
					NSEventType::OtherMouseDragged => web.otherMouseDragged(&event),
					_ => web.mouseMoved(&event),
				}
			},
			Step::Wheel { at, dx, dy, mods } => {
				let at = web.convertPoint_toView(at, None);
				// An `NSEvent` made from a `CGEvent` has no window, and its
				// `locationInWindow` is its screen location, which is what
				// `WebKit` reads as the window point: place it there.
				let top = NSScreen::screens(web.mtm())
					.firstObject()
					.map_or_default(|screen| screen.frame().size.height);
				let cg = CGEvent::new_scroll_wheel_event2(
					None,
					CGScrollEventUnit::Pixel,
					2,
					-dy.round() as i32,
					-dx.round() as i32,
					0,
				)
				.ok_or("CoreGraphics refused a wheel event")?;
				CGEvent::set_location(Some(&cg), CGPoint::new(at.x, top - at.y));
				CGEvent::set_flags(Some(&cg), CGEventFlags(flags(mods).0 as u64));
				let event = NSEvent::eventWithCGEvent(&cg).ok_or("AppKit refused a wheel event")?;
				web.scrollWheel(&event);
			},
			Step::Key { stroke, down, mods } => {
				if down && let Some(edit) = menu_edit(&stroke, mods) {
					self.evaluate(KEEP_KEYDOWN, None);
					self.edit.set(Some(edit));
				}
				let mut held = flags(mods);
				if stroke.function {
					held |= NSEventModifierFlags::Function;
				}
				if stroke.keypad {
					held |= NSEventModifierFlags::NumericPad;
				}
				if let Some(modifier) = stroke.modifier {
					let flag = modifier_flag(modifier);
					if down {
						held |= flag;
					} else {
						held &= !flag;
					}
					let cg = CGEvent::new_keyboard_event(None, stroke.code, down)
						.ok_or("CoreGraphics refused a key event")?;
					CGEvent::set_type(Some(&cg), CGEventType::FlagsChanged);
					CGEvent::set_flags(Some(&cg), CGEventFlags(held.0 as u64));
					let event = NSEvent::eventWithCGEvent(&cg).ok_or("AppKit refused a key event")?;
					let stamp = deliver_key(&event, || web.flagsChanged(&event));
					self.keys.borrow_mut().push(stamp);
				} else {
					let kind = if down {
						NSEventType::KeyDown
					} else {
						NSEventType::KeyUp
					};
					let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
						kind,
						NSPoint::ZERO,
						held,
						time,
						number,
						None,
						&NSString::from_str(&stroke.chars),
						&NSString::from_str(&stroke.bare),
						false,
						stroke.code,
					)
					.ok_or("AppKit refused a key event")?;
					let stamp = deliver_key(&event, || {
						if down {
							web.keyDown(&event);
						} else {
							web.keyUp(&event);
						}
					});
					self.keys.borrow_mut().push(stamp);
				}
			},
			Step::Text(text) => {
				let text = NSString::from_str(&text);
				let nowhere = NSRange::new(NSNotFound as usize, 0);
				// SAFETY: `WKWebView` implements `NSTextInputClient`.
				let () = unsafe { msg_send![web, insertText: &*text, replacementRange: nowhere] };
			},
		}
		Ok(())
	}
}

/// The event type of `button` among the left, right and other kinds.
const fn pick(button: PointerButton, [left, right, other]: [NSEventType; 3]) -> NSEventType {
	match button {
		PointerButton::Primary => left,
		PointerButton::Secondary => right,
		PointerButton::Auxiliary | PointerButton::Back | PointerButton::Forward => other,
	}
}

/// `mods` as event flags.
fn flags(mods: Modifiers) -> NSEventModifierFlags {
	let mut flags = NSEventModifierFlags::empty();
	for (held, flag) in [
		(mods.shift, NSEventModifierFlags::Shift),
		(mods.secondary, NSEventModifierFlags::Control),
		(mods.alt, NSEventModifierFlags::Option),
		(mods.primary, NSEventModifierFlags::Command),
	] {
		if held {
			flags |= flag;
		}
	}
	flags
}

/// The flag modifier key `modifier` holds.
const fn modifier_flag(modifier: Modifier) -> NSEventModifierFlags {
	match modifier {
		Modifier::Shift => NSEventModifierFlags::Shift,
		Modifier::Control => NSEventModifierFlags::Control,
		Modifier::Option => NSEventModifierFlags::Option,
		Modifier::Command => NSEventModifierFlags::Command,
		Modifier::CapsLock => NSEventModifierFlags::CapsLock,
		Modifier::Function => NSEventModifierFlags::Function,
	}
}

/// Runs `then` once `web`'s page presented its next update, or after
/// [`PATIENCE`] at the latest.
pub fn after_presentation(web: &WKWebView, then: impl FnOnce() + 'static) {
	after(web, Queue::Page, Box::new(|| {}), then);
}

/// Runs `then` once `web`'s `queue` drained (or its page presented), or
/// after [`PATIENCE`] at the latest. `settled` runs once it really drained,
/// however late (without `WebKit`'s hooks: when `then` runs).
fn after(web: &WKWebView, queue: Queue, settled: Box<dyn FnOnce()>, then: impl FnOnce() + 'static) {
	/// What runs once, whichever comes first.
	type Once = Cell<Option<Box<dyn FnOnce()>>>;
	let once: Rc<Once> = Rc::new(Cell::new(Some(Box::new(then))));
	let run = |once: &Once| {
		if let Some(then) = once.take() {
			then();
		}
	};
	let hook = match queue {
		Queue::Mouse => sel!(_doAfterProcessingAllPendingMouseEvents:),
		Queue::Key => sel!(_doAfterProcessingAllPendingKeyEvents:),
		Queue::Page => sel!(_doAfterNextPresentationUpdate:),
	};
	let hooked = web.respondsToSelector(hook);
	let mut late_settled = Some(settled);
	if hooked {
		let mine = Rc::clone(&once);
		let settled = Cell::new(late_settled.take());
		let block = RcBlock::new(move || {
			if let Some(settled) = settled.take() {
				settled();
			}
			run(&mine);
		});
		// SAFETY: `WebKit`'s test hooks take a `void (^)(void)` block, which
		// they copy and call on the main thread; presence checked above.
		unsafe {
			match queue {
				Queue::Mouse => msg_send![web, _doAfterProcessingAllPendingMouseEvents: &*block],
				Queue::Key => msg_send![web, _doAfterProcessingAllPendingKeyEvents: &*block],
				Queue::Page => msg_send![web, _doAfterNextPresentationUpdate: &*block],
			}
		}
	}
	if !hooked {
		/// The missing hooks are reported once.
		static MISSING: std::sync::Once = std::sync::Once::new();
		MISSING.call_once(|| {
			tracing::warn!("WebKit's input settling hooks are missing, input waits on timers");
		});
	}
	let wait = if hooked { PATIENCE } else { FALLBACK };
	let late = MainThreadBound::new((once, late_settled), web.mtm());
	let when = DispatchTime::try_from(wait).unwrap_or(DispatchTime::NOW);
	let _ = DispatchQueue::main().post_after(when, move || {
		// SAFETY: this closure runs on the main queue.
		let mtm = unsafe { objc2::MainThreadMarker::new_unchecked() };
		let (once, settled) = late.into_inner(mtm);
		if let Some(settled) = settled {
			settled();
		}
		run(&once);
	});
}
