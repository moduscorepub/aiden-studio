//! Paths and strokes denser than one bin or tile holds, rendered on the
//! GPU: crowded bins and tiles split into smaller ones, and dash intervals
//! come from a binary search, without changing what is drawn.

use aiden_color::Rgba;
use aiden_gfx::{Dash, GlyphImage, GlyphKey, GlyphSource, Image, Paint, Renderer, Scene};
use aiden_math::Vec2;

use super::test_gpu;

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

const RED: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);

/// Renders `scene` over white at device scale 1.
fn render(scene: &Scene, w: u32, h: u32) -> Image {
	let gpu = test_gpu::device().expect("Metal device");
	let mut renderer = Renderer::new(&gpu);
	renderer.render_to_image(&gpu, scene, &mut NoGlyphs, w, h, 1.0, Rgba::WHITE)
}

/// Red coverage of a pixel of a red-over-white render.
fn coverage(image: &Image, x: u32, y: u32) -> f32 {
	1.0 - f32::from(image.pixel(x, y).0[1]) / 255.0
}

/// Butt-capped dash intervals (arc length) of a line `length` long.
fn dashes(pattern: &[f32], offset: f32, length: f32) -> Vec<[f32; 2]> {
	let pattern = if pattern.len() % 2 == 1 {
		pattern.repeat(2)
	} else {
		pattern.to_vec()
	};
	let total: f32 = pattern.iter().sum();
	let mut start = -offset.rem_euclid(total);
	let mut out = Vec::new();
	let repeats = ((length - start) / total).ceil() as usize;
	for _ in 0..repeats {
		for (i, l) in pattern.iter().enumerate() {
			let (lo, hi) = (start.max(0.0), (start + l).min(length));
			if i % 2 == 0 && lo < hi {
				out.push([lo, hi]);
			}
			start += l;
		}
	}
	out
}

/// Coverage at arc length `s` on the center line of a stroke with half width
/// `hw` dashed into `dashes`: the shader's one-pixel ramp across the nearest
/// dash end.
fn dash_coverage(dashes: &[[f32; 2]], hw: f32, s: f32) -> f32 {
	let d = dashes
		.iter()
		.map(|&[lo, hi]| {
			let outside = (lo - s).max(s - hi);
			outside.max(-hw)
		})
		.fold(f32::INFINITY, f32::min);
	(0.5 - d).clamp(0.0, 1.0)
}

/// Distance from `s` to the nearest dash end.
fn to_end(dashes: &[[f32; 2]], s: f32) -> f32 {
	dashes
		.iter()
		.flat_map(|&[lo, hi]| [(s - lo).abs(), (s - hi).abs()])
		.fold(f32::INFINITY, f32::min)
}

