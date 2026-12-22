//! Pointers and gestures: buttons, devices, gesture phases and directions,
//! Apple Pencil gestures.

use aiden_math::Vec2;

/// Button of a pointer press or release (DOM `PointerEvent.button`); a pen
/// or finger touching down is [`PointerButton::Primary`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerButton {
	/// Left / primary button (control-click is reported as this with `ctrl`).
	#[default]
	Primary,
	/// Right / secondary button.
	Secondary,
	/// Middle button / wheel click (DOM auxiliary).
	Auxiliary,
	/// Back side button (DOM button 3; X1, `BTN_SIDE`, AppKit button 3).
	Back,
	/// Forward side button (DOM button 4; X2, `BTN_EXTRA`, AppKit button 4).
	Forward,
}

/// Kind of device behind a pointer event (DOM `PointerEvent.pointerType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerType {
	/// A mouse, trackpad or anything else driving the system cursor.
	#[default]
	Mouse,
	/// A stylus on a tablet or pen display.
	Pen,
	/// A finger on a touch screen: no hover, one-finger drags pan the nearest
	/// scroll container, a tap clicks, a long press opens the context menu,
	/// two fingers pinch and rotate.
	Touch,
}

/// The pointer behind a pointer event and its contact details (DOM
/// `PointerEvent`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
	/// Device kind.
	pub kind:       PointerType,
	/// Id, stable while the contact lasts (DOM `pointerId`): 1 for the
	/// mouse; touches and pens carry the host's ids.
	pub id:         u32,
	/// Normalized pressure `0..=1` (DOM `pressure`); 0 for a mouse (the
	/// document reports DOM's 0.5 while a button is down).
	pub pressure:   f32,
	/// Pen tilt from vertical in degrees, in `-90..=90` (DOM `tiltX` /
	/// `tiltY`); zero for other kinds.
	pub tilt:       Vec2,
	/// The primary pointer of its kind: the mouse, the pen, the first finger
	/// down (DOM `isPrimary`).
	pub primary:    bool,
	/// A pen is used by its eraser end (DOM: `button` 5 on the press and
	/// release, `buttons & 32` while it touches): a flipped tablet pen
	/// (macOS `NSPointingDeviceType.eraser` from its proximity event,
	/// Windows `PEN_FLAG_ERASER` / `PEN_FLAG_INVERTED`). Its press and
	/// release are still [`PointerButton::Primary`]; `false` for other kinds.
	pub eraser:     bool,
	/// The press is the click that brought an inactive window forward on
	/// macOS (AppKit's first mouse): it moves focus and presses controls,
	/// but places no caret and starts no selection in text. The release and
	/// click of that press carry it too; `false` everywhere else.
	pub activating: bool,
}

impl Pointer {
	/// The mouse (and trackpad): id 1, no pressure or tilt.
	pub const MOUSE: Self = Self {
		kind:       PointerType::Mouse,
		id:         1,
		pressure:   0.0,
		tilt:       Vec2::ZERO,
		primary:    true,
		eraser:     false,
		activating: false,
	};
}

/// The mouse.
impl Default for Pointer {
	fn default() -> Self {
		Self::MOUSE
	}
}

/// Gesture phase of a scroll, magnify or rotate event (trackpads report
/// phases; wheels and Ctrl+wheel pinches do not), used for both the finger
/// phase and a scroll's momentum phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollPhase {
	/// Not part of a gesture (classic wheel) or no momentum.
	#[default]
	None,
	/// The gesture (or momentum) started; fingers touching the trackpad
	/// (AppKit's `MayBegin`) start it too.
	Began,
	/// The gesture (or momentum) continued.
	Changed,
	/// The gesture (or momentum) ended normally.
	Ended,
	/// The gesture (or momentum) was canceled.
	Canceled,
}

/// Direction the fingers moved in a swipe. In left-to-right history,
/// `Right` goes back and `Left` forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwipeDirection {
	/// Fingers moved left.
	Left,
	/// Fingers moved right.
	Right,
	/// Fingers moved up.
	Up,
	/// Fingers moved down.
	Down,
}

/// An Apple Pencil gesture (`UIPencilInteraction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PencilGesture {
	/// A double tap on the Pencil's flat side.
	DoubleTap,
	/// A squeeze of Apple Pencil Pro (phased).
	Squeeze,
}

/// What the user chose Apple Pencil gestures to do in Settings
/// (`UIPencilPreferredAction`): drawing surfaces follow it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PencilAction {
	/// Do nothing.
	#[default]
	Ignore,
	/// Switch between the current tool and the eraser.
	SwitchEraser,
	/// Switch between the current tool and the previous one.
	SwitchPrevious,
	/// Show the color palette.
	ShowColorPalette,
	/// Show the current tool's ink attributes.
	ShowInkAttributes,
	/// Show the contextual tool palette.
	ShowContextualPalette,
	/// The system runs the user's shortcut: nothing for the app to do.
	RunSystemShortcut,
}
