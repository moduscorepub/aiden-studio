//! A native infinite canvas: shapes, pressure ink, arrows, text and images on
//! an endless page, drawn through `aiden-gfx` and edited through
//! `aiden-ui`.
//!
//! # Layers
//!
//! - [`model`]: the document's records ([`model::Shape`], [`model::Asset`],
//!   [`model::Meta`]) and the [`model::Change`]s that move a document from one
//!   state to the next. Records are the unit of persistence, undo and sync:
//!   every edit is a batch of whole-record puts and removes, so replicas merge
//!   by record (last writer wins) and a host can sequence them.
//! - [`doc`]: a [`model::Records`] set plus what is derived from it (child and
//!   paint order, page transforms and bounds, a spatial index, arrow bindings),
//!   kept current as changes apply.
//! - [`geom`]: pure geometry per shape kind: bounds, vector outlines in the
//!   clean and hand-drawn looks, hit tests, arrow routes and heads.
//! - [`ink`] and [`recognize`]: pressure strokes (outline, presets, the live
//!   wet stroke) and hold-to-snap shape recognition.
//! - [`camera`] and [`overlay`]: what the editor tells the renderer besides the
//!   document: where the view looks and the transient chrome over it.
//! - [`render`], [`text`] and [`theme`]: the document, camera and overlay as
//!   `gfx` commands, the world in cached tile layers.
//! - [`freeform`] and [`tldraw`]: Apple Freeform pasteboard data and tldraw
//!   clipboard content as shapes.
//! - [`view`]: the `aiden-ui` widget: input, in-place text, chrome.

mod i18n;

pub mod camera;
pub mod doc;
pub mod editor;
pub mod export;
pub mod freeform;
pub mod geom;
pub mod ink;
pub mod model;
pub mod overlay;
pub mod recognize;
pub mod render;
#[cfg(test)]
#[path = "../../gfx/tests/support/device.rs"]
mod test_gpu;
#[cfg(test)]
mod testing;
pub mod text;
pub mod theme;
pub mod tldraw;
pub mod view;

#[cfg(test)]
use aiden_ui::gfx;
