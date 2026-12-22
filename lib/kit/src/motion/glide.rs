//! Retargetable geometry: where a kit motion shows a node right now, and
//! springs that pick up from there.
//!
//! [`super::reveal`], [`super::reveal_spring`], [`super::flip`],
//! [`super::flip_spring`], [`glide`] and [`clip_glide`] record on their node
//! the rectangle they show as a function of their animation's clock, so
//! [`presented`] reads back where the node is drawn at this instant and how
//! fast each edge moves: exactly, with no layout read and no guess between
//! keyframes. [`glide`] starts from there, so an interrupted pane motion
//! turns toward its new place from wherever it is and keeps its velocity,
//! instead of jumping to the end of the old motion and starting over.
//!
//! Rectangles are in one coordinate space per node (say the stage's px):
//! only differences matter, as for [`super::reveal`].
//!
//! # Example
//! ```ignore
//! use aiden_kit::motion::{Glide, Pin, glide};
//!
//! // A pane laid out at `layout` slides in from the edge it split; a close
//! // arriving mid-flight retargets from where it is drawn.
//! let (anim, ms) = glide(ui, pane, layout, edge, layout, Glide::heavy().pin(Pin::Start, Pin::Start));
//! // later, mid-flight:
//! let (anim, ms) = glide(ui, pane, layout, layout, gone, Glide::heavy());
//! ```

use std::array;

use aiden_ui::{
	Document, NodeId,
	anim::{AnimId, Fill, Timing},
	css::{Property, TimingFunction, Transform},
	gfx::Rect,
};

use super::{Keyframe, Pin, SAMPLE_HZ, fling::SpringParams, inset, reveal_frame, timing};

/// How a [`glide`] moves: its spring, the edges its content keeps to, the
/// crop's corner radius and the animation's fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
	/// The spring every edge rides (unit mass).
	pub spring: SpringParams,
	/// Which edge the content keeps to along x and y ([`super::reveal`]).
	pub pin:    (Pin, Pin),
	/// The crop's corner radius (px; 0: square, as for panes).
	pub radius: f32,
	/// The animation's fill (default [`Fill::Forwards`]: it holds where it
	/// landed until the caller lays the node out there).
	pub fill:   Fill,
}

impl Glide {
	/// A glide on `SwiftUI`'s `Spring(duration:bounce:)` (seconds), content
	/// pinned to the start edges, square, filling forwards.
	pub fn new(duration: f64, bounce: f64) -> Self {
		Self {
			spring: SpringParams::from_duration(duration, bounce),
			pin:    (Pin::Start, Pin::Start),
			radius: 0.0,
			fill:   Fill::Forwards,
		}
	}

	/// Smooth: .5 s, no bounce (fills, pills, anything the user didn't throw).
	pub fn smooth() -> Self {
		Self::new(0.5, 0.0)
	}

	/// Snappy: .5 s, bounce .15 (thumbs, toggles, chips).
	pub fn snappy() -> Self {
		Self::new(0.5, 0.15)
	}

	/// Heavy: .42 s, no bounce (Aiden's tab carousel).
	pub fn heavy() -> Self {
		Self::new(0.42, 0.0)
	}

	/// The edges the content keeps to along x and y.
	#[must_use]
	pub const fn pin(mut self, x: Pin, y: Pin) -> Self {
		self.pin = (x, y);
		self
	}

	/// The crop's corner radius (px).
	#[must_use]
	pub const fn radius(mut self, radius: f32) -> Self {
		self.radius = radius;
		self
	}

	/// The animation's fill.
	#[must_use]
	pub const fn fill(mut self, fill: Fill) -> Self {
		self.fill = fill;
		self
	}
}

/// Where a kit motion shows a node at this instant ([`presented`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presented {
	/// The rectangle it shows, in the space its motion was started in.
	pub rect:     Rect,
	/// How fast it changes: x, y, width, height (px/s).
	pub velocity: [f64; 4],
}

/// What a kit motion shows on its node, as a function of its animation's
/// clock.
pub(super) struct Shown {
	/// The animation drawing it: gone (cancelled, ended without fill, node
	/// removed) means nothing kit-driven shows.
	anim: AnimId,
	/// Its path.
	path: Path,
}

