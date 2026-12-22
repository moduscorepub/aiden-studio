//! A screen block's input: the local pointer, wheel, keys and text, mapped
//! onto the shared display and sent to its host while control is on.
//!
//! Points speak the display's own px: viewport px to the canvas, the canvas
//! to the frame's place in it ([`paint::placement`]), the frame to the
//! display. A press outside the frame (the letterbox) stays here. Keys go
//! by their physical position (W3C key codes to USB HID) with the modifiers
//! held after them. Shortcuts translate between Mac and PC conventions unless
//! the block sends keys as pressed. Text an input method commits, or a key
//! without a position types, goes as text. A key goes one
//! way or the other, never both: a key sent is consumed before it can type.
//!
//! A grabbed pointer ([`Grab`]) drives the host's pointer by its motion
//! (locked in the window where the platform can, [`super::locked_event`];
//! elsewhere from the moves over the canvas), so it reaches every edge;
//! every key but the release chord goes to the host then.
//!
//! A zoomed display pans: a drag or the wheel in view only, the wheel with
//! ⌃⌥ (Ctrl+Alt) held while controlling; a pinch zooms at the pointer.
//!
//! The release chord (`release_screen`) runs as Aiden's own chords do; once
//! it switched the block to view only, the same chord pressed again within
//! [`AGAIN_MS`], its key lifted in between and no other key pressed, turns
//! control back on and goes to the host ([`key_down`]). On this machine
//! that press comes back to the block as a fresh one, which releases again.

use std::rc::Rc;

use aiden_math::Vec2;
use aiden_screen::{
	Button, Buttons, Mods, Os,
	keys::Code,
	proto::Request,
	translate::{Clip, Convention},
};
use aiden_termview::Keyboard;
use aiden_ui::{Document, Event, Key, KeyPress, Keymap, Modifiers, NodeId, PointerButton};
use web_time::Instant;

use super::{Face, ScreenPane, ScreenView, Aiden, control_on, paint, paint::Zoom};
use crate::view::{commands::Command, defer, defer_tracked, keymap::Action, keys};

/// USB HID usage of the C key (the copy chord's).
pub const HID_C: u16 = 0x06;
/// USB HID usage of the V key (the paste chord's).
pub const HID_V: u16 = 0x19;
/// How soon after the release chord switched a block to view only the same
/// chord, pressed again, goes to the host instead (ms).
const AGAIN_MS: f64 = 500.0;
/// The px a notched wheel's line arrives as (macOS and the web; close
/// enough to Windows' 33⅓).
const LINE: f32 = 40.0;

/// A grabbed pointer: where it put the host's pointer, which its motion
/// moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
	/// The host's pointer (display px).
	pub at: Vec2,
	/// Where the local pointer was last (viewport px), without a lock.
	last:   Option<Vec2>,
}

impl Grab {
	/// A grab of a `display`'s pointer, last sent to `at` (`None`: it starts
	/// in the middle).
	pub fn start(at: Option<Vec2>, display: [u32; 2]) -> Self {
		#[expect(clippy::cast_precision_loss, reason = "display sizes are far below 2^24")]
		let middle = Vec2::new(display[0] as f32 / 2.0, display[1] as f32 / 2.0);
		Self { at: at.unwrap_or(middle), last: None }
	}

	/// The host's pointer moved `delta` display px: where it is now, kept
	/// on the display.
	pub fn moved(&mut self, delta: Vec2, display: [u32; 2]) -> Vec2 {
		#[expect(clippy::cast_precision_loss, reason = "display sizes are far below 2^24")]
		let (w, h) = (display[0] as f32, display[1] as f32);
		let at = self.at + delta;
		self.at = Vec2::new(at.x.clamp(0.0, (w - 1.0).max(0.0)), at.y.clamp(0.0, (h - 1.0).max(0.0)));
		self.at
	}

	/// Without a lock, the local pointer at `pos` (viewport px): how far it
	/// went since the last (nothing the first time).
	pub fn followed(&mut self, pos: Vec2) -> Vec2 {
		let delta = self.last.map_or(Vec2::ZERO, |last| pos - last);
		self.last = Some(pos);
		delta
	}
}

/// A block's physical input and what it last sent to its host.
#[derive(Debug, Default)]
pub struct Held {
	/// Pointer buttons.
	pub buttons: Buttons,
	/// Physical keys that went to the host, in the order they went down.
	pub keys:    Vec<Code>,
	/// Where the pointer was last sent (display px).
	pub at:      Option<Vec2>,
	/// Host modifiers last sent by a key or pointer event.
	mods:        Mods,
	/// Physical modifiers, kept for pointer cancellation which reports none.
	physical:    Mods,
	/// When input last went to the host (scripts wait for what it draws).
	pub sent:    Option<Instant>,
}

/// The release chord's last press on a block, which switched it to view
/// only.
#[derive(Clone, Copy, Debug)]
pub struct Released {
	/// When (document time, ms).
	pub at:     f64,
	/// A key went up since: a press of the chord now is a second one, not
	/// its key repeating.
	pub lifted: bool,
}

