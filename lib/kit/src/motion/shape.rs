//! Matched-geometry motion with per-axis corner and content correction.

use aiden_math::{DVec2, DVec4};
use aiden_ui::{
	Document, NodeId,
	anim::Fill,
	css::{Length, Property, TimingFunction, Transform, Value},
	gfx::Rect,
};

use super::{Keyframe, SpringAnimation, SpringCallbacks, SpringRun, origin, run::attach, timing};

/// A FLIP endpoint in a shared CSS-pixel coordinate space, including each
/// circular corner radius in clockwise order: top-left, top-right,
/// bottom-right, bottom-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlipRect {
	/// Endpoint rectangle.
	pub rect:  Rect,
	/// Corner radii in screen-space CSS pixels, before FLIP scaling.
	pub radii: DVec4,
}

/// Per-sample FLIP geometry. Elliptical local radii become the intended
/// circular screen-space radii under a nonuniform parent scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlipGeometry {
	/// Parent translation from the destination layout's top-left.
	pub translation:   DVec2,
	/// Parent scale, per axis.
	pub scale:         DVec2,
	/// Child scale, per axis (the exact reciprocal of parent scale).
	pub counter_scale: DVec2,
	/// Elliptical local corner radii `[rx, ry]`, clockwise from top-left.
	pub radii:         [DVec2; 4],
}

impl FlipRect {
	/// Corrected geometry at spring progress `x`. Width and height are
	/// bounded away from zero even when a spring overshoots a tiny endpoint.
	/// Endpoint dimensions must be positive and finite; radii nonnegative.
	pub fn geometry(self, to: Self, x: f64) -> FlipGeometry {
		let valid = |shape: Self| {
			shape.rect.x.is_finite()
				&& shape.rect.y.is_finite()
				&& shape.rect.w.is_finite()
				&& shape.rect.h.is_finite()
				&& shape.rect.w > 0.0
				&& shape
					.radii
					.to_array()
					.iter()
					.all(|r| r.is_finite() && *r >= 0.0)
		};
		assert!(valid(self) && valid(to) && x.is_finite());
		let mix = |a: f64, b: f64| a + (b - a) * x;
		let width =
			mix(f64::from(self.rect.w), f64::from(to.rect.w)).max(f64::from(to.rect.w) * 0.0001);
		let height =
			mix(f64::from(self.rect.h), f64::from(to.rect.h)).max(f64::from(to.rect.h) * 0.0001);
		let sx = width / f64::from(to.rect.w);
		let sy = height / f64::from(to.rect.h);
		let mut radii = std::array::from_fn::<_, 4, _>(|i| mix(self.radii[i], to.radii[i]).max(0.0));
		// CSS overlapping-corners normalization, in visual space before
		// dividing by scale. One factor preserves relative corner sizes.
		let mut factor = 1.0_f64;
		for (span, sum) in [
			(width, radii[0] + radii[1]),
			(width, radii[2] + radii[3]),
			(height, radii[0] + radii[3]),
			(height, radii[1] + radii[2]),
		] {
			if sum > 0.0 {
				factor = factor.min(span / sum);
			}
		}
		for radius in &mut radii {
			*radius *= factor;
		}
		FlipGeometry {
			translation:   DVec2::new(
				f64::from(self.rect.x - to.rect.x) * (1.0 - x),
				f64::from(self.rect.y - to.rect.y) * (1.0 - x),
			),
			scale:         DVec2::new(sx, sy),
			counter_scale: DVec2::new(1.0 / sx, 1.0 / sy),
			radii:         radii.map(|r| DVec2::new(r / sx, r / sy)),
		}
	}
}

impl FlipGeometry {
	/// The parent keyframe; origin is top-left so scale and translation use
	/// exactly the same coordinate system as the measured rectangles.
	pub fn frame(self) -> Keyframe {
		let mut frame = Keyframe::new()
			.set(Property::TransformOrigin, origin(0.0, 0.0))
			.set(Property::Transform, [
				Transform::translate(self.translation[0] as f32, self.translation[1] as f32),
				Transform::scale3d(self.scale[0] as f32, self.scale[1] as f32, 1.0),
			]);
		for (property, DVec2 { x: rx, y: ry }) in [
			Property::BorderTopLeftRadius,
			Property::BorderTopRightRadius,
			Property::BorderBottomRightRadius,
			Property::BorderBottomLeftRadius,
		]
		.into_iter()
		.zip(self.radii)
		{
			frame = frame.set(property, Value::Radius(Length::from(rx), Length::from(ry)));
		}
		frame
	}

	/// Content wrapper's keyframe. With top-left origin, the parent moves
	/// the wrapper's anchor while glyphs and images keep their natural size.
	pub fn content_frame(self) -> Keyframe {
		Keyframe::new()
			.set(Property::TransformOrigin, origin(0.0, 0.0))
			.set(
				Property::Transform,
				Transform::scale3d(self.counter_scale[0] as f32, self.counter_scale[1] as f32, 1.0),
			)
	}
}

