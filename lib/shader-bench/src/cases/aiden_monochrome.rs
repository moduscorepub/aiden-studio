//! Aiden's `monochrome()` filter (app/aiden/src/view/monochrome.wgsl),
//! registered as monochrome.rs does, over a full window of mixed content:
//! the plain kind, and the stroked kind at the deck's 1px and a wide stroke.

use aiden_color::Rgba;
use aiden_gfx::{
	Filter, FilterDesc, FilterKind, Gpu, Layer, Paint, Radii, Rect, Renderer, Scene,
};
use aiden_math::{Size, Vec2};

use crate::harness::Case;

const SIZE: [u32; 2] = [1280, 800];

fn kind(renderer: &mut Renderer, gpu: &Gpu, label: &'static str, passes: u8) -> FilterKind {
	renderer.register_filter(gpu, FilterDesc {
		label,
		wgsl: include_str!("../../../../app/aiden/src/view/monochrome.wgsl").into(),
		margin: |_| 0.0,
		passes,
		spatial: None,
	})
}

/// Colored, translucent and rounded cards under one filtered layer.
fn scene(filter: Filter) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let mut layer = Layer::new(Rect::new(0.0, 0.0, SIZE[0] as f32, SIZE[1] as f32));
	layer.filters.push(filter);
	scene.push_layer(layer);
	for row in 0..10u8 {
		for col in 0..16u8 {
			let rect = Rect::new(f32::from(col) * 80.0 + 6.0, f32::from(row) * 80.0 + 6.0, 68.0, 68.0);
			let t = f32::from(row * 16 + col) / 160.0;
			let a = if (row + col) % 3 == 0 { 0.6 } else { 1.0 };
			scene.fill(rect, Radii::all(14.0), &Paint::Solid(Rgba::new(t, 0.8 - 0.6 * t, 1.0 - t, a)));
			let inner =
				Rect::from_origin_size(rect.origin() + Vec2::splat(16.0), Size::new(36.0, 36.0));
			scene.fill(inner, Radii::all(18.0), &Paint::Solid(Rgba::new(0.05, 0.05, 0.1, 1.0)));
		}
	}
	scene.pop_layer();
	scene
}

fn case(name: &'static str, stroke: f32) -> Case {
	Case::scene(name, SIZE, move |gpu, renderer| {
		let k = if stroke > 0.0 {
			kind(renderer, gpu, "aiden-monochrome-stroke", 2)
		} else {
			kind(renderer, gpu, "aiden-monochrome", 1)
		};
		scene(Filter::Custom {
			kind:   k,
			params: vec![[0.1, 0.1, 0.12, 1.0], [1.0, stroke, 0.0, 0.0]].into(),
			aux:    None,
			shape:  None,
		})
	})
	.scale(2.0)
}

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		case("aiden_monochrome.plain", 0.0),
		case("aiden_monochrome.stroke1", 1.0),
		case("aiden_monochrome.stroke6", 6.0),
	]
}
