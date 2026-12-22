//! Device toolbar: Chrome's device mode for the inspected viewport.
//!
//! Presets and width × height (and, headless, the device pixel ratio) resize
//! the inspected window's content through
//! [`Driver::set_viewport`](aiden_window::Driver::set_viewport);
//! rotate swaps the sides, reset and [`detach`] restore the window's own
//! size.
//!
//! Phone and tablet presets also emulate their touch screen ([`touch`]): the
//! mouse acts as fingers (⌥ for a second one) and touch selections show the
//! platform's handles. The toolbar's touch toggle turns it on or off for any
//! size; desktop presets and reset turn it off.

pub mod view;

mod touch;

use aiden_ui::{InputEvent, SelectionHandles, gfx::Size};
use aiden_window::Driver;

use crate::agent::Cx;

/// The screen of a [`Preset`]: a desktop's, or a touch screen in its
/// platform's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
	/// Mouse and trackpad.
	#[default]
	Desktop,
	/// An iPhone's or iPad's.
	Ios,
	/// An Android phone's.
	Android,
}

impl Screen {
	/// The handles its touch selections show; `None`: the window's own.
	const fn handles(self) -> Option<SelectionHandles> {
		match self {
			Self::Desktop => None,
			Self::Ios => Some(SelectionHandles::Lollipop),
			Self::Android => Some(SelectionHandles::Teardrop),
		}
	}
}

/// A device the toolbar emulates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
	/// The translation key for its name in the menu.
	pub name_key: &'static str,
	/// Viewport width in CSS px.
	pub width:    f32,
	/// Viewport height in CSS px.
	pub height:   f32,
	/// Its device pixel ratio; `None` keeps the window's.
	pub scale:    Option<f32>,
	/// Its screen: touch is emulated on all but [`Screen::Desktop`].
	pub screen:   Screen,
}

/// The presets after Responsive: desktop sizes first (the house
/// verification sizes 1440×900 and 1280×800 among them), then tablets and
/// phones.
pub const PRESETS: &[Preset] = &[
	Preset {
		name_key: "device.preset_desktop",
		width:    1440.0,
		height:   900.0,
		scale:    None,
		screen:   Screen::Desktop,
	},
	Preset {
		name_key: "device.preset_desktop_small",
		width:    1280.0,
		height:   800.0,
		scale:    None,
		screen:   Screen::Desktop,
	},
	Preset {
		name_key: "device.preset_macbook_pro",
		width:    1512.0,
		height:   982.0,
		scale:    None,
		screen:   Screen::Desktop,
	},
	Preset {
		name_key: "device.preset_ipad_landscape",
		width:    1024.0,
		height:   768.0,
		scale:    None,
		screen:   Screen::Ios,
	},
	Preset {
		name_key: "device.preset_ipad_pro",
		width:    834.0,
		height:   1194.0,
		scale:    None,
		screen:   Screen::Ios,
	},
	Preset {
		name_key: "device.preset_iphone",
		width:    393.0,
		height:   852.0,
		scale:    Some(3.0),
		screen:   Screen::Ios,
	},
	Preset {
		name_key: "device.preset_pixel",
		width:    412.0,
		height:   915.0,
		scale:    Some(2.6),
		screen:   Screen::Android,
	},
];

/// What the Device toolbar panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// The viewport: its size in CSS px and the device scale.
	pub viewport: (Size, f32),
	/// The window's own viewport while the toolbar emulates another.
	pub original: Option<(Size, f32)>,
	/// The preset the viewport is ([`PRESETS`] index); `None`: Responsive.
	pub preset:   Option<usize>,
	/// Touch is emulated: the mouse acts as fingers.
	pub touch:    bool,
}

/// What the Device toolbar panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Resizes the viewport; `scale` sets the device pixel ratio (headless
	/// only), `None` keeps it.
	Set {
		/// Width in CSS px.
		width:  f32,
		/// Height in CSS px.
		height: f32,
		/// Device pixel ratio.
		scale:  Option<f32>,
	},
	/// Emulates the preset at this index of [`PRESETS`], and its screen.
	Preset(usize),
	/// Swaps width and height.
	Rotate,
	/// Turns touch emulation on or off.
	Touch(bool),
	/// Restores the window's own viewport (Responsive) and ends touch
	/// emulation.
	Reset,
}

