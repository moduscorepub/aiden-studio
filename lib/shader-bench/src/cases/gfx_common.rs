//! Cases for common.wgsl, the 2D renderer's shared helpers: rounded-rect
//! distances and clip chains, shadow erf, gradient stops, dashed-border
//! perimeter, retained-path coverage, shape clips and layer composites.
//! Full-window at scale 2, overdrawn so the helpers dominate the frame.

use aiden_color::Rgba;
use aiden_gfx::{
	FillRule, GlyphInstance, GlyphKey, Gradient, GradientGeometry, Layer, LineStyle, Mask, Paint,
	Radii, Rect, Scene, Shadow, Shape, ShapeSet, Size, Spread, Stop, Vec2,
};
use aiden_math::Insets;
use aiden_path::{Path, PathBuilder};

use crate::harness::Case;

const SIZE: [u32; 2] = [2560, 1600];

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("gfx_common.clipped_fills", SIZE, |_, _| clipped_fills()).scale(2.0),
		Case::scene("gfx_common.shadows", SIZE, |_, _| shadows()).scale(2.0),
		Case::scene("gfx_common.gradients", SIZE, |_, _| gradients()).scale(2.0),
		Case::scene("gfx_common.dashed_borders", SIZE, |_, _| borders()).scale(2.0),
		Case::scene("gfx_common.perimeter_paint", SIZE, |_, _| perimeter_paint()).scale(2.0),
		Case::scene("gfx_common.text", SIZE, |_, _| text()).scale(2.0),
		Case::scene("gfx_common.layers", SIZE, |_, _| layers()).scale(2.0),
		Case::scene("gfx_common.paths", SIZE, |_, _| paths()).scale(2.0),
		Case::scene("gfx_common.path_clips", SIZE, |_, _| path_clips()).scale(2.0),
	]
}

fn color(i: u32) -> Rgba {
	let t = (i % 97) as f32 / 97.0;
	Rgba::new(t, 0.4 + 0.3 * (1.0 - t), 1.0 - t, 0.85)
}

const fn elliptic(a: f32, b: f32) -> Radii {
	Radii {
		tl:       Vec2::new(a, b),
		tr:       Vec2::new(b, a),
		br:       Vec2::new(a, a),
		bl:       Vec2::new(b, b),
		exponent: 2.0,
	}
}

/// Overlapping rounded fills with elliptical and circular corners under a
/// four-deep rounded clip chain.
fn clipped_fills() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.push_clip(Rect::new(10.0, 10.0, 1260.0, 780.0), Radii::all(40.0));
	scene.push_clip(Rect::new(30.0, 20.0, 1220.0, 760.0), elliptic(60.0, 30.0));
	scene.push_clip(Rect::new(20.0, 30.0, 1230.0, 750.0), Radii::all(80.0));
	scene.push_clip(Rect::new(40.0, 40.0, 1200.0, 720.0), elliptic(20.0, 90.0));
	for layer in 0..8u32 {
		for row in 0..16u32 {
			for col in 0..26u32 {
				let o = layer as f32 * 3.0;
				let rect = Rect::new(col as f32 * 49.0 + o, row as f32 * 50.0 + o, 60.0, 60.0);
				let radii = if layer % 2 == 0 {
					elliptic(14.0, 22.0)
				} else {
					Radii::all(18.0)
				};
				scene.fill(rect, radii, &Paint::Solid(color(layer * 500 + row * 26 + col)));
			}
		}
	}
	for _ in 0..4 {
		scene.pop_clip();
	}
	scene
}

/// Blurred outer and inset box shadows.
fn shadows() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..10u32 {
		for col in 0..16u32 {
			let rect = Rect::new(col as f32 * 80.0 + 12.0, row as f32 * 80.0 + 12.0, 56.0, 56.0);
			let inset = (row + col) % 3 == 0;
			let shadow = Shadow {
				offset: Vec2::new(2.0, 6.0),
				blur: 18.0 + (col % 4) as f32 * 6.0,
				spread: 2.0,
				color: Rgba::new(0.0, 0.0, 0.2, 0.5),
				inset,
			};
			let radii = if col % 2 == 0 {
				Radii::all(12.0)
			} else {
				elliptic(10.0, 20.0)
			};
			scene.shadow(rect, radii, &shadow);
		}
	}
	scene
}