/// The modifier-event keymap; web keyboards use the browser's platform.
#[cfg(wasm)]
fn physical_keymap(keyboard: Keyboard) -> Keymap {
	if keyboard == Keyboard::Web {
		aiden_platform::browser_keymap()
	} else {
		keyboard.keymap()
	}
}

/// The keymap the local platform uses to report modifier events.
#[cfg(not(wasm))]
const fn physical_keymap(keyboard: Keyboard) -> Keymap {
	keyboard.keymap()
}

/// The shortcut convention of the viewer's keyboard.
#[cfg_attr(
	not(wasm),
	expect(clippy::missing_const_for_fn, reason = "the web client's version reads the browser")
)]
pub(super) fn convention(keyboard: Keyboard) -> Convention {
	match physical_keymap(keyboard) {
		Keymap::Apple => Convention::Mac,
		Keymap::Pc => Convention::Pc,
	}
}

/// The modifier keys `m` holds on `keyboard`, as the protocol carries them:
/// by the physical key, not its role, so Ctrl (a PC's `primary`, a Mac's
/// `secondary`) is Control and ⌘ or the Windows/Super key Meta.
#[cfg_attr(
	not(wasm),
	expect(clippy::missing_const_for_fn, reason = "the web client's version reads the browser")
)]
fn mods(m: Modifiers, keyboard: Keyboard) -> Mods {
	let held = m.physical(physical_keymap(keyboard));
	let mut bits = 0;
	if held.shift {
		bits |= Mods::SHIFT.0;
	}
	if held.ctrl {
		bits |= Mods::CONTROL.0;
	}
	if held.alt {
		bits |= Mods::ALT.0;
	}
	if held.meta {
		bits |= Mods::META.0;
	}
	Mods(bits)
}

/// The physical key of a key event on `keyboard`: where the system swaps
/// Ctrl and ⌘ ([`Keyboard::Swapped`]) it reports each as the other, which
/// [`mods`] undoes for the modifiers, so the keys swap back too.
const fn code(key: aiden_ui::Code, keyboard: Keyboard) -> Option<Code> {
	let Some(code) = Code::from_key(key) else {
		return None;
	};
	if !matches!(keyboard, Keyboard::Swapped) {
		return Some(code);
	}
	Some(match code {
		Code::LEFT_CONTROL => Code::LEFT_META,
		Code::LEFT_META => Code::LEFT_CONTROL,
		Code::RIGHT_CONTROL => Code::RIGHT_META,
		Code::RIGHT_META => Code::RIGHT_CONTROL,
		other => other,
	})
}

/// The modifier HID key `code` is, if it is one.
const fn modifier(code: Code) -> Option<Mods> {
	match code.0 {
		0xe0 | 0xe4 => Some(Mods::CONTROL),
		0xe1 | 0xe5 => Some(Mods::SHIFT),
		0xe2 | 0xe6 => Some(Mods::ALT),
		0xe3 | 0xe7 => Some(Mods::META),
		_ => None,
	}
}

/// The protocol's button for a UI one.
const fn button(button: PointerButton) -> Button {
	match button {
		PointerButton::Primary => Button::Left,
		PointerButton::Secondary => Button::Right,
		PointerButton::Auxiliary => Button::Middle,
		PointerButton::Back => Button::Back,
		PointerButton::Forward => Button::Forward,
	}
}

/// Sends `request` on `view`'s session, noting when input last went.
pub(super) fn send(view: &mut ScreenView, request: Request) {
	if let Some(link) = &view.link {
		link.send(request);
		view.held.sent = Some(Instant::now());
	}
}

/// Sends the host key events for a physical key with `held` modifiers.
fn send_key(view: &mut ScreenView, code: Code, down: bool, held: Mods) {
	view.held.physical = held;
	for request in view.translator.key(code, down, held) {
		if let Request::Key { mods, .. } = request {
			view.held.mods = mods;
		}
		send(view, request);
	}
}

/// Translates and records the modifiers for a pointer event.
fn pointer_mods(view: &mut ScreenView, held: Mods) -> Mods {
	let mods = view.translator.mods(held);
	view.held.physical = held;
	view.held.mods = mods;
	mods
}

/// Translates wheel modifiers without changing as-pressed pointer tracking.
fn wheel_mods(view: &mut ScreenView, held: Mods) -> Mods {
	if view.translator.translates() {
		pointer_mods(view, held)
	} else {
		view.translator.mods(held)
	}
}

/// Where a viewport point is over a canvas.
#[derive(Clone, Copy, Debug)]
struct Spot {
	/// Display px, brought to the frame's nearest edge when outside it (a
	/// drag that left it).
	at:     Vec2,
	/// Canvas px.
	local:  Vec2,
	/// Over the frame (not the letterbox or past the canvas).
	inside: bool,
	/// Display px per canvas px.
	per:    f32,
}

