//! Built-in filter passes (filter.wgsl): layer blurs from tiny to huge
//! sigmas, drop shadows, color matrices, luminance masks, displacement and
//! full-window and panel backdrop blurs, at scale 2 (2560x1600 device px).

use aiden_color::Rgba;
use aiden_gfx::{
	Filter, Gpu, ImageData, ImageFormat, ImageId, Layer, Paint, Radii, Rect, Renderer, Scene,
};
use aiden_math::Vec2;

use crate::harness::Case;

const SIZE: [u32; 2] = [1280, 800];

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let mut v = Vec::new();
	for sigma in [4_u16, 16, 64] {
		v.push(
			Case::scene(&format!("gfx_filter.backdrop_blur{sigma}"), SIZE, move |_, _| {
				backdrop(vec![Filter::Blur(f32::from(sigma))])
			})
			.scale(2.0),
		);
	}
	v.push(
		Case::scene("gfx_filter.backdrop_blur_sat", SIZE, |_, _| {
			backdrop(vec![Filter::Blur(20.0), Filter::Saturate(1.8)])
		})
		.scale(2.0),
	);
	v.push(
		Case::scene("gfx_filter.backdrop_sat_blur", SIZE, |_, _| {
			backdrop(vec![Filter::Saturate(1.8), Filter::Blur(40.0)])
		})
		.scale(2.0),
	);
	v.push(Case::scene("gfx_filter.backdrop_panels", SIZE, |_, _| panels()).scale(2.0));
	for (name, sigma) in [("tiny", 0.15_f32), ("2", 2.0), ("24", 24.0), ("96", 96.0)] {
		v.push(
			Case::scene(&format!("gfx_filter.layer_blur{name}"), SIZE, move |_, _| {
				layer(vec![Filter::Blur(sigma)])
			})
			.scale(2.0),
		);
	}
	v.push(
		Case::scene("gfx_filter.layer_blur_sat", SIZE, |_, _| {
			layer(vec![Filter::Blur(1.5), Filter::Saturate(1.5)])
		})
		.scale(2.0),
	);
	for (name, sigma) in [("drop_shadow_small", 1.5), ("drop_shadow", 12.0)] {
		v.push(
			Case::scene(&format!("gfx_filter.{name}"), SIZE, move |_, _| {
				layer(vec![Filter::DropShadow {
					offset: Vec2::new(0.0, 8.0),
					sigma,
					color: Rgba::new(0.0, 0.0, 0.0, 0.5),
				}])
			})
			.scale(2.0),
		);
	}
	v.push(
		Case::scene("gfx_filter.color", SIZE, |_, _| {
			layer(vec![
				Filter::Brightness(1.2),
				Filter::Opacity(0.8),
				Filter::Saturate(0.5),
				Filter::LuminanceToAlpha,
				Filter::Saturate(1.5),
				Filter::LuminanceToAlpha,
			])
		})
		.scale(2.0),
	);
	v.push(
		Case::scene("gfx_filter.displace", SIZE, |gpu, renderer| {
			let map = wave_map(gpu, renderer);
			backdrop(vec![Filter::Displacement { map, scale: [20.0, 24.0, 28.0], pre_blur: 3.0 }])
		})
		.scale(2.0),
	);
	v
}

/// A 256x256 displacement map of smooth R/G waves.
fn wave_map(gpu: &Gpu, renderer: &mut Renderer) -> ImageId {
	let mut bytes = Vec::with_capacity(256 * 256 * 4);
	for y in 0..256_u32 {
		for x in 0..256_u32 {
			let fx = (x as f32 / 256.0 * std::f32::consts::TAU * 3.0).sin();
			let fy = (y as f32 / 256.0 * std::f32::consts::TAU * 2.0).cos();
			bytes.extend_from_slice(&[
				(127.5 + 127.0 * fx) as u8,
				(127.5 + 127.0 * fy) as u8,
				128,
				255,
			]);
		}
	}
	renderer.upload_image(gpu, &ImageData {
		width: 256,
		height: 256,
		format: ImageFormat::Rgba8Premul,
		bytes,
	})
}

/// Colorful, partly transparent content covering the window.
fn content(scene: &mut Scene) {
	for row in 0..20_u16 {
		for col in 0..32_u16 {
			let rect = Rect::new(f32::from(col) * 40.0 + 2.0, f32::from(row) * 40.0 + 2.0, 34.0, 34.0);
			let t = f32::from(row * 32 + col) / 640.0;
			scene.fill(
				rect,
				Radii::all(8.0),
				&Paint::Solid(Rgba::new(t, 1.0 - t, 0.5, 0.6 + 0.4 * t)),
			);
		}
	}
}

const fn full() -> Rect {
	Rect::new(0.0, 0.0, SIZE[0] as f32, SIZE[1] as f32)
}

/// A full-window panel filtering what lies under it.
fn backdrop(filters: Vec<Filter>) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	content(&mut scene);
	let mut l = Layer::new(full());
	l.backdrop = filters;
	l.backdrop_shape = Some((full(), Radii::all(0.0)));
	scene.push_layer(l);
	scene.fill(
		Rect::new(100.0, 100.0, 200.0, 100.0),
		Radii::all(12.0),
		&Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.3)),
	);
	scene.pop_layer();
	scene
}

/// Six frosted rounded panels (sidebar, toolbar, cards) over the content.
fn panels() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	content(&mut scene);
	let rects = [
		Rect::new(0.0, 0.0, 280.0, 800.0),
		Rect::new(300.0, 10.0, 960.0, 60.0),
		Rect::new(320.0, 100.0, 420.0, 300.0),
		Rect::new(780.0, 100.0, 420.0, 300.0),
		Rect::new(320.0, 440.0, 420.0, 300.0),
		Rect::new(780.0, 440.0, 420.0, 300.0),
	];
	for (i, rect) in rects.into_iter().enumerate() {
		let mut l = Layer::new(rect);
		l.backdrop = vec![Filter::Blur(10.0 + 8.0 * i as f32), Filter::Saturate(1.6)];
		l.backdrop_shape = Some((rect, Radii::all(16.0)));
		scene.push_layer(l);
		scene.fill(rect, Radii::all(16.0), &Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.2)));
		scene.pop_layer();
	}
	scene
}

/// The window's content in a layer with these filters.
fn layer(filters: Vec<Filter>) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let mut l = Layer::new(full());
	l.filters = filters;
	scene.push_layer(l);
	content(&mut scene);
	scene.pop_layer();
	scene
}
