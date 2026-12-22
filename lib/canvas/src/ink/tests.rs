use std::sync::Arc;

use aiden_math::DVec2;

use super::{freehand::Opts, *};
use crate::{
	geom::El,
	model::{Color, Easing, InkPoint, Pen, Pressure, Swatch},
};

fn ink(points: &[(f64, f64, f32)], pressure: Pressure, easing: Easing) -> Ink {
	Ink {
		pen: Pen::Ink,
		color: Color::Swatch(Swatch::INK),
		size: 8.0,
		points: points
			.iter()
			.map(|&(x, y, pressure)| InkPoint { x: x as f32, y: y as f32, pressure })
			.collect(),
		pressure,
		thinning: 0.62,
		smoothing: 0.5,
		streamline: 0.3,
		easing,
		nib: None,
		closed: false,
		fill: None,
		fill_style: Default::default(),
	}
}

fn outline_points(ink: &Ink) -> Vec<DVec2> {
	let opts = Opts::of(ink);
	freehand::outline_points(&freehand::stroke_points(&ink.points, &opts), &opts)
}

/// The largest distance from the x axis of outline points with x in
/// `lo..hi`: the stroke's half width there.
fn half_width(outline: &[DVec2], lo: f64, hi: f64) -> f64 {
	outline
		.iter()
		.filter(|p| p.x > lo && p.x < hi)
		.map(|p| p.y.abs())
		.fold(0.0, f64::max)
}

/// Closed polygons approximating a path (quadratics split in 8).
fn flatten(path: &Path, offset: DVec2) -> Vec<Vec<DVec2>> {
	let mut loops = Vec::new();
	let mut current: Vec<DVec2> = Vec::new();
	for el in &path.els {
		match *el {
			El::Move(p) => {
				if current.len() > 2 {
					loops.push(std::mem::take(&mut current));
				}
				current = vec![p + offset];
			},
			El::Line(p) => current.push(p + offset),
			El::Quad(c, p) => {
				let a = current[current.len() - 1];
				let (c, p) = (c + offset, p + offset);
				for i in 1..=8 {
					let t = f64::from(i) / 8.0;
					current.push(a * (1.0 - t) * (1.0 - t) + c * 2.0 * t * (1.0 - t) + p * t * t);
				}
			},
			El::Cubic(..) => unreachable!("ink outlines are quadratic"),
			El::Close => loops.push(std::mem::take(&mut current)),
		}
	}
	if current.len() > 2 {
		loops.push(current);
	}
	loops
}

/// The x spans of row `y` inside `loops` filled together (nonzero).
fn spans(loops: &[Vec<DVec2>], y: f64) -> Vec<(f64, f64)> {
	let mut crossings = Vec::new();
	for poly in loops {
		for i in 0..poly.len() {
			let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
			let dir = if a.y <= y && b.y > y {
				1
			} else if b.y <= y && a.y > y {
				-1
			} else {
				continue;
			};
			crossings.push((a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x), dir));
		}
	}
	crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
	let (mut out, mut winding, mut start) = (Vec::new(), 0, 0.0);
	for (x, dir) in crossings {
		if winding == 0 {
			start = x;
		}
		winding += dir;
		if winding == 0 {
			out.push((start, x));
		}
	}
	out
}

fn inside(spans: &[(f64, f64)], x: f64) -> bool {
	spans.iter().any(|&(a, b)| a <= x && x < b)
}

#[test]
fn outline_is_a_closed_smooth_path() {
	let stroke =
		ink(&[(0.0, 0.0, 0.5), (30.0, 10.0, 0.5), (60.0, 0.0, 0.5)], Pressure::Real, Easing::Pen);
	let path = outline(&stroke);
	let Some(El::Move(start)) = path.els.first().copied() else {
		panic!("starts with a move");
	};
	assert_eq!(path.els.last(), Some(&El::Close));
	let Some(El::Quad(_, end)) = path.els[path.els.len() - 2..].first().copied() else {
		panic!("quadratic segments");
	};
	assert!(end.distance(start) < 1e-9, "the last curve returns to the start");
	assert!(
		path.els[1..path.els.len() - 1]
			.iter()
			.all(|el| matches!(el, El::Quad(..)))
	);
}

