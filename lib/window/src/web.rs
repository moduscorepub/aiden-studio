//! The web build's entry (wasm32).
//!
//! [`mount`] runs an [`App`] on a page's `<canvas>`, rendered with the
//! browser's WebGPU, as the native command line runs it in a window: the
//! same identity, boot and extensions.
//! [`#[app]`](crate::app) exports it to the page as `mount(canvas, args)`,
//! the arguments going to [`App::web_boot`]:
//!
//! ```js
//! import init, { mount } from "./pkg/example_web.js";
//!
//! await init();
//! const app = await mount(document.querySelector("canvas"), []);
//! // …later
//! app.unmount();
//! ```
//!
//! CSS sizes the canvas; the app follows its size and the device pixel
//! ratio. A web build is a `cdylib` crate that re-exports the app crate's
//! `mount` (wasm-pack builds it).

use std::rc::Rc;

#[doc(hidden)]
pub use ::wasm_bindgen;
use ::wasm_bindgen::prelude::*;
#[doc(hidden)]
pub use ::wasm_bindgen_futures;
use aiden_ui::gfx::Gpu;
pub use web_sys::HtmlCanvasElement;

use crate::{App, DocWindow};

/// A mounted app: what the page's `mount` resolves to.
#[wasm_bindgen]
pub struct Mounted {
	/// The host's hold on the canvas.
	mount: aiden_platform::Mount,
}

#[wasm_bindgen]
impl Mounted {
	/// Stops the app and detaches it from the canvas (the JS object is
	/// consumed).
	pub fn unmount(self) {
		self.mount.unmount();
	}
}

/// Mounts app `A` on `canvas`.
///
/// Starts its diagnostics (the console, role
/// `<NAME>-web`, as [`App::trace`] adjusts them), sets its identity
/// ([`App::identity`]), opens WebGPU, boots it from the page's `args`
/// ([`App::web_boot`]) and runs it with its window options ([`App::window`])
/// and extensions ([`App::extensions`]).
///
/// # Errors
/// The browser offers no WebGPU adapter or device, or the app does not boot
/// (the message says which).
#[expect(clippy::future_not_send, reason = "WebGPU handles are JS objects of the page's thread")]
pub async fn mount<A: App>(
	canvas: HtmlCanvasElement,
	args: Vec<String>,
) -> Result<Mounted, JsError> {
	console_error_panic_hook::set_once();
	crate::i18n::init_system_locale();
	let role = format!("{}-web", A::NAME);
	aiden_trace::init(A::trace(aiden_trace::Config::new(A::DISPLAY_NAME, &role)));
	aiden_platform::set_app_identity(A::identity());
	aiden_ui::picture::set_web_rasterizer(|job| {
		aiden_platform::rasterize_svg(job.svg, job.size, job.region, job.done);
	});
	let gpu = Gpu::open()
		.await
		.map_err(|err| JsError::new(&err.to_string()))?;
	let app = A::web_boot(args).await.map_err(|err| JsError::new(&err))?;
	let options = A::window();
	let window = DocWindow::new(Rc::new(gpu), Box::new(app), A::extensions(), &options);
	Ok(Mounted { mount: aiden_platform::run(canvas, options, window) })
}
