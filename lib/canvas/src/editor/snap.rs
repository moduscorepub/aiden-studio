//! Snapping a moving box to nearby shapes: edge and center alignment, and
//! equal gaps (repeating a neighbouring pair's gap, or centering between
//! two shapes). The port of the old engines' `computeSnap`.

use aiden_math::DVec2;

use crate::{geom::DRect, overlay::Guide};

/// The snap threshold, view px.
pub const THRESHOLD: f64 = 8.0;
/// Snap against at most this many of the nearest shapes.
pub const TARGETS: usize = 64;

/// A snap: the correction to add to the proposed move and its guides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
	/// Page correction.
	pub delta:  DVec2,
	/// Guides to show.
	pub guides: Vec<Guide>,
}

/// A box on one axis: its extent along it and its breadth across.
#[derive(Clone, Copy, Debug)]
struct Span {
	start:       f64,
	end:         f64,
	cross_start: f64,
	cross_end:   f64,
}

impl Span {
	const fn of(b: &DRect, x: bool) -> Self {
		if x {
			Self { start: b.x, end: b.x + b.w, cross_start: b.y, cross_end: b.y + b.h }
		} else {
			Self { start: b.y, end: b.y + b.h, cross_start: b.x, cross_end: b.x + b.w }
		}
	}

	fn size(&self) -> f64 {
		self.end - self.start
	}
}

/// One gap marker on an axis: from `start` to `end` at cross position
/// `cross`.
#[derive(Clone, Copy, Debug)]
struct GapLine {
	start: f64,
	end:   f64,
	cross: f64,
}

/// The best snap on one axis.
#[derive(Clone, Debug)]
struct AxisSnap {
	delta:    f64,
	position: f64,
	gap:      bool,
	/// Alignment: the targets sharing the snapped coordinate.
	targets:  Vec<usize>,
	/// Gap: the markers.
	lines:    Vec<GapLine>,
}

/// Smaller correction wins; then alignment over gaps, then the smaller
/// signed correction, then the smaller position.
fn better(candidate: Option<AxisSnap>, current: Option<AxisSnap>) -> Option<AxisSnap> {
	let (Some(c), Some(u)) = (&candidate, &current) else {
		return candidate.or(current);
	};
	let key = |s: &AxisSnap| (s.delta.abs(), s.gap, s.delta, s.position);
	let (kc, ku) = (key(c), key(u));
	let less = kc
		.0
		.total_cmp(&ku.0)
		.then(kc.1.cmp(&ku.1))
		.then(kc.2.total_cmp(&ku.2))
		.then(kc.3.total_cmp(&ku.3))
		.is_lt();
	if less { candidate } else { current }
}

const fn positions(b: &DRect, x: bool) -> [f64; 3] {
	let s = Span::of(b, x);
	[s.start, f64::midpoint(s.start, s.end), s.end]
}

fn align(moving: &DRect, targets: &[DRect], x: bool, threshold: f64) -> Option<AxisSnap> {
	let mut best: Option<AxisSnap> = None;
	for (ti, t) in targets.iter().enumerate() {
		for to in positions(t, x) {
			for from in positions(moving, x) {
				let delta = to - from;
				if delta.abs() > threshold {
					continue;
				}
				match &mut best {
					Some(b) if delta == b.delta && to == b.position => {
						if !b.targets.contains(&ti) {
							b.targets.push(ti);
						}
					},
					Some(b) if delta.abs() >= b.delta.abs() => {},
					_ => {
						best = Some(AxisSnap {
							delta,
							position: to,
							gap: false,
							targets: vec![ti],
							lines: Vec::new(),
						});
					},
				}
			}
		}
	}
	best
}

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> bool {
	a0 <= b1 && b0 <= a1
}

const fn mid_cross(a: &Span, b: &Span) -> f64 {
	f64::midpoint(a.cross_start.max(b.cross_start), a.cross_end.min(b.cross_end))
}

