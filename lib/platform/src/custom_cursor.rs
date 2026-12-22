//! How hosts draw a [`Cursor::Custom`](crate::Cursor::Custom): its
//! registered [`CursorImage`]'s SVG in a document turned about the hotspot,
//! with the drop shadow the image asks for, which stays below and right of
//! the drawing on screen however it turns. Natively the document is drawn
//! by the rasterizer the window runtime installs ([`set_cursor_rasterizer`]):
//! the platform sits below the renderer.

#[cfg(native)]
use std::cell::RefCell;
use std::fmt::Write as _;

use aiden_input::CursorImage;

/// Draws a custom cursor's document into premultiplied pixels
/// ([`set_cursor_rasterizer`]).
#[cfg(native)]
type Rasterizer = Box<dyn Fn(&str, [u32; 2]) -> Option<aiden_image::PremulBitmap>>;

#[cfg(native)]
thread_local! {
	/// What draws custom cursors on this thread.
	static RASTERIZER: RefCell<Option<Rasterizer>> = const { RefCell::new(None) };
}

/// Installs what draws custom cursors on the calling thread, the one the
/// host's windows run on, replacing the one before.
///
/// `rasterize(svg, [width, height])` returns the SVG document `svg`
/// stretched over that many premultiplied pixels, or `None` when it cannot
/// draw it. The window runtime installs one on its GPU device as its first
/// window opens; without one (no device, another thread) hosts show a custom
/// cursor's [`fallback`](CursorImage::fallback).
#[cfg(native)]
pub fn set_cursor_rasterizer(
	rasterize: impl Fn(&str, [u32; 2]) -> Option<aiden_image::PremulBitmap> + 'static,
) {
	RASTERIZER.set(Some(Box::new(rasterize)));
}

/// `image` turned `angle` degrees clockwise about its hotspot as an SVG
/// document, [`CursorImage::size`] units square. Attributes use single
/// quotes so a CSS `url("data:…")` holds it once its `#` and `%` are
/// escaped.
pub fn svg(image: &CursorImage, angle: u16) -> String {
	let size = image.size;
	let (hx, hy) = (image.hotspot.x, image.hotspot.y);
	let mut svg = String::with_capacity(image.svg.len() + 512);
	let _ = write!(
		svg,
		"<svg xmlns='http://www.w3.org/2000/svg' width='{size}' height='{size}' viewBox='0 0 {size} \
		 {size}'>"
	);
	if image.shadow {
		// The shadow falls one unit right and down on screen: undo the turn
		// the filter's group applies.
		let back = -f64::from(angle).to_radians();
		let (sin, cos) = back.sin_cos();
		let (dx, dy) = (cos - sin, sin + cos);
		let _ = write!(
			svg,
			"<defs><filter id='shadow' x='-40%' y='-40%' width='180%' height='180%' \
			 color-interpolation-filters='sRGB'><feDropShadow dx='{dx:.3}' dy='{dy:.3}' \
			 stdDeviation='1.2' flood-opacity='.5'/></filter></defs>"
		);
	}
	let _ = write!(svg, "<g transform='rotate({angle} {hx} {hy})'");
	if image.shadow {
		svg.push_str(" filter='url(#shadow)'");
	}
	let _ = write!(svg, ">{}</g></svg>", image.svg);
	svg
}

/// Custom cursor `image` turned `angle` degrees clockwise at `scale` pixels per
/// point (`size × scale` pixels square, rounded up), drawn by this thread's
/// [`set_cursor_rasterizer`]; `None` if it cannot be drawn.
#[cfg(native)]
pub fn image(image: &CursorImage, angle: u16, scale: f64) -> Option<crate::Image> {
	let scale = if scale.is_finite() && scale > 0.0 {
		scale
	} else {
		1.0
	};
	// Saturates; a side too large for the rasterizer fails there.
	let side = ((f64::from(image.size) * scale).ceil() as u32).max(1);
	let bitmap =
		RASTERIZER.with_borrow(|rasterize| rasterize.as_ref()?(&svg(image, angle), [side, side]))?;
	Some(crate::Image {
		width:    bitmap.width,
		height:   bitmap.height,
		scale:    f64::from(bitmap.width) / f64::from(image.size),
		pixels:   bitmap.unpremultiply().pixels.into(),
		template: false,
	})
}

/// The hotspot of `image` drawn at `pixel_scale` pixels per point, whole
/// pixels from the top-left.
#[cfg(any(windows, target_os = "linux"))]
pub fn hotspot_px(image: &CursorImage, pixel_scale: f64) -> (u32, u32) {
	let px = |v: f32| (f64::from(v) * pixel_scale).round().max(0.0) as u32;
	(px(image.hotspot.x), px(image.hotspot.y))
}
