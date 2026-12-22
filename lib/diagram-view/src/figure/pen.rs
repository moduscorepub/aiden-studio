//! A streamed figure drawn on shape by shape ([`SvgReveal`]) instead of
//! appearing in jumps as drawings land.
//!
//! Shapes are drawn one after another in paint order. A shape drawn with
//! none waiting after it takes the stream's pace: about as long as the
//! stream took to write the shapes before it, so the drawing keeps up with
//! the stream without pausing. Once the next one is ready, the shape under
//! way finishes within [`HANDOFF`] and the next starts; a backlog (a figure
//! first seen halfway, a drawing bringing several shapes) drains within
//! [`CATCH_UP`].
//!
//! Each shape eases out: off at an even speed, settling as it completes.
//! Hurrying a shape keeps its progress and speed where they are and only
//! brings its end closer, so no hand-off jumps.

use aiden_media::SvgReveal;

/// Longest a shape keeps drawing once the next one is ready, in ms.
const HANDOFF: f64 = 100.0;

/// Longest a backlog of shapes takes to draw, in ms.
const CATCH_UP: f64 = 600.0;

/// A shape's time with none waiting until the stream shows its pace, in ms.
const PACE: f64 = 250.0;

/// Shortest and longest time a shape with none waiting takes, in ms.
const PACE_RANGE: (f64, f64) = (80.0, 1000.0);

/// How far a streamed figure's drawing is drawn on, kept with its figure.
#[derive(Debug)]
pub struct Pen {
	/// Shapes in the drawing shown.
	known:   usize,
	/// Shapes drawn whole.
	drawn:   usize,
	/// The shape under way.
	stroke:  Option<Stroke>,
	/// When shapes last arrived (document ms); `None` before any drawing.
	arrived: Option<f64>,
	/// The stream's time per shape, in ms.
	pace:    f64,
	/// A shape's time while others wait, set as the backlog arrives, in ms.
	step:    f64,
}

impl Pen {
	/// Nothing drawn, nothing shown yet.
	pub const fn new() -> Self {
		Self { known: 0, drawn: 0, stroke: None, arrived: None, pace: PACE, step: HANDOFF }
	}

	/// Takes the drawing shown from `now` on, of `shapes` shapes: those it
	/// adds are drawn on after the rest, and the stream's pace is sampled
	/// from how long they took to arrive.
	pub fn arrive(&mut self, shapes: usize, now: f64) {
		self.at(now);
		if shapes < self.known {
			// Shapes went (the source was rewritten): what is gone is not
			// drawn on.
			if self.drawn >= shapes {
				self.drawn = shapes;
				self.stroke = None;
			}
			self.known = shapes;
			return;
		}
		let added = shapes - self.known;
		match self.arrived {
			Some(last) if added > 0 => {
				let sample = (now - last) / added as f64;
				self.pace = f64::midpoint(self.pace, sample).clamp(PACE_RANGE.0, PACE_RANGE.1);
			},
			Some(_) => return,
			None => {},
		}
		self.arrived = Some(now);
		self.known = shapes;
		if self.known - self.drawn > 1 {
			self.step = (CATCH_UP / (self.known - self.drawn) as f64).min(HANDOFF);
			if let Some(stroke) = &mut self.stroke {
				stroke.hasten(now, now + self.step);
			}
		}
		// A pen at rest starts on the new shapes as they arrive.
		self.at(now);
	}

	/// Draws every shape it has whole at once: a capture shows the drawing
	/// as it settles. Returns whether any was still to draw.
	pub const fn finish(&mut self) -> bool {
		let left = self.drawn < self.known;
		self.drawn = self.known;
		self.stroke = None;
		left
	}

	/// How far the drawing is drawn at `now`; `None` once every shape it has
	/// is whole (nothing left to animate).
	pub fn at(&mut self, now: f64) -> Option<SvgReveal> {
		let mut start = now;
		while self.drawn < self.known {
			let ms = if self.known - self.drawn > 1 {
				self.pace.min(self.step)
			} else {
				self.pace
			};
			let stroke = *self.stroke.get_or_insert_with(|| Stroke::new(start, ms));
			if now < stroke.to {
				let (progress, _) = stroke.at(now);
				return Some(SvgReveal { drawn: self.drawn, progress: progress as f32 });
			}
			// Done: the next shape starts where it ended.
			self.drawn += 1;
			self.stroke = None;
			start = stroke.to;
		}
		None
	}
}

/// One shape being drawn: its progress (0–1) as a cubic Hermite curve from
/// progress `p` at rate `v` (per ms) at time `from` to 1, at rest, at `to`.
#[derive(Clone, Copy, Debug)]
struct Stroke {
	/// When the curve starts (document ms).
	from: f64,
	/// When the shape is whole.
	to:   f64,
	/// Progress at `from`.
	p:    f64,
	/// Rate at `from`, per ms.
	v:    f64,
}

