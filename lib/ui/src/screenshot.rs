//! Screenshots: the document as it shows, rendered offscreen and laid out by
//! the app ([`Document::screenshot`](crate::Document::screenshot)).
//!
//! Behind the `capture` feature (on by default). Like a screen transition's
//! capture, the request is honored at the next paint ([`Document::scene`],
//! after the extensions finished the scene): the finished display
//! list renders into a texture at the viewport's device size (the
//! [`Capture`]), the request's [`Compose`] lays that texture into a scene of
//! its own ([`Capture::plain`]: the viewport alone), and the renderer reads
//! that scene back. The app's callback gets the pixels in the next
//! [`Document::run_callbacks`], so drivers need
//! nothing new. Native only: the readback blocks on the GPU, which the
//! browser cannot do.

use crate::{Document, color::Rgba, gfx};

/// The viewport a screenshot captured, for its [`Compose`] to lay out.
#[derive(Clone, Copy, Debug)]
pub struct Capture {
	/// The viewport as the paint showed it, a texture `viewport * scale`
	/// device px large, removed once the screenshot is read back.
	pub page:     gfx::ImageId,
	/// The viewport, CSS px.
	pub viewport: gfx::Size,
	/// Device px per CSS px.
	pub scale:    f32,
	/// The canvas color under the page (translucent for glass, which has no
	/// desktop to show offscreen).
	pub canvas:   Rgba,
}

impl Capture {
	/// The page alone, as large as the viewport.
	pub fn plain(self) -> Composed {
		let gfx::Size { w, h } = self.viewport;
		let bounds = gfx::Rect::new(0.0, 0.0, w, h);
		let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		scene.image(bounds, gfx::Radii::ZERO, self.page, 1.0, gfx::Sampling::Linear);
		Composed { scene, size: gfx::Size::new(w, h), clear: Rgba::TRANSPARENT }
	}
}

/// What a screenshot reads back: a scene over a [`Capture`]'s page.
#[derive(Debug)]
pub struct Composed {
	/// The image's display list (CSS px from its top-left).
	pub scene: gfx::Scene,
	/// The image's size, CSS px (rendered at the capture's scale).
	pub size:  gfx::Size,
	/// Color under the scene.
	pub clear: Rgba,
}

/// Lays a screenshot's [`Capture`] out into the image it reads back.
pub type Compose = Box<dyn FnOnce(Capture) -> Composed>;

/// A document's screenshot bookkeeping.
#[derive(Default)]
pub struct ScreenshotState {
	/// Requested; taken at the next paint.
	pending: Option<Compose>,
	/// Taken, waiting for the callbacks.
	taken:   Option<gfx::Image>,
}

impl Document {
	/// Asks the next paint for a screenshot laid out by `compose` (a later
	/// request before that paint replaces it);
	/// [`Document::screenshot`](crate::Document::screenshot) also hands it to
	/// the app.
	pub fn request_screenshot(&mut self, compose: impl FnOnce(Capture) -> Composed + 'static) {
		self.screenshot.pending = Some(Box::new(compose));
	}

	/// Whether a screenshot waits for the next paint.
	pub(crate) const fn screenshot_pending(&self) -> bool {
		self.screenshot.pending.is_some()
	}

	/// The screenshot the last paint took, once.
	pub(crate) const fn take_screenshot(&mut self) -> Option<gfx::Image> {
		self.screenshot.taken.take()
	}
}

/// Honors a pending request with the freshly built scene.
#[cfg(native)]
pub(crate) fn end_scene(doc: &mut Document, gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) {
	let Some(compose) = doc.screenshot.pending.take() else {
		return;
	};
	let _span = tracing::debug_span!("screenshot").entered();
	let (viewport, scale) = (doc.viewport, doc.scale);
	let gfx::Size { w, h } = viewport;
	let px = |v: f32| (v * scale).round() as u32;
	let canvas = crate::paint::canvas_color(doc);
	let page = renderer.render_to_texture(
		gpu,
		&doc.paint.scene,
		&mut doc.fonts,
		px(w),
		px(h),
		scale,
		canvas,
	);
	let Composed { scene, size, clear } = compose(Capture { page, viewport, scale, canvas });
	let gfx::Size { w: fw, h: fh } = size;
	let image = renderer.render_to_image(gpu, &scene, &mut doc.fonts, px(fw), px(fh), scale, clear);
	renderer.remove_image(page);
	doc.screenshot.taken = Some(image);
}

/// The browser cannot read the GPU back: requests are dropped.
#[cfg(wasm)]
pub(crate) fn end_scene(doc: &mut Document, _gpu: &gfx::Gpu, _renderer: &mut gfx::Renderer) {
	if doc.screenshot.pending.is_some() {
		tracing::warn!("screenshot unavailable in the browser");
	}
	doc.screenshot.pending = None;
}
