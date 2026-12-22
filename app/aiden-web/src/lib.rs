//! Aiden's web client as a WebAssembly module: the terminal on a `<canvas>`,
//! rendered with the browser's WebGPU, attached to the session daemon that
//! `aiden web serve` fronts (see `aiden::web`). The module is Aiden's
//! web entry (`#[app]`'s `mount`, see `aiden_window::web`): the identity
//! and extensions of the native app, booted by `aiden::web::boot`
//! from the daemon's address.
//!
//! ```js
//! import init, { mount, mountSurface, takeSurface } from "./pkg/aiden_aiden_web.js";
//!
//! await init();
//! const aiden = await mount(document.querySelector("canvas"), ["ws://127.0.0.1:8377/wire?token=…"]);
//! // …later
//! aiden.unmount();
//! ```
//!
//! The same module can host a page-driven TSP program without a daemon:
//!
//! ```js
//! const surface = await mountSurface(document.querySelector("canvas"), {
//!   theme: "system",
//!   onEvent: json => console.log(JSON.parse(json)),
//! });
//! surface.feedRaw(new TextEncoder().encode("Hello from the page\r\n"));
//! // …later
//! surface.unmount();
//! ```
//!
//! With the string-argument entry, pass `["--surface"]` to `mount` and
//! retrieve the page's bridge with `takeSurface()` after the mount resolves.
//!
//! CSS sizes the canvas; Aiden follows its size and the device pixel ratio.
//! `just aiden-web` builds the module and its page (`index.html`) into
//! `target/aiden-web`, which `aiden web serve` serves. Empty on native targets.
#![cfg(wasm)]

pub use aiden::{
	view::app::mount,
	web::embed::{AidenSurface, mount_surface, take_surface},
};
