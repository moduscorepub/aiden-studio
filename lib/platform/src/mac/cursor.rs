//! [`Cursor`] → `NSCursor`. macOS 15 added the zoom, column/row divider and
//! frame-edge cursors; before it dividers and edges use the older
//! `resize*Cursor`s and the zoom and diagonal cursors fall back to the arrow.
//! AppKit has no help, busy, cell, move or all-scroll cursor: help and busy
//! show the arrow (the system shows its own busy cursor), cell the
//! crosshair, move and all-scroll the open hand. A custom cursor is drawn
//! for 1× and 2× screens, once per id and angle.

use std::{
	cell::{OnceCell, RefCell},
	collections::HashMap,
};

use objc2::{AnyThread, ClassType, rc::Retained, runtime::Sel, sel};
use objc2_app_kit::{
	NSCursor, NSCursorFrameResizeDirections as Directions, NSCursorFrameResizePosition as Position,
	NSImage, NSView,
};
use objc2_foundation::{NSPoint, NSSize};

use super::menu;
use crate::{Cursor, CursorId, custom_cursor};

/// The view whose cursor shows at `at` (in `view`'s window's coordinates):
/// the one the pointer hits there. A web view above the app's view takes the
/// pointer, except where its container passes it on (a hole, a page taking
/// no pointer input), so the app's view and a page never both claim a point.
pub fn owner(view: &NSView, at: NSPoint) -> Option<Retained<NSView>> {
	// `hitTest:` takes a point in the receiver's superview, here the
	// window's frame view, which fills the window in its coordinates.
	view.window()?.contentView()?.hitTest(at)
}

/// The `NSCursor` for `cursor`.
pub fn ns_cursor(cursor: Cursor) -> Retained<NSCursor> {
	match cursor {
		Cursor::Default | Cursor::Help | Cursor::Progress | Cursor::Wait => NSCursor::arrowCursor(),
		Cursor::None => hidden(),
		Cursor::ContextMenu => NSCursor::contextualMenuCursor(),
		Cursor::Pointer => NSCursor::pointingHandCursor(),
		Cursor::Cell | Cursor::Crosshair => NSCursor::crosshairCursor(),
		Cursor::Text => NSCursor::IBeamCursor(),
		Cursor::VerticalText => NSCursor::IBeamCursorForVerticalLayout(),
		Cursor::Alias => NSCursor::dragLinkCursor(),
		Cursor::Copy => NSCursor::dragCopyCursor(),
		Cursor::Move | Cursor::AllScroll | Cursor::Grab => NSCursor::openHandCursor(),
		Cursor::Grabbing => NSCursor::closedHandCursor(),
		Cursor::NoDrop | Cursor::NotAllowed => NSCursor::operationNotAllowedCursor(),
		Cursor::ColResize => {
			if has(sel!(columnResizeCursor)) {
				NSCursor::columnResizeCursor()
			} else {
				legacy(Legacy::LeftRight)
			}
		},
		Cursor::RowResize => {
			if has(sel!(rowResizeCursor)) {
				NSCursor::rowResizeCursor()
			} else {
				legacy(Legacy::UpDown)
			}
		},
		Cursor::EwResize => frame(Position::Right, Directions::All, Legacy::LeftRight),
		Cursor::NsResize => frame(Position::Bottom, Directions::All, Legacy::UpDown),
		Cursor::EResize => frame(Position::Right, Directions::Outward, Legacy::Right),
		Cursor::WResize => frame(Position::Left, Directions::Outward, Legacy::Left),
		Cursor::NResize => frame(Position::Top, Directions::Outward, Legacy::Up),
		Cursor::SResize => frame(Position::Bottom, Directions::Outward, Legacy::Down),
		Cursor::NeResize => frame(Position::TopRight, Directions::Outward, Legacy::Arrow),
		Cursor::NwResize => frame(Position::TopLeft, Directions::Outward, Legacy::Arrow),
		Cursor::SeResize => frame(Position::BottomRight, Directions::Outward, Legacy::Arrow),
		Cursor::SwResize => frame(Position::BottomLeft, Directions::Outward, Legacy::Arrow),
		Cursor::NeswResize => frame(Position::TopRight, Directions::All, Legacy::Arrow),
		Cursor::NwseResize => frame(Position::TopLeft, Directions::All, Legacy::Arrow),
		Cursor::ZoomIn => {
			if has(sel!(zoomInCursor)) {
				NSCursor::zoomInCursor()
			} else {
				NSCursor::arrowCursor()
			}
		},
		Cursor::ZoomOut => {
			if has(sel!(zoomOutCursor)) {
				NSCursor::zoomOutCursor()
			} else {
				NSCursor::arrowCursor()
			}
		},
		Cursor::Custom { id, angle } => custom(id, angle),
	}
}