#[test]
fn straight_constant_pressure_stroke_is_symmetric() {
	let points: Vec<_> = (0..=50).map(|i| (f64::from(i) * 2.0, 0.0, 0.5)).collect();
	let stroke = ink(&points, Pressure::Real, Easing::Pen);
	let polygon = outline_points(&stroke);
	let b = outline(&stroke).bounds().unwrap();
	assert!((b.y + b.h + b.y).abs() < 1e-6, "as wide above as below: {b:?}");
	let radius = 8.0 * (0.5_f64 * 0.65 + (0.5 * std::f64::consts::FRAC_PI_2).sin() * 0.35);
	assert!((b.h / 2.0 - radius).abs() < 1e-6, "half width is the radius at half pressure");
	// The rails mirror each other.
	let above = polygon
		.iter()
		.filter(|p| p.y < -1e-9 && p.x > 10.0 && p.x < 90.0)
		.count();
	let below = polygon
		.iter()
		.filter(|p| p.y > 1e-9 && p.x > 10.0 && p.x < 90.0)
		.count();
	assert_eq!(above, below);
}

#[test]
fn real_pressure_thins_where_pressure_is_low() {
	let points: Vec<_> = (0..=100)
		.map(|i| (f64::from(i) * 2.0, 0.0, i as f32 / 100.0))
		.collect();
	let polygon = outline_points(&ink(&points, Pressure::Real, Easing::Pen));
	let light = half_width(&polygon, 30.0, 50.0);
	let firm = half_width(&polygon, 150.0, 170.0);
	assert!(light < firm * 0.85, "light {light} vs firm {firm}");
}

/// A pen stroke with `brush` at size 4 through page `samples` (x, y, raw
/// pressure), finished.
fn drawn(brush: Brush, samples: impl IntoIterator<Item = (f64, f64, f32)>) -> Ink {
	let mut drawing = Drawing::new(Input::Pen, Pen::Ink, brush, 4.0, Color::Swatch(Swatch::INK));
	for (i, (x, y, pressure)) in samples.into_iter().enumerate() {
		let time_ms = i as f64 * 4.0;
		drawing.push(Sample { pos: DVec2::new(x, y), pressure, time_ms }, 1.0);
	}
	drawing.finish().expect("a stroke").1
}

/// The half width of a straight pen stroke drawn at a steady raw
/// `pressure` with the pen preset, size 4, measured mid-stroke.
fn pen_half_width(pressure: f32) -> f64 {
	let stroke = drawn(Brush::Pen, (0..=60).map(|i| (f64::from(i) * 4.0, 0.0, pressure)));
	half_width(&outline_points(&stroke), 100.0, 140.0)
}

#[test]
fn pen_pressure_shapes_the_width_evenly() {
	let widths: Vec<f64> = [0.0, 0.05, 0.1, 0.24, 0.35, 0.6, 1.0]
		.into_iter()
		.map(pen_half_width)
		.collect();
	assert!(widths.is_sorted_by(|a, b| a < b), "heavier is wider: {widths:?}");
	let [feather, _, writing, average, heavy, firm, full] = widths[..] else {
		unreachable!()
	};
	assert!(feather > 1.0, "a feather touch still draws: {feather}");
	// An average touch draws 1.16× the nominal size, a 2.32 half width.
	assert!((average - 2.32).abs() < 0.05, "average touch {average}");
	let (ordinary, firmer) = (heavy / writing, firm / writing);
	assert!((1.4..1.55).contains(&ordinary), "light to heavy writing: {ordinary}");
	assert!((1.65..1.8).contains(&firmer), "light writing to a firm press: {firmer}");
	assert!((2.3..2.7).contains(&(full / feather)), "feather to full force: {}", full / feather);
}

