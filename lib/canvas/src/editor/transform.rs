//! Moving, scaling, flipping and rotating shape records in page terms.
//!
//! Every function returns the changed record; callers commit them. Groups
//! are rigid (no scale), so scaling and flipping reach a group's leaves
//! while moving and rotating move the group record itself.

use std::sync::Arc;

use aiden_math::{DAffine2, DVec2};

use super::Core;
use crate::{
	geom,
	model::{InkPoint, Kind, Shape},
};

/// The smallest box extent a resize leaves (page units).
pub const MIN_EXTENT: f64 = 1.0;

/// The parent → page transform of `shape` (its resolved parent in the
/// document).
fn parent_of(core: &Core, shape: &Shape) -> DAffine2 {
	core.parent_transform(core.parent(shape.id))
}

/// `shape` moved by `delta` page units.
#[must_use]
pub fn translate(core: &Core, shape: &Shape, delta: DVec2) -> Shape {
	let d = parent_of(core, shape).inverse().transform_vector2(delta);
	Shape { x: shape.x + d.x, y: shape.y + d.y, ..shape.clone() }
}

/// `shape` turned by `angle` (radians, clockwise) about page point `pivot`.
#[must_use]
pub fn rotate(core: &Core, shape: &Shape, pivot: DVec2, angle: f64) -> Shape {
	let parent = parent_of(core, shape);
	let origin = parent.transform_point2(DVec2::new(shape.x, shape.y));
	let moved = pivot + DVec2::from_angle(angle).rotate(origin - pivot);
	let local = parent.inverse().transform_point2(moved);
	Shape { x: local.x, y: local.y, rotation: shape.rotation + angle, ..shape.clone() }
}

/// Moves `shape` so its frame's center lands on page point `target`.
fn settle(core: &Core, shape: &mut Shape, target: DVec2) {
	let local = DAffine2::from_angle_translation(shape.rotation, DVec2::new(shape.x, shape.y));
	let center = local.transform_point2(geom::frame(shape).center());
	let want = parent_of(core, shape).inverse().transform_point2(target);
	shape.x += want.x - center.x;
	shape.y += want.y - center.y;
}

/// A signed scale along one local axis: the image of the unit axis'
/// length, negative when it points back.
fn axis_scale(image: DVec2, along: DVec2) -> f64 {
	let len = image.length();
	if image.dot(along) < 0.0 { -len } else { len }
}

/// Leaf `shape`, whose local → page transform is `t`, under page transform
/// `m`: its frame center follows `m` and its extents scale by `m` seen in
/// its own axes (exact when `m` scales along them). `fonts` scales text by
/// `sqrt(|sx·sy|)` (else text rewraps at its new width).
#[must_use]
pub fn scale(core: &Core, shape: &Shape, t: DAffine2, m: &DAffine2, fonts: bool) -> Shape {
	let l = t.inverse() * *m * t;
	let s =
		DVec2::new(axis_scale(l.matrix2.x_axis, DVec2::X), axis_scale(l.matrix2.y_axis, DVec2::Y));
	let target = m.transform_point2(t.transform_point2(geom::frame(shape).center()));
	let mut out = scale_local(shape, s, fonts);
	settle(core, &mut out, target);
	out
}

/// Leaf `shape` mirrored across the vertical (`horizontal`) or horizontal
/// line through page point `center`.
#[must_use]
pub fn flip(core: &Core, shape: &Shape, horizontal: bool, center: DVec2) -> Shape {
	let t = core.doc.transform(shape.id);
	let page_rotation = t.matrix2.x_axis.y.atan2(t.matrix2.x_axis.x);
	let parent = parent_of(core, shape);
	let parent_rotation = parent.matrix2.x_axis.y.atan2(parent.matrix2.x_axis.x);
	let c = t.transform_point2(geom::frame(shape).center());
	let target = if horizontal {
		DVec2::new(2.0 * center.x - c.x, c.y)
	} else {
		DVec2::new(c.x, 2.0 * center.y - c.y)
	};
	let mut out = Shape { rotation: -page_rotation - parent_rotation, ..shape.clone() };
	let s = if horizontal {
		DVec2::new(-1.0, 1.0)
	} else {
		DVec2::new(1.0, -1.0)
	};
	out = scale_local(&out, s, false);
	settle(core, &mut out, target);
	out
}