#[cfg_attr(not(target_os = "macos"), test)]
fn dashed_stroke_places_every_gap_exactly() {
	let pattern = [3.0, 2.0, 5.0, 4.0, 1.5];
	let offset = 2.25;
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.stroke(
		&[Vec2::new(10.0, 20.5), Vec2::new(110.0, 20.5)],
		4.0,
		&Paint::Solid(RED),
		Some(Dash { pattern: pattern.to_vec(), offset }),
		false,
	);
	let image = render(&scene, 128, 40);
	let dashes = dashes(&pattern, offset, 100.0);
	for x in 0..128 {
		let s = x as f32 + 0.5 - 10.0;
		let expected = if (0.0..=100.0).contains(&s) {
			dash_coverage(&dashes, 2.0, s)
		} else {
			0.0
		};
		let actual = coverage(&image, x, 20);
		assert!(
			(actual - expected).abs() <= 3.0 / 255.0,
			"pixel {x}: coverage {actual}, expected {expected}"
		);
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn dense_polyline_with_a_long_pattern_keeps_its_dashes() {
	// 4000 collinear segments of 1/4 px: hundreds through every 48 px tile.
	let points: Vec<Vec2> = (0..=4000)
		.map(|i| Vec2::new(12.0 + i as f32 * 0.25, 24.5))
		.collect();
	// 41 lengths: repeated twice, 82 intervals whose parity flips.
	let pattern: Vec<f32> = (0..41)
		.map(|i| {
			if i % 2 == 0 {
				5.0 + (i % 4) as f32 * 0.75
			} else {
				6.0 + (i % 3) as f32
			}
		})
		.collect();
	let offset = 7.5;
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.stroke(
		&points,
		2.0,
		&Paint::Solid(RED),
		Some(Dash { pattern: pattern.clone(), offset }),
		false,
	);
	let image = render(&scene, 1024, 48);
	let dashes = dashes(&pattern, offset, 1000.0);
	let mut probes = 0;
	for x in 14..1010 {
		let s = x as f32 + 0.5 - 12.0;
		// Interior joints round off dash pieces up to a half width past a
		// dash end; probe pixels clear of that.
		if to_end(&dashes, s) < 1.0 + 0.75 {
			continue;
		}
		let expected = dash_coverage(&dashes, 1.0, s);
		let actual = coverage(&image, x, 24);
		assert!(
			(actual - expected).abs() <= 3.0 / 255.0,
			"pixel {x}: coverage {actual}, expected {expected}"
		);
		probes += 1;
	}
	assert!(probes > 300, "{probes} probes");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn fan_through_one_point_matches_a_reference_rasterizer() {
	// 200 wedges meeting at (64, 64): 400 edges cross the center bin.
	let mut builder = tiny_skia::PathBuilder::new();
	let mut retained = aiden_gfx::PathBuilder::new();
	let wedges = 200;
	let at = |k: f32| {
		let angle = k * std::f32::consts::TAU / wedges as f32;
		(64.0 + 60.0 * angle.cos(), 64.0 + 60.0 * angle.sin())
	};
	for i in 0..wedges {
		let (x0, y0) = at(i as f32);
		let (x1, y1) = at(i as f32 + 0.5);
		builder.move_to(64.0, 64.0);
		builder.line_to(x0, y0);
		builder.line_to(x1, y1);
		builder.close();
		retained.move_to(Vec2::splat(64.0));
		retained.line_to(Vec2::new(x0, y0));
		retained.line_to(Vec2::new(x1, y1));
		retained.close();
	}
	let outline = builder.finish().unwrap();
	let mut reference = tiny_skia::Pixmap::new(128, 128).unwrap();
	let mut paint = tiny_skia::Paint::default();
	paint.set_color_rgba8(255, 0, 0, 255);
	reference.fill_path(
		&outline,
		&paint,
		tiny_skia::FillRule::Winding,
		tiny_skia::Transform::identity(),
		None,
	);
	let path = retained.finish().unwrap();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.fill_path(
		&path,
		aiden_gfx::FillRule::NonZero,
		aiden_math::Affine2::IDENTITY,
		&Paint::Solid(RED),
	);
	let image = render(&scene, 128, 128);
	// Mean coverage of 6x6 blocks: the wedges are too thin for single
	// pixels of two anti-aliasing methods to agree.
	for radius in [12.0_f32, 20.0, 32.0, 45.0, 54.0] {
		for angle in [0.3_f32, 1.9, 3.5, 5.0] {
			let cx = (64.0 + radius * angle.cos()) as u32 - 3;
			let cy = (64.0 + radius * angle.sin()) as u32 - 3;
			let (mut actual, mut expected) = (0.0, 0.0);
			for y in cy..cy + 6 {
				for x in cx..cx + 6 {
					actual += coverage(&image, x, y);
					expected += f32::from(reference.pixel(x, y).unwrap().alpha()) / 255.0;
				}
			}
			let (actual, expected) = (actual / 36.0, expected / 36.0);
			assert!(
				(actual - expected).abs() <= 0.05,
				"block at r {radius}, angle {angle}: coverage {actual}, expected {expected}"
			);
		}
	}
	assert_eq!(coverage(&image, 64, 2), 0.0, "outside the fan");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn subpixel_holes_keep_their_coverage_across_bin_boundaries() {
	use aiden_gfx::{Edges, FillRule, PathBuilder};
	use aiden_math::Affine2;

	// Each pixel has holes at one or three columns of its 4x4 samples.
	// Offset the exterior so some pixels straddle a 4 px bin boundary.
	let mut b = PathBuilder::new();
	b.push_rect(-0.7, -0.7, 9.4, 9.4, 0.0, 0.0);
	for y in 0..32 {
		for x in 0..32 {
			if x % 4 < 1 + 2 * ((x / 4) % 2) {
				b.push_rect(x as f32 * 0.25 + 0.05, y as f32 * 0.25 + 0.05, 0.15, 0.15, 0.0, 0.0);
			}
		}
	}
	let path = b.finish().unwrap();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	// The crisp copy's pixel center lands on the second sample column.
	for (edges, offset) in
		[(Edges::Smooth, Vec2::splat(1.0)), (Edges::Crisp, Vec2::new(11.125, 1.125))]
	{
		scene.fill_path_edges(
			&path,
			FillRule::EvenOdd,
			Affine2::from_translation(offset),
			&Paint::Solid(RED),
			edges,
		);
	}
	let gpu = test_gpu::device().expect("GPU device");
	let pixels = Renderer::new(&gpu)
		.render_to_premul_rgba(&gpu, &scene, &mut NoGlyphs, [20, 10], 1.0, Rgba::TRANSPARENT)
		.expect("RGBA readback");
	for y in 1..=8 {
		for x in 0..8 {
			let alpha = |start: usize| pixels[y * 20 + start + x].0[3];
			let (smooth, crisp) = if x % 2 == 0 { (191, 255) } else { (64, 0) };
			assert!(alpha(1).abs_diff(smooth) <= 1, "smooth ({x}, {y}): {}", alpha(1));
			assert_eq!(alpha(11), crisp, "crisp ({x}, {y})");
		}
	}
}

test_gpu::batch!(shared_device_regressions:
	dashed_stroke_places_every_gap_exactly,
	dense_polyline_with_a_long_pattern_keeps_its_dashes,
	fan_through_one_point_matches_a_reference_rasterizer,
	subpixel_holes_keep_their_coverage_across_bin_boundaries,
);
