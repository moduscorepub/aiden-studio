//! The stroke being drawn: samples in, the wet outline and the finished
//! [`Ink`] out.
//!
//! The wet outline is cut into chunks of [`CHUNK`] stroke points that are
//! outlined once, when the stroke has grown [`TAIL`] points past them, and
//! then shared unchanged (`Arc`) with the overlay; only the live tail is
//! outlined per frame. Input streamlining and the outline walk run
//! incrementally across chunks (each chunk resumes the walk's state), so the
//! chunks follow the same line, width and pressure as the finished stroke's
//! outline; consecutive chunks share [`OVERLAP`] points and both end in
//! round caps, so their union has no seam.

use std::{f64::consts::PI, sync::Arc};

use aiden_math::{DAffine2, DVec2};

use super::{
	freehand::{self, END_NOISE_THRESHOLD, Opts, Rails, Streamline, StrokePoint},
	presets::{Brush, Input, Params, PenPressure, nominal, params},
};
use crate::{
	geom::Path,
	model::{Color, Ink, InkPoint, Pen, Pressure},
	overlay::Wet,
	recognize::{Hold, HoldState},
};

/// Samples closer than this (screen px) merge into the previous one.
const MERGE_DISTANCE_PX: f64 = 0.75;
/// At most this many predicted samples extend the wet stroke.
const MAX_PREDICTED: usize = 3;
/// A predicted sample farther than this many median segments from the last
/// one is the predictor overshooting, not a continuation.
const PREDICTED_MAX_SEGMENT_RATIO: f64 = 2.5;
/// Fraction of a predicted sample's sideways offset that survives (the
/// predictor amplifies hand tremor across the stroke).
const PREDICTED_PERP_DAMPING: f64 = 0.25;
/// Segments the median cadence is taken over.
const MEDIAN_WINDOW: usize = 8;
/// A last point turning back at least this sharply...
const SPIKE_MIN_REVERSAL: f64 = 130.0 * PI / 180.0;
/// ...over at most this many median segments is a lift-off flick.
const SPIKE_MAX_SEGMENT_RATIO: f64 = 0.5;
/// Straight segments snap to multiples of this angle.
const STRAIGHT_STEP: f64 = PI / 12.0;
/// Stroke points per baked chunk.
const CHUNK: usize = 64;
/// Stroke points always left to the live tail beyond the last chunk.
const TAIL: usize = 32;
/// Stroke points consecutive chunks share.
const OVERLAP: usize = 3;
/// The pen counts as having come back around its start once it is this
/// many sizes from where it touched down.
const CLOSE_SIZES: f64 = 1.0;

/// One pointer sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
	/// Page position.
	pub pos:      DVec2,
	/// Reported pressure, `0..=1` (whatever the device reports when it has
	/// none; simulated strokes ignore it).
	pub pressure: f32,
	/// Event time, ms (any monotonic clock).
	pub time_ms:  f64,
}

/// A stroke being drawn with the pen or highlighter.
///
/// Feed it real samples ([`push`](Self::push), or
/// [`push_straight`](Self::push_straight) while the straight-line modifier is
/// held) and the platform's predicted samples ([`predict`](Self::predict));
/// draw [`wet`](Self::wet) each frame, tick [`hold`](Self::hold) for
/// hold-to-snap, and [`finish`](Self::finish) on release.
#[derive(Clone, Debug)]
pub struct Drawing {
	params:           Params,
	opts:             Opts,
	pen:              Pen,
	color:            Color,
	/// Page position of the local origin (the first sample).
	origin:           Option<DVec2>,
	/// Committed samples, local.
	points:           Vec<InkPoint>,
	pressure:         PenPressure,
	/// The last real sample, page (merged ones too): pressure changes are
	/// limited by the distance from it.
	last:             Option<DVec2>,
	/// Predicted samples after `points`, local; replaced by the next real
	/// sample.
	predicted:        Vec<InkPoint>,
	/// A predicted sample was refused; later ones extrapolate from it.
	predicted_closed: bool,
	/// The straight segment's anchor (an index into `points`) while the
	/// straight-line modifier is held.
	straight:         Option<usize>,
	free_angle:       bool,
	hold:             Hold,
	/// Streamline state after `points[..processed]`.
	line:             Option<Streamline>,
	/// Committed samples streamlined so far: all but the last, which is the
	/// stroke's anchored end and still moves.
	processed:        usize,
	/// Stroke points of `points[..processed]`.
	stroke:           Vec<StrokePoint>,
	chunks:           Vec<Arc<Path>>,
	/// The stroke point the next chunk (or the tail) starts at.
	next:             usize,
	/// The outline walk's state before `stroke[next]`, once a chunk is
	/// baked.
	rails:            Option<Rails>,
}

