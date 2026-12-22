//! Arrow and line geometry: routes, default bends, heads and the label
//! position.

use aiden_math::{DSize, DVec2};

use super::{
	Cap, DRect, Paint, Part, Path,
	flatten::{Polyline, flatten},
};
use crate::model::{Arrow, Color, Dash, Head, Heads, Line, Route};

/// Flattening tolerance for route geometry (hit tests, bounds, labels).
pub(super) const ROUTE_TOLERANCE: f64 = 0.1;
/// Arrow label font size the label box estimate assumes.
const LABEL_SIZE: f64 = 14.0;
/// Average glyph advance per character, in ems, for the estimate.
const LABEL_ADVANCE: f64 = 0.62;
/// Label line height, in ems.
const LABEL_LINE: f64 = 1.2;
/// Label chip padding: horizontal, vertical.
const LABEL_PAD: DVec2 = DVec2::new(8.0, 4.0);
/// The bend of a spline's spans: how far along its neighbours' chord a
/// point's tangent reaches, over `1/6` (tldraw's `CubicSpline2d`).
const SPLINE_TENSION: f64 = 1.25;
/// The space a label keeps from a headed or bound end, past its chip.
const LABEL_CLEAR: f64 = 4.0;

/// Head size: an explicit finite positive size wins, else `max(8, 4w)` for
/// stroke width `w` (no upper clamp).
#[must_use]
pub fn head_size(heads: &Heads, width: f32) -> f64 {
	match heads.size {
		Some(s) if s.is_finite() && s > 0.0 => f64::from(s),
		_ => (f64::from(width) * 4.0).max(8.0),
	}
}

/// The default bend of a route from `start` to `end`: the midpoint, except
/// a curve, which bows perpendicular by `min(96, max(32, len·0.28))`.
#[must_use]
pub fn default_bend(start: DVec2, end: DVec2, route: Route) -> DVec2 {
	let mid = (start + end) * 0.5;
	let d = end - start;
	let length = d.length();
	if route != Route::Curve || length == 0.0 {
		return mid;
	}
	let offset = (length * 0.28).clamp(32.0, 96.0);
	mid + d.perp() / length * offset
}

/// The arrow's control point: its bend, else the route's default.
fn control(arrow: &Arrow) -> DVec2 {
	arrow
		.bend
		.unwrap_or_else(|| default_bend(arrow.start.point, arrow.end.point, arrow.route))
}

/// The axes an elbow's first and last legs run along (unit X or Y).
///
/// Bound ends leave and enter their shapes square to them: horizontal, or
/// the first and last legs through its waypoints. `None` for other routes.
#[must_use]
pub fn elbow_axes(arrow: &Arrow) -> Option<[DVec2; 2]> {
	if arrow.route != Route::Elbow {
		return None;
	}
	let axis = |d: DVec2| {
		if d.y.abs() > d.x.abs() {
			DVec2::Y
		} else {
			DVec2::X
		}
	};
	Some(match (arrow.waypoints.first(), arrow.waypoints.last()) {
		(Some(&first), Some(&last)) => {
			[axis(first - arrow.start.point), axis(arrow.end.point - last)]
		},
		_ => [DVec2::X; 2],
	})
}

/// The waypoints of an elbow from `start` to `end` that runs vertical
/// first, its middle leg level at `row`.
#[must_use]
pub fn vertical_elbow(start: DVec2, end: DVec2, row: f64) -> Vec<DVec2> {
	vec![DVec2::new(start.x, row), DVec2::new(end.x, row)]
}

/// Where the bend handle sits, local: on the route's middle.
///
/// A curve's apex, the middle of an elbow's middle leg, a straight arrow's
/// midpoint (which bends it). `None` for routes through waypoints, except
/// an elbow through two (its middle leg moves).
#[must_use]
pub fn bend_handle(arrow: &Arrow) -> Option<DVec2> {
	let (s, e) = (arrow.start.point, arrow.end.point);
	match (arrow.route, arrow.waypoints.as_slice()) {
		(Route::Straight, []) => Some((s + e) * 0.5),
		(Route::Curve, []) => Some((s + control(arrow) * 2.0 + e) * 0.25),
		(Route::Elbow, []) => Some(DVec2::new(control(arrow).x, f64::midpoint(s.y, e.y))),
		(Route::Elbow, [a, b]) => Some((*a + *b) * 0.5),
		_ => None,
	}
}

