//! Emits one cached shape into a target space: a world tile (cached
//! layer) or the view (previews), with its level of detail.

use aiden_color::Rgba;
use aiden_gfx as gfx;
use aiden_math::{DAffine2, DSize, DVec2, Mat4, Vec2, Vec3};
use aiden_path::PathBuilder;
use aiden_ui::PaintCx;

use super::{
	entry::{Draw, Entry, Part, Picture, TextBlock, affine, gfx_rect},
	images::{Found, Images},
};
use crate::{
	doc::Doc,
	geom::{self, DRect},
};

/// Ink thinner than this many device px draws its center line.
pub const INK_LOD_PX: f64 = 1.5;
/// Text smaller than this many device px draws greek bars.
pub const GREEK_PX: f64 = 3.0;
/// Greek bars' opacity.
pub const GREEK_ALPHA: f32 = 0.55;
/// Greek bars are at least this many device px thick.
pub const GREEK_MIN_PX: f64 = 2.5;

/// Where a shape is drawn.
#[derive(Clone, Copy, Debug)]
pub(super) struct Target {
	/// Shape local → absolute target space (raster space for tiles, view
	/// space for previews).
	pub m:       DAffine2,
	/// Subtracted from absolute target coordinates to get the scene's
	/// (a tile's corner; minus the canvas's offset in the view).
	pub shift:   DVec2,
	/// Target units per page unit.
	pub units:   f64,
	/// Device px per target unit.
	pub density: f32,
	/// The part of the target that shows, scene coordinates.
	pub clip:    gfx::Rect,
}

impl Target {
	/// Shape local → scene coordinates.
	fn scene(&self) -> DAffine2 {
		DAffine2::from_translation(-self.shift) * self.m
	}

	/// Whether the shape is drawn rotated (or otherwise not by a positive
	/// uniform scale): text and pictures then draw in a local layer. A
	/// half-turn has no off-diagonal terms but negative diagonal ones.
	fn rotated(&self) -> bool {
		let m = self.m.matrix2;
		let (a, d) = (m.x_axis.x, m.y_axis.y);
		m.x_axis.y.abs() > 1e-9 || m.y_axis.x.abs() > 1e-9 || a <= 0.0 || (a - d).abs() > 1e-9 * a
	}
}

/// Scratch buffers reused across emissions.
#[derive(Debug, Default)]
pub(super) struct Scratch {
	glyphs: Vec<gfx::GlyphInstance>,
}

/// Draws `entry` into `t` at opacity `alpha` (the shape's, its groups' and
/// any fade or preview factor).
pub(super) fn emit(
	cx: &mut PaintCx<'_>,
	images: &mut Images,
	doc: &Doc,
	scratch: &mut Scratch,
	entry: &mut Entry,
	t: &Target,
	alpha: f32,
) -> bool {
	let alpha = alpha * entry.alpha;
	if alpha <= 0.0 {
		return false;
	}
	let scene_m = t.scene();
	let group = (alpha < 1.0 && !entry.foldable()) || entry.blend != gfx::BlendMode::Normal;
	let paint_alpha = if group {
		let bounds = gfx_rect(&entry.bounds.transform(&scene_m)).intersect(&t.clip);
		if bounds.is_empty() {
			return false;
		}
		cx.scene.push_layer(gfx::Layer {
			opacity: alpha,
			blend: entry.blend,
			raster_scale: Some(t.density),
			..gfx::Layer::new(bounds)
		});
		1.0
	} else {
		alpha
	};
	let dpp = t.units * f64::from(t.density);
	let mut pending = false;
	let thin = entry
		.ink
		.as_ref()
		.is_some_and(|ink| ink.size * dpp < INK_LOD_PX);
	if thin && let Some(ink) = &mut entry.ink {
		// A loop's fill (every part but the outline, the last) still shows.
		let m = affine(&scene_m);
		let fills = entry.parts.len().saturating_sub(1);
		for part in &mut entry.parts[..fills] {
			part_draw(cx, part, m, dpp, Some(&ink.ink), paint_alpha);
		}
		let color = ink.color.fade(paint_alpha);
		let width = (ink.size * 0.75).max(1.0 / dpp) as f32;
		if let Some(line) = ink.line(dpp) {
			// Joins this thin are invisible; round ones would add an arc per
			// vertex.
			let stroke = gfx::StrokeStyle {
				width,
				cap: gfx::LineCap::Round,
				join: gfx::LineJoin::Bevel,
				..gfx::StrokeStyle::default()
			};
			cx.scene
				.stroke_path(line, &stroke, affine(&scene_m), &gfx::Paint::Solid(color));
		}
	} else {
		if let Some((rect, dark)) = entry.lift {
			lift_draw(cx, &rect, dark, t, paint_alpha);
		}
		let m = affine(&scene_m);
		let ink = entry.ink.as_ref().map(|i| &i.ink);
		for part in &mut entry.parts {
			part_draw(cx, part, m, dpp, ink, paint_alpha);
		}
	}
	if let Some(picture) = entry.picture {
		pending |= picture_draw(cx, images, doc, &picture, t, paint_alpha);
	}
	if let Some(text) = &mut entry.text {
		text_draw(cx, scratch, text, t, paint_alpha);
	}
	if group {
		cx.scene.pop_layer();
	}
	pending
}

