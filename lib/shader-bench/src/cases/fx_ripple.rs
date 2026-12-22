//! Ripple filter (effects ripple.wgsl) on full-window layers and backdrops
//! (2560x1600 device px): wave mid-flight, early (mostly pre-front
//! early-outs), late (decayed), the app's press-ripple parameters, and on a
//! perspective-transformed layer and backdrop. Each layer chains several
//! ripples so the pass dominates the frame.

use aiden_color::Rgba;
use aiden_effects::gpu;
use aiden_gfx::{Layer, Paint, Radii, Rect, Scene};
use aiden_math::Vec2;

use crate::harness::Case;

const SIZE: [u32; 2] = [1280, 800];
/// Ripple passes per layer (their margins add up, so late, high-amplitude
/// chains also grow the layer texture).
const CHAIN: u8 = 16;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("fx_ripple.layer_mid", SIZE, |_, _| layer(0.6, 12.0, Mode::Filter)).scale(2.0),
		Case::scene("fx_ripple.layer_early", SIZE, |_, _| layer(0.1, 8.0, Mode::Filter)).scale(2.0),
		Case::scene("fx_ripple.layer_late", SIZE, |_, _| layer(3.0, 24.0, Mode::Filter)).scale(2.0),
		Case::scene("fx_ripple.layer_press", SIZE, |_, _| press()).scale(2.0),
		Case::scene("fx_ripple.backdrop_mid", SIZE, |_, _| layer(0.8, 16.0, Mode::Backdrop))
			.scale(2.0),
		Case::scene("fx_ripple.perspective_mid", SIZE, |_, _| layer(0.6, 12.0, Mode::Perspective))
			.scale(2.0),
		Case::scene("fx_ripple.perspective_backdrop_mid", SIZE, |_, _| {
			layer(0.8, 16.0, Mode::PerspectiveBackdrop)
		})
		.scale(2.0),
	]
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
	Filter,
	Backdrop,
	Perspective,
	PerspectiveBackdrop,
}

/// Full-window striped content.
fn stripes(scene: &mut Scene, alpha: f32) {
	for i in 0..64u8 {
		let t = f32::from(i) / 64.0;
		scene.fill(
			Rect::new(f32::from(i) * 20.0, 0.0, 12.0, 800.0),
			Radii::ZERO,
			&Paint::Solid(Rgba::new(t, 0.4, 1.0 - t, alpha)),
		);
	}
}

/// `CHAIN` ripples around the window center, each slightly offset in center
/// and time.
fn chain(
	time: f32,
	amplitude: f32,
	frequency: f32,
	decay: f32,
	speed: f32,
) -> Vec<aiden_gfx::Filter> {
	(0..CHAIN)
		.map(|i| {
			let k = f32::from(i);
			gpu::ripple(gpu::Ripple {
				center: Vec2::new(640.0 + 37.0 * k - 130.0, 400.0 + 23.0 * k - 80.0),
				time: time + 0.01 * k,
				amplitude,
				frequency,
				decay,
				speed,
			})
		})
		.collect()
}

/// Striped content under a chain of full-window ripples applied to the
/// layer or its backdrop, the layer optionally perspective-transformed (a
/// perspective backdrop takes the projective plane mapping).
fn layer(time: f32, amplitude: f32, mode: Mode) -> Scene {
	gpu::register();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let bounds = Rect::new(0.0, 0.0, SIZE[0] as f32, SIZE[1] as f32);
	let ripples = chain(time, amplitude, 18.0, 0.8, 900.0);
	let mut l = Layer::new(bounds);
	if matches!(mode, Mode::Perspective | Mode::PerspectiveBackdrop) {
		let persp = aiden_math::Mat4::from_cols(
			aiden_math::Vec4::X,
			aiden_math::Vec4::Y,
			aiden_math::Vec4::new(0.0, 0.0, 1.0, -1.0 / 2000.0),
			aiden_math::Vec4::W,
		);
		l.transform = aiden_math::Mat4::from_translation(aiden_math::vec3(640.0, 400.0, 0.0))
			* persp
			* aiden_math::Mat4::from_rotation_y(0.35)
			* aiden_math::Mat4::from_scale(aiden_math::vec3(0.9, 0.9, 1.0))
			* aiden_math::Mat4::from_translation(aiden_math::vec3(-640.0, -400.0, 0.0));
	}
	if matches!(mode, Mode::Backdrop | Mode::PerspectiveBackdrop) {
		stripes(&mut scene, 1.0);
		l.backdrop = ripples;
		l.backdrop_shape = Some((bounds, Radii::ZERO));
		scene.push_layer(l);
		scene.fill(
			Rect::new(100.0, 100.0, 200.0, 100.0),
			Radii::all(8.0),
			&Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.3)),
		);
	} else {
		l.filters = ripples;
		scene.push_layer(l);
		stripes(&mut scene, 0.9);
	}
	scene.pop_layer();
	scene
}

/// The app's press ripple (compose.rs) parameters on full-window layers:
/// fast front, high frequency and decay.
fn press() -> Scene {
	gpu::register();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let bounds = Rect::new(0.0, 0.0, SIZE[0] as f32, SIZE[1] as f32);
	let mut l = Layer::new(bounds);
	l.filters = chain(0.15, 7.0 * 0.6, 32.0, 6.0, 1280.0 * 3.0 / 0.6);
	scene.push_layer(l);
	stripes(&mut scene, 0.9);
	scene.pop_layer();
	scene
}
