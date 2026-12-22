//! Primitive uber-shader cases (prim.wgsl, `prim_paint.wgsl)`: dense UI of
//! rounded fills, borders, blurred shadows, gradients, text, images, strokes
//! and paths, at scale 2, with and without MSAA.

use aiden_color::Rgba;
use aiden_gfx::{
	Dash, FillRule, GlyphEffect, GlyphInstance, GlyphKey, Gradient, GradientGeometry, ImageData,
	ImageFormat, LineStyle, Paint, Radii, Rect, RenderOptions, Sampling, Scene, Shadow, Size, Stop,
	Vec2,
};
use aiden_math::Insets;
use aiden_path::PathBuilder;

use crate::harness::Case;

const SIZE: [u32; 2] = [2560, 1600];

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let msaa = RenderOptions { msaa: 4, ..RenderOptions::default() };
	vec![
		Case::scene("gfx_prim.fills", SIZE, |_, _| fills(Radii::all(8.0))).scale(2.0),
		Case::scene("gfx_prim.square_fills", SIZE, |_, _| fills(Radii::ZERO)).scale(2.0),
		Case::scene("gfx_prim.panel_outlines", SIZE, |_, _| panel_outlines()).scale(2.0),
		Case::scene("gfx_prim.borders", SIZE, |_, _| borders()).scale(2.0),
		Case::scene("gfx_prim.shadows", SIZE, |_, _| shadows(12.0, false)).scale(2.0),
		Case::scene("gfx_prim.shadows_inset", SIZE, |_, _| shadows(8.0, true)).scale(2.0),
		Case::scene("gfx_prim.gradients", SIZE, |_, _| gradients()).scale(2.0),
		Case::scene("gfx_prim.text", SIZE, |_, _| text()).scale(2.0),
		Case::scene("gfx_prim.images", SIZE, images).scale(2.0),
		Case::scene("gfx_prim.strokes", SIZE, |_, _| strokes()).scale(2.0),
		Case::scene("gfx_prim.paths", SIZE, |_, _| paths()).scale(2.0),
		Case::scene("gfx_prim.clipped", SIZE, |_, _| clipped()).scale(2.0),
		Case::scene("gfx_prim.effects", SIZE, effects).scale(2.0),
		Case::scene("gfx_prim.ui_msaa", SIZE, |_, _| ui())
			.scale(2.0)
			.options(msaa),
		Case::scene("gfx_prim.shadows_msaa", SIZE, |_, _| shadows(12.0, false))
			.scale(2.0)
			.options(msaa),
	]
}

fn color(i: u32) -> Rgba {
	let t = (i % 97) as f32 / 97.0;
	Rgba::new(t, 0.5, 1.0 - t, 0.9)
}

/// Grid of `w`x`h` cells over the 1280x800 logical canvas, `layers` times.
#[expect(clippy::while_float, reason = "lays out by float px steps that always advance")]
fn grid(w: f32, h: f32, layers: u32, mut f: impl FnMut(Rect, u32)) {
	let mut i = 0;
	for l in 0..layers {
		let off = l as f32 * 3.0;
		let mut y = 4.0 + off;
		while y + h < 800.0 {
			let mut x = 4.0 + off;
			while x + w < 1280.0 {
				f(Rect::new(x, y, w - 8.0, h - 8.0), i);
				i += 1;
				x += w;
			}
			y += h;
		}
	}
}

fn fills(radii: Radii) -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(64.0, 40.0, 6, |r, i| s.fill(r, radii, &Paint::Solid(color(i))));
	s
}

/// Pane-sized rounded outlines, drawn both as borders and as CSS inset shadows.
fn panel_outlines() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(600.0, 360.0, 8, |r, i| {
		let radii = Radii::all(10.0);
		if i % 2 == 0 {
			s.ring(r, radii, 1.0, &Paint::Solid(color(i)));
		} else {
			s.shadow(r, radii, &Shadow {
				offset: Vec2::splat(0.0),
				blur:   0.0,
				spread: 1.0,
				color:  color(i),
				inset:  true,
			});
		}
	});
	s
}

fn borders() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(80.0, 50.0, 3, |r, i| {
		let c = color(i);
		match i % 4 {
			0 => s.ring(r, Radii::all(8.0), 2.0, &Paint::Solid(c)),
			1 => s.border(
				r,
				Radii::all(6.0),
				Insets::new(1.0, 2.0, 3.0, 4.0),
				[c, color(i + 30), c, color(i + 60)],
				[LineStyle::Solid; 4],
			),
			2 => s.border(r, Radii::all(10.0), Insets::from([2.0; 4]), [c; 4], [LineStyle::Dashed; 4]),
			_ => s.border(r, Radii::all(4.0), Insets::from([3.0; 4]), [c; 4], [LineStyle::Dotted; 4]),
		}
	});
	s
}