#[test]
fn a_press_at_the_end_of_a_stroke_cannot_balloon() {
	// Level writing, then the pen slows to a crawl over its last size and
	// presses down hard (the end of a hook).
	let mut samples: Vec<_> = (0..=40).map(|i| (f64::from(i) * 4.0, 0.0, 0.2)).collect();
	samples.extend((1..=16).map(|i| (160.0 + f64::from(i) * 0.25, 0.0, 1.0)));
	let stroke = drawn(Brush::Pen, samples);
	let polygon = outline_points(&stroke);
	let (body, end) = (half_width(&polygon, 100.0, 140.0), half_width(&polygon, 150.0, 170.0));
	// One size of travel allows a pressure change of `SLEW`: under 10% (the
	// old pen doubled its width here).
	assert!(end - body < 0.25, "the end swells by {} over {body}", end - body);
	assert!(end >= body, "but it still follows the press");
}

#[test]
fn a_hard_landing_does_not_blot_the_start() {
	// The Pencil's first forces read hard as it lands slowly, then settle to
	// ordinary writing (the old pen drew a blot 1.5× as wide).
	let landing = (0..3).map(|i| (f64::from(i), 0.0, 1.0));
	let writing = (1..=40).map(|i| (2.0 + f64::from(i) * 4.0, 0.0, 0.24));
	let stroke = drawn(Brush::Pen, landing.chain(writing));
	let polygon = outline_points(&stroke);
	let (start, body) = (half_width(&polygon, -10.0, 8.0), half_width(&polygon, 100.0, 140.0));
	assert!(start < body * 1.04, "start {start} vs body {body}");
}

#[test]
fn monoline_keeps_its_width_whatever_the_pressure() {
	let samples = (0..=60).map(|i| (f64::from(i) * 4.0, 0.0, i as f32 / 60.0));
	let polygon = outline_points(&drawn(Brush::Monoline, samples));
	for x in [20.0, 80.0, 140.0, 200.0] {
		let w = half_width(&polygon, x, x + 10.0);
		assert!((w - 2.0).abs() < 1e-6, "half the size at x {x}: {w}");
	}
}

/// The half width across a straight fountain pen stroke heading `degrees`
/// (clockwise from +x, as seen), measured mid-stroke.
fn fountain_half_width(degrees: f64) -> f64 {
	let d = DVec2::from_angle(degrees.to_radians());
	let stroke = drawn(
		Brush::Fountain,
		(0..=40).map(|i| {
			let p = d * f64::from(i) * 4.0;
			(p.x, p.y, 0.24)
		}),
	);
	let middle = stroke.points[20];
	let middle = DVec2::new(f64::from(middle.x), f64::from(middle.y));
	outline_points(&stroke)
		.iter()
		.map(|&p| p - middle)
		.filter(|p| p.dot(d).abs() < 30.0)
		.map(|p| d.perp_dot(p).abs())
		.fold(0.0, f64::max)
}

#[test]
fn a_fountain_pen_is_broad_across_its_nib_and_thin_along_it() {
	// The nib runs up and to the right: a stroke that way is a hairline,
	// one down and to the right takes the whole nib.
	let along = fountain_half_width(-45.0);
	let across = fountain_half_width(45.0);
	let (level, upright) = (fountain_half_width(0.0), fountain_half_width(90.0));
	assert!(along < 0.6, "hairline {along}");
	assert!(across > 3.2, "broad {across}");
	assert!((level - upright).abs() < 0.05, "level {level} and upright {upright} match");
	assert!(along < level && level < across);
	// Reversed, a stroke is as wide: the nib has no front.
	assert!((fountain_half_width(225.0) - across).abs() < 0.05);
	assert!((fountain_half_width(135.0) - along).abs() < 0.05);
}

/// A pen loop of `radius` around (50, 50), a turn and a quarter pressed
/// harder and harder, at size 4.
fn pen_loop(brush: Brush, radius: f64) -> Ink {
	drawn(
		brush,
		(0..=50).map(|i| {
			let a = f64::from(i) * 0.16;
			(50.0 + radius * a.cos(), 50.0 + radius * a.sin(), 0.2 + i as f32 * 0.015)
		}),
	)
}