/// Where viewport point (`x`, `y`) is over the canvas; `None` before a frame.
fn locate(ui: &Document, canvas: NodeId, x: f32, y: f32) -> Option<Spot> {
	let r = ui.rect_now(canvas).raw();
	let painter = ui.painted::<paint::Canvas>(canvas)?;
	let scene = painter.0.borrow();
	let place = paint::placement(r.size(), scene.display, scene.zoom, scene.center, ui.scale);
	if place.is_empty() || scene.display[0] == 0 {
		return None;
	}
	let local = Vec2::new(x, y) - r.origin();
	let (u, v) = ((local.x - place.x) / place.w, (local.y - place.y) / place.h);
	let inside = (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v);
	#[expect(clippy::cast_precision_loss, reason = "display sizes are far below 2^24")]
	let (w, h) = (scene.display[0] as f32, scene.display[1] as f32);
	// The last pixel, not one past it.
	let at = Vec2::new((u.clamp(0.0, 1.0) * w).min(w - 1.0), (v.clamp(0.0, 1.0) * h).min(h - 1.0));
	Some(Spot { at, local, inside, per: w / place.w })
}

/// Whether an input method composes in `input`, which then shows what it
/// composes (the text goes to the host once committed).
fn composing(ui: &mut Document, input: NodeId) -> bool {
	let on = ui.node(input).input().preedit().is_some();
	ui.toggle_class(input, "ime", on);
	on
}

/// Shows the host's pointer under the local one at canvas point `local`
/// (`None`: where the host says), hiding the local pointer over the frame.
fn follow(ui: &mut Document, view: &ScreenView, local: Option<Vec2>) {
	let mut scene = view.scene.borrow_mut();
	if scene.local == local {
		return;
	}
	scene.local = local;
	let own = local.is_some() && scene.shape.is_some();
	drop(scene);
	let canvas = view.canvas(ui);
	ui.toggle_class(canvas, "over", own);
	ui.mark_paint(canvas);
}

/// Decide capture while the event is live. A press on the letterbox stays
/// local, so a secondary press there can still open the pane menu.
pub(super) fn press(doc: &mut Document, root: NodeId, id: u64, ev: &mut Event) {
	let face = doc.context::<Rc<Face>>(root).expect("screen context");
	let canvas = ev.current;
	let (btn, x, y, held) = (ev.button, ev.x, ev.y, ev.mods);
	let grabbed = face.grab;
	let pan = !face.drives && face.zoom != Zoom::Fit && btn == PointerButton::Primary;
	let spot = if !grabbed && face.drives {
		locate(doc, canvas, x, y).filter(|spot| spot.inside)
	} else {
		None
	};
	if !grabbed && !pan && spot.is_none() {
		return;
	}
	ScreenPane::focus(doc, root);
	ev.keep_focus();
	if !grabbed {
		doc.set_pointer_capture(canvas);
	}
	ev.prevent();
	ev.stop();
	defer_tracked(doc, move |app| pointer_down(app, id, btn, Vec2::new(x, y), spot, held));
}

/// A press on block `id`'s canvas: with control on, a press over the frame
/// goes to the host (captured until every button is up).
fn pointer_down(
	app: &mut Aiden,
	id: u64,
	btn: PointerButton,
	point: Vec2,
	spot: Option<Spot>,
	held_mods: Modifiers,
) {
	if app
		.stage
		.registered::<crate::view::screen::ScreenView>(id)
		.is_some_and(ScreenView::grabbed)
	{
		grab_button(app, id, btn, true, held_mods);
		return;
	}
	let control = control_on(app, id);
	let keyboard = app.session.settings.keyboard();
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) else {
		return;
	};
	if !view.live(control) {
		// A zoomed display pans with a drag.
		if view.zoom() != Zoom::Fit && btn == PointerButton::Primary {
			view.panning = Some(point);
		}
		return;
	}
	let Some(Spot { at, local, .. }) = spot else {
		return;
	};
	follow(ui, view, Some(local));
	view.held.buttons = Buttons(view.held.buttons.0 | button(btn).bit().0);
	view.held.at = Some(at);
	let held = pointer_mods(view, mods(held_mods, keyboard));
	let pointer =
		Request::Pointer { x: at.x, y: at.y, buttons: view.held.buttons, mods: held };
	send(view, pointer);
}

pub(super) fn motion(doc: &mut Document, id: u64, grabbed: bool, ev: &mut Event) {
	if grabbed {
		ev.prevent();
	}
	let (x, y, held_mods) = (ev.x, ev.y, ev.mods);
	defer_tracked(doc, move |app| pointer_move(app, id, x, y, held_mods));
}