/// Bends `arrow` so its route's middle passes through local point `p`.
///
/// The bend handle dragged there: a straight or curved arrow becomes a
/// curve through `p`, or straight again within `straighten` of its chord;
/// an elbow moves its middle leg to `p`.
pub fn bend_to(arrow: &mut Arrow, p: DVec2, straighten: f64) {
	let (s, e) = (arrow.start.point, arrow.end.point);
	match (arrow.route, arrow.waypoints.as_mut_slice()) {
		(Route::Straight | Route::Curve, []) => {
			let off = (e - s)
				.try_normalize()
				.map_or_default(|u| u.perp_dot(p - s).abs());
			if off <= straighten {
				arrow.route = Route::Straight;
				arrow.bend = None;
			} else {
				arrow.route = Route::Curve;
				arrow.bend = Some(p * 2.0 - (s + e) * 0.5);
			}
		},
		(Route::Elbow, []) => arrow.bend = Some(p),
		(Route::Elbow, [a, b]) => {
			if (a.y - b.y).abs() <= (a.x - b.x).abs() {
				(a.y, b.y) = (p.y, p.y);
			} else {
				(a.x, b.x) = (p.x, p.x);
			}
		},
		_ => {},
	}
}

/// Carries `arrow`'s bend and waypoints along after its ends moved.
///
/// The ends moved from `from` (start, end) to where they are: a curve
/// keeps its shape against its chord (turned and scaled with it); an elbow
/// keeps its legs where they were between the ends on each axis, so they
/// stay square.
pub fn follow(arrow: &mut Arrow, from: [DVec2; 2]) {
	let to = [arrow.start.point, arrow.end.point];
	if to == from || (arrow.bend.is_none() && arrow.waypoints.is_empty()) {
		return;
	}
	let (u, v) = (from[1] - from[0], to[1] - to[0]);
	let elbow = arrow.route == Route::Elbow;
	// Where the ends lie on top of each other (on an axis, for an elbow), a
	// point moves with the end it belongs to: `side`, else the nearer.
	let map = |p: DVec2, side: Option<usize>| -> DVec2 {
		let with = |i: Option<usize>| {
			let d =
				|end: usize| i.map_or_else(|| p.distance(from[end]), |i| (p[i] - from[end][i]).abs());
			let end = side.unwrap_or_else(|| usize::from(d(1) < d(0)));
			to[end] - from[end]
		};
		if elbow {
			let axis = |i: usize| {
				if u[i].abs() > 1e-9 {
					to[0][i] + (p[i] - from[0][i]) * v[i] / u[i]
				} else {
					p[i] + with(Some(i))[i]
				}
			};
			DVec2::new(axis(0), axis(1))
		} else if u.length_squared() > 1e-18 {
			// The similarity taking the old chord onto the new one.
			let k = DVec2::new(u.dot(v), u.perp_dot(v)) / u.length_squared();
			to[0] + k.rotate(p - from[0])
		} else {
			p + with(None)
		}
	};
	if let Some(bend) = &mut arrow.bend {
		*bend = map(*bend, None);
	}
	let n = arrow.waypoints.len();
	for (i, w) in arrow.waypoints.iter_mut().enumerate() {
		let side = match (2 * i + 1).cmp(&n) {
			std::cmp::Ordering::Less => Some(0),
			std::cmp::Ordering::Greater => Some(1),
			std::cmp::Ordering::Equal => None,
		};
		*w = map(*w, side);
	}
}

