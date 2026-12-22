//! Pointer cursors from the user's cursor theme (`Xcursor.theme` and
//! `Xcursor.size`, else `$XCURSOR_THEME` and `$XCURSOR_SIZE`), loaded once
//! per shape: the CSS name themes file it under, else its legacy X name,
//! else the arrow. [`Cursor::None`] is a blank cursor. A custom cursor is
//! drawn at the display's scale through RENDER, once per id, angle and size
//! (its fallback's theme cursor without it).

use std::{cell::RefCell, collections::HashMap};

use x11rb::{
	connection::Connection as _,
	cursor::Handle,
	protocol::{
		render::{ConnectionExt as _, CreatePictureAux, PictType},
		xproto::{ConnectionExt as _, CreateGCAux, ImageFormat, Rectangle},
	},
	resource_manager,
	xcb_ffi::XCBConnection,
};

use super::Conn;
use crate::{Cursor, CursorId, CursorImage, custom_cursor};

/// The theme and the cursors loaded from it.
pub struct Cursors {
	/// The theme (`None`: it could not be read; cursors stay the default).
	handle: Option<Handle>,
	/// X cursors by shape.
	loaded: RefCell<HashMap<Cursor, u32>>,
	/// Custom cursors by id, angle and display scale (its bits).
	custom: RefCell<HashMap<(CursorId, u16, u64), u32>>,
}

impl Cursors {
	/// The theme of screen `screen`.
	pub fn new(xcb: &XCBConnection, screen: usize) -> Self {
		let handle = resource_manager::new_from_default(xcb)
			.ok()
			.and_then(|database| Handle::new(xcb, screen, &database).ok()?.reply().ok());
		if handle.is_none() {
			tracing::debug!("cannot read the cursor theme");
		}
		Self { handle, loaded: RefCell::new(HashMap::new()), custom: RefCell::new(HashMap::new()) }
	}

	/// The X cursor of `cursor` (`0`: the parent's, the default arrow).
	pub fn get(&self, x: &Conn, cursor: Cursor) -> u32 {
		if let Cursor::Custom { id, angle } = cursor {
			let scale = x.scale.get();
			let key = (id, angle, scale.to_bits());
			if let Some(&drawn) = self.custom.borrow().get(&key) {
				return drawn;
			}
			let drawn = custom(x.xcb, x.root, &id.image(), angle, scale)
				.unwrap_or_else(|| self.get(x, cursor.keyword()));
			self.custom.borrow_mut().insert(key, drawn);
			return drawn;
		}
		if let Some(&loaded) = self.loaded.borrow().get(&cursor) {
			return loaded;
		}
		let loaded = if cursor == Cursor::None {
			blank(x.xcb, x.root).unwrap_or(x11rb::NONE)
		} else {
			self.load(x.xcb, cursor)
		};
		self.loaded.borrow_mut().insert(cursor, loaded);
		loaded
	}

	/// Loads `cursor` from the theme by its CSS name, its legacy X name, or
	/// the arrow's.
	fn load(&self, xcb: &XCBConnection, cursor: Cursor) -> u32 {
		let Some(handle) = &self.handle else {
			return x11rb::NONE;
		};
		[cursor.name(), legacy(cursor), "default", "left_ptr"]
			.into_iter()
			.find_map(|name| {
				handle
					.load_cursor(xcb, name)
					.ok()
					.filter(|&c| c != x11rb::NONE)
			})
			.unwrap_or(x11rb::NONE)
	}
}

/// An invisible cursor: a 1×1 pixmap, cleared (a new pixmap's contents are
/// undefined), as both its image and its empty mask.
fn blank(xcb: &XCBConnection, root: u32) -> Option<u32> {
	let pixmap = xcb.generate_id().ok()?;
	xcb.create_pixmap(1, pixmap, root, 1, 1).ok()?;
	let gc = xcb.generate_id().ok()?;
	xcb.create_gc(gc, pixmap, &CreateGCAux::new().foreground(0))
		.ok()?;
	xcb.poly_fill_rectangle(pixmap, gc, &[Rectangle { x: 0, y: 0, width: 1, height: 1 }])
		.ok()?;
	xcb.free_gc(gc).ok()?;
	let cursor = xcb.generate_id().ok()?;
	xcb.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)
		.ok()?;
	xcb.free_pixmap(pixmap).ok()?;
	Some(cursor)
}