fn stops(n: u32) -> Vec<Stop> {
	(0..n)
		.map(|i| Stop { offset: i as f32 / (n - 1) as f32, color: color(i * 13) })
		.collect()
}

/// Linear, radial and conic gradients with 3 to 16 stops, some repeating,
/// overdrawn four times.
fn gradients() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for pass in 0..4u32 {
		let o = pass as f32 * 5.0;
		for row in 0..4u32 {
			for col in 0..6u32 {
				let rect =
					Rect::new(col as f32 * 212.0 + 4.0 + o, row as f32 * 198.0 + 4.0 + o, 204.0, 190.0);
				let center = rect.origin() + Vec2::new(100.0, 90.0);
				let n = 3 + (row * 6 + col + pass * 5) % 14;
				let spread = if col % 2 == 1 {
					Spread::RepeatStops
				} else {
					Spread::Pad
				};
				let geometry = match (row + col + pass) % 3 {
					0 => GradientGeometry::Linear {
						start: rect.origin(),
						end:   rect.origin() + Vec2::new(150.0, 190.0),
					},
					1 => GradientGeometry::Elliptical { center, radius: Vec2::new(90.0, 60.0) },
					_ => GradientGeometry::Conic { center, angle: 0.3 },
				};
				let paint = Paint::Gradient(Gradient::new(geometry, stops(n)).with_spread(spread));
				scene.fill(rect, Radii::all(16.0), &paint);
			}
		}
	}
	scene
}

/// Dashed and dotted rounded borders (perimeter parameterization), large
/// and overlapping.
fn borders() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for pass in 0..3u32 {
		let o = pass as f32 * 13.0;
		for row in 0..10u32 {
			for col in 0..16u32 {
				let rect =
					Rect::new(col as f32 * 80.0 + 2.0 + o, row as f32 * 80.0 + 2.0 + o, 96.0, 96.0);
				let style = if (row + col + pass) % 2 == 0 {
					LineStyle::Dashed
				} else {
					LineStyle::Dotted
				};
				let c = color(row * 16 + col + pass * 7);
				scene.border(
					rect,
					elliptic(16.0, 28.0),
					Insets::new(6.0, 9.0, 6.0, 9.0),
					[c; 4],
					[style; 4],
				);
			}
		}
	}
	scene
}

/// aiden-effects' registered perimeter gradient (`border_perimeter`,
/// `perimeter_lengths`, `paint_stops`) filling large rounded rects, overdrawn.
fn perimeter_paint() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for pass in 0..3u32 {
		let o = pass as f32 * 11.0;
		for row in 0..4u32 {
			for col in 0..6u32 {
				let rect =
					Rect::new(col as f32 * 212.0 + 4.0 + o, row as f32 * 198.0 + 4.0 + o, 204.0, 190.0);
				let radii = if (row + col) % 2 == 0 {
					elliptic(24.0, 48.0)
				} else {
					Radii::all(32.0)
				};
				let paint = aiden_effects::gpu::perimeter(&aiden_effects::gpu::Perimeter {
					rect,
					radii,
					stops: stops(3 + (row * 6 + col) % 8),
					phase: 0.1 * pass as f32,
				});
				scene.fill(rect, radii, &paint);
			}
		}
	}
	scene
}

/// Dense glyph runs under a two-deep rounded clip.
fn text() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.push_clip(Rect::new(8.0, 8.0, 1264.0, 784.0), Radii::all(24.0));
	scene.push_clip(Rect::new(16.0, 4.0, 1250.0, 790.0), elliptic(40.0, 70.0));
	let glyphs: Vec<GlyphInstance> = (0..400u32)
		.flat_map(|row| {
			(0..640u32).map(move |col| GlyphInstance {
				key: GlyphKey(u64::from(col % 50)),
				x:   col as f32 * 2.0,
				y:   row as f32 * 2.0 + 2.0,
			})
		})
		.collect();
	scene.glyphs(&glyphs, &Paint::Solid(Rgba::new(0.1, 0.1, 0.1, 1.0)));
	scene.pop_clip();
	scene.pop_clip();
	scene
}