/// The rectangle a motion shows over time.
pub(super) enum Path {
	/// `from` to `to` on `timing`'s easing ([`super::reveal`],
	/// [`super::flip`]).
	Eased {
		/// Where it starts.
		from:   Rect,
		/// Where it lands.
		to:     Rect,
		/// Its timing (delay, duration, easing).
		timing: Timing,
	},
	/// `from` to `to` on the 0→1 spring of [`super::spring_frames`]
	/// ([`super::reveal_spring`], [`super::flip_spring`]).
	Unit {
		/// Where it starts.
		from:   Rect,
		/// Where it lands.
		to:     Rect,
		/// The spring.
		spring: SpringParams,
	},
	/// Four independent springs (x, y, w, h) toward `to` from offset `x0`
	/// at velocity `v0` ([`glide`]).
	Edges {
		/// Where it lands.
		to:     Rect,
		/// The start, relative to `to`.
		x0:     [f64; 4],
		/// The start velocity (px/s).
		v0:     [f64; 4],
		/// The spring.
		spring: SpringParams,
	},
}

/// A rectangle as x, y, width, height.
fn comps(r: Rect) -> [f64; 4] {
	[r.x, r.y, r.w, r.h].map(f64::from)
}

/// The rectangle of [`comps`] `c`, sizes kept from going negative.
#[expect(clippy::cast_possible_truncation, reason = "CSS px, back to the rect's f32")]
const fn rect_of(c: [f64; 4]) -> Rect {
	Rect::new(c[0] as f32, c[1] as f32, c[2].max(0.0) as f32, c[3].max(0.0) as f32)
}

impl Path {
	/// The rectangle shown and its velocity (px/s) `t` ms into an animation
	/// lasting `end` ms.
	fn at(&self, t: f64, end: f64) -> ([f64; 4], [f64; 4]) {
		let mix = |a: [f64; 4], b: [f64; 4], e: f64| array::from_fn(|i| a[i] + (b[i] - a[i]) * e);
		match self {
			Self::Eased { from, to, timing } => {
				let eased = |t: f64| {
					if timing.duration <= 0.0 {
						return 1.0;
					}
					#[expect(clippy::cast_possible_truncation, reason = "a progress in 0..1")]
					let p = ((t - timing.delay) / timing.duration).clamp(0.0, 1.0) as f32;
					f64::from(timing.easing.evaluate(p))
				};
				let (a, b) = (comps(*from), comps(*to));
				// The easing's slope over the next millisecond.
				let (e0, e1) = (eased(t), eased(t + 1.0));
				(mix(a, b, e0), array::from_fn(|i| (b[i] - a[i]) * (e1 - e0) * 1000.0))
			},
			Self::Unit { from, to, spring } => {
				if t >= end {
					return (comps(*to), [0.0; 4]);
				}
				let (x, v) = spring.eval(-1.0, 0.0, t / 1000.0);
				let (a, b) = (comps(*from), comps(*to));
				(mix(a, b, 1.0 + x), array::from_fn(|i| (b[i] - a[i]) * v))
			},
			Self::Edges { to, x0, v0, spring } => {
				let b = comps(*to);
				if t >= end {
					return (b, [0.0; 4]);
				}
				let s = t / 1000.0;
				let at: [(f64, f64); 4] = array::from_fn(|i| spring.eval(x0[i], v0[i], s));
				(array::from_fn(|i| b[i] + at[i].0), array::from_fn(|i| at[i].1))
			},
		}
	}
}

/// Records what `anim` shows on `node` for [`presented`].
pub(super) fn record(ui: &mut aiden_ui::Document, node: NodeId, anim: AnimId, path: Path) {
	ui.set_state(node, Shown { anim, path });
}

/// Where a kit motion shows `node` at this instant and how fast it moves.
///
/// Kit motions: [`glide`], [`clip_glide`], [`super::reveal`],
/// [`super::reveal_spring`], [`super::flip`], [`super::flip_spring`]. `None`
/// once its animation is gone (cancelled, ended without a fill, or never
/// started). A motion that ended with a fill shows where it landed, at rest.
pub fn presented(doc: &Document, node: NodeId) -> Option<Presented> {
	let shown = doc.state::<Shown>(node)?;
	let t = doc.anim_current_time(shown.anim)?;
	let end = doc.anim_duration(shown.anim)?;
	let (rect, velocity) = shown.path.at(t, end);
	Some(Presented { rect: rect_of(rect), velocity })
}

