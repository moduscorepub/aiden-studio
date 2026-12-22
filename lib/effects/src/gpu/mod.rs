//! GPU paint and filter passes behind the native effects.
//!
//! Paint kinds include color fields, omp's intro, flux and perimeter
//! gradients; spatial filters include ripple, variable blur, snapshot warp,
//! and dissolve.
//! They use gfx's registries ([`aiden_ui::gfx::register_paint`],
//! [`aiden_ui::gfx::register_filter`]).
//!
//! Geometry is in
//! logical px; paints are relative to the filled primitive's rect top-left
//! (like gfx gradients) and position and tile like them
//! ([`aiden_ui::gfx::Paint::translate`],
//! [`aiden_ui::gfx::Paint::set_tile`]).

mod field;
mod filters;
mod flux;
mod intro;
mod perimeter;

pub use field::{ColorAnchor, ColorField, MAX_FIELD_ANCHORS, color_field};
pub use filters::{Ripple, dissolve, ripple, snapshot_warp, variable_blur};
pub use flux::{FluxPaint, flux};
pub use intro::{IntroPaint, omp_intro};
pub use perimeter::{Perimeter, perimeter};

/// Registers every paint kind and filter pass with gfx; renderers build
/// their pipelines at their next frame.
pub fn register() {
	field::register();
	flux::register();
	intro::register();
	perimeter::register();
	filters::register();
}

/// 1 for true, 0 for false.
const fn flag(b: bool) -> f32 {
	if b { 1.0 } else { 0.0 }
}