/// The agent's Device toolbar state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// The window's own viewport, from the first emulated size until reset.
	original: Option<(Size, f32)>,
	/// The screen of the preset chosen last, until reset: the look of touch
	/// selections while touch is emulated.
	screen:   Screen,
	/// Touch emulation, while on.
	touch:    Option<touch::Emulation>,
	/// A request changed something: republish now.
	dirty:    bool,
}

/// Smallest side the toolbar sets (px).
const MIN_SIDE: f32 = 50.0;
/// Largest side the toolbar sets (px).
const MAX_SIDE: f32 = 10_000.0;

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, _model: &mut Model, request: Request) {
	state.dirty = true;
	let now = cx.target.viewport();
	let (size, _) = now;
	match request {
		Request::Set { width, height, scale } => {
			state.original.get_or_insert(now);
			let scale = scale
				.filter(|s| s.is_finite() && *s > 0.0)
				.map(|s| s.clamp(0.5, 5.0));
			cx.target
				.set_viewport(side(width, size.w), side(height, size.h), scale);
		},
		Request::Preset(index) => {
			if let Some(p) = PRESETS.get(index) {
				let (_, original_scale) = *state.original.get_or_insert(now);
				cx.target
					.set_viewport(p.width, p.height, Some(p.scale.unwrap_or(original_scale)));
				state.screen = p.screen;
				set_touch(state, cx, p.screen != Screen::Desktop);
			}
		},
		Request::Rotate => {
			state.original.get_or_insert(now);
			cx.target.set_viewport(size.h, size.w, None);
		},
		Request::Touch(on) => set_touch(state, cx, on),
		Request::Reset => reset(state, cx),
	}
}

/// Draws the fingers while touch is emulated, and brings `model` up to date
/// while the toolbar shows.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	if let Some(touch) = &mut state.touch {
		let doc = cx.target.document();
		if let Some(marks) = touch.marks(doc.viewport) {
			cx.core.overlay.marks(doc, touch::LAYER, &marks);
		}
	}
	if !cx.view.device && !state.dirty {
		return;
	}
	let viewport = cx.target.viewport();
	if !state.dirty && model.viewport == viewport && model.original == state.original {
		return;
	}
	state.dirty = false;
	model.viewport = viewport;
	model.original = state.original;
	model.touch = state.touch.is_some();
	let (size, scale) = viewport;
	model.preset = PRESETS
		.iter()
		.position(|p| p.width == size.w && p.height == size.h && p.scale.is_none_or(|s| s == scale));
	cx.bump(&mut model.version);
}

/// Input about to reach the document: while touch is emulated, the mouse's
/// goes to it as fingers ([`touch`]). Returns whether it was taken.
pub(crate) fn intercept(state: &mut State, target: &mut dyn Driver, event: &InputEvent) -> bool {
	state
		.touch
		.as_mut()
		.is_some_and(|touch| touch.input(target, event))
}

/// Restores the window's own viewport and input (the devtools close).
pub(crate) fn detach(state: &mut State, cx: &mut Cx<'_>) {
	reset(state, cx);
}

/// Restores the window's own viewport, if the toolbar changed it, and ends
/// touch emulation.
fn reset(state: &mut State, cx: &mut Cx<'_>) {
	state.screen = Screen::Desktop;
	set_touch(state, cx, false);
	if let Some((size, scale)) = state.original.take()
		&& cx.target.viewport() != (size, scale)
	{
		cx.target.set_viewport(size.w, size.h, Some(scale));
	}
}

/// Turns touch emulation on (touch selections in [`State::screen`]'s look)
/// or off.
fn set_touch(state: &mut State, cx: &mut Cx<'_>, on: bool) {
	if !on {
		if let Some(touch) = state.touch.take() {
			touch.stop(cx.target);
			cx.core
				.overlay
				.marks(cx.target.document(), touch::LAYER, &[]);
		}
		return;
	}
	let handles = state.screen.handles();
	match &state.touch {
		Some(touch) => touch.handles(cx.target.document(), handles),
		None => state.touch = Some(touch::Emulation::start(cx.target, handles)),
	}
}