/// The pointer moved over block `id`'s canvas (or anywhere, captured): the
/// host's pointer follows it over the frame.
fn pointer_move(app: &mut Aiden, id: u64, x: f32, y: f32, held_mods: Modifiers) {
	// Grabbed without a lock: the moves over the canvas drive it.
	if let Some(grab) = app
		.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
		.and_then(|v| v.grab.as_mut())
	{
		let delta = grab.followed(Vec2::new(x, y));
		grab_motion(app, id, delta, held_mods);
		return;
	}
	let control = control_on(app, id);
	let keyboard = app.session.settings.keyboard();
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) else {
		return;
	};
	if let Some(last) = view.panning {
		let at = Vec2::new(x, y);
		view.panning = Some(at);
		pan_by(ui, view, last - at);
		return;
	}
	if !view.live(control) {
		follow(ui, view, None);
		return;
	}
	let dragging = view.held.buttons.0 != 0;
	let spot = locate(ui, view.canvas(ui), x, y);
	follow(ui, view, spot.filter(|s| s.inside).map(|s| s.local));
	let Some(at) = spot.filter(|s| s.inside || dragging).map(|s| s.at) else {
		return;
	};
	let before = view.held.mods;
	let held = pointer_mods(view, mods(held_mods, keyboard));
	if view.held.at == Some(at) && before == held {
		return;
	}
	view.held.at = Some(at);
	let pointer =
		Request::Pointer { x: at.x, y: at.y, buttons: view.held.buttons, mods: held };
	send(view, pointer);
}

pub(super) fn lift(doc: &mut Document, id: u64, drives: bool, zoom: Zoom, ev: &mut Event) {
	if drives || (zoom != Zoom::Fit && ev.button == PointerButton::Primary) {
		ev.prevent();
		ev.stop();
	}
	let (btn, x, y, held_mods) = (ev.button, ev.x, ev.y, ev.mods);
	defer_tracked(doc, move |app| pointer_up(app, id, btn, x, y, held_mods));
}

/// A release over (or captured by) block `id`'s canvas: the host releases
/// the button too.
fn pointer_up(app: &mut Aiden, id: u64, btn: PointerButton, x: f32, y: f32, held_mods: Modifiers) {
	if app
		.stage
		.registered::<crate::view::screen::ScreenView>(id)
		.is_some_and(ScreenView::grabbed)
	{
		grab_button(app, id, btn, false, held_mods);
		return;
	}
	let keyboard = app.session.settings.keyboard();
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) else {
		return;
	};
	if btn == PointerButton::Primary && view.panning.take().is_some() {
		ui.release_pointer_capture();
		return;
	}
	let bit = button(btn).bit().0;
	if view.held.buttons.0 & bit == 0 {
		return;
	}
	view.held.buttons = Buttons(view.held.buttons.0 & !bit);
	let at = locate(ui, view.canvas(ui), x, y)
		.map(|s| s.at)
		.or(view.held.at)
		.unwrap_or_default();
	view.held.at = Some(at);
	let held = pointer_mods(view, mods(held_mods, keyboard));
	let pointer =
		Request::Pointer { x: at.x, y: at.y, buttons: view.held.buttons, mods: held };
	send(view, pointer);
	if view.held.buttons.0 == 0 {
		ui.release_pointer_capture();
	}
}

/// The pointer left block `id`'s canvas: the host's pointer draws where the
/// host says again.
pub fn pointer_left(app: &mut Aiden, id: u64) {
	let Aiden { ui, stage, .. } = app;
	if let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) {
		follow(ui, view, None);
	}
}

/// The press under way on block `id`'s canvas was taken away (canceled,
/// capture lost): the host releases the buttons it holds.
pub fn lost(app: &mut Aiden, id: u64) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
	else {
		return;
	};
	view.panning = None;
	if view.held.buttons.0 == 0 {
		return;
	}
	view.held.buttons = Buttons(0);
	let at = view.held.at.unwrap_or_default();
	let held = pointer_mods(view, view.held.physical);
	let pointer =
		Request::Pointer { x: at.x, y: at.y, buttons: Buttons(0), mods: held };
	send(view, pointer);
}

/// Block `id` lost the keys (focus moved away): the host lets go of
/// everything it holds.
pub fn blurred(app: &mut Aiden, id: u64) {
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
	{
		release(view);
		if view.grab.take().is_some() {
			tracing::debug!(id, "screen pointer let go: the block lost the keys");
			app.render();
		}
	}
}

/// Moves `view`'s zoomed display by `by` canvas px (the view goes that
/// way).
fn pan_by(ui: &mut Document, view: &ScreenView, by: Vec2) {
	let size = ui.rect(view.canvas(ui)).raw().size();
	let mut scene = view.scene.borrow_mut();
	scene.center = paint::pan(size, scene.display, scene.zoom, scene.center, ui.scale, by);
	drop(scene);
	ui.mark_paint(view.canvas(ui));
}

/// CSS px per display px of `view`'s canvas.
fn per_display(ui: &Document, view: &ScreenView) -> f32 {
	let size = ui.rect_now(view.canvas(ui)).raw().size();
	let scene = view.scene.borrow();
	paint::per(size, scene.display, scene.zoom, ui.scale)
}

