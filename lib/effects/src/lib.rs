//! Optional native effects for `aiden-ui`, registered through the
//! framework's registries instead of patched into it: vendor `-aiden-*`
//! longhands (registered properties), procedural paints (`color-field()`,
//! `omp-intro()`, `flux()`, `perimeter-gradient()`, `mesh-gradient()`),
//! analytic geometry (`-aiden-shape: shape-union(…)`, `-aiden-bridge`)
//! and source-matched tool panels (`-aiden-island`),
//! filters (`ripple()`, `variable-blur()`,
//! `snapshot-warp()`, `dissolve()`, `color-matrix()`), CSS-described
//! snapshot transitions and background extension, retained glyph motion
//! (`-aiden-text-effect`),
//! whole-screen transitions over a captured frame ([`screen`]), and the GPU
//! passes behind them.
//!
//! Apps list the [`Effects`] plugin first in `#[app(plugins = [..])]`,
//! which registers it before the first stylesheet parses or
//! [`aiden_ui::Document`] is created; tests without an app call
//! [`Plugin::register`] on it.

pub mod blur;
pub mod bridge;
pub mod compose;
pub mod field;
pub mod flux;
pub mod follow;
pub mod glyph;
pub mod gpu;
mod grammar;
/// The compiled translations for effects authoring diagnostics.
pub mod i18n;
pub mod intro;
mod island;
pub mod matrix;
pub mod mesh;
pub mod mirror;
pub mod particles;
pub mod perimeter;
pub mod props;
pub mod ripple;
pub mod screen;
pub mod shape;
pub mod snapshot;
pub mod warp;

use std::sync::Once;

use aiden_ui::{
	Plugin,
	css::{Length, lerp_length},
};

/// The effects as a [`Plugin`] (`#[app(plugins = [aiden_effects::Effects,
/// ..])]`).
///
/// Registers every effect with the CSS engine, the renderer and the document
/// (properties, functions, paint kinds, filter passes and element extensions),
/// which must precede the first stylesheet parse.
pub struct Effects;

impl Plugin for Effects {
	fn register() {
		static ONCE: Once = Once::new();
		ONCE.call_once(|| {
			i18n::init();
			gpu::register();
			props::register();
			shape::register();
			island::register(); // the bridge reads the pose after geometry is sampled
			bridge::register();
			field::register();
			intro::register();
			flux::register();
			perimeter::register();
			mesh::register();
			ripple::register();
			blur::register();
			warp::register();
			matrix::register();
			snapshot::register();
			mirror::register();
			particles::register();
			follow::register();
			glyph::register();
			screen::register();
		});
	}
}

/// `a` → `b` at `t`, as css interpolates numbers.
pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
	a + (b - a) * t
}

/// Lengths interpolated componentwise.
pub(crate) fn lengths<const N: usize>(a: &[Length; N], b: &[Length; N], t: f32) -> [Length; N] {
	std::array::from_fn(|i| lerp_length(&a[i], &b[i], t))
}

/// Numbers interpolated componentwise.
pub(crate) fn numbers<const N: usize>(a: &[f32; N], b: &[f32; N], t: f32) -> [f32; N] {
	std::array::from_fn(|i| lerp(a[i], b[i], t))
}