/// A side the user typed, clamped; `fallback` when it is no number.
const fn side(value: f32, fallback: f32) -> f32 {
	if value.is_finite() {
		value.round().clamp(MIN_SIDE, MAX_SIDE)
	} else {
		fallback
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{
		Cursor, EventKind, InputEvent, Modifiers, Pointer, PointerButton, SelectionHandles, Tag,
		gfx::Size,
	};
	use aiden_window::Driver as _;

	use super::{PRESETS, Request as R};
	use crate::{Request, testing::Pair};

	/// The index of the preset named `name`.
	fn preset(name: &str) -> usize {
		PRESETS.iter().position(|d| d.name_key == name).unwrap()
	}

	/// A mouse event at `(x, y)` with `mods`: `down`, `move` or `up`.
	fn mouse(what: &str, x: f32, y: f32, mods: Modifiers) -> InputEvent {
		let (button, pointer) = (PointerButton::Primary, Pointer::MOUSE);
		match what {
			"down" => InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods },
			"move" => InputEvent::PointerMove { x, y, pointer, mods },
			"up" => InputEvent::PointerUp { x, y, button, pointer, mods },
			_ => unreachable!("{what}"),
		}
	}

	/// The devtools window's own events, which Windows delivers from inside
	/// the resize a request makes, find the link free and its title kept.
	#[test]
	fn the_devtools_window_reads_the_link_while_a_request_resizes_the_target() {
		let mut p = Pair::default();
		let link = std::rc::Rc::clone(&p.front.link);
		let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
		let read = std::rc::Rc::clone(&seen);
		p.target.resizing = Some(Box::new(move || {
			let link = link.borrow();
			*read.borrow_mut() = Some((link.closed, link.model.title.clone()));
		}));
		p.send(Request::Device(R::Rotate));
		p.settle();
		assert_eq!(p.target.viewport.0, Size::new(768.0, 1024.0));
		assert_eq!(*seen.borrow(), Some((false, String::from("Fake"))));
	}

	#[test]
	fn presets_rotate_and_detach_restore_the_window_viewport() {
		let mut p = Pair::default();
		p.front.show_device(true);
		let phone = preset("device.preset_iphone");
		p.send(Request::Device(R::Preset(phone)));
		p.settle();
		assert_eq!(p.target.viewport, (Size::new(393.0, 852.0), 3.0));
		assert_eq!(p.front.model().device.preset, Some(phone));

		p.send(Request::Device(R::Rotate));
		p.settle();
		assert_eq!(p.target.viewport, (Size::new(852.0, 393.0), 3.0));
		assert_eq!(p.front.model().device.preset, None);

		p.send(Request::Device(R::Preset(0)));
		p.settle();
		assert_eq!(
			p.target.viewport,
			(Size::new(1440.0, 900.0), 1.0),
			"desktop presets keep the window's scale"
		);

		p.send(Request::Device(R::Set { width: 900.4, height: 10.0, scale: Some(2.0) }));
		p.settle();
		assert_eq!(p.target.viewport, (Size::new(900.0, 50.0), 2.0));
		assert_eq!(p.front.model().device.original, Some((Size::new(1024.0, 768.0), 1.0)));

		p.inspector.detach(&mut p.target);
		assert_eq!(p.target.viewport, (Size::new(1024.0, 768.0), 1.0));
	}

	#[test]
	fn reset_restores_the_window_size_and_forgets_it() {
		let mut p = Pair::default();
		p.send(Request::Device(R::Preset(1)));
		p.settle();
		assert_eq!(p.target.viewport, (Size::new(1280.0, 800.0), 1.0));
		p.send(Request::Device(R::Reset));
		p.settle();
		assert_eq!(p.target.viewport, (Size::new(1024.0, 768.0), 1.0));
		assert_eq!(p.front.model().device.original, None);
	}

	#[test]
	fn a_phone_turns_the_mouse_into_a_finger_until_the_devtools_close() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let button = doc.create(Tag::Button);
		doc.set_style(button, "position:absolute;left:10px;top:10px;width:100px;height:40px");
		let body = doc.body();
		doc.append(body, button);
		doc.set_state(button, Vec::<String>::new());
		for (kind, name) in [
			(EventKind::PointerMove, "move"),
			(EventKind::PointerDown, "down"),
			(EventKind::Click, "click"),
		] {
			doc.on(button, kind, move |doc, ev| {
				doc.state_mut::<Vec<String>>(button)
					.unwrap()
					.push(format!("{name} {:?}", ev.pointer.kind));
			});
		}
		p.send(Request::Device(R::Preset(preset("device.preset_iphone"))));
		p.settle();
		assert!(p.front.model().device.touch);
		let handles = |p: &mut Pair| p.target.document().host_config().caps.selection_handles;
		assert_eq!(handles(&mut p), SelectionHandles::Lollipop, "iOS handles on touch selections");
		let cursor = |p: &mut Pair| p.target.document().input().cursor();
		let fingertip = cursor(&mut p);
		assert!(matches!(fingertip, Cursor::Custom { .. }), "the pointer is a fingertip");

		let none = Modifiers::default();
		for what in ["move", "down"] {
			assert!(
				p.inspector
					.intercept(&mut p.target, &mouse(what, 20.0, 20.0, none))
			);
		}
		assert_ne!(cursor(&mut p), fingertip, "a pressed fingertip");
		assert!(
			p.inspector
				.intercept(&mut p.target, &mouse("up", 20.0, 20.0, none))
		);
		let log = p.target.document().state::<Vec<String>>(button).unwrap();
		assert_eq!(log.as_slice(), ["down Touch", "click Touch"], "no hover: a tap");
		assert_eq!(cursor(&mut p), fingertip);

		p.inspector.detach(&mut p.target);
		assert_eq!(handles(&mut p), SelectionHandles::None);
		assert_eq!(cursor(&mut p), Cursor::Default);
		assert!(
			!p.inspector
				.intercept(&mut p.target, &mouse("down", 20.0, 20.0, none))
		);
	}

	#[test]
	fn option_drag_pinches_about_the_viewport_center() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let root = doc.root();
		doc.set_state(root, Vec::<String>::new());
		doc.on(root, EventKind::Magnify, move |doc, ev| {
			doc.state_mut::<Vec<String>>(root).unwrap().push(format!(
				"{:?} {}",
				ev.phase,
				ev.scale > 1.0
			));
		});
		p.send(Request::Device(R::Touch(true)));
		p.settle();
		assert!(p.front.model().device.touch, "the toggle emulates touch at any size");

		// 1024 × 768: the second finger lands at (824, 568), mirrored about
		// the center, and shows there while ⌥ is held.
		let alt = Modifiers { alt: true, ..Modifiers::default() };
		assert!(
			p.inspector
				.intercept(&mut p.target, &mouse("move", 200.0, 200.0, alt))
		);
		p.settle();
		let doc = p.target.document();
		let circles = doc.query_all("[data-devtools=overlay] > div").unwrap();
		let r = doc.rect_now(circles[0]).raw();
		assert_eq!((circles.len(), r.center().x, r.center().y), (1, 824.0, 568.0));
		for (what, x, y) in [("down", 200.0, 200.0), ("move", 100.0, 100.0), ("up", 100.0, 100.0)] {
			assert!(
				p.inspector
					.intercept(&mut p.target, &mouse(what, x, y, alt))
			);
		}
		let log = p.target.document().state::<Vec<String>>(root).unwrap();
		assert!(log.iter().any(|l| l == "Changed true"), "spreading zooms in: {log:?}");
		assert_eq!(log.last().map(String::as_str), Some("Ended false"), "{log:?}");

		p.send(Request::Device(R::Reset));
		p.settle();
		assert!(!p.front.model().device.touch);
		let up = mouse("up", 0.0, 0.0, Modifiers::default());
		assert!(!p.inspector.intercept(&mut p.target, &up), "the mouse is a mouse again");
	}
}