/// Morphs a destination-laid-out surface from `from` to `to`.
///
/// Unlike the
/// translation-only `flip_spring`, this changes visual width/height as well.
/// Radii are corrected per axis and each listed content wrapper counter-
/// scales: text is never squeezed by a wide-to-tall morph. The wrappers must
/// be disjoint descendants, with no existing transform; author clipping on
/// the surface if the old bounds should crop the new content.
///
/// All parts sample one progress track at the same instants. Progress 0 is
/// the source and 1 the destination; both corners and content are exact at
/// either endpoint. The returned handle cancels the whole group and both
/// callbacks. Author destination styles before calling, so cancellation
/// reveals the correct final layout. To interrupt with custom geometry,
/// `SpringRun::sample` supplies
/// the current progress/velocity; use `FlipRect::geometry` with a retained
/// track to preserve that state rather than restarting from rest.
pub fn flip_morph_spring(
	doc: &mut Document,
	node: NodeId,
	content: &[NodeId],
	from: FlipRect,
	to: FlipRect,
	track: SpringAnimation,
	callbacks: SpringCallbacks,
) -> SpringRun {
	let seconds = track.settling_duration();
	let timing = timing(seconds * 1000.0, TimingFunction::Linear, Fill::Both);
	let mut animations = Vec::with_capacity(content.len() + 1);
	animations.push(doc.animate(
		node,
		track.frames(seconds, |x, _, _| from.geometry(to, x).frame()),
		timing,
	));
	if let Some((&last, others)) = content.split_last() {
		let keys = track.frames(seconds, |x, _, _| from.geometry(to, x).content_frame());
		for &child in others {
			animations.push(doc.animate(child, keys.clone(), timing));
		}
		animations.push(doc.animate(last, keys, timing));
	}
	attach(doc, node, animations, track, seconds, callbacks)
}

impl SpringRun {
	/// Retargets a corrected FLIP group while preserving live progress and
	/// velocity. Keep the same endpoint coordinate system (`from`/`to`);
	/// set `next.target` to 0 to reverse toward the source, or 1 to continue
	/// toward the destination. All children and old callbacks are replaced.
	pub fn retarget_morph(
		&mut self,
		doc: &mut Document,
		node: NodeId,
		content: &[NodeId],
		from: FlipRect,
		to: FlipRect,
		next: SpringAnimation,
		callbacks: SpringCallbacks,
	) {
		let state = self.sample(doc);
		self.cancel(doc);
		*self = flip_morph_spring(
			doc,
			node,
			content,
			from,
			to,
			next.from_state(state, next.target),
			callbacks,
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn nonuniform_scale_preserves_circular_radii_and_content() {
		let from = FlipRect {
			rect:  Rect::new(10.0, 20.0, 100.0, 200.0),
			radii: DVec4::from([12.0, 18.0, 24.0, 6.0]),
		};
		let to = FlipRect { rect: Rect::new(60.0, 80.0, 400.0, 100.0), radii: DVec4::splat(24.0) };
		for x in [0.0, 0.25, 0.6, 1.0] {
			let g = from.geometry(to, x);
			for axis in 0..2 {
				assert!((g.scale[axis] * g.counter_scale[axis] - 1.0).abs() < 1e-12);
			}
			for i in 0..4 {
				let expected = from.radii[i] + (to.radii[i] - from.radii[i]) * x;
				assert!((g.radii[i].x * g.scale.x - expected).abs() < 1e-12);
				assert!((g.radii[i].y * g.scale.y - expected).abs() < 1e-12);
			}
		}
		assert_eq!(from.geometry(to, 0.0).scale, DVec2::new(0.25, 2.0));
		assert_eq!(from.geometry(to, 1.0).scale, DVec2::ONE);
		assert_eq!(from.geometry(to, 1.0).translation, DVec2::ZERO);
	}

	#[test]
	fn overshoot_cannot_invert_a_tiny_destination() {
		let from =
			FlipRect { rect: Rect::new(0.0, 0.0, 1000.0, 1000.0), radii: DVec4::splat(300.0) };
		let to = FlipRect { rect: Rect::new(0.0, 0.0, 1.0, 2.0), radii: DVec4::splat(1.0) };
		let g = from.geometry(to, 1.15);
		assert!(
			g.scale
				.to_array()
				.iter()
				.chain(g.counter_scale.to_array().iter())
				.all(|s| s.is_finite() && *s > 0.0)
		);
		assert!(
			g.radii
				.iter()
				.flat_map(|r| r.to_array())
				.all(|r| r.is_finite() && r >= 0.0)
		);
	}
}