/// The grabbed pointer of block `id` moved `delta` CSS px: the host's
/// pointer moves as far over the display as it shows, and a zoomed view
/// follows it to keep it in sight.
pub(super) fn grab_motion(app: &mut Aiden, id: u64, delta: Vec2, held: Modifiers) {
	let keyboard = app.session.settings.keyboard();
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) else {
		return;
	};
	let k = per_display(ui, view);
	if k <= 0.0 {
		return;
	}
	let display = view.scene.borrow().display;
	let Some(at) = view.grab.as_mut().map(|g| g.moved(delta / k, display)) else {
		return;
	};
	if view.zoom() != Zoom::Fit {
		let size = ui.rect(view.canvas(ui)).raw().size();
		let scene = view.scene.borrow();
		let place = paint::placement(size, display, scene.zoom, scene.center, ui.scale);
		drop(scene);
		let p = place.origin() + at * k;
		let inside = Vec2::new(p.x.clamp(0.0, size.w), p.y.clamp(0.0, size.h));
		if p != inside {
			pan_by(ui, view, p - inside);
		}
	}
	view.scene.borrow_mut().at = Some(at);
	ui.mark_paint(view.canvas(ui));
	view.held.at = Some(at);
	let mods = pointer_mods(view, mods(held, keyboard));
	send(view, Request::Pointer { x: at.x, y: at.y, buttons: view.held.buttons, mods });
}

/// A press (`down`) or release of `pressed` while block `id`'s pointer is
/// grabbed: at the host's pointer.
pub(super) fn grab_button(
	app: &mut Aiden,
	id: u64,
	pressed: PointerButton,
	down: bool,
	held: Modifiers,
) {
	let keyboard = app.session.settings.keyboard();
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
	else {
		return;
	};
	let Some(at) = view.grab.map(|g| g.at) else {
		return;
	};
	let bit = button(pressed).bit().0;
	view.held.buttons = Buttons(if down {
		view.held.buttons.0 | bit
	} else {
		view.held.buttons.0 & !bit
	});
	let mods = pointer_mods(view, mods(held, keyboard));
	send(view, Request::Pointer { x: at.x, y: at.y, buttons: view.held.buttons, mods });
}

/// A scroll of `delta` CSS px (`precise`: a trackpad's, else a wheel's
/// lines) while block `id`'s pointer is grabbed: at the host's pointer.
pub(super) fn grab_wheel(app: &mut Aiden, id: u64, delta: Vec2, precise: bool, held: Modifiers) {
	let keyboard = app.session.settings.keyboard();
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<crate::view::screen::ScreenView>(id) else {
		return;
	};
	let Some(at) = view.grab.map(|g| g.at) else {
		return;
	};
	let k = per_display(ui, view);
	let d = if precise && k > 0.0 {
		delta / k
	} else {
		delta / LINE
	};
	let mods = wheel_mods(view, mods(held, keyboard));
	send(view, Request::Wheel { x: at.x, y: at.y, dx: d.x, dy: d.y, lines: !precise, mods });
}

/// A pinch over block `id`'s canvas zooms at the pointer.
pub(super) fn magnify(doc: &mut Document, id: u64, ev: &mut Event) {
	let r = doc.rect(ev.current).raw();
	let Some(canvas) = doc.painted::<paint::Canvas>(ev.current) else {
		return;
	};
	let display = canvas.0.borrow().display;
	drop(canvas);
	let fit = paint::fit_scale(r.size(), display, doc.scale);
	let scale = ev.scale;
	if fit <= 0.0 || !scale.is_finite() || scale <= 0.0 {
		return;
	}
	let at = Vec2::new(ev.x, ev.y) - r.origin();
	ev.prevent();
	ev.stop();
	defer_tracked(doc, move |app| {
		if let Some(view) = app.stage.registered::<ScreenView>(id) {
			let zoom = paint::pinched(view.zoom(), fit, scale);
			super::set_zoom(app, id, zoom, Some(at));
		}
	});
}

/// The wheel over block `id`'s frame scrolls on the host: a trackpad's
/// pixels (as the frame shows them, in display px), a wheel's lines. A
/// zoomed display pans instead in view only, or with ⌃⌥ (Ctrl+Alt) held.
pub(super) fn wheel(doc: &mut Document, id: u64, grabbed: bool, live: bool, ev: &mut Event) {
	let (delta, precise, held) = (ev.delta, ev.precise, ev.mods);
	let viewer = held.alt && (held.secondary || held.primary);
	if grabbed {
		defer_tracked(doc, move |app| grab_wheel(app, id, delta, precise, held));
	} else if (viewer || !live)
		&& doc
			.painted::<paint::Canvas>(ev.current)
			.is_some_and(|p| p.0.borrow().zoom != Zoom::Fit)
	{
		defer_tracked(doc, move |app| {
			if let Some(view) = app.stage.registered::<ScreenView>(id) {
				pan_by(&mut app.ui, view, delta);
			}
		});
	} else if live
		&& let Some(Spot { at, inside: true, per, .. }) = locate(doc, ev.current, ev.x, ev.y)
	{
		let d = if precise { delta * per } else { delta / LINE };
		defer_tracked(doc, move |app| {
			let control = control_on(app, id);
			if let Some(view) = app
				.stage
				.registered_mut::<ScreenView>(id)
				.filter(|v| v.live(control))
			{
				let mods = wheel_mods(view, mods(held, app.session.settings.keyboard()));
				send(view, Request::Wheel {
					x: at.x,
					y: at.y,
					dx: d.x,
					dy: d.y,
					lines: !precise,
					mods,
				});
			}
		});
	} else {
		return;
	}
	ev.prevent();
	ev.stop();
}