fn gaps(moving: &DRect, targets: &[DRect], x: bool, threshold: f64) -> Option<AxisSnap> {
	if targets.len() < 2 {
		return None;
	}
	let m = Span::of(moving, x);
	let mut spans: Vec<Span> = targets.iter().map(|t| Span::of(t, x)).collect();
	spans.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
	let mut best = None;
	for (i, left) in spans.iter().enumerate() {
		for right in &spans[i + 1..] {
			if left.end > right.start
				|| !overlap(left.cross_start, left.cross_end, right.cross_start, right.cross_end)
			{
				continue;
			}
			let (b0, b1) =
				(left.cross_start.max(right.cross_start), left.cross_end.min(right.cross_end));
			if !overlap(m.cross_start, m.cross_end, b0, b1) {
				continue;
			}
			let gap = right.start - left.end;
			let pair = GapLine { start: left.end, end: right.start, cross: mid_cross(left, right) };
			// Repeat the gap after the pair…
			let after = right.end + gap;
			if (after - m.start).abs() <= threshold {
				best = better(
					Some(AxisSnap {
						delta:    after - m.start,
						position: after,
						gap:      true,
						targets:  Vec::new(),
						lines:    vec![pair, GapLine {
							start: right.end,
							end:   after,
							cross: mid_cross(right, &m),
						}],
					}),
					best,
				);
			}
			// …or before it.
			let before = left.start - gap;
			if (before - m.end).abs() <= threshold {
				best = better(
					Some(AxisSnap {
						delta:    before - m.end,
						position: before,
						gap:      true,
						targets:  Vec::new(),
						lines:    vec![pair, GapLine {
							start: before,
							end:   left.start,
							cross: mid_cross(&m, left),
						}],
					}),
					best,
				);
			}
			// Centered between them.
			let room = right.start - left.end - m.size();
			if room >= 0.0 {
				let start = left.end + room * 0.5;
				if (start - m.start).abs() <= threshold {
					best = better(
						Some(AxisSnap {
							delta:    start - m.start,
							position: start,
							gap:      true,
							targets:  Vec::new(),
							lines:    vec![
								GapLine { start: left.end, end: start, cross: mid_cross(left, &m) },
								GapLine {
									start: start + m.size(),
									end:   right.start,
									cross: mid_cross(&m, right),
								},
							],
						}),
						best,
					);
				}
			}
		}
	}
	best
}

fn guides(out: &mut Vec<Guide>, snap: &AxisSnap, x: bool, snapped: &DRect, targets: &[DRect]) {
	let point = |along: f64, across: f64| {
		if x {
			DVec2::new(along, across)
		} else {
			DVec2::new(across, along)
		}
	};
	if snap.gap {
		for l in &snap.lines {
			out.push(Guide::Gap(point(l.start, l.cross), point(l.end, l.cross)));
		}
		return;
	}
	let s = Span::of(snapped, x);
	let (mut lo, mut hi) = (s.cross_start, s.cross_end);
	for &t in &snap.targets {
		let ts = Span::of(&targets[t], x);
		lo = lo.min(ts.cross_start);
		hi = hi.max(ts.cross_end);
	}
	out.push(Guide::Line(point(snap.position, lo), point(snap.position, hi)));
}

/// Snaps `moving` to `targets` within `threshold` page units on the axes
/// asked for.
#[must_use]
pub fn snap(moving: DRect, targets: &[DRect], threshold: f64, axes: [bool; 2]) -> Snap {
	if targets.is_empty() || threshold.is_nan() || threshold < 0.0 {
		return Snap::default();
	}
	let axis =
		|x: bool| better(gaps(&moving, targets, x, threshold), align(&moving, targets, x, threshold));
	let sx = axes[0].then(|| axis(true)).flatten();
	let sy = axes[1].then(|| axis(false)).flatten();
	let delta =
		DVec2::new(sx.as_ref().map_or_default(|s| s.delta), sy.as_ref().map_or_default(|s| s.delta));
	let snapped = moving + delta;
	let mut out = Vec::new();
	if let Some(s) = &sx {
		guides(&mut out, s, true, &snapped, targets);
	}
	if let Some(s) = &sy {
		guides(&mut out, s, false, &snapped, targets);
	}
	Snap { delta, guides: out }
}

/// The edges of `moving` that follow a dragged resize handle on each axis
/// (`None`: the axis does not move): how far its start and end edges move
/// per unit the handle moves along the axis (`(0, 1)` dragging the end
/// edge, `(1, 0)` the start, `(-1, 1)` the end about the center).
pub type Follow = Option<(f64, f64)>;