impl Drawing {
	/// A stroke drawn with `input` and `pen` (with `brush`, for the pen) at
	/// the chosen `size` (see [`params`](super::params)) in `color`.
	#[must_use]
	pub fn new(input: Input, pen: Pen, brush: Brush, size: f32, color: Color) -> Self {
		let params = params(input, pen, brush, size);
		Self {
			params,
			opts: Opts::new(
				params.size,
				params.thinning,
				params.smoothing,
				params.streamline,
				params.pressure,
				params.easing,
				params.nib,
			),
			pen,
			color,
			origin: None,
			points: Vec::new(),
			pressure: PenPressure::default(),
			last: None,
			predicted: Vec::new(),
			predicted_closed: false,
			straight: None,
			free_angle: false,
			hold: Hold::default(),
			line: None,
			processed: 0,
			stroke: Vec::new(),
			chunks: Vec::new(),
			next: 0,
			rails: None,
		}
	}

	/// The stroke's outline options.
	#[must_use]
	pub const fn params(&self) -> Params {
		self.params
	}

	/// Number of committed samples.
	#[must_use]
	pub const fn len(&self) -> usize {
		self.points.len()
	}

	/// Whether no sample arrived yet.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.points.is_empty()
	}

	/// The committed samples, page space.
	pub fn points(&self) -> impl ExactSizeIterator<Item = DVec2> + '_ {
		let origin = self.origin.unwrap_or_default();
		self.points.iter().map(move |p| origin + pos(*p))
	}

	/// The last committed sample, page space.
	#[must_use]
	pub fn tip(&self) -> Option<DVec2> {
		Some(self.origin? + pos(*self.points.last()?))
	}

	/// A real sample at `zoom` (samples closer than 0.75 screen px to the
	/// last one merge into it, keeping the stronger pressure). Drops the
	/// predicted samples and ends a straight segment.
	pub fn push(&mut self, sample: Sample, zoom: f64) {
		self.clear_predicted();
		self.straight = None;
		let pressure = self.commit_pressure(sample);
		let point = self.local(sample.pos, pressure);
		match self.points.last_mut() {
			Some(last) if *last == point => {},
			Some(last) if pos(*last).distance(pos(point)) < MERGE_DISTANCE_PX / zoom => {
				last.pressure = last.pressure.max(point.pressure);
			},
			_ => {
				self.points.push(point);
				self.catch_up();
			},
		}
		self.track(sample.time_ms, zoom);
	}

	/// A real sample while the straight-line modifier is held: the stroke
	/// ends in one straight segment from the anchor (the last sample when
	/// the modifier went down, the first when it was down from the start)
	/// to the sample, snapped to 15° steps unless `free_angle`.
	pub fn push_straight(&mut self, sample: Sample, free_angle: bool, zoom: f64) {
		self.clear_predicted();
		self.free_angle = free_angle;
		let pressure = self.commit_pressure(sample);
		let point = self.local(sample.pos, pressure);
		let Some(last) = self.points.len().checked_sub(1) else {
			self.points.push(point);
			self.straight = Some(0);
			self.track(sample.time_ms, zoom);
			return;
		};
		let index = self.straight.unwrap_or(last).min(last);
		self.straight = Some(index);
		let anchor = self.points[index];
		let end = snap_straight(pos(anchor), pos(point), free_angle);
		let end = ink_point(end, pressure);
		self.truncate(index + 1);
		if end != anchor {
			self.points.push(end);
		}
		self.catch_up();
		self.track(sample.time_ms, zoom);
	}

	/// A predicted sample: drawn wet until the next real sample, never
	/// committed. At most three; one that overshoots the stroke's recent
	/// cadence or leaves a 45° cone around its direction is refused along
	/// with the rest of the batch, and the sideways part of the others is
	/// damped.
	pub fn predict(&mut self, sample: Sample) {
		let (Some(origin), Some(&committed)) = (self.origin, self.points.last()) else {
			return;
		};
		if self.predicted_closed || self.predicted.len() >= MAX_PREDICTED {
			return;
		}
		let pressure = match self.params.pressure {
			Pressure::Real => self
				.pressure
				.predict(sample.pressure, self.step(sample.pos)),
			Pressure::Simulated => 0.5,
		};
		let last = self.predicted.last().copied().unwrap_or(committed);
		let at = sample.pos - origin;
		if let Some(index) = self.straight {
			let anchor = pos(self.points[index.min(self.points.len() - 1)]);
			let point = ink_point(snap_straight(anchor, at, self.free_angle), pressure);
			if point != last {
				self.predicted.push(point);
			}
			return;
		}
		let point = ink_point(at, pressure);
		if point == last {
			return;
		}
		let from = pos(last);
		let max_segment = median_segment(&self.points) * PREDICTED_MAX_SEGMENT_RATIO;
		if max_segment > 0.0 && from.distance(at) > max_segment {
			self.predicted_closed = true;
			return;
		}
		let point = match recent_direction(&self.points) {
			Some(dir) => {
				let delta = at - from;
				let along = delta.dot(dir);
				let across = dir.perp_dot(delta);
				if along <= 0.0 || across.abs() > along {
					self.predicted_closed = true;
					return;
				}
				ink_point(from + dir * along + dir.perp() * across * PREDICTED_PERP_DAMPING, pressure)
			},
			None => point,
		};
		self.predicted.push(point);
	}

	/// Advances the hold-to-snap clock to `time_ms` at `zoom`. The
	/// highlighter never snaps.
	pub fn hold(&mut self, time_ms: f64, zoom: f64) -> HoldState {
		match (self.pen, self.tip()) {
			(Pen::Ink, Some(tip)) => self.hold.feed(tip, time_ms, zoom, self.points.len()),
			_ => HoldState::Idle,
		}
	}

	/// The wet stroke to draw this frame; `None` before the first sample.
	/// Costs the tail only: the chunks are shared, outlined once.
	///
	/// A scribble is drawn as its disc only once the pen has closed on it: a
	/// stroke that has merely curved would otherwise show a dot as wide as its
	/// box for as long as it stays within the scribble's few sizes, then drop
	/// it as the stroke grows.
	#[must_use]
	pub fn wet(&self) -> Option<Wet> {
		let origin = self.origin?;
		let all = self.points.iter().chain(&self.predicted).copied();
		let scribble = if self.pen == Pen::Ink {
			freehand::scribble(all.clone(), &self.opts)
		} else {
			None
		};
		let (chunks, tail) = if let Some(scribble) = scribble.filter(|_| self.closed()) {
			// What the finished stroke draws, once the pen has closed the
			// shape a disc would cover: a disc (whatever was baked).
			let pressure = f64::from(nominal(self.params.pressure));
			(Vec::new(), freehand::smooth(&freehand::disc(scribble, pressure, &self.opts)))
		} else if let Some(rails) = self.rails {
			(self.chunks.clone(), self.tail(rails))
		} else {
			let points = freehand::stroke_points(&all.collect::<Vec<_>>(), &self.opts);
			(Vec::new(), freehand::smooth(&freehand::outline_points(&points, &self.opts)))
		};
		Some(Wet {
			transform: DAffine2::from_translation(origin),
			color: self.color,
			pen: self.pen,
			chunks,
			tail,
		})
	}

	/// Whether the samples end within [`CLOSE_SIZES`] sizes of where they
	/// began: the shape a scribble's disc covers has been drawn.
	///
	/// A stroke that has only curved — the hook a hand makes landing, a
	/// half-drawn loop — reads as a scribble long before it is one, and the
	/// disc reaches from the samples' center to the farthest of them: several
	/// times the line's width.
	fn closed(&self) -> bool {
		let (Some(first), Some(last)) =
			(self.points.first(), self.predicted.last().or_else(|| self.points.last()))
		else {
			return false;
		};
		pos(*first).distance(pos(*last)) <= f64::from(self.params.size) * CLOSE_SIZES
	}

	/// The finished stroke: the page position of its local origin and the
	/// ink, its points rebased to their top-left corner. A trailing lift-off
	/// flick is trimmed unless the stroke ends in a straight segment. A tap
	/// is a one-point dot; `None` when nothing was drawn.
	#[must_use]
	pub fn finish(mut self) -> Option<(DVec2, Ink)> {
		let origin = self.origin?;
		if self.straight.is_none() {
			trim_trailing_spike(&mut self.points);
		}
		let (x, y) = self
			.points
			.iter()
			.fold((f32::INFINITY, f32::INFINITY), |(x, y), p| (x.min(p.x), y.min(p.y)));
		if self.points.is_empty() {
			return None;
		}
		let points: Arc<[InkPoint]> = self
			.points
			.iter()
			.map(|p| InkPoint { x: p.x - x, y: p.y - y, pressure: p.pressure })
			.collect();
		let corner = origin + DVec2::new(f64::from(x), f64::from(y));
		Some((corner, self.params.ink(self.pen, self.color, points)))
	}

	fn commit_pressure(&mut self, sample: Sample) -> f32 {
		let step = self.step(sample.pos);
		self.last = Some(sample.pos);
		match self.params.pressure {
			Pressure::Real => self.pressure.commit(sample.pressure, step),
			Pressure::Simulated => 0.5,
		}
	}

	/// The distance from the last real sample to `page`, in stroke sizes.
	fn step(&self, page: DVec2) -> f32 {
		self
			.last
			.map_or_default(|last| (last.distance(page) / f64::from(self.params.size)) as f32)
	}

	/// `page` as a local point, the first one fixing the local origin.
	fn local(&mut self, page: DVec2, pressure: f32) -> InkPoint {
		ink_point(page - *self.origin.get_or_insert(page), pressure)
	}

	fn clear_predicted(&mut self) {
		self.predicted.clear();
		self.predicted_closed = false;
	}

	fn track(&mut self, time_ms: f64, zoom: f64) {
		if let Some(tip) = self.tip() {
			// Only resets the clock on movement; firing is `hold`'s.
			let _ = self.hold.feed(tip, time_ms, zoom, self.points.len());
		}
	}

	/// Streamlines every committed sample but the last, baking chunks as
	/// they fill.
	fn catch_up(&mut self) {
		while self.processed + 1 < self.points.len() {
			let p = self.points[self.processed];
			match &mut self.line {
				None => {
					let (line, first) = Streamline::start(pos(p), p.pressure, &self.opts);
					self.line = Some(line);
					self.stroke.push(first);
				},
				Some(line) => {
					for sp in line.step(pos(p), p.pressure, false) {
						freehand::push_point(&mut self.stroke, sp);
						self.bake();
					}
				},
			}
			self.processed += 1;
		}
	}

	/// Drops committed samples past `len`, restarting the outline when
	/// streamlined ones go.
	fn truncate(&mut self, len: usize) {
		self.points.truncate(len);
		if self.processed + 1 > len {
			self.line = None;
			self.processed = 0;
			self.stroke.clear();
			self.chunks.clear();
			self.next = 0;
			self.rails = None;
			self.catch_up();
		}
	}

	/// Outlines every chunk that has [`TAIL`] stroke points (and some
	/// length) after it.
	fn bake(&mut self) {
		let (mut left, mut right, mut out) = (Vec::new(), Vec::new(), Vec::new());
		loop {
			let (a, b) = (self.next, self.next + CHUNK - 1);
			let n = self.stroke.len();
			let total = self.stroke[n - 1].running;
			if b + TAIL >= n || total - self.stroke[b].running < 2.0 * END_NOISE_THRESHOLD {
				return;
			}
			let mut rails = self
				.rails
				.unwrap_or_else(|| Rails::start(&self.stroke, &self.opts));
			rails.begin();
			// The very first points save their rail points as the library
			// does; a resumed chunk saves its first.
			let force = if a == 0 { 2 } else { a + 1 };
			let resume_at = b + 1 - OVERLAP;
			left.clear();
			right.clear();
			out.clear();
			let (stroke, opts) = (&self.stroke, &self.opts);
			rails.walk(stroke, a..resume_at, None, total, force, opts, &mut left, &mut right);
			let resume = rails;
			rails.walk(stroke, resume_at..b + 1, None, total, force, opts, &mut left, &mut right);
			freehand::assemble(stroke, a, b, &rails, opts, &left, &right, &mut out);
			self.chunks.push(Arc::new(freehand::smooth(&out)));
			self.rails = Some(resume);
			self.next = resume_at;
		}
	}

	/// The outline from the last chunk's overlap to the end, predicted
	/// samples included.
	fn tail(&self, mut rails: Rails) -> Path {
		rails.begin();
		let mut points = self.stroke[self.next..].to_vec();
		let mut line = self.line.expect("a baked stroke has streamlined points");
		let rest = &self.points[self.processed..];
		let count = rest.len() + self.predicted.len();
		for (i, p) in rest.iter().chain(&self.predicted).enumerate() {
			for sp in line.step(pos(*p), p.pressure, i + 1 == count) {
				points.push(sp);
			}
		}
		let last = points.len() - 1;
		let total = points[last].running;
		let (mut left, mut right, mut out) = (Vec::new(), Vec::new(), Vec::new());
		rails.walk(&points, 0..points.len(), Some(last), total, 1, &self.opts, &mut left, &mut right);
		freehand::assemble(&points, 0, last, &rails, &self.opts, &left, &right, &mut out);
		freehand::smooth(&out)
	}
}

