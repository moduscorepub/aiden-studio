//! Variable blur (blur.wgsl): full-window layers and backdrops at small and
//! large sigma, uniform and gradient masks, and a perspective layer.

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{
	Gpu, ImageData, ImageFormat, ImageId, Layer, Paint, Radii, Rect, Renderer, Scene,
};
use aiden_math::Mat4;

use crate::harness::Case;

const W: f32 = 1280.0;
const H: f32 = 800.0;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let case = |name: &str, build: fn(&Gpu, &mut Renderer) -> Scene| {
		Case::scene(name, [2560, 1600], build).scale(2.0)
	};
	vec![
		case("fx_blur.layer_small", |g, r| layer(full(g, r), 2.0, Mat4::IDENTITY)),
		case("fx_blur.layer_large", |g, r| layer(full(g, r), 24.0, Mat4::IDENTITY)),
		case("fx_blur.layer_gradient", |g, r| layer(ramp(g, r), 16.0, Mat4::IDENTITY)),
		case("fx_blur.backdrop_gradient", |g, r| backdrop(ramp(g, r), 12.0)),
		case("fx_blur.layer_perspective", |g, r| layer(ramp(g, r), 10.0, perspective())),
	]
}

/// An opaque A8 mask.
fn full(gpu: &Gpu, renderer: &mut Renderer) -> ImageId {
	renderer.upload_image(gpu, &ImageData {
		width:  1,
		height: 1,
		format: ImageFormat::A8,
		bytes:  vec![255],
	})
}

/// An RGBA mask whose alpha ramps 0..1 left to right (CSS gradient masks).
fn ramp(gpu: &Gpu, renderer: &mut Renderer) -> ImageId {
	let bytes = (0..256u32).flat_map(|x| [0, 0, 0, x as u8]).collect();
	renderer.upload_image(gpu, &ImageData {
		width: 256,
		height: 1,
		format: ImageFormat::Rgba8Premul,
		bytes,
	})
}

/// Dense colored detail over the whole window.
fn content(scene: &mut Scene) {
	for row in 0..40u16 {
		for col in 0..64u16 {
			let shade = f32::from((row * 7 + col * 3) % 32) / 31.0;
			let rect = Rect::new(f32::from(col) * 20.0 + 2.0, f32::from(row) * 20.0 + 2.0, 14.0, 14.0);
			scene.fill(rect, Radii::all(3.0), &Paint::Solid(Rgba::new(shade, 1.0 - shade, 0.5, 1.0)));
		}
	}
}

fn layer(mask: ImageId, sigma: f32, transform: Mat4) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let bounds = Rect::new(0.0, 0.0, W, H);
	let mut layer = Layer::new(bounds);
	layer.transform = transform;
	layer.filters.push(gpu::variable_blur(mask, sigma, None));
	scene.push_layer(layer);
	content(&mut scene);
	scene.pop_layer();
	scene
}

fn backdrop(mask: ImageId, sigma: f32) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	content(&mut scene);
	let bounds = Rect::new(80.0, 60.0, W - 160.0, H - 120.0);
	let mut layer = Layer::new(bounds);
	layer.backdrop.push(gpu::variable_blur(mask, sigma, None));
	scene.push_layer(layer);
	scene.fill(bounds, Radii::ZERO, &Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.1)));
	scene.pop_layer();
	scene
}

/// A mild rotation about y with perspective, around the window center.
fn perspective() -> Mat4 {
	let c = aiden_math::Vec3::new(W / 2.0, H / 2.0, 0.0);
	let project = Mat4::from_cols(
		aiden_math::Vec4::X,
		aiden_math::Vec4::Y,
		aiden_math::Vec4::new(0.0, 0.0, 1.0, -1.0 / 2000.0),
		aiden_math::Vec4::W,
	);
	Mat4::from_translation(c) * project * Mat4::from_rotation_y(0.3) * Mat4::from_translation(-c)
}
