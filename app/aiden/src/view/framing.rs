//! A screenshot's frame.
//!
//! The captured window over an opaque backing (the
//! canvas color: glass has no desktop to show offscreen) with rounded
//! corners, shadows and a rim, on a backdrop ([`aiden_ui::screenshot`]
//! renders the window and reads the framed scene back).

use aiden_ui::{
	gfx,
	screenshot::{Capture, Composed},
};

/// How a screenshot frames the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Framing {
	/// Layers filling the whole image, painted in order (gradient geometry in
	/// CSS px from the image's top-left, which is
	/// `viewport + 2 * padding` wide); empty leaves the margin transparent.
	pub backdrop: Vec<gfx::Paint>,
	/// Space around the window (CSS px).
	pub padding:  f32,
	/// The window's corner radius (CSS px).
	pub radius:   f32,
	/// Cast by the window onto the backdrop, painted in order.
	pub shadows:  Vec<gfx::Shadow>,
	/// A rim just inside the window's edge, over it: width (CSS px) and
	/// paint, like the hairline a window's frame draws.
	pub rim:      Option<(f32, gfx::Paint)>,
}

impl Framing {
	/// `capture`'s page framed: backdrop, shadows, the opaque canvas color,
	/// the page and the rim, `2 * padding` larger than the viewport.
	pub fn compose(self, capture: Capture) -> Composed {
		let Capture { page, viewport: aiden_ui::gfx::Size { w, h }, canvas, .. } = capture;
		let pad = self.padding.max(0.0);
		let (fw, fh) = (w + 2.0 * pad, h + 2.0 * pad);
		let bounds = gfx::Rect::new(pad, pad, w, h);
		let radii = gfx::Radii::all(self.radius);
		let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		let backdrop = gfx::Rect::new(0.0, 0.0, fw, fh);
		for layer in &self.backdrop {
			scene.fill(backdrop, gfx::Radii::ZERO, layer);
		}
		for shadow in &self.shadows {
			scene.shadow(bounds, radii, shadow);
		}
		scene.fill(bounds, radii, &gfx::Paint::Solid(canvas.with_alpha(1.0)));
		scene.image(bounds, radii, page, 1.0, gfx::Sampling::Linear);
		if let Some((width, paint)) = &self.rim {
			scene.ring(bounds, radii, *width, paint);
		}
		Composed { scene, size: gfx::Size::new(fw, fh), clear: aiden_ui::color::Rgba::TRANSPARENT }
	}
}