/// The arrow's route, local.
///
/// Straight segments through the waypoints; a curve bowing through its
/// control (a quadratic) or, with waypoints, a Catmull-Rom curve through
/// them; an elbow `start → (bend.x, start.y) → (bend.x, end.y) → end`, or
/// straight legs through explicit waypoints ([`vertical_elbow`]).
#[must_use]
pub fn route(arrow: &Arrow) -> Path {
	let mut through = Vec::with_capacity(arrow.waypoints.len() + 2);
	through.push(arrow.start.point);
	through.extend_from_slice(&arrow.waypoints);
	through.push(arrow.end.point);
	match arrow.route {
		Route::Straight => Path::polyline(&through, false),
		Route::Curve if through.len() > 2 => catmull_rom(&through, false),
		Route::Curve => {
			let mut path = Path::default();
			path
				.move_to(arrow.start.point)
				.quad_to(control(arrow), arrow.end.point);
			path
		},
		Route::Elbow if arrow.waypoints.is_empty() => {
			let (s, e, b) = (arrow.start.point, arrow.end.point, control(arrow));
			Path::polyline(&[s, DVec2::new(b.x, s.y), DVec2::new(b.x, e.y), e], false)
		},
		Route::Elbow => Path::polyline(&through, false),
	}
}

/// A Catmull-Rom curve through `points` as cubics (end tangents clamped
/// for open curves, periodic for closed ones).
pub(super) fn catmull_rom(points: &[DVec2], closed: bool) -> Path {
	let n = points.len();
	let mut path = Path::default();
	let Some(&first) = points.first() else {
		return path;
	};
	path.move_to(first);
	let spans = if closed { n } else { n - 1 };
	let at = |i: isize| -> DVec2 {
		if closed {
			points[i.rem_euclid(n as isize) as usize]
		} else {
			points[i.clamp(0, n as isize - 1) as usize]
		}
	};
	for i in 0..spans as isize {
		let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
		path.cubic_to(p1 + (p2 - p0) / 6.0, p2 - (p3 - p1) / 6.0, p2);
	}
	if closed {
		path.close();
	}
	path
}

/// The flattened route.
pub(super) fn route_line(arrow: &Arrow) -> Polyline {
	flatten(&route(arrow), ROUTE_TOLERANCE)
		.into_iter()
		.next()
		.unwrap_or_default()
}

/// A line's points in order: its start, waypoints and end.
#[must_use]
pub fn line_points(line: &Line) -> Vec<DVec2> {
	let mut points = Vec::with_capacity(line.waypoints.len() + 2);
	points.push(line.start);
	points.extend_from_slice(&line.waypoints);
	points.push(line.end);
	points
}

/// The cubics of a spline through `points` (three or more), one per span
/// (tldraw's `CubicSpline2d`): inner points' tangents run along their
/// neighbours' chord, the ends leave and arrive along their span.
fn spline_spans(points: &[DVec2]) -> impl Iterator<Item = [DVec2; 4]> + '_ {
	let last = points.len() - 2;
	let k = SPLINE_TENSION / 6.0;
	(0..=last).map(move |i| {
		let (p1, p2) = (points[i], points[i + 1]);
		let c1 = if i == 0 {
			p1
		} else {
			p1 + (p2 - points[i - 1]) * k
		};
		let c2 = if i == last {
			p2
		} else {
			p2 - (points[i + 2] - p1) * k
		};
		[p1, c1, c2, p2]
	})
}

/// A line's path, local: straight segments through its points, or with
/// [`Line::spline`] one smooth curve through them all.
#[must_use]
pub fn line_path(line: &Line) -> Path {
	let points = line_points(line);
	if !line.spline || points.len() < 3 {
		return Path::polyline(&points, false);
	}
	let mut path = Path::default();
	path.move_to(points[0]);
	for [_, c1, c2, b] in spline_spans(&points) {
		path.cubic_to(c1, c2, b);
	}
	path
}

/// The flattened line.
pub(super) fn line_line(line: &Line) -> Polyline {
	if !line.spline || line.waypoints.is_empty() {
		return Polyline { points: line_points(line), closed: false };
	}
	flatten(&line_path(line), ROUTE_TOLERANCE)
		.into_iter()
		.next()
		.unwrap_or_default()
}

