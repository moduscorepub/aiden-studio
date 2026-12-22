//! The model backdrop (`background.wgsl`): a backdrop-only model render over
//! a full window at scale 2 (2560x1600 device px), sky and ground bands and
//! panorama faces as VRML worlds give them.

use std::sync::Arc;

use aiden_color::Rgba;
use aiden_gfx::{ImageData, ImageFormat, Radii, Rect, Scene};
use aiden_math::{Mat3, Mat4};
use aiden_model::{Model, ModelBackground, ModelNode, ModelState, ModelView};

use crate::harness::Case;

const SIZE: [u32; 2] = [2560, 1600];

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let case = |name: &str, background: fn() -> (ModelBackground, Vec<Arc<ImageData>>)| {
		Case::scene(name, SIZE, move |_, _| {
			let (background, textures) = background();
			backdrop(background, textures)
		})
		.scale(2.0)
	};
	vec![
		case("model_background.plain", || (ModelBackground::default(), Vec::new())),
		case("model_background.sky_ground", || (sky_ground(3, 3), Vec::new())),
		case("model_background.bands", || (sky_ground(12, 8), Vec::new())),
		case("model_background.panorama", || {
			let mut background = sky_ground(3, 3);
			background.faces = [Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)];
			(background, (0..6).map(face).collect())
		}),
	]
}

/// `sky` sky colors and `ground` ground colors, evenly spread over their
/// hemispheres, the ground ending a little below the horizon.
fn sky_ground(sky: usize, ground: usize) -> ModelBackground {
	let color = |i: usize, n: usize, base: [f32; 3]| {
		let t = i as f32 / n.max(1) as f32;
		[base[0] * (1.0 - t) + t * 0.9, base[1] * (1.0 - t) + t * 0.8, base[2] * (1.0 - t) + t * 0.7]
	};
	let angles = |n: usize, span: f32| {
		(1..n)
			.map(|i| span * i as f32 / n as f32)
			.collect::<Vec<_>>()
	};
	ModelBackground {
		sky_colors: (0..sky).map(|i| color(i, sky, [0.1, 0.2, 0.6])).collect(),
		sky_angles: angles(sky, 1.7),
		ground_colors: (0..ground)
			.map(|i| color(i, ground, [0.2, 0.15, 0.05]))
			.collect(),
		ground_angles: angles(ground, 1.45),
		rotation: Mat3::from_rotation_y(0.4),
		..ModelBackground::default()
	}
}

/// Panorama face `index`: 1024x1024 premultiplied, an opaque landscape below
/// a jagged skyline and clear sky above it (the top face clear, the bottom
/// opaque).
fn face(index: usize) -> Arc<ImageData> {
	const N: u32 = 1024;
	let mut bytes = Vec::with_capacity((N * N * 4) as usize);
	for y in 0..N {
		for x in 0..N {
			let skyline = 500.0
				+ 120.0 * ((x as f32 * 0.013 + index as f32).sin() + 0.4 * (x as f32 * 0.051).sin());
			let shown = match index {
				4 => false,
				5 => true,
				_ => y as f32 > skyline,
			};
			let a = if shown { 255u8 } else { 0 };
			let shade = |v: u32| {
				if shown {
					((v % 256) as u8 / 2).saturating_add(40)
				} else {
					0
				}
			};
			bytes.extend_from_slice(&[shade(x ^ y), shade(x + index as u32 * 40), shade(y), a]);
		}
	}
	Arc::new(ImageData { width: N, height: N, format: ImageFormat::Rgba8Premul, bytes })
}

/// A backdrop-only model over the whole window, seen through a 75° lens
/// turned and tilted a little down so sky, ground and several faces show.
fn backdrop(background: ModelBackground, textures: Vec<Arc<ImageData>>) -> Scene {
	let model = Arc::new(Model::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), textures));
	let view = Mat4::from_rotation_x(0.25) * Mat4::from_rotation_y(0.6);
	let aspect = SIZE[0] as f32 / SIZE[1] as f32;
	let clip =
		aiden_math::camera::rh::proj::directx::perspective(75f32.to_radians(), aspect, 0.1, 100.0);
	let view = ModelView { clip: clip * view, view, base: Rgba::WHITE, point_size: 1.0 };
	let state = Arc::new(ModelState { background: Some(background), ..ModelState::default() });
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let rect = Rect::new(0.0, 0.0, SIZE[0] as f32 / 2.0, SIZE[1] as f32 / 2.0);
	ModelNode::new().draw(&mut scene, rect, Radii::ZERO, &model, &view, &state);
	scene
}
