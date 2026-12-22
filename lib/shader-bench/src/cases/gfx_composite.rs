//! Layer compositing (composite.wgsl): stacks of full-window layers at scale
//! 2, each holding two cheap fills, so the frame is dominated by the
//! composite passes. One case per hot path: pixel-aligned blits, pathless
//! composites under rotation/scale and perspective, a rounded parent clip,
//! gradient masks (few and many stops), MSAA (per-sample coverage), the
//! blend-mode pipelines, destination-in masking and backdrop composites
//! (rounded and analytic shape coverage, with their destination-out punch).

use aiden_color::Rgba;
use aiden_gfx::{
	BlendMode, Filter, Layer, Mask, Paint, Radii, Rect, RenderOptions, Scene, Shape, ShapeSet,
};
use aiden_math::{Mat4, Vec2, Vec3, Vec4};

use crate::harness::Case;

const SIZE: [u32; 2] = [2560, 1600];
const W: f32 = 1280.0;
const H: f32 = 800.0;
const LAYERS: u32 = 24;

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let case = |name: &str, layers: u32, clip: bool, f: fn(u32, &mut Layer)| {
		Case::scene(name, SIZE, move |_, _| stack(layers, clip, f)).scale(2.0)
	};
	let rotate = |i: u32, l: &mut Layer| {
		l.opacity = 0.5;
		l.transform = about_center(
			Mat4::from_rotation_z(0.05 * (i as f32 + 1.0)) * Mat4::from_scale(Vec3::splat(1.1)),
		);
	};
	vec![
		case("gfx_composite.blit", LAYERS, false, |i, l| l.opacity = 0.3 + 0.02 * i as f32),
		case("gfx_composite.unfiltered", LAYERS, false, |_, _| {}),
		case("gfx_composite.neutral_filter", LAYERS, false, |_, l| {
			l.filters = vec![Filter::Brightness(1.0)];
		}),
		case("gfx_composite.rotate", LAYERS, false, rotate),
		case("gfx_composite.perspective", LAYERS, false, |i, l| {
			l.opacity = 0.5;
			let p =
				Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 1.0, -1.0 / 2000.0), Vec4::W);
			l.transform = about_center(p * Mat4::from_rotation_y(0.02 * (i as f32 + 1.0)));
		}),
		case("gfx_composite.parent_clip", LAYERS, true, |i, l| {
			l.opacity = 0.6;
			l.transform =
				about_center(Mat4::from_scale(Vec3::new(1.0 + 0.003 * (i as f32 + 1.0), 1.0, 1.0)));
		}),
		case("gfx_composite.mask", LAYERS, false, |i, l| {
			l.mask = Some(match i % 3 {
				0 => Mask::Linear {
					start:     Vec2::new(0.0, 0.0),
					end:       Vec2::new(W, H),
					stops:     vec![(0.0, 1.0), (0.5, 0.2), (1.0, 0.8)],
					repeating: false,
				},
				1 => Mask::Radial {
					center:    Vec2::new(W / 2.0, H / 2.0),
					radius:    Vec2::new(W / 2.0, H / 2.0),
					stops:     vec![(0.0, 0.9), (1.0, 0.1)],
					repeating: true,
				},
				_ => Mask::Conic {
					center:    Vec2::new(W / 2.0, H / 2.0),
					angle:     0.3,
					stops:     vec![(0.0, 0.2), (0.5, 0.9), (1.0, 0.2)],
					repeating: false,
				},
			});
		}),
		case("gfx_composite.mask_stops", LAYERS, false, |i, l| {
			let stops: Vec<(f32, f32)> = (0..12)
				.map(|s| (s as f32 / 11.0, if s % 2 == 0 { 0.9 } else { 0.3 }))
				.collect();
			l.mask = Some(if i % 2 == 0 {
				Mask::Linear {
					start: Vec2::new(0.0, 0.0),
					end: Vec2::new(W, 0.0),
					stops,
					repeating: false,
				}
			} else {
				Mask::Radial {
					center: Vec2::new(W / 2.0, H / 2.0),
					radius: Vec2::new(W / 2.0, H / 2.0),
					stops,
					repeating: false,
				}
			});
		}),
		case("gfx_composite.msaa", 12, true, rotate)
			.options(RenderOptions { msaa: 4, ..RenderOptions::default() }),
		case("gfx_composite.blend", LAYERS, false, |i, l| {
			l.blend = match i % 3 {
				0 => BlendMode::Multiply,
				1 => BlendMode::Screen,
				_ => BlendMode::Plus,
			};
			l.opacity = 0.4;
		}),
		case("gfx_composite.dest_in", LAYERS, false, |i, l| {
			if i % 2 == 1 {
				l.blend = BlendMode::DestinationIn;
				l.opacity = 0.97;
			}
		}),
		case("gfx_composite.backdrop", 12, false, |i, l| {
			let o = 8.0 * i as f32;
			l.backdrop = vec![Filter::Brightness(0.97)];
			l.backdrop_shape = Some((Rect::new(o, o, W - 2.0 * o, H - 2.0 * o), Radii::all(48.0)));
			l.opacity = 0.9;
		}),
		case("gfx_composite.backdrop_shape", 12, false, |i, l| {
			let o = 6.0 * i as f32;
			let shapes = [
				Shape {
					rect:     Rect::new(o, o, W * 0.6, H * 0.6),
					radii:    Radii::all(60.0),
					exponent: 4.0,
				},
				Shape {
					rect:     Rect::new(W * 0.35 - o, H * 0.35, W * 0.6, H * 0.6),
					radii:    Radii::all(80.0),
					exponent: 2.0,
				},
			];
			l.backdrop = vec![Filter::Brightness(0.97)];
			l.shape = Some(ShapeSet::new(shapes, 20.0));
			l.opacity = 0.9;
		}),
	]
}

fn about_center(m: Mat4) -> Mat4 {
	let c = Vec3::new(W / 2.0, H / 2.0, 0.0);
	Mat4::from_translation(c) * m * Mat4::from_translation(-c)
}

/// `layers` full-window layers, each holding a translucent fill under a
/// small opaque card (overlapping, so the layer cannot fold into its
/// parent), over an opaque background; `clip` puts them under a rounded clip.
fn stack(layers: u32, clip: bool, f: fn(u32, &mut Layer)) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let full = Rect::new(0.0, 0.0, W, H);
	scene.fill(full, Radii::all(0.0), &Paint::Solid(Rgba::new(0.9, 0.9, 0.85, 1.0)));
	if clip {
		scene.push_clip(Rect::new(24.0, 24.0, W - 48.0, H - 48.0), Radii::all(64.0));
	}
	for i in 0..layers {
		let mut layer = Layer::new(full);
		f(i, &mut layer);
		scene.push_layer(layer);
		let t = i as f32 / layers as f32;
		scene.fill(full, Radii::all(0.0), &Paint::Solid(Rgba::new(t, 0.4, 1.0 - t, 0.5)));
		let r = Rect::new(40.0 + 30.0 * i as f32, 60.0 + 20.0 * i as f32, 300.0, 200.0);
		scene.fill(r, Radii::all(24.0), &Paint::Solid(Rgba::new(1.0 - t, t, 0.3, 1.0)));
		scene.pop_layer();
	}
	if clip {
		scene.pop_clip();
	}
	scene
}