/// Snaps the moving edges of a box being resized to `targets`' edges and
/// centers within `threshold` page units: the correction is for the
/// handle (page), the guides at the snapped edges.
#[must_use]
pub fn snap_edges(moving: DRect, targets: &[DRect], threshold: f64, follow: [Follow; 2]) -> Snap {
	if targets.is_empty() || threshold.is_nan() || threshold < 0.0 {
		return Snap::default();
	}
	// The best (edge correction, handle correction, position, targets).
	let axis = |x: bool, (ws, we): (f64, f64)| -> Option<(f64, AxisSnap)> {
		let s = Span::of(&moving, x);
		let mut best: Option<(f64, AxisSnap)> = None;
		for (from, w) in [(s.start, ws), (s.end, we)] {
			if w == 0.0 {
				continue;
			}
			for (ti, t) in targets.iter().enumerate() {
				for to in positions(t, x) {
					let delta = to - from;
					if delta.abs() > threshold {
						continue;
					}
					match &mut best {
						Some((_, b)) if delta == b.delta && to == b.position => {
							if !b.targets.contains(&ti) {
								b.targets.push(ti);
							}
						},
						Some((_, b)) if delta.abs() >= b.delta.abs() => {},
						_ => {
							best = Some((delta / w, AxisSnap {
								delta,
								position: to,
								gap: false,
								targets: vec![ti],
								lines: Vec::new(),
							}));
						},
					}
				}
			}
		}
		best
	};
	let sx = follow[0].and_then(|w| axis(true, w));
	let sy = follow[1].and_then(|w| axis(false, w));
	let handle =
		DVec2::new(sx.as_ref().map_or_default(|s| s.0), sy.as_ref().map_or_default(|s| s.0));
	let (ws, we) = (
		DVec2::new(follow[0].map_or_default(|w| w.0), follow[1].map_or_default(|w| w.0)),
		DVec2::new(follow[0].map_or_default(|w| w.1), follow[1].map_or_default(|w| w.1)),
	);
	let (min, max) = (moving.origin() + ws * handle, moving.max() + we * handle);
	let snapped = DRect::from_corners(min, max);
	let mut out = Vec::new();
	if let Some((_, s)) = &sx {
		guides(&mut out, s, true, &snapped, targets);
	}
	if let Some((_, s)) = &sy {
		guides(&mut out, s, false, &snapped, targets);
	}
	Snap { delta: handle, guides: out }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn edges_snap_within_the_threshold_only() {
		let target = DRect::new(0.0, 0.0, 100.0, 100.0);
		let near = snap(DRect::new(103.0, 0.0, 50.0, 50.0), &[target], 8.0, [true, true]);
		assert_eq!(near.delta, DVec2::new(-3.0, 0.0));
		assert!(near.guides.iter().all(|g| matches!(g, Guide::Line(..))));
		let far = snap(DRect::new(130.0, 130.0, 50.0, 50.0), &[target], 8.0, [true, true]);
		assert_eq!(far.delta, DVec2::ZERO);
		assert!(far.guides.is_empty());
	}

	#[test]
	fn a_row_repeats_its_gap_and_centers_between_neighbours() {
		let row = [DRect::new(0.0, 0.0, 50.0, 50.0), DRect::new(80.0, 0.0, 50.0, 50.0)];
		// Gap 30 repeated after the pair: start at 160.
		let after = snap(DRect::new(163.0, 10.0, 40.0, 40.0), &row, 8.0, [true, false]);
		assert_eq!(after.delta.x, -3.0);
		assert_eq!(
			after
				.guides
				.iter()
				.filter(|g| matches!(g, Guide::Gap(..)))
				.count(),
			2
		);
		// Between two shapes 100 apart a 40 wide box centers at 30 from each.
		let pair = [DRect::new(0.0, 0.0, 50.0, 50.0), DRect::new(150.0, 0.0, 50.0, 50.0)];
		let middle = snap(DRect::new(78.0, 5.0, 40.0, 40.0), &pair, 8.0, [true, false]);
		assert_eq!(middle.delta.x, 2.0);
	}

	#[test]
	fn resizing_snaps_only_the_moving_edges() {
		let target = DRect::new(0.0, 0.0, 100.0, 100.0);
		// Dragging the right edge: 203 → the target's right edge 200 is out
		// of reach, but the box's right edge at 103 snaps to 100.
		let right =
			snap_edges(DRect::new(40.0, 2.0, 63.0, 30.0), &[target], 8.0, [Some((0.0, 1.0)), None]);
		assert_eq!(right.delta, DVec2::new(-3.0, 0.0), "y is not moving, so not snapped");
		assert_eq!(right.guides.len(), 1);
		assert!(matches!(right.guides[0], Guide::Line(a, b) if a.x == 100.0 && b.x == 100.0));
		// The fixed left edge at 52 is near the center 50 but never snaps.
		let fixed =
			snap_edges(DRect::new(52.0, 0.0, 120.0, 30.0), &[target], 8.0, [Some((0.0, 1.0)), None]);
		assert_eq!(fixed.delta, DVec2::ZERO);
		assert!(fixed.guides.is_empty());
		// About the center: the start edge at -4 snaps to 0, the handle on
		// the end edge moves the other way.
		let centered =
			snap_edges(DRect::new(-4.0, 0.0, 150.0, 30.0), &[target], 8.0, [Some((-1.0, 1.0)), None]);
		assert_eq!(centered.delta.x, -4.0);
	}
}
