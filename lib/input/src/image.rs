//! [`Image`]: a bitmap the host shows or exchanges (menu item and tray icons,
//! clipboard images).

use std::sync::Arc;

use aiden_color::Rgba8;

/// A bitmap for menu items, tray icons and the clipboard.
///
/// Template images are masks (only alpha counts) that the host tints like
/// text: macOS template images, the menu or taskbar text color on Windows,
/// the menu text color on the web.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
	/// Width in pixels.
	pub width:    u32,
	/// Height in pixels.
	pub height:   u32,
	/// Pixels per point (the point size is `width / scale`).
	pub scale:    f64,
	/// Straight-alpha sRGB pixels, row-major from the top-left
	/// (`width * height` of them; shared, so clones are cheap).
	pub pixels:   Arc<[Rgba8]>,
	/// Only alpha counts; the host tints it.
	pub template: bool,
}