#[test]
fn small_loops_are_round_discs_that_grow_with_the_loop() {
	let tip = params(Input::Pen, Pen::Ink, Brush::Pen, 4.0).tip_radius();
	let mut previous: Option<f64> = None;
	for step in 2..=13 {
		let radius = f64::from(step) * 0.5;
		let stroke = pen_loop(Brush::Pen, radius);
		let path = outline(&stroke);
		let b = path.bounds().unwrap();
		let center = b.center();
		let distances: Vec<f64> = flatten(&path, DVec2::ZERO)
			.concat()
			.iter()
			.map(|p| p.distance(center))
			.collect();
		let (near, far) = distances
			.iter()
			.fold((f64::MAX, 0.0_f64), |(lo, hi), &d| (lo.min(d), hi.max(d)));
		// No lumps, no ears: every edge point as far from the center.
		assert!(far / near < 1.02, "loop {radius}: edge from {near} to {far}");
		assert!((far - (radius + tip)).abs() < 0.2, "loop {radius}: covers it, {far}");
		// No cliff: the disc grows as the loop does.
		if let Some(before) = previous {
			assert!(far > before && far - before < 0.7, "loop {radius}: {before} → {far}");
		}
		previous = Some(far);
	}
	// A loop past three and a half sizes is drawn: a ring.
	let ring = outline(&pen_loop(Brush::Pen, 9.0));
	let b = ring.bounds().unwrap();
	let row = spans(&flatten(&ring, DVec2::ZERO), b.center().y);
	assert!(!inside(&row, b.center().x), "an open ring: {row:?}");
	// A fountain pen's scribble is its lozenge, grown alike.
	let small = outline(&pen_loop(Brush::Fountain, 1.0)).bounds().unwrap();
	let large = outline(&pen_loop(Brush::Fountain, 4.0)).bounds().unwrap();
	assert!(large.w > small.w + 4.0, "{small:?} → {large:?}");
}

#[test]
fn zigzags_turn_sharply_without_knees() {
	// A zigzag sampled 4 units apart at an average touch, size 4: the line
	// reaches every corner (streamlining would cut it and bend back: a
	// knee), and no outline point pokes past the tip (the library's spur).
	let corners = [(0.0, 0.0), (30.0, 60.0), (60.0, 0.0), (90.0, 60.0), (120.0, 0.0)];
	let mut samples = Vec::new();
	for &[(ax, ay), (bx, by)] in corners.array_windows() {
		let (a, b) = (DVec2::new(ax, ay), DVec2::new(bx, by));
		let n = (a.distance(b) / 4.0).ceil() as u32;
		samples.extend((0..n).map(|i| a.lerp(b, f64::from(i) / f64::from(n))));
	}
	samples.push(DVec2::new(120.0, 0.0));
	for brush in [Brush::Pen, Brush::Monoline] {
		let stroke = drawn(brush, samples.iter().map(|p| (p.x, p.y, 0.24)));
		let shift = stroke.points[0];
		let shift = DVec2::new(f64::from(shift.x), f64::from(shift.y));
		let line: Vec<DVec2> = corners
			.iter()
			.map(|&(x, y)| DVec2::new(x, y) + shift)
			.collect();
		let off = |p: DVec2| {
			line
				.array_windows()
				.map(|&[a, b]| {
					let d = b - a;
					let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
					p.distance(a + d * t)
				})
				.fold(f64::MAX, f64::min)
		};
		let tip = params(Input::Pen, Pen::Ink, brush, 4.0).tip_radius();
		let worst = outline_points(&stroke)
			.into_iter()
			.map(off)
			.fold(0.0, f64::max);
		assert!(worst < tip + 1e-3, "{brush:?}: an outline point {worst} off the line");
		let opts = Opts::of(&stroke);
		let points = freehand::stroke_points(&stroke.points, &opts);
		for &c in &line[1..4] {
			let near = points
				.iter()
				.map(|p| p.point.distance(c))
				.fold(f64::MAX, f64::min);
			assert!(near < 1e-4, "{brush:?}: corner {c} cut by {near}");
		}
	}
}