fn shadows(blur: f32, inset: bool) -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(96.0, 72.0, 2, |r, i| {
		let shadow = Shadow {
			offset: Vec2::new(0.0, 4.0),
			blur,
			spread: 0.0,
			color: Rgba::new(0.0, 0.0, 0.0, 0.4),
			inset,
		};
		let radii = Radii::all(if i % 3 == 0 { 0.0 } else { 10.0 });
		if inset {
			s.fill(r, radii, &Paint::Solid(color(i)));
		}
		s.shadow(r, radii, &shadow);
		if !inset {
			s.fill(r, radii, &Paint::Solid(color(i)));
		}
	});
	s
}

fn stops(i: u32) -> Vec<Stop> {
	vec![Stop { offset: 0.0, color: color(i) }, Stop { offset: 0.5, color: color(i + 40) }, Stop {
		offset: 1.0,
		color:  color(i + 70),
	}]
}

fn gradients() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(80.0, 60.0, 4, |r, i| {
		let paint = if i % 2 == 0 {
			linear(r.origin(), r.max(), i)
		} else {
			radial(r.center(), r.size(), i)
		};
		s.fill(r, Radii::all(8.0), &paint);
	});
	s
}

fn radial(center: Vec2, size: Size, i: u32) -> Paint {
	Paint::Gradient(Gradient::new(
		GradientGeometry::Elliptical { center, radius: Vec2::from(size) * 0.6 },
		stops(i),
	))
}

fn linear(start: Vec2, end: Vec2, i: u32) -> Paint {
	Paint::Gradient(Gradient::new(GradientGeometry::Linear { start, end }, stops(i)))
}

#[expect(clippy::while_float, reason = "lays out by float px steps that always advance")]
fn text() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for layer in 0..4u32 {
		let mut glyphs = Vec::new();
		let mut y = 8.0 + layer as f32;
		while y < 800.0 {
			let mut x = 2.0;
			while x < 1278.0 {
				glyphs.push(GlyphInstance { key: GlyphKey(u64::from(layer)), x, y });
				x += 2.0;
			}
			y += 2.0;
		}
		s.glyphs(&glyphs, &Paint::Solid(color(layer * 20)));
	}
	s
}

fn images(gpu: &aiden_gfx::Gpu, renderer: &mut aiden_gfx::Renderer) -> Scene {
	let mut bytes = Vec::with_capacity(256 * 256 * 4);
	for y in 0..256u32 {
		for x in 0..256u32 {
			bytes.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8, 255]);
		}
	}
	let id = renderer.upload_image(gpu, &ImageData {
		width: 256,
		height: 256,
		format: ImageFormat::Rgba8Premul,
		bytes,
	});
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(128.0, 96.0, 4, |r, i| {
		let sampling = if i % 4 == 0 {
			Sampling::Nearest
		} else {
			Sampling::Linear
		};
		s.image(r, Radii::all(if i % 2 == 0 { 12.0 } else { 0.0 }), id, 0.9, sampling);
	});
	s
}

fn strokes() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(120.0, 80.0, 2, |r, i| {
		let pts: Vec<Vec2> = (0..8)
			.map(|k| {
				Vec2::new(r.x + r.w * k as f32 / 7.0, r.y + r.h * if k % 2 == 0 { 0.1 } else { 0.9 })
			})
			.collect();
		let dash = (i % 2 == 1).then(|| Dash { pattern: vec![6.0, 3.0], offset: 0.0 });
		s.stroke(&pts, 2.0, &Paint::Solid(color(i)), dash, i % 3 == 0);
	});
	s
}

fn paths() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(100.0, 80.0, 2, |r, i| {
		let mut p = PathBuilder::new();
		let start = Vec2::new(r.x, r.y + r.h * 0.5);
		p.move_to(start);
		p.cubic_to(
			Vec2::new(r.x + r.w * 0.3, r.y - r.h * 0.2),
			Vec2::new(r.x + r.w * 0.7, r.y + r.h * 1.2),
			Vec2::new(r.x + r.w, start.y),
		);
		p.quad_to(Vec2::new(r.x + r.w * 0.5, r.y + r.h), start);
		p.close();
		let p = p.finish().expect("a finite path");
		s.fill_path(&p, FillRule::NonZero, aiden_math::Affine2::IDENTITY, &Paint::Solid(color(i)));
	});
	s
}