/// The middle (by length) of each of a line's spans, local: where a point
/// goes in between them.
#[must_use]
pub fn line_midpoints(line: &Line) -> Vec<DVec2> {
	let points = line_points(line);
	if !line.spline || points.len() < 3 {
		return points
			.array_windows()
			.map(|&[a, b]| (a + b) * 0.5)
			.collect();
	}
	spline_spans(&points)
		.map(|[a, c1, c2, b]| {
			let mut span = Path::default();
			span.move_to(a).cubic_to(c1, c2, b);
			let flat = flatten(&span, ROUTE_TOLERANCE)
				.into_iter()
				.next()
				.unwrap_or_default();
			flat.at_length(flat.length() * 0.5)
		})
		.collect()
}

/// Where the label sits, local: [`Arrow::label_at`] of the way along the
/// route by length, kept clear of the ends ([`label_range`]).
#[must_use]
pub fn arrow_label_at(arrow: &Arrow) -> DVec2 {
	let line = route_line(arrow);
	let (lo, hi) = label_range(arrow, &line);
	let t = if arrow.label_at.is_finite() {
		arrow.label_at.clamp(lo, hi)
	} else {
		0.5
	};
	line.at_length(line.length() * t)
}

/// The share of the route the label's center keeps to, as tldraw's
/// `getArrowLabelRange`: a headed or bound end keeps the chip (and
/// [`LABEL_CLEAR`] past it and the head) off it; a bare end lets it reach.
/// A route too short for the chip keeps it in the middle.
fn label_range(arrow: &Arrow, line: &Polyline) -> (f64, f64) {
	let Some(size) = label_size(arrow) else {
		return (0.0, 1.0);
	};
	let len = line.length();
	if len <= 0.0 {
		return (0.5, 0.5);
	}
	let head = head_size(&arrow.heads, arrow.stroke.width);
	// The furthest share from `end` (0 or 1) where the chip still covers
	// it, by bisection (the chip leaves the end as it moves away).
	let clear = |end: f64, head_kind: Head, bound: bool| -> f64 {
		if head_kind == Head::None && !bound {
			return end;
		}
		let tip = line.at_length(len * end);
		let reach = f64::from(arrow.stroke.width)
			+ LABEL_CLEAR
			+ if head_kind == Head::None { 0.0 } else { head };
		let half = size * 0.5 + DVec2::splat(reach);
		let covers = |t: f64| {
			let d = (line.at_length(len * t) - tip).abs();
			d.x <= half.x && d.y <= half.y
		};
		let (mut near, mut far) = (end, 0.5);
		if covers(far) {
			return far;
		}
		for _ in 0..24 {
			let mid = f64::midpoint(near, far);
			if covers(mid) {
				near = mid;
			} else {
				far = mid;
			}
		}
		far
	};
	let lo = clear(0.0, arrow.heads.start, arrow.start.bind.is_some());
	let hi = clear(1.0, arrow.heads.end, arrow.end.bind.is_some());
	if lo > hi { (0.5, 0.5) } else { (lo, hi) }
}

/// The [`Arrow::label_at`] that puts the label's center nearest local
/// point `p`: the middle within `snap` (local units) of it, kept clear of
/// the ends as [`arrow_label_at`] keeps it.
#[must_use]
pub fn label_along(arrow: &Arrow, p: DVec2, snap: f64) -> f64 {
	let line = route_line(arrow);
	let len = line.length();
	if len <= 0.0 {
		return 0.5;
	}
	let t = line.along(p) / len;
	if line.at_length(len * t).distance(line.at_length(len * 0.5)) <= snap {
		return 0.5;
	}
	let (lo, hi) = label_range(arrow, &line);
	t.clamp(lo, hi)
}

/// The label chip's estimated size; `None` without a label.
fn label_size(arrow: &Arrow) -> Option<DVec2> {
	let text = arrow.label.trim();
	if text.is_empty() {
		return None;
	}
	let chars = text
		.split('\n')
		.map(|l| l.chars().count())
		.max()
		.unwrap_or(0);
	let lines = text.split('\n').count();
	Some(
		DVec2::new(chars as f64 * LABEL_SIZE * LABEL_ADVANCE, lines as f64 * LABEL_SIZE * LABEL_LINE)
			+ LABEL_PAD * 2.0,
	)
}

