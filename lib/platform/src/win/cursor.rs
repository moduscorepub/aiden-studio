//! Cursors as Win32 shows them: the system's for the CSS keywords
//! ([`set_system`]), and [`Cursor::Custom`] drawn at the window's scale
//! ([`custom`]).

use std::{cell::RefCell, collections::HashMap, ptr};

use windows_sys::Win32::UI::WindowsAndMessaging::{
	HICON, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO,
	IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT, LoadCursorW,
	SetCursor,
};

use super::icon::cursor_from_pixels;
use crate::{Cursor, CursorId, custom_cursor};

/// Shows the system cursor nearest `cursor` (`None`: none). Windows has no
/// zoom, hand-grab, context-menu, alias, copy or cell cursors: zoom,
/// context-menu, alias and copy fall back to the arrow, grab, grabbing,
/// move and all-scroll to the move cursor, cell to the crosshair; one-way
/// edge resizes use the two-way ones. A custom cursor shows the arrow (the
/// window draws its own first, [`custom`]).
pub fn set_system(cursor: Cursor) {
	let name = match cursor {
		Cursor::None => {
			// SAFETY: a null cursor hides it over the client area.
			unsafe { SetCursor(ptr::null_mut()) };
			return;
		},
		Cursor::Default
		| Cursor::Custom { .. }
		| Cursor::ContextMenu
		| Cursor::Alias
		| Cursor::Copy
		| Cursor::ZoomIn
		| Cursor::ZoomOut => IDC_ARROW,
		Cursor::Help => IDC_HELP,
		Cursor::Pointer => IDC_HAND,
		Cursor::Progress => IDC_APPSTARTING,
		Cursor::Wait => IDC_WAIT,
		Cursor::Cell | Cursor::Crosshair => IDC_CROSS,
		Cursor::Text | Cursor::VerticalText => IDC_IBEAM,
		Cursor::Move | Cursor::Grab | Cursor::Grabbing | Cursor::AllScroll => IDC_SIZEALL,
		Cursor::NoDrop | Cursor::NotAllowed => IDC_NO,
		Cursor::ColResize | Cursor::EResize | Cursor::WResize | Cursor::EwResize => IDC_SIZEWE,
		Cursor::RowResize | Cursor::NResize | Cursor::SResize | Cursor::NsResize => IDC_SIZENS,
		Cursor::NeResize | Cursor::SwResize | Cursor::NeswResize => IDC_SIZENESW,
		Cursor::NwResize | Cursor::SeResize | Cursor::NwseResize => IDC_SIZENWSE,
	};
	// SAFETY: shared system cursor resources.
	unsafe { SetCursor(LoadCursorW(ptr::null_mut(), name)) };
}

/// Custom cursor `id` turned `angle` for a window `scale` px per point,
/// drawn once per id, angle and scale and kept for the thread's life (a few
/// dozen small cursors at most). A hit reads no registry: `WM_SETCURSOR`
/// asks on every mouse move. `None` if it cannot be drawn.
pub fn custom(id: CursorId, angle: u16, scale: f64) -> Option<HICON> {
	thread_local! {
		static CUSTOM: RefCell<HashMap<(CursorId, u16, u64), HICON>> = RefCell::new(HashMap::new());
	}
	let key = (id, angle, scale.to_bits());
	CUSTOM.with(|cache| {
		if let Some(&cursor) = cache.borrow().get(&key) {
			return Some(cursor);
		}
		let look = id.image();
		let image = custom_cursor::image(&look, angle, scale)?;
		let hotspot = custom_cursor::hotspot_px(&look, image.scale);
		let cursor = cursor_from_pixels(image.width as i32, &image.pixels, hotspot)?;
		cache.borrow_mut().insert(key, cursor);
		Some(cursor)
	})
}