/// Draws `part` at `m` and `dpp` device px per local unit (a thinned copy
/// where it is dense; `ink` is its entry's, an ink outline's source).
fn part_draw(
	cx: &mut PaintCx<'_>,
	part: &mut Part,
	m: aiden_math::Affine2,
	dpp: f64,
	ink: Option<&crate::model::Ink>,
	alpha: f32,
) {
	let Part { path, draw, color, thin: lod } = part;
	let paint = gfx::Paint::Solid(color.fade(alpha));
	let path = lod
		.as_mut()
		.and_then(|lod| lod.at(dpp, ink))
		.unwrap_or(path);
	match draw {
		Draw::Fill => cx.scene.fill_path(path, gfx::FillRule::NonZero, m, &paint),
		Draw::Stroke(s) => cx.scene.stroke_path(path, s, m, &paint),
	}
}

/// Starts a layer whose local units are the shape's local units × the
/// target's units, placed by the shape's (rotated) transform, over the
/// local rect `local`: content inside draws unrotated and rasterizes at the
/// target's density.
fn push_local_layer(cx: &mut PaintCx<'_>, t: &Target, local: &DRect) {
	let k = t.units;
	let m = t.scene() * DAffine2::from_scale(DVec2::splat(1.0 / k));
	let a = affine(&m);
	let transform = Mat4::from_cols(
		a.matrix2.x_axis.extend(0.0).extend(0.0),
		a.matrix2.y_axis.extend(0.0).extend(0.0),
		Vec3::Z.extend(0.0),
		a.translation.extend(0.0).extend(1.0),
	);
	let bounds = gfx_rect(&DRect::from_origin_size(local.origin() * k, local.size() * k));
	cx.scene.push_layer(gfx::Layer {
		transform,
		raster_scale: Some(t.density),
		..gfx::Layer::new(bounds)
	});
}

/// Draws a sticky note's shadows ([`geom::NOTE_LIFT`]) under its local box
/// `rect`, for the dark page or the light one, at opacity `alpha`.
fn lift_draw(cx: &mut PaintCx<'_>, rect: &DRect, dark: bool, t: &Target, alpha: f32) {
	let rotated = t.rotated();
	let k = t.units;
	if rotated {
		push_local_layer(cx, t, &rect.outset(geom::NOTE_LIFT_REACH));
	}
	// Local → the space drawn in (scene coordinates, or the local layer).
	let space = if rotated {
		DAffine2::from_scale(DVec2::splat(k))
	} else {
		t.scene()
	};
	let r = gfx_rect(&rect.transform(&space));
	for lift in geom::NOTE_LIFT {
		let shadow = gfx::Shadow {
			offset: Vec2::new(0.0, (lift.dy * k) as f32),
			blur:   (lift.blur * k) as f32,
			spread: (lift.spread * k) as f32,
			color:  Rgba::new(0.0, 0.0, 0.0, lift.alpha[usize::from(dark)] * alpha),
			inset:  false,
		};
		cx.scene.shadow(r, gfx::Radii::ZERO, &shadow);
	}
	if rotated {
		cx.scene.pop_layer();
	}
}