fn pos(p: InkPoint) -> DVec2 {
	DVec2::new(f64::from(p.x), f64::from(p.y))
}

const fn ink_point(p: DVec2, pressure: f32) -> InkPoint {
	InkPoint { x: p.x as f32, y: p.y as f32, pressure }
}

/// The straight segment's end: `end` turned to the nearest 15° step around
/// `anchor`, keeping its length, unless `free_angle`.
fn snap_straight(anchor: DVec2, end: DVec2, free_angle: bool) -> DVec2 {
	let d = end - anchor;
	let length = d.length();
	if length == 0.0 {
		return anchor;
	}
	if free_angle {
		return end;
	}
	let angle = (d.y.atan2(d.x) / STRAIGHT_STEP).round() * STRAIGHT_STEP;
	anchor + DVec2::from_angle(angle) * length
}

/// The median length of the last few segments (median, so one jump does
/// not move it).
fn median_segment(points: &[InkPoint]) -> f64 {
	if points.len() < 2 {
		return 0.0;
	}
	let start = points.len().saturating_sub(MEDIAN_WINDOW).max(1);
	let mut lengths: Vec<f64> = points[start - 1..]
		.array_windows()
		.map(|&[a, b]| pos(a).distance(pos(b)))
		.collect();
	lengths.sort_by(f64::total_cmp);
	let mid = lengths.len() / 2;
	if lengths.len().is_multiple_of(2) {
		f64::midpoint(lengths[mid - 1], lengths[mid])
	} else {
		lengths[mid]
	}
}