#[test]
fn a_fountain_pen_dot_is_its_nib_shape() {
	let stroke = drawn(Brush::Fountain, [(10.0, 10.0, 0.5)]);
	assert_eq!(stroke.points.len(), 1);
	let tap = DVec2::new(f64::from(stroke.points[0].x), f64::from(stroke.points[0].y));
	let polygon = outline_points(&stroke);
	assert!(polygon.len() > 13);
	let nib = DVec2::from_angle(-std::f64::consts::FRAC_PI_4);
	let reach = |d: DVec2| {
		polygon
			.iter()
			.map(|&p| (p - tap).dot(d))
			.fold(0.0, f64::max)
	};
	let (long, short) = (reach(nib), reach(nib.perp()));
	assert!(long > short * 1.2, "longer along the nib: {long} vs {short}");
	let b = outline(&stroke).bounds().unwrap();
	assert!(b.center().distance(tap) < 0.1, "centered on the tap");
}

#[test]
fn a_two_point_stroke_keeps_its_pressure() {
	let width = |pressure: f32| {
		let stroke = ink(&[(0.0, 0.0, pressure), (40.0, 0.0, pressure)], Pressure::Real, Easing::Pen);
		half_width(&outline_points(&stroke), 10.0, 30.0)
	};
	let (light, firm) = (width(0.1), width(0.9));
	assert!(light < firm * 0.6, "light {light} vs firm {firm}");
}

#[test]
fn simulated_pressure_thins_where_the_stroke_is_fast() {
	let mut points: Vec<_> = (0..=80).map(|i| (f64::from(i), 0.0, 0.5)).collect();
	points.extend((1..=30).map(|i| (80.0 + f64::from(i) * 12.0, 0.0, 0.5)));
	let polygon = outline_points(&ink(&points, Pressure::Simulated, Easing::Sine));
	let slow = half_width(&polygon, 50.0, 70.0);
	let fast = half_width(&polygon, 250.0, 350.0);
	assert!(fast < slow * 0.8, "fast {fast} vs slow {slow}");
}

#[test]
fn a_single_point_draws_a_dot() {
	for points in [vec![(10.0, 20.0, 0.5)], vec![(10.0, 20.0, 0.5); 4]] {
		let stroke = ink(&points, Pressure::Real, Easing::Pen);
		let polygon = outline_points(&stroke);
		assert_eq!(polygon.len(), 13);
		let distances: Vec<f64> = polygon
			.iter()
			.map(|p| p.distance(DVec2::new(10.0, 20.0)))
			.collect();
		assert!(distances.iter().all(|d| (d - distances[0]).abs() < 1e-9), "a circle");
		assert!(distances[0] > 1.0, "visible");
		let b = outline(&stroke).bounds().unwrap();
		assert!(b.center().distance(DVec2::new(10.0, 20.0)) < 0.5, "centered on the tap");
	}
}

#[test]
fn bounds_hold_the_outline() {
	let wave: Vec<_> = (0..200)
		.map(|i| {
			let t = f64::from(i) * 0.1;
			(t * 15.0, (t * 1.7).sin() * 40.0, ((t * 0.9).cos() * 0.5 + 0.5) as f32)
		})
		.collect();
	let corner = [(0.0, 0.0, 1.0), (100.0, 0.0, 1.0), (0.0, 3.0, 1.0)];
	let mut strokes = vec![
		ink(&wave, Pressure::Real, Easing::Linear),
		ink(&wave, Pressure::Simulated, Easing::Sine),
		ink(&corner, Pressure::Real, Easing::Pen),
		ink(&[(5.0, 5.0, 1.0)], Pressure::Real, Easing::Pen),
	];
	for points in [&wave[..], &corner, &[(5.0, 5.0, 1.0)]] {
		let mut fountain = ink(points, Pressure::Real, Easing::Pen);
		rebrush(&mut fountain, Brush::Fountain);
		strokes.push(fountain);
	}
	let mut highlighter = ink(&wave, Pressure::Simulated, Easing::Sine);
	highlighter.thinning = 0.0;
	highlighter.size = 24.0;
	strokes.push(highlighter);
	for stroke in &strokes {
		let outer = bounds(stroke);
		let inner = outline(stroke).bounds().unwrap();
		assert!(outer.outset(1e-9).contains_rect(&inner), "{outer:?} ⊉ {inner:?}");
	}
}

