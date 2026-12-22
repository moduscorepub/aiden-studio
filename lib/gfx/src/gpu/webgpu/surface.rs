//! Presenting into an HTML canvas ([`Surface`]) through its `webgpu`
//! context.
//!
//! Configuring sets the canvas's backing size; its current texture is the
//! frame's [`Drawable`], which the browser shows once the page yields.

use std::rc::Rc;

use wasm_bindgen::JsCast;
use web_sys::HtmlCanvasElement;

use super::{
	Shared, Texture, WebGpu, map, message, navigator_gpu,
	sys::{Dict, GpuCanvasContext, texture_usage},
};
use crate::gpu::{
	backend,
	types::{Acquired, Error, Format, Pacing, SurfaceCaps, SurfaceConfig},
};

/// A canvas's WebGPU context.
#[derive(Debug)]
pub struct Surface {
	shared:    Rc<Shared>,
	canvas:    HtmlCanvasElement,
	context:   GpuCanvasContext,
	/// The browser's preferred canvas format.
	preferred: Format,
	/// The size it is configured at, once it is.
	size:      Option<[u32; 2]>,
}

impl Surface {
	/// The surface of `canvas`, on `shared`'s device.
	pub(super) fn new(shared: &Rc<Shared>, canvas: HtmlCanvasElement) -> Result<Self, Error> {
		let context = match canvas.get_context("webgpu") {
			Ok(Some(context)) => context.unchecked_into::<GpuCanvasContext>(),
			Ok(None) => {
				return Err(Error::CreateSurface(
					"the canvas has no WebGPU context: it has a context of another kind".to_owned(),
				));
			},
			Err(error) => return Err(Error::CreateSurface(message(&error))),
		};
		let preferred = navigator_gpu()
			.and_then(|gpu| map::canvas_format(&gpu.preferred_canvas_format()))
			.unwrap_or(Format::Bgra8);
		Ok(Self { shared: Rc::clone(shared), canvas, context, preferred, size: None })
	}
}

impl backend::Surface<WebGpu> for Surface {
	fn caps(&self) -> SurfaceCaps {
		let other = if self.preferred == Format::Bgra8 {
			Format::Rgba8
		} else {
			Format::Bgra8
		};
		SurfaceCaps {
			formats:     vec![self.preferred, other],
			// The browser paces the canvas with the page's frames.
			pacings:     vec![Pacing::Fifo],
			translucent: true,
		}
	}

	fn configure(&mut self, config: &SurfaceConfig) -> Result<(), Error> {
		self.size = None;
		let [width, height] = config.size;
		// Setting either, even to what it is, replaces the drawing buffer.
		if self.canvas.width() != width {
			self.canvas.set_width(width);
		}
		if self.canvas.height() != height {
			self.canvas.set_height(height);
		}
		let dict = Dict::new();
		dict.set_device(&self.shared.device);
		dict.set_format(map::format(config.format));
		dict.set_usage(texture_usage::RENDER_ATTACHMENT);
		dict.set_alpha_mode(if config.opaque {
			"opaque"
		} else {
			"premultiplied"
		});
		self
			.context
			.configure(&dict)
			.map_err(|error| Error::Gpu(message(&error)))?;
		self.size = Some(config.size);
		Ok(())
	}

	fn acquire(&mut self) -> Acquired<Drawable> {
		let Some(size) = self.size else {
			return Acquired::Outdated;
		};
		// The page may have sized the canvas since.
		if self.canvas.width() != size[0] || self.canvas.height() != size[1] {
			return Acquired::Outdated;
		}
		let texture = match self.context.get_current_texture() {
			Ok(texture) => texture,
			Err(error) => {
				tracing::debug!(error = %message(&error), "getCurrentTexture failed");
				return Acquired::Lost;
			},
		};
		match Texture::borrowed(texture) {
			Ok(texture) => Acquired::Ready(Drawable(texture)),
			Err(error) => {
				tracing::debug!(error = %message(&error), "the canvas texture has no view");
				Acquired::Lost
			},
		}
	}
}

impl Drop for Surface {
	fn drop(&mut self) {
		self.context.unconfigure();
	}
}

/// The canvas's current texture: rendered into, then shown once the page
/// yields.
#[derive(Debug)]
pub struct Drawable(Texture);

impl backend::Drawable<WebGpu> for Drawable {
	fn texture(&self) -> Texture {
		self.0.clone()
	}
}