/// Draws a picture; true while it waits for its decode.
fn picture_draw(
	cx: &mut PaintCx<'_>,
	images: &mut Images,
	doc: &Doc,
	picture: &Picture,
	t: &Target,
	alpha: f32,
) -> bool {
	let local = DRect::from_origin_size(DVec2::ZERO, DSize::from(picture.size));
	let found = images.get(cx, doc, picture.asset);
	let rotated = t.rotated();
	let (space, k) = if rotated {
		push_local_layer(cx, t, &local);
		(DAffine2::from_scale(DVec2::splat(t.units)), t.units)
	} else {
		(t.scene(), t.units)
	};
	let rect = local.transform(&space);
	let r = gfx_rect(&rect);
	match found {
		Found::Ready(image) => {
			let natural = doc.asset(picture.asset).map_or_else(
				|| DVec2::from(local.size()),
				|a| DVec2::new(f64::from(a.width), f64::from(a.height)),
			);
			match picture.crop {
				Some(crop) if crop.w > 0.0 && crop.h > 0.0 => {
					let s = DVec2::from(rect.size()) / DVec2::new(crop.w, crop.h);
					let full = DRect::from_origin_size(
						rect.origin() - DVec2::new(crop.x, crop.y) * s,
						DSize::from(natural * s),
					);
					cx.scene.push_clip(r, gfx::Radii::ZERO);
					cx.scene.image(
						gfx_rect(&full),
						gfx::Radii::ZERO,
						image,
						alpha,
						gfx::Sampling::Linear,
					);
					cx.scene.pop_clip();
				},
				_ => cx
					.scene
					.image(r, gfx::Radii::ZERO, image, alpha, gfx::Sampling::Linear),
			}
		},
		Found::Pending | Found::Missing => {
			let tint = Rgba::new(0.5, 0.5, 0.55, 0.16 * alpha);
			cx.scene
				.fill(r, gfx::Radii::all((4.0 * k) as f32), &gfx::Paint::Solid(tint));
			if found == Found::Missing {
				broken_mark(cx, &rect, alpha);
			}
		},
	}
	if rotated {
		cx.scene.pop_layer();
	}
	found == Found::Pending
}

/// Smaller placeholders (target units) go without the broken mark.
const BROKEN_MIN: f64 = 12.0;

/// A struck-through picture frame centered in `rect` (target units): the
/// image's bytes are missing or do not decode, unlike a placeholder that is
/// still decoding.
fn broken_mark(cx: &mut PaintCx<'_>, rect: &DRect, alpha: f32) {
	let side = rect.w.min(rect.h) * 0.3;
	if side < BROKEN_MIN {
		return;
	}
	let c = rect.center();
	let (hw, hh) = (side * 0.5, side * 0.375);
	let f = |x: f64, y: f64| (c + DVec2::new(x, y)).as_vec2();
	let mut b = PathBuilder::with_capacity(7);
	b.push_polyline(&[f(-hw, -hh), f(hw, -hh), f(hw, hh), f(-hw, hh)], true);
	b.move_to(f(-hw * 1.2, hh * 1.4));
	b.line_to(f(hw * 1.2, -hh * 1.4));
	let Some(path) = b.finish() else {
		return;
	};
	let stroke = gfx::StrokeStyle {
		width: (side * 0.06).max(1.0) as f32,
		cap: gfx::LineCap::Round,
		join: gfx::LineJoin::Round,
		..gfx::StrokeStyle::default()
	};
	let ink = Rgba::new(0.5, 0.5, 0.55, 0.6 * alpha);
	cx.scene
		.stroke_path(&path, &stroke, aiden_math::Affine2::IDENTITY, &gfx::Paint::Solid(ink));
}