/// [`super::reveal`]'s crop alone: `clip-path: inset(… round radius)`
/// cropping a box laid out at `layout` to rectangle `shown`, with no
/// transform (the content stays where it is laid out).
///
/// The active-label clip: stack a copy of a label row styled active
/// (`aria-hidden`, `pointer-events: none`, laid out exactly over the real
/// row) and crop it to the selection fill's rectangle on the fill's own
/// clock, so the label changes color exactly where the fill is, frame by
/// frame. A fill sampled by its own spring (a liquid tab fill) pushes this
/// frame for its lead rectangle at every sample onto the copy, on the same
/// timing; a fill moved by [`glide`] uses [`clip_glide`].
pub fn clip_frame(layout: Rect, shown: Rect, radius: f32) -> Keyframe {
	let top = (shown.y - layout.y).max(0.0);
	let right = (layout.right() - shown.right()).max(0.0);
	let bottom = (layout.bottom() - shown.bottom()).max(0.0);
	let left = (shown.x - layout.x).max(0.0);
	Keyframe::new().set(
		Property::ClipPath,
		inset(
			f64::from(top),
			f64::from(right),
			f64::from(bottom),
			f64::from(left),
			f64::from(radius),
		),
	)
}

/// What a glide draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Draw {
	/// The box shown as the rectangle ([`reveal_frame`]).
	Reveal,
	/// The box cropped to the rectangle in place ([`clip_frame`]).
	Crop,
}

/// Glides `node`, laid out at `layout`, to show rectangle `to`, on
/// `glide`'s spring.
///
/// It starts where the node is drawn now ([`presented`]: a glide, reveal or
/// flip still running on it, sampled with its velocity, then cancelled), or
/// from `from` at rest when no kit motion runs on it. Call it again with a
/// new `to` mid-flight and it turns from where it is, keeping its speed;
/// nothing jumps.
///
/// As in [`super::reveal`], the box keeps its layout: a `transform` places
/// the content (kept to `glide.pin`'s edges) and a `clip-path: inset()`
/// crops it to the rectangle, so a terminal grid inside never reflows
/// mid-flight. A pure slide (the layout, the start and `to` the same size,
/// no size velocity) draws `transform` alone, with no `clip-path`, so a
/// moving pane's lift shadow is not cropped.
///
/// Returns the animation and how long it plays (ms).
pub fn glide(
	doc: &mut Document,
	node: NodeId,
	layout: Rect,
	from: Rect,
	to: Rect,
	glide: Glide,
) -> (AnimId, f64) {
	run(doc, node, layout, (from, to), glide, Draw::Reveal)
}

/// [`glide`] for an active-label copy laid out at `layout` ([`clip_frame`]).
///
/// Only its crop moves, to rectangle `to`, on `glide`'s spring, starting
/// where its crop is drawn now ([`presented`]) or at `from`. Started on the
/// same frame as the fill's [`glide`] with the same spring and rectangles,
/// the two stay frame-exact, through retargets too. Returns the animation
/// and how long it plays (ms).
pub fn clip_glide(
	doc: &mut Document,
	overlay: NodeId,
	layout: Rect,
	from: Rect,
	to: Rect,
	glide: Glide,
) -> (AnimId, f64) {
	run(doc, overlay, layout, (from, to), glide, Draw::Crop)
}

/// [`glide`] and [`clip_glide`].
fn run(
	doc: &mut Document,
	node: NodeId,
	layout: Rect,
	(from, to): (Rect, Rect),
	glide: Glide,
	draw: Draw,
) -> (AnimId, f64) {
	let previous = doc.state::<Shown>(node).map(|s| s.anim);
	let (start, mut v0) = presented(doc, node).map_or((from, [0.0; 4]), |p| (p.rect, p.velocity));
	let full = |r: Rect| (r.w - layout.w).abs() < 0.5 && (r.h - layout.h).abs() < 0.5;
	let slides =
		draw == Draw::Reveal && full(start) && full(to) && v0[2].abs() < 1.0 && v0[3].abs() < 1.0;
	let frame = |r: Rect| match draw {
		Draw::Reveal if slides => Keyframe::new().set(
			Property::Transform,
			Transform::translate(f64::from(r.x - layout.x), f64::from(r.y - layout.y)),
		),
		Draw::Reveal => reveal_frame(layout, r, glide.pin, glide.radius),
		Draw::Crop => clip_frame(layout, r, glide.radius),
	};
	let (a, b) = (comps(start), comps(to));
	let mut x0: [f64; 4] = array::from_fn(|i| a[i] - b[i]);
	if slides {
		x0[2..].fill(0.0);
		v0[2..].fill(0.0);
	}
	let (keys, ms) =
		edge_frames(glide.spring, x0, v0, |x| frame(rect_of(array::from_fn(|i| b[i] + x[i]))));
	let anim = doc.animate(node, keys, timing(ms, TimingFunction::Linear, glide.fill));
	let path = Path::Edges { to, x0, v0, spring: glide.spring };
	if let Some(previous) = previous.filter(|&p| p != anim) {
		doc.anim_cancel(previous);
	}
	record(doc, node, anim, path);
	(anim, ms)
}