fn ui() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let shadow = Shadow {
		offset: Vec2::new(0.0, 2.0),
		blur:   8.0,
		spread: 0.0,
		color:  Rgba::new(0.0, 0.0, 0.0, 0.3),
		inset:  false,
	};
	grid(160.0, 100.0, 2, |r, i| {
		s.shadow(r, Radii::all(10.0), &shadow);
		s.fill(r, Radii::all(10.0), &Paint::Solid(color(i)));
		s.ring(r, Radii::all(10.0), 1.0, &Paint::Solid(color(i + 50)));
		let inner = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, 20.0);
		s.fill(inner, Radii::all(4.0), &radial(inner.center(), inner.size(), i));
		let glyphs: Vec<GlyphInstance> = (0..60)
			.map(|k| GlyphInstance {
				key: GlyphKey(0),
				x:   r.x + 8.0 + k as f32 * 2.0,
				y:   r.y + 50.0,
			})
			.collect();
		s.glyphs(&glyphs, &Paint::Solid(Rgba::WHITE));
	});
	s
}

/// Cards under rounded clips that cut through every primitive, so each one
/// takes the clip coverage path.
fn clipped() -> Scene {
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let shadow = Shadow {
		offset: Vec2::new(0.0, 2.0),
		blur:   8.0,
		spread: 0.0,
		color:  Rgba::new(0.0, 0.0, 0.0, 0.3),
		inset:  false,
	};
	grid(160.0, 100.0, 2, |r, i| {
		s.push_clip(Rect::new(r.x + r.w * 0.25, r.y - 6.0, r.w, r.h), Radii::all(12.0));
		s.shadow(r, Radii::all(10.0), &shadow);
		s.fill(r, Radii::all(10.0), &Paint::Solid(color(i)));
		s.ring(r, Radii::all(10.0), 1.0, &Paint::Solid(color(i + 50)));
		let inner = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, 20.0);
		s.fill(
			inner,
			Radii::all(4.0),
			&linear(inner.origin(), Vec2::new(inner.x + inner.w, inner.y), i),
		);
		let glyphs: Vec<GlyphInstance> = (0..60)
			.map(|k| GlyphInstance {
				key: GlyphKey(0),
				x:   r.x + 8.0 + k as f32 * 2.0,
				y:   r.y + 50.0,
			})
			.collect();
		s.glyphs(&glyphs, &Paint::Solid(Rgba::WHITE));
		s.pop_clip();
	});
	s
}

/// The rest of `fs_prim`: blurred and scaled glyph effects, A8 masks and
/// gradient-painted text.
fn effects(gpu: &aiden_gfx::Gpu, renderer: &mut aiden_gfx::Renderer) -> Scene {
	let mut bytes = Vec::with_capacity(64 * 64);
	for y in 0..64u32 {
		for x in 0..64u32 {
			bytes.push(((x * 4) ^ (y * 4)) as u8);
		}
	}
	let mask = renderer.upload_image(gpu, &ImageData {
		width: 64,
		height: 64,
		format: ImageFormat::A8,
		bytes,
	});
	let mut s = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	grid(160.0, 100.0, 1, |r, i| {
		s.mask(
			Rect::from_origin_size(r.origin(), Size::new(60.0, 60.0)),
			mask,
			&linear(r.origin(), r.origin() + Vec2::splat(60.0), i),
		);
		let glyphs: Vec<GlyphInstance> = (0..40)
			.map(|k| GlyphInstance {
				key: GlyphKey(0),
				x:   r.x + 70.0 + (k % 10) as f32 * 7.0,
				y:   r.y + 10.0 + (k / 10) as f32 * 7.0,
			})
			.collect();
		let fx: Vec<GlyphEffect> = (0..40)
			.map(|k| GlyphEffect {
				offset:  Vec2::new(0.5, 0.5),
				scale:   Vec2::new(2.0, 2.0),
				opacity: 0.8,
				blur:    (k % 3) as f32,
			})
			.collect();
		s.glyphs_effects(&glyphs, &fx, &Paint::Solid(color(i)));
		let line: Vec<GlyphInstance> = (0..70)
			.map(|k| GlyphInstance { key: GlyphKey(0), x: r.x + k as f32 * 2.0, y: r.y + 80.0 })
			.collect();
		s.glyphs(&line, &radial(r.center(), r.size(), i + 5));
	});
	s
}