/// The direction of the last few samples; `None` while they span less
/// than 2 units.
fn recent_direction(points: &[InkPoint]) -> Option<DVec2> {
	let n = points.len();
	if n < 2 {
		return None;
	}
	let span = pos(points[n - 1]) - pos(points[n.saturating_sub(4)]);
	(span.length() >= 2.0).then(|| span.normalize())
}

/// Drops a last point that turns sharply back over a short distance: the
/// flick of a lifting pen (or a prediction that slipped into the commit).
fn trim_trailing_spike(points: &mut Vec<InkPoint>) {
	let [.., before, prev, tip] = points[..] else {
		return;
	};
	let (incoming, outgoing) = (pos(prev) - pos(before), pos(tip) - pos(prev));
	let (in_len, out_len) = (incoming.length(), outgoing.length());
	if in_len == 0.0 || out_len == 0.0 {
		return;
	}
	let angle = (incoming.dot(outgoing) / (in_len * out_len))
		.clamp(-1.0, 1.0)
		.acos();
	if angle < SPIKE_MIN_REVERSAL {
		return;
	}
	let reference = median_segment(points);
	if reference > 0.0 && out_len > reference * SPIKE_MAX_SEGMENT_RATIO {
		return;
	}
	points.pop();
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::Swatch;

	fn sample(x: f64, y: f64, pressure: f32) -> Sample {
		Sample { pos: DVec2::new(x, y), pressure, time_ms: 0.0 }
	}

	fn drawing(input: Input) -> Drawing {
		Drawing::new(input, Pen::Ink, Brush::Pen, 4.0, Color::Swatch(Swatch::INK))
	}

	/// A rightward stroke at a 5-unit cadence ending at (45, 0).
	fn rightward() -> Drawing {
		let mut d = drawing(Input::Mouse);
		for i in 0..10 {
			d.push(sample(f64::from(i) * 5.0, 0.0, 0.5), 1.0);
		}
		d
	}

	fn predicted(d: &Drawing) -> Vec<DVec2> {
		d.predicted
			.iter()
			.map(|&p| d.origin.unwrap() + pos(p))
			.collect()
	}

	#[test]
	fn near_samples_merge_keeping_the_stronger_pressure() {
		let mut d = drawing(Input::Pen);
		d.push(sample(10.0, 10.0, 0.2), 1.0);
		d.push(sample(10.4, 10.0, 1.0), 1.0);
		assert_eq!(d.len(), 1, "0.4 screen px merges");
		// The second sample's smoothed pressure is the stronger: it stays.
		let mut smooth = PenPressure::default();
		let (first, second) = (smooth.commit(0.2, 0.0), smooth.commit(1.0, 0.1));
		assert!(second > first);
		assert!((d.points[0].pressure - second).abs() < 1e-6);
		assert_eq!(d.tip(), Some(DVec2::new(10.0, 10.0)), "the merged sample stays put");
		// The same distance is 1.6 screen px at zoom 4.
		d.push(sample(10.4, 10.0, 1.0), 4.0);
		assert_eq!(d.len(), 2);
		assert!(d.tip().unwrap().distance(DVec2::new(10.4, 10.0)) < 1e-6);
	}

	#[test]
	fn pen_samples_store_curved_smoothed_pressure() {
		let mut d = drawing(Input::Pen);
		let mut expected = PenPressure::default();
		for (i, raw) in [0.1, 0.9, 0.9, 0.3].into_iter().enumerate() {
			d.push(sample(f64::from(i as u32) * 10.0, 0.0, raw), 1.0);
			// Samples 10 apart are 2.5 sizes apart at size 4.
			let step = if i == 0 { 0.0 } else { 2.5 };
			assert_eq!(d.points[i].pressure, expected.commit(raw, step));
		}
		let mut mouse = drawing(Input::Mouse);
		mouse.push(sample(0.0, 0.0, 0.9), 1.0);
		assert_eq!(mouse.points[0].pressure, 0.5, "simulated strokes store half pressure");
	}

	#[test]
	fn predicted_samples_are_capped_and_replaced_by_real_ones() {
		let mut d = rightward();
		for i in 1..=5 {
			d.predict(sample(45.0 + f64::from(i) * 5.0, 0.0, 0.5));
		}
		assert_eq!(predicted(&d).len(), 3);
		d.push(sample(50.0, 0.0, 0.5), 1.0);
		assert!(d.predicted.is_empty());
		d.predict(sample(55.0, 0.0, 0.5));
		let (_, ink) = d.finish().unwrap();
		assert_eq!(ink.points.len(), 11, "predictions never commit");
	}

	#[test]
	fn predicted_overshoot_closes_the_batch() {
		let mut d = rightward();
		d.predict(sample(50.0, 0.0, 0.5));
		// 13 units past the last one: more than 2.5 median segments.
		d.predict(sample(63.0, 0.0, 0.5));
		d.predict(sample(65.0, 0.0, 0.5));
		assert_eq!(predicted(&d), [DVec2::new(50.0, 0.0)]);
	}

	#[test]
	fn predicted_samples_stay_in_a_forward_cone_with_damped_drift() {
		let mut d = rightward();
		d.predict(sample(49.0, 2.0, 0.5));
		let first = predicted(&d)[0];
		assert!((first.x - 49.0).abs() < 1e-5 && (first.y - 0.5).abs() < 1e-5, "{first}");
		// Sideways more than forward: refused, and the batch closes.
		d.predict(sample(50.0, 7.0, 0.5));
		d.predict(sample(54.0, 0.5, 0.5));
		assert_eq!(predicted(&d).len(), 1);
		// Backwards is refused too.
		let mut d = rightward();
		d.predict(sample(42.0, 0.0, 0.5));
		assert!(predicted(&d).is_empty());
	}

	#[test]
	fn a_lift_off_flick_is_trimmed() {
		let mut d = rightward();
		d.push(sample(43.0, 0.5, 0.5), 1.0);
		let (corner, ink) = d.finish().unwrap();
		assert_eq!(ink.points.len(), 10);
		assert_eq!(corner + pos(ink.points[9]), DVec2::new(45.0, 0.0));

		// A long reversal is drawing, not a flick.
		let mut d = rightward();
		d.push(sample(30.0, 1.0, 0.5), 1.0);
		assert_eq!(d.finish().unwrap().1.points.len(), 11);
	}

	#[test]
	fn straight_segments_snap_and_keep_their_reversal() {
		let mut d = rightward();
		d.push_straight(sample(80.0, 9.0, 0.5), false, 1.0);
		d.push_straight(sample(60.0, 1.5, 0.5), false, 1.0);
		let points: Vec<_> = d.points().collect();
		assert_eq!(points.len(), 11, "one segment from the anchor");
		let end = points[10] - DVec2::new(45.0, 0.0);
		assert!(end.y.abs() < 1e-4 && (end.x - 15.0f64.hypot(1.5)).abs() < 1e-4, "{end}");
		// Turning back along the segment is intended: no trim.
		d.push_straight(sample(43.0, 0.0, 0.5), false, 1.0);
		assert_eq!(d.finish().unwrap().1.points.len(), 11);

		let mut free = drawing(Input::Mouse);
		free.push_straight(sample(0.0, 0.0, 0.5), true, 1.0);
		free.push_straight(sample(30.0, 7.0, 0.5), true, 1.0);
		assert_eq!(free.points().last(), Some(DVec2::new(30.0, 7.0)), "free angle");
	}

	#[test]
	fn straight_segments_from_a_long_stroke_rebuild_the_outline() {
		let mut d = drawing(Input::Mouse);
		for i in 0..400 {
			d.push(sample(f64::from(i) * 2.0, (f64::from(i) * 0.1).sin() * 20.0, 0.5), 1.0);
		}
		let chunks = d.wet().unwrap().chunks.len();
		assert!(chunks > 2);
		d.straight = Some(100);
		d.push_straight(sample(200.0, 100.0, 0.5), false, 1.0);
		assert_eq!(d.len(), 102);
		let wet = d.wet().unwrap();
		assert!(wet.chunks.len() < chunks, "chunks past the anchor are gone");
		let b = wet.tail.bounds().unwrap().transform(&wet.transform);
		assert!(b.max().x < 400.0, "nothing past the segment remains: {b:?}");
	}

	#[test]
	fn finish_rebases_to_the_top_left_corner() {
		let mut d = drawing(Input::Mouse);
		for (x, y) in [(100.0, 50.0), (90.0, 70.0), (120.0, 60.0)] {
			d.push(sample(x, y, 0.5), 1.0);
		}
		let page: Vec<_> = d.points().collect();
		let (corner, ink) = d.finish().unwrap();
		assert_eq!(corner, DVec2::new(90.0, 50.0));
		let back: Vec<_> = ink.points.iter().map(|&p| corner + pos(p)).collect();
		assert_eq!(back, page);
		assert_eq!(
			(ink.thinning, ink.easing, ink.pressure),
			(0.5, crate::model::Easing::Sine, Pressure::Simulated)
		);
	}

	#[test]
	fn a_tap_is_a_dot_and_nothing_is_none() {
		let mut d = drawing(Input::Touch);
		d.push(sample(5.0, 5.0, 0.5), 1.0);
		let (corner, ink) = d.finish().unwrap();
		assert_eq!((corner, ink.points.len()), (DVec2::splat(5.0), 1));
		assert!(super::super::outline(&ink).bounds().unwrap().w > 2.0);
		assert!(drawing(Input::Mouse).finish().is_none());
		assert!(drawing(Input::Mouse).wet().is_none());
	}

	#[test]
	fn a_tiny_scribble_draws_wet_as_the_disc_it_commits() {
		// The dot of a question mark drawn as a little loop, pressed harder
		// and harder.
		let mut d = drawing(Input::Pen);
		for i in 0..=18 {
			let a = f64::from(i) * 0.4;
			d.push(sample(50.0 + 2.5 * a.cos(), 50.0 + 2.5 * a.sin(), 0.3 + i as f32 * 0.04), 1.0);
		}
		let wet = d.wet().unwrap();
		let wet = wet.tail.bounds().unwrap().transform(&wet.transform);
		let (corner, ink) = d.finish().unwrap();
		assert!(ink.points.len() > 10, "the samples are kept");
		let b = super::super::outline(&ink).bounds().unwrap();
		let b = b.transform(&DAffine2::from_translation(corner));
		assert!(wet.origin().distance(b.origin()) < 1e-4 && wet.max().distance(b.max()) < 1e-4);
		assert!(b.center().distance(DVec2::new(50.0, 50.0)) < 0.5, "on the loop: {b:?}");
		let tip = params(Input::Pen, Pen::Ink, Brush::Pen, 4.0).tip_radius();
		assert!((b.w / 2.0 - (2.5 + tip)).abs() < 0.1, "covering the loop: {}", b.w / 2.0);

		// The highlighter draws its loop.
		let mut h =
			Drawing::new(Input::Pen, Pen::Highlighter, Brush::Pen, 4.0, Color::Swatch(Swatch::YELLOW));
		for i in 0..=18 {
			let a = f64::from(i) * 0.4;
			h.push(sample(50.0 + 2.5 * a.cos(), 50.0 + 2.5 * a.sin(), 0.3), 1.0);
		}
		let (_, marker) = h.finish().unwrap();
		let m = super::super::outline(&marker).bounds().unwrap();
		assert!(m.w > 12.0, "its own width, not a pen's disc: {m:?}");
	}

	#[test]
	fn a_hooked_start_draws_wet_as_itself_not_as_the_disc() {
		// A hand landing on the paper curves: the samples read as a scribble
		// within its first few sizes, and the disc covering them is several
		// times the line's width. Drawn wet it flashes that dot and drops it
		// as the stroke grows; it belongs to a stroke that ended there.
		let mut d = drawing(Input::Pen);
		for (x, y) in [(0.0, 0.0), (2.0, 4.0), (6.0, 7.0), (11.0, 9.0), (14.0, 5.0), (13.0, 0.0)] {
			d.push(sample(x, y, 0.3), 1.0);
		}
		let wet = d.wet().unwrap();
		let wet = wet.tail.bounds().expect("the hook draws");
		let (_, ink) = d.clone().finish().unwrap();
		let disc = super::super::outline(&ink)
			.bounds()
			.expect("the dot paints");
		assert!(disc.h > wet.h + 4.0, "the disc covers the hook's box: {disc:?} vs {wet:?}");
		let tip = params(Input::Pen, Pen::Ink, Brush::Pen, 4.0).tip_radius();
		assert!((wet.h - (9.0 + 2.0 * tip)).abs() < 1.0, "the hook's own ink: {wet:?}");
		// The pen came back around: the disc is what it draws.
		d.push(sample(1.0, 2.0, 0.3), 1.0);
		let wet = d.wet().unwrap();
		let wet = wet.tail.bounds().expect("the loop draws");
		assert!(wet.h > 12.0, "the loop's disc, not its thin outline: {wet:?}");
	}

	#[test]
	fn holding_still_fires_and_the_highlighter_never_does() {
		let mut d = rightward();
		d.push(Sample { time_ms: 1000.0, ..sample(50.0, 0.0, 0.5) }, 1.0);
		assert_eq!(d.hold(1100.0, 1.0), HoldState::Idle);
		assert!(matches!(d.hold(1300.0, 1.0), HoldState::Arc(_)));
		assert_eq!(d.hold(1500.0, 1.0), HoldState::Fire);

		let mut h =
			Drawing::new(Input::Pen, Pen::Highlighter, Brush::Pen, 4.0, Color::Swatch(Swatch::YELLOW));
		for i in 0..10 {
			h.push(Sample { time_ms: 0.0, ..sample(f64::from(i) * 5.0, 0.0, 0.5) }, 1.0);
		}
		assert_eq!(h.hold(2000.0, 1.0), HoldState::Idle);
	}
}