enum KeyRoute {
	LeaveFull,
	Window,
	Host,
	Text,
}

/// Decide ownership before the native key can type or move focus. A grab
/// takes even Aiden's shortcuts, except the release chord.
pub(super) fn key_down(doc: &mut Document, ev: &mut Event) {
	let Some(press) = ev.key_press() else { return };
	if doc.layer_owns_keys() {
		return;
	}
	let face = doc.context::<Rc<Face>>(ev.current).expect("screen context");
	let (id, live, grabbed, full) = (face.id, face.drives, face.grab, face.full);
	let plain = !(press.mods.shift || press.mods.alt || press.mods.primary || press.mods.secondary);
	let claimed = (!grabbed || keys::binds(&press, &Action::Run(Command::ReleaseScreen)))
		&& keys::claims(doc, &press);
	let ime = live && composing(doc, ev.current);
	let route = if full && !live && plain && press.key == Key::Escape {
		ev.prevent();
		KeyRoute::LeaveFull
	} else if claimed {
		ev.prevent();
		KeyRoute::Window
	} else if !live {
		KeyRoute::Window
	} else if ime {
		KeyRoute::Text
	} else {
		if Code::from_key(press.physical.code).is_some() || Command::native_pressed(&press).is_some()
		{
			ev.prevent();
		}
		KeyRoute::Host
	};
	ev.stop();
	let time = ev.time;
	defer(doc, move |app| route_key(app, id, &press, time, route));
}

/// A key down in block `id`'s input. Aiden's own chords go on to the
/// window's keys; with control on other keys go to the host, translating
/// shortcuts if enabled (consumed, so they type nothing here), except while an
/// input method composes and for keys without a position, whose text arrives as
/// [`text`]. The release chord pressed again right after it switched the
/// block to view only goes to the host ([`again`]); any other key ends that
/// chance.
fn route_key(app: &mut Aiden, id: u64, press: &KeyPress, time: f64, route: KeyRoute) {
	if again(app, id, press, time) {
		pass(app, id, press);
		return;
	}
	if press.key.modifier().is_none()
		&& let Some(view) = app
			.stage
			.registered_mut::<crate::view::screen::ScreenView>(id)
	{
		view.released = None;
	}
	match route {
		KeyRoute::LeaveFull => return super::set_full(app, id, false),
		KeyRoute::Window => return keys::keydown_app(app, press, press.mods, time),
		KeyRoute::Text => return,
		KeyRoute::Host => {},
	}
	let control = control_on(app, id);
	let keyboard = app.session.settings.keyboard();
	let Some(view) = app
		.stage
		.registered_mut::<ScreenView>(id)
		.filter(|view| view.live(control))
	else {
		return;
	};
	// ⌘C and ⌘V (the menu bar's, outside the keymap) use the host's own
	// chords. A PC browser can report Ctrl in the same shortcut slot as ⌘;
	// when translating, let the translator distinguish left and right Ctrl.
	if let Some(command) = Command::native_pressed(press)
		&& (!view.translator.translates() || convention(keyboard) == Convention::Mac)
	{
		command.run(app);
		return;
	}
	let Some(code) = code(press.physical.code, keyboard) else {
		return;
	};
	// A modifier's own flag may come before or after its change: its
	// event carries the state after it.
	let mut held = mods(press.mods, keyboard);
	if let Some(bit) = modifier(code) {
		held = held | bit;
	}
	if let Some(clip) = view.translator.clipboard(code, held) {
		let command = match clip {
			Clip::Copy => Command::Copy,
			Clip::Paste => Command::Paste,
		};
		command.run(app);
		return;
	}
	if !view.held.keys.contains(&code) {
		view.held.keys.push(code);
	}
	send_key(view, code, true, held);
}

/// A key up in block `id`'s input: only a key the host took stays there.
pub(super) fn key_up(doc: &mut Document, id: u64, live: bool, ev: &mut Event) {
	composing(doc, ev.current);
	let (physical, held, time, up) = (ev.physical.code, ev.mods, ev.time, ev.key_press());
	if live && Code::from_key(physical).is_some() {
		ev.prevent();
	}
	ev.stop();
	defer(doc, move |app| {
		let keyboard = app.session.settings.keyboard();
		if let Some(view) = app.stage.registered_mut::<ScreenView>(id)
			&& let Some(code) = code(physical, keyboard)
			&& lift_key(view, code, mods(held, keyboard))
		{
			return;
		}
		keys::keyup_app(app, held, time, up.as_ref());
	});
}