#[test]
fn centerline_is_smoothed_and_keeps_the_ends() {
	let points: Vec<_> = (0..40)
		.map(|i| (f64::from(i) * 5.0, if i % 2 == 0 { 0.0 } else { 3.0 }, 0.5))
		.collect();
	let stroke = ink(&points, Pressure::Real, Easing::Pen);
	let line = centerline(&stroke);
	assert_eq!(line[0], DVec2::ZERO);
	assert_eq!(line[line.len() - 1], DVec2::new(195.0, 3.0));
	let interior = &line[4..line.len() - 4];
	assert!(interior.iter().all(|p| p.y > 0.5 && p.y < 2.5), "tremor is smoothed out");
	assert_eq!(centerline(&ink(&[(4.0, 4.0, 0.5)], Pressure::Real, Easing::Pen)), [DVec2::splat(
		4.0
	)]);
}

/// A long wavy stroke, page samples.
fn wave(n: usize) -> Vec<Sample> {
	(0..n)
		.map(|i| {
			let t = i as f64 * 0.05;
			Sample {
				pos:      DVec2::new(1000.0 + t * 40.0, -500.0 + (t * 0.8).sin() * 60.0),
				pressure: (0.5 + 0.4 * (t * 1.3).sin()) as f32,
				time_ms:  i as f64 * 8.0,
			}
		})
		.collect()
}

#[test]
fn wet_chunks_cover_what_the_finished_stroke_covers() {
	for (input, pen, brush) in [
		(Input::Pen, Pen::Ink, Brush::Pen),
		(Input::Mouse, Pen::Ink, Brush::Pen),
		(Input::Mouse, Pen::Highlighter, Brush::Pen),
		(Input::Pen, Pen::Ink, Brush::Fountain),
		(Input::Mouse, Pen::Ink, Brush::Fountain),
		(Input::Pen, Pen::Ink, Brush::Monoline),
	] {
		let mut drawing = Drawing::new(input, pen, brush, 6.0, Color::Swatch(Swatch::INK));
		for sample in wave(600) {
			drawing.push(sample, 1.0);
		}
		let wet = drawing.wet().unwrap();
		assert!(wet.chunks.len() >= 5, "a long stroke is baked in chunks");
		let origin = wet.transform.translation;
		let mut wet_loops: Vec<Vec<DVec2>> = wet
			.chunks
			.iter()
			.flat_map(|chunk| flatten(chunk, origin))
			.collect();
		wet_loops.extend(flatten(&wet.tail, origin));
		let (corner, finished) = drawing.finish().unwrap();
		let full = flatten(&outline(&finished), corner);

		let b = bounds(&finished);
		let (lo, hi) = (corner + b.origin(), corner + b.max());
		let (mut both, mut only_full, mut only_wet) = (0, 0, 0);
		let step = 0.5;
		let cells = ((hi - lo) / step).ceil();
		for row in 0..cells.y as u32 {
			let y = lo.y + f64::from(row) * step;
			let row_full = spans(&full, y);
			// Each chunk is its own contour: covered when any contour
			// winds around the point.
			let row_wet: Vec<(f64, f64)> = wet_loops
				.iter()
				.flat_map(|l| spans(std::slice::from_ref(l), y))
				.collect();
			for column in 0..cells.x as u32 {
				let x = lo.x + f64::from(column) * step;
				match (inside(&row_full, x), inside(&row_wet, x)) {
					(true, true) => both += 1,
					(true, false) => only_full += 1,
					(false, true) => only_wet += 1,
					(false, false) => {},
				}
			}
		}
		let area = f64::from(both + only_full);
		assert!(
			f64::from(only_full) / area < 0.01 && f64::from(only_wet) / area < 0.01,
			"{pen:?}/{input:?}/{brush:?}: {both} shared, {only_full} only finished, {only_wet} only \
			 wet"
		);
	}
}