impl Stroke {
	/// A shape drawn from `at` over `ms`: off at the even rate, settling at
	/// the end (`s + s² − s³` over the normalized time `s`).
	fn new(at: f64, ms: f64) -> Self {
		Self { from: at, to: at + ms, p: 0.0, v: 1.0 / ms }
	}

	/// Progress and rate at `now`.
	fn at(&self, now: f64) -> (f64, f64) {
		let span = self.to - self.from;
		if now >= self.to || span <= 0.0 {
			return (1.0, 0.0);
		}
		let s = ((now - self.from) / span).max(0.0);
		let (s2, s3) = (s * s, s * s * s);
		// Start slope in normalized time.
		let m = self.v * span;
		let p =
			(2.0 * s3 - 3.0 * s2 + 1.0) * self.p + (s3 - 2.0 * s2 + s) * m + (3.0 * s2 - 2.0 * s3);
		let dp =
			(6.0 * s2 - 6.0 * s) * self.p + (3.0 * s2 - 4.0 * s + 1.0) * m + (6.0 * s - 6.0 * s2);
		(p.clamp(0.0, 1.0), dp / span)
	}

	/// Brings its end to `to` (from `now` on) when that is sooner, carrying
	/// on from its progress and rate at `now`.
	fn hasten(&mut self, now: f64, to: f64) {
		if to >= self.to || to <= now {
			return;
		}
		let (p, v) = self.at(now);
		// Past three times the even rate over what is left, the curve would
		// overshoot whole before settling.
		let v = v.min(3.0 * (1.0 - p) / (to - now));
		*self = Self { from: now, to, p, v };
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The shape under way and its progress.
	fn drawing(pen: &mut Pen, now: f64) -> Option<(usize, f32)> {
		pen.at(now).map(|r| (r.drawn, r.progress))
	}

	#[test]
	fn a_shape_alone_draws_at_the_streams_pace() {
		let mut pen = Pen::new();
		pen.arrive(0, 0.0);
		pen.arrive(1, 400.0);
		// The shape took 400 ms to arrive: its pace runs between the default
		// and that.
		let pace = f64::midpoint(PACE, 400.0);
		let (shape, early) = drawing(&mut pen, 400.0 + pace / 4.0).expect("under way");
		assert_eq!(shape, 0);
		assert!(early > 0.2 && early < 0.5, "{early}");
		assert!(drawing(&mut pen, 400.0 + pace - 1.0).is_some(), "still drawing");
		assert_eq!(drawing(&mut pen, 400.0 + pace), None, "whole at its pace");
	}

	#[test]
	fn the_next_shape_hands_off_within_the_limit_without_jumping() {
		let mut pen = Pen::new();
		pen.arrive(0, 0.0);
		pen.arrive(1, 900.0);
		let before = drawing(&mut pen, 1000.0).expect("under way").1;
		pen.arrive(2, 1000.0);
		let after = drawing(&mut pen, 1000.0).expect("under way").1;
		assert!((after - before).abs() < 1e-6, "hurrying keeps its progress");
		let (shape, sooner) = drawing(&mut pen, 1010.0).expect("under way");
		assert_eq!(shape, 0);
		assert!(sooner > after, "and goes on");
		assert_eq!(drawing(&mut pen, 1000.0 + HANDOFF).map(|(s, _)| s), Some(1), "the next started");
	}

	#[test]
	fn hurrying_never_overshoots_or_goes_back() {
		let mut pen = Pen::new();
		pen.arrive(0, 0.0);
		pen.arrive(1, 1000.0);
		let mut last = 0.0;
		for t in (1000..1600).step_by(4) {
			if t == 1300 {
				pen.arrive(2, f64::from(t));
			}
			let Some((0, progress)) = drawing(&mut pen, f64::from(t)) else {
				break;
			};
			assert!(progress >= last && progress <= 1.0, "{last} → {progress} at {t}");
			last = progress;
		}
	}

	#[test]
	fn a_backlog_drains_within_the_catch_up_time() {
		let mut pen = Pen::new();
		pen.arrive(40, 0.0);
		let Some((first, _)) = drawing(&mut pen, 0.0) else {
			panic!("drawing on")
		};
		assert_eq!(first, 0, "from the first shape");
		// Every shape but the last has a successor waiting; the last takes
		// the pace.
		assert_eq!(drawing(&mut pen, CATCH_UP).map(|(s, _)| s), Some(39));
		assert_eq!(drawing(&mut pen, CATCH_UP + PACE), None);
	}

	#[test]
	fn the_same_shapes_again_change_nothing() {
		let mut pen = Pen::new();
		pen.arrive(0, 0.0);
		pen.arrive(2, 300.0);
		let at = drawing(&mut pen, 350.0);
		// A theme switch: the same shapes in new colors.
		pen.arrive(2, 350.0);
		assert_eq!(drawing(&mut pen, 350.0), at);
	}
}