/// Custom cursor `look` turned `angle` at `scale` px per point, as an ARGB
/// RENDER cursor; `None` without RENDER's 32-bit direct format.
fn custom(
	xcb: &XCBConnection,
	root: u32,
	look: &CursorImage,
	angle: u16,
	scale: f64,
) -> Option<u32> {
	let image = custom_cursor::image(look, angle, scale)?;
	let width = u16::try_from(image.width).ok()?;
	let height = u16::try_from(image.height).ok()?;
	let (hx, hy) = custom_cursor::hotspot_px(look, image.scale);
	let (hx, hy) = (u16::try_from(hx).ok()?, u16::try_from(hy).ok()?);
	let formats = xcb.render_query_pict_formats().ok()?.reply().ok()?;
	let format = formats
		.formats
		.iter()
		.find(|f| {
			f.type_ == PictType::DIRECT
				&& f.depth == 32
				&& (f.direct.alpha_shift, f.direct.alpha_mask) == (24, 0xff)
				&& (f.direct.red_shift, f.direct.red_mask) == (16, 0xff)
				&& (f.direct.green_shift, f.direct.green_mask) == (8, 0xff)
				&& (f.direct.blue_shift, f.direct.blue_mask) == (0, 0xff)
		})?
		.id;
	// Premultiplied ARGB, little-endian.
	let data: Vec<u8> = image
		.pixels
		.iter()
		.flat_map(|pixel| {
			let [r, g, b, a] = pixel.0;
			let premul = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
			[premul(b), premul(g), premul(r), a]
		})
		.collect();
	let pixmap = xcb.generate_id().ok()?;
	xcb.create_pixmap(32, pixmap, root, width, height).ok()?;
	let gc = xcb.generate_id().ok()?;
	xcb.create_gc(gc, pixmap, &CreateGCAux::new()).ok()?;
	xcb.put_image(ImageFormat::Z_PIXMAP, pixmap, gc, width, height, 0, 0, 0, 32, &data)
		.ok()?;
	let picture = xcb.generate_id().ok()?;
	xcb.render_create_picture(picture, pixmap, format, &CreatePictureAux::new())
		.ok()?;
	let cursor = xcb.generate_id().ok()?;
	xcb.render_create_cursor(cursor, picture, hx, hy).ok()?;
	xcb.render_free_picture(picture).ok()?;
	xcb.free_gc(gc).ok()?;
	xcb.free_pixmap(pixmap).ok()?;
	Some(cursor)
}

/// The `cursorfont.h` name older themes file `cursor` under.
const fn legacy(cursor: Cursor) -> &'static str {
	match cursor {
		// `get` draws a custom cursor, else loads its fallback.
		Cursor::Default
		| Cursor::None
		| Cursor::ContextMenu
		| Cursor::Alias
		| Cursor::Copy
		| Cursor::Custom { .. } => "left_ptr",
		Cursor::Help => "question_arrow",
		Cursor::Pointer => "hand2",
		Cursor::Progress => "left_ptr_watch",
		Cursor::Wait => "watch",
		Cursor::Cell | Cursor::Crosshair => "crosshair",
		Cursor::Text | Cursor::VerticalText => "xterm",
		Cursor::Move | Cursor::AllScroll | Cursor::Grab | Cursor::Grabbing => "fleur",
		Cursor::NoDrop | Cursor::NotAllowed => "crossed_circle",
		Cursor::ColResize | Cursor::EwResize | Cursor::EResize | Cursor::WResize => {
			"sb_h_double_arrow"
		},
		Cursor::RowResize | Cursor::NsResize | Cursor::NResize | Cursor::SResize => {
			"sb_v_double_arrow"
		},
		Cursor::NeResize => "top_right_corner",
		Cursor::NwResize => "top_left_corner",
		Cursor::SeResize => "bottom_right_corner",
		Cursor::SwResize => "bottom_left_corner",
		Cursor::NeswResize => "fd_double_arrow",
		Cursor::NwseResize => "bd_double_arrow",
		Cursor::ZoomIn | Cursor::ZoomOut => "crosshair",
	}
}