/// Samples four springs (offsets `x0`, velocities `v0`, px and px/s) into
/// [`SAMPLE_HZ`] linear keyframes until all settle; `frame_at` builds each
/// from the four offsets, the last exactly at 0. Returns the frames and the
/// duration in ms.
fn edge_frames(
	spring: SpringParams,
	x0: [f64; 4],
	v0: [f64; 4],
	mut frame_at: impl FnMut([f64; 4]) -> Keyframe,
) -> (Vec<Keyframe>, f64) {
	let t_end = (0..4)
		.map(|i| spring.settle_time(x0[i], v0[i], SAMPLE_HZ))
		.fold(0.0, f64::max);
	let dt = 1.0 / SAMPLE_HZ;
	#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "≤ 2 s of frames")]
	let n = (t_end / dt).ceil().max(1.0) as usize;
	let mut out = Vec::with_capacity(n + 1);
	for step in 0..n {
		#[expect(clippy::cast_precision_loss, reason = "small frame counts")]
		let t = step as f64 * dt;
		out.push(frame_at(array::from_fn(|i| spring.eval(x0[i], v0[i], t).0)));
	}
	out.push(frame_at([0.0; 4]));
	#[expect(clippy::cast_precision_loss, reason = "small frame counts")]
	let ms = n as f64 * dt * 1000.0;
	(out, ms)
}

#[cfg(test)]
mod tests {
	use aiden_ui::Tag;

	use super::*;

	fn node() -> (Document, NodeId) {
		let mut doc = Document::new();
		let node = doc.create(Tag::Div);
		let body = doc.body();
		doc.append(body, node);
		doc.update(0.0);
		(doc, node)
	}

	/// A glide interrupted mid-flight starts the new one where it was drawn,
	/// moving as it was: no jump in place or speed.
	#[test]
	fn a_retarget_starts_from_the_presented_rect_and_velocity() {
		let (mut ui, pane) = node();
		let layout = Rect::new(0.0, 0.0, 400.0, 300.0);
		let edge = Rect::new(400.0, 0.0, 0.0, 300.0);
		glide(&mut ui, pane, layout, edge, layout, Glide::heavy());
		ui.update(60.0);
		let mid = presented(&ui, pane).unwrap();
		assert!(mid.rect.x > 0.0 && mid.rect.x < 400.0, "{mid:?}");
		assert!(mid.velocity[0] < 0.0, "moving left: {mid:?}");
		let gone = Rect::new(400.0, 0.0, 0.0, 300.0);
		glide(&mut ui, pane, layout, layout, gone, Glide::heavy());
		let turned = presented(&ui, pane).unwrap();
		assert!((turned.rect.x - mid.rect.x).abs() < 0.01, "{turned:?} vs {mid:?}");
		assert!((turned.velocity[0] - mid.velocity[0]).abs() < 0.01);
	}

	/// The same size throughout: a slide keeps its size (only x and y
	/// spring), and its sampled frames end exactly on the target.
	#[test]
	fn a_pure_slide_moves_only_its_origin() {
		let (mut ui, pane) = node();
		let layout = Rect::new(0.0, 0.0, 400.0, 300.0);
		glide(&mut ui, pane, layout, Rect::new(-200.0, 0.0, 400.0, 300.0), layout, Glide::heavy());
		ui.update(40.0);
		let mid = presented(&ui, pane).unwrap();
		assert!(mid.rect.x < 0.0 && mid.rect.x > -200.0, "{mid:?}");
		assert_eq!((mid.rect.w, mid.rect.h), (400.0, 300.0));
		assert_eq!((mid.velocity[2], mid.velocity[3]), (0.0, 0.0));
		let mut last = None;
		edge_frames(Glide::heavy().spring, [-200.0, 0.0, 0.0, 0.0], [0.0; 4], |x| {
			last = Some(x);
			Keyframe::new()
		});
		assert_eq!(last, Some([0.0; 4]));
	}

	#[test]
	fn clip_frame_crops_in_place() {
		let spec =
			clip_frame(Rect::new(0.0, 0.0, 300.0, 28.0), Rect::new(100.0, 2.0, 80.0, 24.0), 7.0);
		assert_eq!(spec.props[0].property, Property::ClipPath);
		assert_eq!(
			spec.props[0].value,
			aiden_ui::css::DeclValue::Value(inset(2.0, 120.0, 2.0, 100.0, 7.0))
		);
	}
}