/// Draws a text block: its pill, then glyphs (or greek bars when tiny),
/// underlines and the clip around them.
fn text_draw(
	cx: &mut PaintCx<'_>,
	scratch: &mut Scratch,
	text: &mut TextBlock,
	t: &Target,
	alpha: f32,
) {
	let rotated = t.rotated();
	let k = t.units;
	if rotated {
		let mut area = text.rect;
		if let Some((pill, _)) = text.pill {
			area = area.union(&pill);
		}
		if let Some(clip) = text.clip {
			area = clip;
		}
		push_local_layer(cx, t, &area);
	}
	// Local → the space drawn in (scene coordinates, or the local layer).
	let space = if rotated {
		DAffine2::from_scale(DVec2::splat(k))
	} else {
		t.scene()
	};
	if let Some((pill, color)) = text.pill {
		let r = gfx_rect(&pill.transform(&space));
		let radius = (super::entry::ARROW_LABEL_RADIUS * k) as f32;
		cx.scene
			.fill(r, gfx::Radii::all(radius), &gfx::Paint::Solid(color.fade(alpha)));
	}
	if let Some(clip) = text.clip {
		cx.scene
			.push_clip(gfx_rect(&clip.transform(&space)), gfx::Radii::ZERO);
	}
	let dpp = k * f64::from(t.density);
	let origin = space.transform_point2(text.rect.origin());
	let bar = |r: DRect| DRect::from_origin_size(origin + r.origin() * k, r.size() * k);
	if f64::from(text.layout.size) * dpp < GREEK_PX {
		let paint = gfx::Paint::Solid(text.color.fade(alpha * GREEK_ALPHA));
		for r in text.layout.greek(text.rect.w, GREEK_MIN_PX / dpp) {
			cx.scene.fill(gfx_rect(&bar(r)), gfx::Radii::ZERO, &paint);
		}
	} else {
		// Glyphs are placed in absolute target space (stable while panning)
		// and moved by whole device pixels into this target.
		let shift = if rotated { DVec2::ZERO } else { t.shift };
		text.place(cx.fonts, origin + shift, k, t.density);
		let offset = (text.placed.anchor - shift).as_vec2();
		scratch.glyphs.clear();
		scratch
			.glyphs
			.extend(text.placed.glyphs.iter().map(|g| gfx::GlyphInstance {
				key: g.key,
				x:   g.x + offset.x,
				y:   g.y + offset.y,
			}));
		let paint = gfx::Paint::Solid(text.color.fade(alpha));
		cx.scene.glyphs(&scratch.glyphs, &paint);
		for r in text.layout.underlines(text.rect.w) {
			cx.scene.fill(gfx_rect(&bar(r)), gfx::Radii::ZERO, &paint);
		}
	}
	if text.clip.is_some() {
		cx.scene.pop_clip();
	}
	if rotated {
		cx.scene.pop_layer();
	}
}

#[cfg(test)]
mod tests {
	use std::f64::consts::{FRAC_PI_2, PI};

	use super::*;

	fn target(m: DAffine2) -> Target {
		Target {
			m,
			shift: DVec2::ZERO,
			units: 2.0,
			density: 2.0,
			clip: gfx::Rect::new(0.0, 0.0, 100.0, 100.0),
		}
	}

	#[test]
	fn only_positive_uniform_scales_draw_text_and_pictures_in_place() {
		let at = |angle: f64| {
			let m = DAffine2::from_scale(DVec2::splat(2.0))
				* DAffine2::from_angle_translation(angle, DVec2::new(5.0, 7.0));
			target(m).rotated()
		};
		assert!(!at(0.0));
		assert!(at(FRAC_PI_2) && at(-FRAC_PI_2));
		assert!(at(PI) && at(-PI), "a half-turn is rotated");
		assert!(target(DAffine2::from_scale(DVec2::new(2.0, -2.0))).rotated(), "a flip");
	}
}