fn lift_key(view: &mut ScreenView, code: Code, mut held: Mods) -> bool {
	if modifier(code).is_none()
		&& let Some(released) = &mut view.released
	{
		released.lifted = true;
	}
	let Some(at) = view.held.keys.iter().position(|&k| k == code) else {
		return false;
	};
	view.held.keys.remove(at);
	if let Some(bit) = modifier(code)
		&& (!view.translator.translates()
			|| !view.held.keys.iter().any(|&key| modifier(key) == Some(bit)))
	{
		held = Mods(held.0 & !bit.0);
	}
	send_key(view, code, false, held);
	true
}

/// Take a commit before the next edit; never send preedit or leave an old
/// commit in the hidden field when control changes.
pub(super) fn text(doc: &mut Document, id: u64, input: NodeId) {
	composing(doc, input);
	let typed = doc.input_value(input);
	if typed.is_empty() {
		return;
	}
	let typed = typed.to_owned();
	doc.set_input_value(input, "");
	defer(doc, move |app| {
		let control = control_on(app, id);
		if let Some(view) = app
			.stage
			.registered_mut::<ScreenView>(id)
			.filter(|v| v.live(control))
		{
			send(view, Request::Text(typed));
		}
	});
}

/// Whether `press` at `at` presses the release chord again: block `id`
/// is still in the view only it switched to under [`AGAIN_MS`] ago, and a
/// key went up since.
fn again(app: &Aiden, id: u64, press: &KeyPress, at: f64) -> bool {
	let Some(released) = app
		.stage
		.registered::<crate::view::screen::ScreenView>(id)
		.and_then(|v| v.released)
	else {
		return false;
	};
	released.lifted
		&& at - released.at <= AGAIN_MS
		&& !control_on(app, id)
		&& keys::binds(press, &Action::Run(Command::ReleaseScreen))
}

/// The release chord pressed again on block `id`: control comes back on
/// and the chord goes to the host.
fn pass(app: &mut Aiden, id: u64, press: &KeyPress) {
	tracing::debug!(id, "screen release chord passed to the host");
	app.session.set_screen_control(id, true);
	let keyboard = app.session.settings.keyboard();
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
	{
		view.released = None;
		if let Some(code) = code(press.physical.code, keyboard) {
			tap(view, code, mods(press.mods, keyboard));
		}
	}
	app.render();
}

/// Presses and releases `key` with the host's command modifier (⌘ on a
/// Mac, else Ctrl): its copy or paste chord.
pub fn chord(view: &mut ScreenView, key: Code) {
	let mods = if view.os.unwrap_or_default() == Os::Mac {
		Mods::META
	} else {
		Mods::CONTROL
	};
	send(view, Request::Key { code: key, down: true, mods });
	send(view, Request::Key { code: key, down: false, mods: Mods::NONE });
	view.held.mods = Mods::NONE;
	if !view.translator.translates() {
		view.held.physical = Mods::NONE;
	}
}

/// Presses and releases `key` on the host with `mods` held. The release
/// lets go of the modifiers too, whatever is held here.
fn tap(view: &mut ScreenView, key: Code, mods: Mods) {
	send_key(view, key, true, mods);
	send_key(view, key, false, Mods::NONE);
}

/// Lets go of everything `view` holds on its host.
pub fn release(view: &mut ScreenView) {
	let translated_mods = view.translator.translates() && view.held.mods != Mods::NONE;
	view.translator.reset();
	if view.held.buttons.0 == 0 && view.held.keys.is_empty() && !translated_mods {
		return;
	}
	view.held.buttons = Buttons(0);
	view.held.keys.clear();
	view.held.mods = Mods::NONE;
	view.held.physical = Mods::NONE;
	send(view, Request::Release);
}

/// Forgets what `view` held (its session ended, which released it all) and
/// where the local pointer was.
pub fn forget(ui: &mut Document, view: &mut ScreenView) {
	view.held = Held::default();
	view.translator.reset();
	view.panning = None;
	follow(ui, view, None);
}

#[cfg(test)]
mod tests {
	use aiden_math::Vec2;
	use aiden_ui::{Code as Key, Held as Keys, Keymap};

	use super::*;

	#[test]
	fn a_grab_starts_where_the_pointer_was_and_stays_on_the_display() {
		let display = [1920, 1080];
		let mut grab = Grab::start(None, display);
		assert_eq!(grab.at, Vec2::new(960.0, 540.0), "the middle when nothing went yet");
		assert_eq!(Grab::start(Some(Vec2::new(5.0, 6.0)), display).at, Vec2::new(5.0, 6.0));
		// Motion moves it; the edges hold it, on the last pixel.
		assert_eq!(grab.moved(Vec2::new(-100.0, 20.0), display), Vec2::new(860.0, 560.0));
		assert_eq!(grab.moved(Vec2::new(-5000.0, 5000.0), display), Vec2::new(0.0, 1079.0));
		assert_eq!(grab.moved(Vec2::new(9000.0, -1.0), display), Vec2::new(1919.0, 1078.0));
	}

