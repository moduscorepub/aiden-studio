//! Aiden's power-off screen transition
//! (`app/aiden/src/view/power_off.wgsl`): the filter registered as
//! `power_off.rs` does, composed as `aiden_effects::screen` composes a
//! filter transition (a knockout layer and the captured frame's layer, both
//! through the filter) over the whole window at scale 2, at each stage of
//! the timeline.

use std::sync::LazyLock;

use aiden_color::Rgba;
use aiden_gfx::{
	BlendMode, Filter, FilterDesc, FilterKind, Layer, Paint, Radii, Rect, Scene, register_filter,
};

use crate::harness::Case;

/// Window size in device px (1280x800 logical at scale 2).
const SIZE: [u32; 2] = [2560, 1600];
const SCALE: f32 = 2.0;

/// The power-off's filter, registered as `power_off::filter` does.
fn power_off() -> FilterKind {
	static KIND: LazyLock<FilterKind> = LazyLock::new(|| {
		register_filter(FilterDesc {
			label:   "aiden power-off",
			wgsl:    include_str!("../../../../app/aiden/src/view/power_off.wgsl").into(),
			margin:  |_| 0.0,
			passes:  1,
			spatial: None,
		})
	});
	*KIND
}

/// This module's cases: `power_off::Beam`s (width, height, white, alpha,
/// glow, dim, blur) from each stage.
pub fn cases() -> Vec<Case> {
	[
		("quiet_dense", [0.998, 0.998, 0.0, 0.87, 0.0, 0.0, 0.46]),
		("quiet_sparse", [0.992, 0.992, 0.0, 0.56, 0.0, 0.0, 1.54]),
		("squeeze", [1.0, 0.3, 0.2, 1.0, 0.0, 0.6, 0.0]),
		("band", [1.0, 0.02, 0.9, 1.0, 0.8, 0.83, 0.0]),
		("line", [0.4, 0.0, 1.0, 1.0, 1.0, 0.85, 0.0]),
		("dot", [0.0, 0.0, 1.0, 0.5, 0.5, 0.4, 0.0]),
	]
	.into_iter()
	.map(|(name, beam)| {
		Case::scene(&format!("aiden_power_off.{name}"), SIZE, move |_, _| scene(beam)).scale(SCALE)
	})
	.collect()
}

/// `power_off::Beam::params`.
fn params([width, height, white, alpha, glow, dim, blur]: [f32; 7]) -> Filter {
	let v = vec![[width, height, white, alpha], [glow, dim, blur, 0.0]];
	Filter::Custom { kind: power_off(), params: v.into(), aux: None, shape: None }
}

/// What the window shows next, the knockout of the captured frame and the
/// frame itself, as `screen::compose` draws them.
fn scene(beam: [f32; 7]) -> Scene {
	let (w, h) = (SIZE[0] as f32 / SCALE, SIZE[1] as f32 / SCALE);
	let bounds = Rect::new(0.0, 0.0, w, h);
	let filters = vec![params(beam)];
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::new(0.15, 0.2, 0.3, 1.0)));
	let mut knockout = Layer::new(bounds);
	knockout.filters.clone_from(&filters);
	knockout.blend = BlendMode::DestinationOut;
	scene.push_layer(knockout);
	scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::BLACK));
	scene.pop_layer();
	let mut frame = Layer::new(bounds);
	frame.filters = filters;
	frame.blend = BlendMode::Plus;
	scene.push_layer(frame);
	scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::new(0.9, 0.9, 0.85, 1.0)));
	for row in 0..20u8 {
		for col in 0..32u8 {
			let rect = Rect::new(f32::from(col) * 40.0 + 4.0, f32::from(row) * 40.0 + 4.0, 32.0, 32.0);
			let shade = f32::from(row) / 20.0;
			let hue = f32::from(col) / 32.0;
			scene.fill(rect, Radii::all(6.0), &Paint::Solid(Rgba::new(hue, shade, 1.0 - hue, 1.0)));
		}
	}
	scene.pop_layer();
	scene
}