#[test]
fn wet_work_per_sample_is_bounded() {
	let mut drawing =
		Drawing::new(Input::Mouse, Pen::Ink, Brush::Pen, 4.0, Color::Swatch(Swatch::INK));
	let samples = wave(5000);
	let mut previous: Vec<Arc<Path>> = Vec::new();
	let mut max_tail = 0;
	for (i, sample) in samples.into_iter().enumerate() {
		drawing.push(sample, 1.0);
		let wet = drawing.wet().unwrap();
		assert!(wet.chunks.len() >= previous.len(), "chunks are never dropped");
		for (old, new) in previous.iter().zip(&wet.chunks) {
			assert!(Arc::ptr_eq(old, new), "sample {i}: a baked chunk was rebuilt");
		}
		max_tail = max_tail.max(wet.tail.els.len());
		previous = wet.chunks;
	}
	// 5k samples, 61 new stroke points per chunk, at least 32 left to the
	// tail.
	assert!((75..=82).contains(&previous.len()), "{} chunks", previous.len());
	assert!(max_tail < 250, "the tail stays short: {max_tail} elements");
}

#[test]
fn wet_matches_the_finished_outline_before_any_chunk() {
	let mut drawing =
		Drawing::new(Input::Pen, Pen::Ink, Brush::Pen, 6.0, Color::Swatch(Swatch::INK));
	for sample in wave(40) {
		drawing.push(sample, 1.0);
	}
	let wet = drawing.wet().unwrap();
	assert!(wet.chunks.is_empty());
	let origin = wet.transform.translation;
	let (corner, finished) = drawing.finish().unwrap();
	let a = wet.tail.bounds().unwrap();
	let b = outline(&finished).bounds().unwrap();
	assert!((origin + a.origin()).distance(corner + b.origin()) < 1e-3);
	assert!((origin + a.max()).distance(corner + b.max()) < 1e-3);
}

/// A stroke round the 200-unit square from the origin (right, down, left,
/// then up the left side), ending `gap` below where it began; samples every
/// 5 units at size 8.
fn square(gap: f64) -> Ink {
	let corners = [
		DVec2::ZERO,
		DVec2::new(200.0, 0.0),
		DVec2::new(200.0, 200.0),
		DVec2::new(0.0, 200.0),
		DVec2::new(0.0, gap),
	];
	let mut points = vec![(0.0, 0.0, 0.5)];
	for &[a, b] in corners.array_windows() {
		let n = (a.distance(b) / 5.0).ceil() as usize;
		points.extend((1..=n).map(|i| {
			let p = a.lerp(b, i as f64 / n as f64);
			(p.x, p.y, 0.5)
		}));
	}
	ink(&points, Pressure::Simulated, Easing::Sine)
}

#[test]
fn a_stroke_closes_when_it_ends_within_reach_of_its_start() {
	// tldraw's reach at size 8 and 100%: 6 + 2·√6.4 + 100 / (1 + (1 / 0.18)³).
	let reach = 6.0 + 2.0 * 6.4_f64.sqrt() + 100.0 / (1.0 + (1.0 / 0.18_f64).powi(3));
	assert!(closes(&square(reach - 0.05), 1.0), "just inside");
	assert!(!closes(&square(reach + 0.05), 1.0), "just outside");
	assert!(closes(&square(reach + 0.05), 0.1), "zoomed far out it reaches further");
	let marker = Ink { pen: Pen::Highlighter, ..square(1.0) };
	assert!(!closes(&marker, 1.0), "the highlighter never closes");
	let dot =
		ink(&[(0.0, 0.0, 0.5), (15.0, 0.0, 0.5), (1.0, 0.0, 0.5)], Pressure::Simulated, Easing::Sine);
	assert!(!closes(&dot, 1.0), "nor does a scribble");
}

#[test]
fn a_closed_stroke_is_a_band_with_no_ends() {
	let open = square(10.0);
	assert_eq!(flatten(&outline(&open), DVec2::ZERO).len(), 1, "rails joined by caps");
	let rails = flatten(&outline(&Ink { closed: true, ..open }), DVec2::ZERO);
	assert_eq!(rails.len(), 2, "each rail its own ring: no caps");
	// Across the middle: the left and right sides, the inside clear.
	let row = spans(&rails, 100.0);
	assert_eq!(row.len(), 2, "{row:?}");
	assert!(!inside(&row, 100.0));
	// Between its ends the band runs on.
	assert!(inside(&spans(&rails, 7.0), 0.0));
}