	#[test]
	fn without_a_lock_a_grab_follows_the_pointer_from_its_first_move() {
		let mut grab = Grab::start(None, [800, 600]);
		assert_eq!(grab.followed(Vec2::new(100.0, 100.0)), Vec2::ZERO, "no motion yet");
		assert_eq!(grab.followed(Vec2::new(103.0, 98.0)), Vec2::new(3.0, -2.0));
		assert_eq!(grab.followed(Vec2::new(103.0, 98.0)), Vec2::ZERO);
	}

	/// What block input sends for the physical key `key` pressed with the
	/// physical modifier keys `keys` held, as `keyboard`'s platform reports
	/// them (a Mac by Apple's convention, swapped system-wide or not).
	fn sent(keyboard: Keyboard, key: Key, keys: Keys) -> (Code, Mods) {
		let native = if matches!(keyboard, Keyboard::Apple | Keyboard::Swapped) {
			Keymap::Apple
		} else {
			Keymap::Pc
		};
		let code = code(key, keyboard).expect("the key has a position");
		let mut held = mods(keys.modifiers(native), keyboard);
		if let Some(bit) = modifier(code) {
			held = held | bit;
		}
		(code, held)
	}

	const CTRL: Keys = Keys { shift: false, ctrl: true, alt: false, meta: false };
	const META: Keys = Keys { shift: false, ctrl: false, alt: false, meta: true };

	#[test]
	fn a_system_swapped_mac_uses_pc_shortcuts() {
		assert_eq!(convention(Keyboard::Apple), Convention::Mac);
		for keyboard in [Keyboard::Windows, Keyboard::Linux, Keyboard::Swapped] {
			assert_eq!(convention(keyboard), Convention::Pc, "{keyboard:?}");
		}
	}

	#[test]
	fn an_apple_keyboard_sends_the_windows_copy_shortcut() {
		let keyboard = Keyboard::Apple;
		let mut translator = aiden_screen::translate::Translator::new(
			convention(keyboard),
			Convention::of(Os::Windows),
			true,
		);
		let (command, held) = sent(keyboard, Key::MetaLeft, META);
		assert!(translator.key(command, true, held).eq([Request::Key {
			code: Code::LEFT_CONTROL,
			down: true,
			mods: Mods::CONTROL,
		}]));
		let (c, held) = sent(keyboard, Key::KeyC, META);
		assert!(translator.key(c, true, held).eq([Request::Key {
			code: Code(HID_C),
			down: true,
			mods: Mods::CONTROL,
		}]));
	}

	#[test]
	fn pc_ctrl_reaches_the_host_as_ctrl() {
		for keyboard in [Keyboard::Windows, Keyboard::Linux] {
			let ctrl = sent(keyboard, Key::ControlLeft, CTRL);
			assert_eq!(ctrl, (Code::LEFT_CONTROL, Mods::CONTROL), "{keyboard:?}");
			let win = sent(keyboard, Key::MetaLeft, META);
			assert_eq!(win, (Code::LEFT_META, Mods::META), "{keyboard:?}");
			let copy = sent(keyboard, Key::KeyC, CTRL);
			assert_eq!(copy, (Code(HID_C), Mods::CONTROL), "{keyboard:?}");
		}
		// What a Windows host and a Mac host press for them: Ctrl, not the
		// Windows key or ⌘.
		assert_eq!(Code::LEFT_CONTROL.windows(), Some((0x1d, false)));
		assert_eq!(Code::LEFT_CONTROL.mac(), Some(0x3b));
		assert_eq!(Code::LEFT_CONTROL.evdev(), Some(29));
	}

	#[test]
	fn mac_command_and_control_keep_their_keys() {
		let cmd = sent(Keyboard::Apple, Key::MetaLeft, META);
		assert_eq!(cmd, (Code::LEFT_META, Mods::META));
		let ctrl = sent(Keyboard::Apple, Key::ControlRight, CTRL);
		assert_eq!(ctrl, (Code::RIGHT_CONTROL, Mods::CONTROL));
		let select_all = sent(Keyboard::Apple, Key::KeyA, META);
		assert_eq!(select_all, (Code(0x04), Mods::META));
		// ⌘ lands on the key in its place on a Windows host: the Windows key.
		assert_eq!(Code::LEFT_META.windows(), Some((0x5b, true)));
	}

	#[test]
	fn system_swapped_ctrl_and_command_swap_back() {
		// The key labelled Ctrl, which the system reports as ⌘.
		let ctrl = sent(Keyboard::Swapped, Key::MetaLeft, META);
		assert_eq!(ctrl, (Code::LEFT_CONTROL, Mods::CONTROL));
		let cmd = sent(Keyboard::Swapped, Key::ControlRight, CTRL);
		assert_eq!(cmd, (Code::RIGHT_META, Mods::META));
		let copy = sent(Keyboard::Swapped, Key::KeyC, META);
		assert_eq!(copy, (Code(HID_C), Mods::CONTROL));
	}
}