/// An estimate of the label chip's box; `None` without a label.
///
/// 14 px text, `0.62em` per char, lines split at `\n`, `8×4` padding,
/// centered at [`arrow_label_at`]. Bounds and hit tests use it so they do not
/// depend on text shaping.
#[must_use]
pub fn label_box(arrow: &Arrow) -> Option<DRect> {
	let size = label_size(arrow)?;
	let c = arrow_label_at(arrow);
	Some(DRect::from_center_size(c, DSize::from(size)))
}

/// The geometry of one head at `tip`, approached from `from`.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum HeadShape {
	/// A stroked polyline.
	Stroked(Vec<DVec2>),
	/// A filled closed polygon.
	Filled(Vec<DVec2>),
	/// A filled disc.
	Dot(DVec2, f64),
}

/// The head of `kind` at `tip`, pointing away from `from`; `None` for no
/// head or a degenerate direction. Wings sit at `tip − u·size ± n·0.45size`;
/// the bar spans `±0.5size` through the tip; the dot has radius `0.4size`
/// with its rim on the tip; the diamond runs tip → wing at half depth →
/// back → wing.
pub(super) fn head(kind: Head, from: DVec2, tip: DVec2, size: f64) -> Option<HeadShape> {
	let dir = (tip - from).try_normalize()?;
	let normal = -dir.perp();
	let back = tip - dir * size;
	let wings = (back + normal * size * 0.45, back - normal * size * 0.45);
	Some(match kind {
		Head::None => return None,
		Head::Open => HeadShape::Stroked(vec![wings.0, tip, wings.1]),
		Head::Filled => HeadShape::Filled(vec![tip, wings.0, wings.1]),
		Head::Bar => HeadShape::Stroked(vec![tip + normal * size * 0.5, tip - normal * size * 0.5]),
		Head::Dot => HeadShape::Dot(tip - dir * size * 0.4, size * 0.4),
		Head::Diamond => {
			let mid = tip - dir * size * 0.5;
			let n = normal * size * 0.45;
			HeadShape::Filled(vec![tip, mid + n, back, mid - n])
		},
	})
}

impl HeadShape {
	/// The head as a hit/brush contour.
	pub(super) fn polyline(&self) -> Polyline {
		match self {
			Self::Stroked(points) => Polyline { points: points.clone(), closed: false },
			Self::Filled(points) => Polyline { points: points.clone(), closed: true },
			Self::Dot(c, r) => Polyline {
				points: (0..16)
					.map(|i| *c + DVec2::from_angle(f64::from(i) / 16.0 * std::f64::consts::TAU) * *r)
					.collect(),
				closed: true,
			},
		}
	}

	/// The head as a painted part.
	pub(super) fn part(&self, color: Color, width: f32) -> Part {
		match self {
			Self::Stroked(points) => Part {
				path:  Path::polyline(points, false),
				paint: Paint::Stroke { color, width, dash: Dash::Solid, cap: Cap::Round },
			},
			Self::Filled(points) => {
				Part { path: Path::polyline(points, true), paint: Paint::Fill(color) }
			},
			Self::Dot(c, r) => {
				Part { path: super::ellipse_path(*c - *r, *c + *r), paint: Paint::Fill(color) }
			},
		}
	}
}