/// Layers composited through rounded clips, `ShapeSet` shapes and gradient
/// masks, under a parent rounded clip.
fn layers() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.push_clip(Rect::new(2.0, 2.0, 1276.0, 796.0), Radii::all(48.0));
	for pass in 0..2u32 {
		let o = pass as f32 * 9.0;
		for row in 0..4u32 {
			for col in 0..6u32 {
				let bounds =
					Rect::new(col as f32 * 212.0 + 4.0 + o, row as f32 * 198.0 + 4.0 + o, 204.0, 190.0);
				let mut layer = Layer::new(bounds);
				layer.opacity = 0.9;
				if (row + col) % 2 == 0 {
					layer.clip = Some((bounds, elliptic(30.0, 50.0)));
				} else {
					let a = Rect::from_origin_size(bounds.origin(), Size::new(140.0, 140.0));
					let b = Rect::from_origin_size(
						bounds.origin() + Vec2::new(64.0, 50.0),
						Size::new(140.0, 140.0),
					);
					layer.shape = Some(ShapeSet::new(
						vec![Shape { rect: a, radii: Radii::all(40.0), exponent: 2.0 }, Shape {
							rect:     b,
							radii:    Radii::all(60.0),
							exponent: 2.0,
						}],
						12.0,
					));
				}
				if (row + pass) % 2 == 1 {
					layer.mask = Some(Mask::Linear {
						start:     bounds.origin(),
						end:       bounds.max(),
						stops:     vec![(0.0, 1.0), (0.3, 0.6), (0.5, 0.9), (0.8, 0.2), (1.0, 1.0)],
						repeating: false,
					});
				}
				scene.push_layer(layer);
				scene.fill(bounds, Radii::ZERO, &Paint::Solid(color(row * 6 + col)));
				scene.fill(
					Rect::from_origin_size(
						bounds.origin() + Vec2::new(20.0, 20.0),
						Size::new(160.0, 150.0),
					),
					Radii::all(20.0),
					&Paint::Solid(color(row * 6 + col + 40)),
				);
				scene.pop_layer();
			}
		}
	}
	scene.pop_clip();
	scene
}

/// A star with curved arms: many edges per bin and overlapping contours.
fn star(cx: f32, cy: f32, r: f32, arms: u32) -> Path {
	let mut b = PathBuilder::new();
	let step = std::f32::consts::TAU / arms as f32;
	b.move_to(Vec2::new(cx + r, cy));
	for k in 0..arms {
		let a0 = k as f32 * step;
		let a1 = a0 + step;
		let mid = a0 + step * 0.5;
		b.quad_to(
			Vec2::new(cx + 0.35 * r * mid.cos(), cy + 0.35 * r * mid.sin()),
			Vec2::new(cx + r * a1.cos(), cy + r * a1.sin()),
		);
	}
	b.close();
	b.push_circle(cx, cy, r * 0.3);
	b.finish().unwrap()
}

/// Retained-path fills (binned winding coverage with supersampled edges).
fn paths() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..6u32 {
		for col in 0..10u32 {
			let path =
				star(col as f32 * 128.0 + 64.0, row as f32 * 132.0 + 66.0, 80.0, 5 + (row + col) % 6);
			let rule = if (row + col) % 2 == 0 {
				FillRule::NonZero
			} else {
				FillRule::EvenOdd
			};
			scene.fill_path(
				&path,
				rule,
				aiden_math::Affine2::IDENTITY,
				&Paint::Solid(color(row * 10 + col)),
			);
		}
	}
	scene
}

/// Rounded fills under retained-path clips.
fn path_clips() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for row in 0..3u32 {
		for col in 0..5u32 {
			let clip = star(
				col as f32 * 256.0 + 128.0,
				row as f32 * 266.0 + 133.0,
				150.0,
				7 + (row + col) % 4,
			);
			scene.push_path_clip(&clip, FillRule::NonZero, aiden_math::Affine2::IDENTITY);
			for k in 0..6u32 {
				let o = k as f32 * 8.0;
				let rect = Rect::new(col as f32 * 256.0 + o, row as f32 * 266.0 + o, 220.0, 220.0);
				scene.fill(rect, Radii::all(30.0), &Paint::Solid(color(row * 50 + col * 6 + k)));
			}
			scene.pop_clip();
		}
	}
	scene
}