/// `shape` with its local geometry scaled by `s` about its frame's center
/// (box kinds keep their origin at the box's corner; a negative scale
/// mirrors). Text scaled unevenly stops autosizing; `fonts` scales its
/// font by `sqrt(|sx·sy|)`. A labelled box or polygon resized keeps the
/// size it reaches as its own: its label's growth (`grown`) clears.
#[must_use]
pub fn scale_local(shape: &Shape, s: DVec2, fonts: bool) -> Shape {
	let c = geom::frame(shape).center();
	let map = |p: DVec2| c + (p - c) * s;
	let mut out = shape.clone();
	// A box kind: the new box `(x0, w', h')` in old local coordinates.
	let boxed = |w: &mut f64, h: &mut f64, mirror: bool| -> DVec2 {
		let (mut x0, mut y0) = (c.x - c.x * s.x, c.y - c.y * s.y);
		let (mut nw, mut nh) = (*w * s.x, *h * s.y);
		if !mirror {
			if nw < 0.0 {
				x0 += nw;
				nw = -nw;
			}
			if nh < 0.0 {
				y0 += nh;
				nh = -nh;
			}
		}
		*w = nw;
		*h = nh;
		DVec2::new(x0, y0)
	};
	let resized = (s.abs() - DVec2::ONE).abs().max_element() > 1e-12;
	let shift = match &mut out.kind {
		Kind::Geo(g) => {
			if resized {
				g.grown = DVec2::ZERO;
			}
			boxed(&mut g.w, &mut g.h, true)
		},
		Kind::Image(i) => boxed(&mut i.w, &mut i.h, false),
		Kind::Text(t) => {
			// Scaled evenly it keeps its fit (an autosized box stays one);
			// stretched, it holds the new width and wraps in it.
			let (ax, ay) = (s.x.abs(), s.y.abs());
			if (ax - ay).abs() > 1e-9 * ax.max(ay) {
				t.autosize = false;
			}
			if fonts {
				t.style.size = (f64::from(t.style.size) * (s.x * s.y).abs().sqrt()) as f32;
			}
			boxed(&mut t.w, &mut t.h, false)
		},
		Kind::Line(l) => {
			l.start = map(l.start);
			l.end = map(l.end);
			l.waypoints.iter_mut().for_each(|p| *p = map(*p));
			DVec2::ZERO
		},
		Kind::Arrow(a) => {
			a.start.point = map(a.start.point);
			a.end.point = map(a.end.point);
			a.bend = a.bend.map(map);
			a.waypoints.iter_mut().for_each(|p| *p = map(*p));
			DVec2::ZERO
		},
		Kind::Polygon(p) => {
			p.points.iter_mut().for_each(|q| *q = map(*q));
			if resized {
				p.grown = DVec2::ZERO;
			}
			DVec2::ZERO
		},
		Kind::Curve(cv) => {
			cv.points.iter_mut().for_each(|q| *q = map(*q));
			DVec2::ZERO
		},
		Kind::Ink(i) => {
			let points: Vec<InkPoint> = i
				.points
				.iter()
				.map(|p| {
					let q = map(DVec2::new(f64::from(p.x), f64::from(p.y)));
					InkPoint { x: q.x as f32, y: q.y as f32, pressure: p.pressure }
				})
				.collect();
			i.points = Arc::from(points);
			// A fountain pen's nib turns with the scale (a flip mirrors it).
			i.nib = i
				.nib
				.map(|a| (s.y * f64::from(a).sin()).atan2(s.x * f64::from(a).cos()) as f32);
			DVec2::ZERO
		},
		Kind::Group => DVec2::ZERO,
	};
	if shift != DVec2::ZERO {
		let d = DVec2::from_angle(out.rotation).rotate(shift);
		out.x += d.x;
		out.y += d.y;
	}
	out
}