/// The heads of a polyline route `points` (start head, end head), aimed
/// along the last distinct vertex so duplicate elbow corners still point
/// the right way.
pub(super) fn heads(points: &[DVec2], heads: &Heads, size: f64) -> [Option<HeadShape>; 2] {
	let start = points.first().and_then(|&tip| {
		let from = points.iter().copied().find(|p| p.distance(tip) > 1e-9)?;
		head(heads.start, from, tip, size)
	});
	let end = points.last().and_then(|&tip| {
		let from = points
			.iter()
			.rev()
			.copied()
			.find(|p| p.distance(tip) > 1e-9)?;
		head(heads.end, from, tip, size)
	});
	[start, end]
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::{Stroke, Terminal};

	fn arrow(route: Route, end: DVec2) -> Arrow {
		Arrow {
			start: Terminal { point: DVec2::ZERO, bind: None },
			end: Terminal { point: end, bind: None },
			route,
			bend: None,
			waypoints: Vec::new(),
			stroke: Stroke::default(),
			heads: Heads { end: Head::Open, ..Heads::default() },
			label: String::new(),
			label_at: 0.5,
		}
	}

	#[test]
	fn straight_ignores_bend_and_passes_waypoints() {
		let mut a = arrow(Route::Straight, DVec2::new(120.0, 0.0));
		a.bend = Some(DVec2::new(60.0, 50.0));
		assert_eq!(route(&a), Path::polyline(&[DVec2::ZERO, DVec2::new(120.0, 0.0)], false));
		a.waypoints = vec![DVec2::new(60.0, 40.0)];
		assert_eq!(route_line(&a).points.len(), 3);
	}

	#[test]
	fn curve_bows_by_the_default_offset() {
		let a = arrow(Route::Curve, DVec2::new(200.0, 0.0));
		// 200·0.28 = 56, perpendicular (+y for a +x arrow)
		assert!((control(&a) - DVec2::new(100.0, 56.0)).length() < 1e-9);
		// a quadratic's midpoint is half way to its control
		assert!((arrow_label_at(&a) - DVec2::new(100.0, 28.0)).length() < 0.5);
		let short = arrow(Route::Curve, DVec2::new(10.0, 0.0));
		assert_eq!(control(&short).y, 32.0);
		let long = arrow(Route::Curve, DVec2::new(1000.0, 0.0));
		assert_eq!(control(&long).y, 96.0);
		let mut through = arrow(Route::Curve, DVec2::new(200.0, 0.0));
		through.waypoints = vec![DVec2::new(100.0, -50.0)];
		let line = route_line(&through);
		assert!(
			line
				.points
				.iter()
				.any(|p| p.distance(DVec2::new(100.0, -50.0)) < 0.2)
		);
	}

	#[test]
	fn elbow_routes_through_the_bend_column() {
		let mut a = arrow(Route::Elbow, DVec2::new(100.0, 80.0));
		a.bend = Some(DVec2::new(30.0, 999.0));
		let expect =
			[DVec2::ZERO, DVec2::new(30.0, 0.0), DVec2::new(30.0, 80.0), DVec2::new(100.0, 80.0)];
		assert_eq!(route(&a), Path::polyline(&expect, false));
		// default bend: the midpoint column
		let b = arrow(Route::Elbow, DVec2::new(100.0, 80.0));
		assert_eq!(route_line(&b).points[1], DVec2::new(50.0, 0.0));
	}

	#[test]
	fn heads_match_the_old_geometry() {
		let (from, tip) = (DVec2::ZERO, DVec2::new(100.0, 0.0));
		let Some(HeadShape::Stroked(w)) = head(Head::Open, from, tip, 10.0) else {
			panic!()
		};
		assert_eq!(w[1], tip);
		assert!(
			(w[0].x - 90.0).abs() < 1e-9
				&& (w[0].y + w[2].y).abs() < 1e-9
				&& (w[0].y.abs() - 4.5).abs() < 1e-9
		);
		let Some(HeadShape::Dot(c, r)) = head(Head::Dot, from, tip, 10.0) else {
			panic!()
		};
		assert_eq!((c, r), (DVec2::new(96.0, 0.0), 4.0));
		let Some(HeadShape::Filled(d)) = head(Head::Diamond, from, tip, 10.0) else {
			panic!()
		};
		assert_eq!(d[2], DVec2::new(90.0, 0.0));
		assert!((d[1].x - 95.0).abs() < 1e-9);
		let Some(HeadShape::Stroked(bar)) = head(Head::Bar, from, tip, 10.0) else {
			panic!()
		};
		assert!((bar[0].y.abs() - 5.0).abs() < 1e-9 && bar[0].x == 100.0);
		assert!(head(Head::Filled, tip, tip, 10.0).is_none());
		assert!(head(Head::None, from, tip, 10.0).is_none());
		assert_eq!(head_size(&Heads::default(), 1.0), 8.0);
		assert_eq!(head_size(&Heads::default(), 12.0), 48.0);
		assert_eq!(head_size(&Heads { size: Some(17.0), ..Heads::default() }, 2.0), 17.0);
		assert_eq!(head_size(&Heads { size: Some(-1.0), ..Heads::default() }, 2.0), 8.0);
	}

	#[test]
	fn elbow_heads_skip_duplicate_corners() {
		// bend column at the end's x: the last corner coincides with the tip
		let mut a = arrow(Route::Elbow, DVec2::new(100.0, 80.0));
		a.bend = Some(DVec2::new(100.0, 0.0));
		let line = route_line(&a);
		let [_, end] = heads(&line.points, &a.heads, 10.0);
		let Some(HeadShape::Stroked(w)) = end else {
			panic!()
		};
		assert!((w[0].y - 70.0).abs() < 1e-9, "aims down the vertical leg");
	}

	#[test]
	fn follow_keeps_curves_against_their_chord_and_elbows_square() {
		// The chord turns a quarter and doubles: so does the bend about it.
		let mut c = arrow(Route::Curve, DVec2::new(100.0, 0.0));
		c.bend = Some(DVec2::new(50.0, 40.0));
		let from = [c.start.point, c.end.point];
		c.end.point = DVec2::new(0.0, 200.0);
		follow(&mut c, from);
		assert!(c.bend.expect("bend").distance(DVec2::new(-80.0, 100.0)) < 1e-9);
		// A vertical-first elbow keeps its legs square and its middle leg
		// halfway down.
		let mut e = arrow(Route::Elbow, DVec2::new(100.0, 200.0));
		e.waypoints = vertical_elbow(e.start.point, e.end.point, 100.0);
		let from = [e.start.point, e.end.point];
		e.end.point = DVec2::new(300.0, 400.0);
		follow(&mut e, from);
		assert_eq!(e.waypoints, [DVec2::new(0.0, 200.0), DVec2::new(300.0, 200.0)]);
		assert_eq!(elbow_axes(&e), Some([DVec2::Y; 2]));
		// Ends level on an axis: each leg follows its own end.
		let mut s = arrow(Route::Elbow, DVec2::new(0.0, 200.0));
		s.waypoints = vertical_elbow(s.start.point, s.end.point, 100.0);
		let from = [s.start.point, s.end.point];
		s.start.point = DVec2::new(50.0, 0.0);
		follow(&mut s, from);
		assert_eq!(s.waypoints, [DVec2::new(50.0, 100.0), DVec2::new(0.0, 100.0)]);
	}

	#[test]
	fn the_bend_handle_rides_the_route_and_drags_it_through() {
		let mut e = arrow(Route::Elbow, DVec2::new(100.0, 80.0));
		assert_eq!(bend_handle(&e), Some(DVec2::new(50.0, 40.0)));
		bend_to(&mut e, DVec2::new(70.0, 10.0), 6.0);
		assert_eq!(route_line(&e).points[1], DVec2::new(70.0, 0.0), "the middle leg moves");
		e.waypoints = vertical_elbow(e.start.point, e.end.point, 40.0);
		assert_eq!(bend_handle(&e), Some(DVec2::new(50.0, 40.0)));
		bend_to(&mut e, DVec2::new(0.0, 60.0), 6.0);
		assert_eq!(e.waypoints, [DVec2::new(0.0, 60.0), DVec2::new(100.0, 60.0)]);
		let mut through = arrow(Route::Curve, DVec2::new(200.0, 0.0));
		through.waypoints = vec![DVec2::new(100.0, 50.0)];
		assert_eq!(bend_handle(&through), None, "waypoint curves have none");
	}

	#[test]
	fn label_box_estimate() {
		let mut a = arrow(Route::Straight, DVec2::new(200.0, 0.0));
		assert!(label_box(&a).is_none());
		a.label = "ab\nabcd".into();
		let b = label_box(&a).unwrap();
		assert!((b.w - (4.0 * 14.0 * 0.62 + 16.0)).abs() < 1e-9);
		assert!((b.h - (2.0 * 14.0 * 1.2 + 8.0)).abs() < 1e-9);
		assert!((b.center() - DVec2::new(100.0, 0.0)).length() < 1e-9);
	}
}