/// Custom cursor `id` turned `angle`, made once per id and angle per thread
/// (its fallback if it cannot be drawn).
fn custom(id: CursorId, angle: u16) -> Retained<NSCursor> {
	thread_local! {
		static CUSTOM: RefCell<HashMap<(CursorId, u16), Retained<NSCursor>>> =
			RefCell::new(HashMap::new());
	}
	CUSTOM.with(|cache| {
		cache
			.borrow_mut()
			.entry((id, angle))
			.or_insert_with(|| {
				draw_custom(id, angle)
					.unwrap_or_else(|| ns_cursor(Cursor::Custom { id, angle }.keyword()))
			})
			.clone()
	})
}

/// Custom cursor `id` turned `angle`: one image with 2× and 1×
/// representations (AppKit shows the one the screen under it needs).
fn draw_custom(id: CursorId, angle: u16) -> Option<Retained<NSCursor>> {
	let look = id.image();
	let image = menu::image(&custom_cursor::image(&look, angle, 2.0)?)?;
	if let Some(one) = custom_cursor::image(&look, angle, 1.0)
		.as_ref()
		.and_then(menu::image)
	{
		for rep in &*one.representations() {
			image.addRepresentation(&rep);
		}
	}
	let (x, y) = (look.hotspot.x, look.hotspot.y);
	let hotspot = NSPoint::new(f64::from(x), f64::from(y));
	Some(NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &image, hotspot))
}

/// Whether `NSCursor` answers class method `sel` (macOS 15 cursors).
fn has(sel: Sel) -> bool {
	NSCursor::class().class_method(sel).is_some()
}

/// The pre-macOS 15 stand-in for a divider or edge cursor.
#[derive(Clone, Copy)]
enum Legacy {
	/// `resizeLeftRightCursor`.
	LeftRight,
	/// `resizeUpDownCursor`.
	UpDown,
	/// `resizeLeftCursor`.
	Left,
	/// `resizeRightCursor`.
	Right,
	/// `resizeUpCursor`.
	Up,
	/// `resizeDownCursor`.
	Down,
	/// No diagonal cursor: the arrow.
	Arrow,
}

/// The `resize*Cursor` for `legacy`.
#[expect(deprecated, reason = "the fallback before macOS 15's divider and frame cursors")]
fn legacy(legacy: Legacy) -> Retained<NSCursor> {
	match legacy {
		Legacy::LeftRight => NSCursor::resizeLeftRightCursor(),
		Legacy::UpDown => NSCursor::resizeUpDownCursor(),
		Legacy::Left => NSCursor::resizeLeftCursor(),
		Legacy::Right => NSCursor::resizeRightCursor(),
		Legacy::Up => NSCursor::resizeUpCursor(),
		Legacy::Down => NSCursor::resizeDownCursor(),
		Legacy::Arrow => NSCursor::arrowCursor(),
	}
}

/// The frame-resize cursor for an edge or corner (macOS 15), else `legacy`.
fn frame(position: Position, directions: Directions, fallback: Legacy) -> Retained<NSCursor> {
	if has(sel!(frameResizeCursorFromPosition:inDirections:)) {
		NSCursor::frameResizeCursorFromPosition_inDirections(position, directions)
	} else {
		legacy(fallback)
	}
}

/// A transparent cursor (CSS `none`), made once per thread.
fn hidden() -> Retained<NSCursor> {
	thread_local! {
		static HIDDEN: OnceCell<Retained<NSCursor>> = const { OnceCell::new() };
	}
	HIDDEN.with(|cell| {
		cell
			.get_or_init(|| {
				let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(1.0, 1.0));
				NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &image, NSPoint::ZERO)
			})
			.clone()
	})
}
