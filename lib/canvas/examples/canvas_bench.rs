//! Frame-time benchmark of the canvas renderer, headless and offscreen at
//! 1440×900 CSS px @2x over a synthetic board of 10 000 shapes (5 000 pen
//! strokes of 100–400 points, labelled boxes, arrows, text).
//!
//! For idle repaint, pan, zoom gesture, dragging one shape and committing a
//! stroke it reports the CPU time per frame: the painter's scene build
//! (`Document::update` + `Document::frame`), `gfx` planning and encoding.
//! Each scenario runs at three zooms: 1 (detail), 0.25 and the whole board
//! (`fit`), or at the zooms given as arguments.
//!
//! `cango run --release -p aiden-canvas --example canvas_bench [zoom|fit
//! ...]`

mod common;

use aiden_canvas::{
	camera::Camera,
	doc::Doc,
	model::{Change, Color, Op, Pen, Swatch},
};
use aiden_math::DVec2;

use crate::common::{Harness, Rng, Timing, board, ink, place, scribble};

/// Frames measured per scenario (after warm-up).
const FRAMES: usize = 90;
/// The board: 100×100 cells of 220 page units.
const COLS: usize = 100;
const CELL: f64 = 220.0;

fn main() {
	let snapshot = board(COLS, COLS, CELL);
	let shapes = snapshot.shapes.len();
	let start = std::time::Instant::now();
	let doc = Doc::new(snapshot);
	let index_ms = start.elapsed().as_secs_f64() * 1e3;
	let Some(mut h) = Harness::new(doc, 1440.0, 900.0, 2.0) else {
		println!("no GPU");
		return;
	};
	println!("{shapes} shapes indexed in {index_ms:.1} ms; 1440x900 @2x");
	let world = COLS as f64 * CELL;
	let center = DVec2::splat(world * 0.5);
	let fit = 1440.0 / world;
	let mut zooms: Vec<f64> = std::env::args()
		.skip(1)
		.filter_map(|a| {
			if a == "fit" {
				Some(fit)
			} else {
				a.parse().ok()
			}
		})
		.collect();
	if zooms.is_empty() {
		zooms = vec![1.0, 0.25, fit];
	}
	for zoom in zooms {
		let camera = Camera { origin: center - DVec2::new(720.0, 450.0) / zoom, zoom };
		h.state().camera = camera;
		let first = std::time::Instant::now();
		let t = h.frame(16.0);
		let built = h.state().renderer.stats();
		println!(
			"\nzoom {zoom:.3}: first frame {:.1} ms wall (build {:.1}, plan {:.1}), {} tiles, {} \
			 shape draws, {} entries built",
			first.elapsed().as_secs_f64() * 1e3,
			t.build,
			t.plan,
			built.tiles,
			built.shapes,
			built.built
		);
		for _ in 0..5 {
			h.frame(16.0);
		}
		run(&mut h, "idle", |_, _| {});
		run(&mut h, "pan", |h, i| {
			let s = &mut *h.state();
			let step = if (i / 45) % 2 == 0 { 1.0 } else { -1.0 };
			s.camera.origin += DVec2::new(7.3, 3.1) * step / s.camera.zoom;
		});
		h.state().camera = camera;
		run(&mut h, "zoom", |h, i| {
			let s = &mut *h.state();
			s.moving = true;
			let k = if i < FRAMES / 2 { 1.012 } else { 1.0 / 1.012 };
			s.camera = s
				.camera
				.zoomed_about(DVec2::new(720.0, 450.0), s.camera.zoom * k);
		});
		{
			let s = &mut *h.state();
			s.moving = false;
			s.camera = camera;
		}
		h.frame(200.0);
		let dragged = pick(&h, camera);
		run(&mut h, "drag", |h, i| {
			let s = &mut *h.state();
			let Some(mut shape) = dragged.and_then(|id| s.doc.shape(id).cloned()) else {
				return;
			};
			let step = if (i / 45) % 2 == 0 { 2.5 } else { -2.5 };
			shape.x += step;
			shape.y += step * 0.5;
			s.doc.apply(&Change::from(Op::Put(shape)));
		});
		let mut rng = Rng::new(99);
		let mut seed = 1000;
		run(&mut h, "commit", |h, _| {
			let s = &mut *h.state();
			seed += 1;
			let at = s
				.camera
				.to_page(DVec2::new(rng.range(100.0, 1300.0), rng.range(100.0, 800.0)));
			let points = scribble(&mut rng, 250, 120.0 / s.camera.zoom.max(0.25));
			let kind = ink(points, Color::Swatch(Swatch::BLUE), 6.0, Pen::Ink);
			let mut shape = place(vec![(at, 0.0, kind)], seed).remove(0);
			shape.index = aiden_canvas::model::ZIndex::between(
				s.doc
					.paint_order()
					.last()
					.and_then(|id| s.doc.shape(*id))
					.map(|s| &s.index),
				None,
			);
			s.doc.apply(&Change::from(Op::Put(shape)));
		});
	}
}

/// The labelled box nearest the view's center.
fn pick(h: &Harness, camera: Camera) -> Option<aiden_canvas::model::Id> {
	let s = h.state();
	let mut ids = Vec::new();
	let c = camera.to_page(DVec2::new(720.0, 450.0));
	let r = 600.0 / camera.zoom;
	s.doc.query(
		aiden_canvas::geom::DRect::from_center_size(c, aiden_math::DSize::new(2.0 * r, 2.0 * r)),
		&mut ids,
	);
	ids.into_iter()
		.filter_map(|id| {
			let shape = s.doc.shape(id)?;
			matches!(shape.kind, aiden_canvas::model::Kind::Geo(_))
				.then(|| (id, (DVec2::new(shape.x, shape.y) - c).length()))
		})
		.min_by(|a, b| a.1.total_cmp(&b.1))
		.map(|(id, _)| id)
}

/// Runs `step` before each of [`FRAMES`] frames and prints the CPU time
/// percentiles.
fn run(h: &mut Harness, name: &str, mut step: impl FnMut(&mut Harness, usize)) {
	let mut times: Vec<Timing> = Vec::with_capacity(FRAMES);
	for i in 0..FRAMES {
		step(h, i);
		times.push(h.frame(16.0));
	}
	let stats = h.state().renderer.stats();
	let pct = |f: &dyn Fn(&Timing) -> f64, q: f64| {
		let mut v: Vec<f64> = times.iter().map(f).collect();
		v.sort_by(f64::total_cmp);
		v[((v.len() - 1) as f64 * q).round() as usize]
	};
	println!(
		"  {name:<7} total p50 {:5.2} p95 {:5.2} max {:6.2} ms | build p50 {:5.2} p95 {:5.2} | plan \
		 p50 {:5.2} p95 {:5.2} | encode p50 {:5.2} | {} tiles {} draws",
		pct(&Timing::total, 0.5),
		pct(&Timing::total, 0.95),
		pct(&Timing::total, 1.0),
		pct(&|t| t.build, 0.5),
		pct(&|t| t.build, 0.95),
		pct(&|t| t.plan, 0.5),
		pct(&|t| t.plan, 0.95),
		pct(&|t| t.encode, 0.5),
		stats.tiles,
		stats.shapes,
	);
}
