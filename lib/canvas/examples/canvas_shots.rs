//! Renders a small board with every kind of shape and chrome to PNGs in
//! both themes and the clean and sketch looks:
//! `target/canvas-shot-{light,dark}-{clean,sketch}.png`, plus a zoomed-in
//! frame held mid-gesture (`target/canvas-shot-held.png`), and the bench's
//! dense board from zoom 1 out to 0.065, where pen strokes draw thinned
//! (`target/canvas-shot-dense-<zoom>.png`).
//!
//! `cango run --release -p aiden-canvas --example canvas_shots`

mod common;

use std::sync::Arc;

use aiden_canvas::{
	doc::Doc,
	ink,
	model::{Color, Form, Image, Kind, Look, Meta, Paper, Pen, Route, Snapshot, Swatch},
	overlay::{Guide, Overlay, Pill, Preview, Selection, Tip, TipKind, Wet},
};
use aiden_math::{DAffine2, DRect, DVec2};

use crate::common::{Harness, Rng, arrow, geo, ink as ink_kind, picture, place, scribble, text};

fn main() {
	let out = aiden_checkout::crate_dir!().join("../../target");
	std::fs::create_dir_all(&out).expect("target directory");
	for (look, name) in [(Look::Clean, "clean"), (Look::Sketch, "sketch")] {
		for dark in [false, true] {
			let (doc, overlay) = board(look);
			let Some(mut h) = Harness::new(doc, 900.0, 600.0, 2.0) else {
				println!("no GPU");
				return;
			};
			{
				let s = &mut *h.state();
				s.dark = dark;
				s.overlay = overlay;
				s.camera.origin = DVec2::new(-40.0, -40.0);
			}
			let image = h.image();
			let theme = if dark { "dark" } else { "light" };
			let path = out.join(format!("canvas-shot-{theme}-{name}.png"));
			aiden_image::write_png(&path, image.width, image.height, &image.pixels)
				.expect("png writes");
			println!("{}", path.display());
			if look == Look::Clean && !dark {
				// Mid-gesture: zoomed 1.15× past the raster zoom.
				{
					let s = &mut *h.state();
					s.moving = true;
					s.camera = s.camera.zoomed_about(DVec2::new(300.0, 200.0), 1.15);
				}
				let held = h.image();
				let path = out.join("canvas-shot-held.png");
				aiden_image::write_png(&path, held.width, held.height, &held.pixels)
					.expect("png writes");
				println!("{}", path.display());
			}
		}
	}
	let (cols, rows, cell) = (48, 32, 220.0);
	let Some(mut h) = Harness::new(Doc::new(common::board(cols, rows, cell)), 900.0, 600.0, 2.0)
	else {
		return;
	};
	let center = DVec2::new(cols as f64, rows as f64) * cell * 0.5;
	for zoom in [1.0, 0.5, 0.25, 0.15, 0.1, 0.065] {
		{
			let s = &mut *h.state();
			s.camera.origin = center - DVec2::new(450.0, 300.0) / zoom;
			s.camera.zoom = zoom;
		}
		let path = out.join(format!("canvas-shot-dense-{zoom}.png"));
		let image = h.image();
		aiden_image::write_png(&path, image.width, image.height, &image.pixels)
			.expect("png writes");
		println!("{}", path.display());
	}
}

/// The board and an overlay showing every kind of chrome.
fn board(look: Look) -> (Doc, Overlay) {
	let mut rng = Rng::new(3);
	let pale = Some(Color::Swatch(Swatch::PALE));
	let light = Some(Color::Swatch(Swatch::LIGHT));
	let asset = picture();
	let kinds = vec![
		(DVec2::new(0.0, 0.0), 0.0, geo(Form::Rect, 180.0, 100.0, pale, "Pale fill label")),
		(DVec2::new(220.0, 0.0), 0.0, geo(Form::Ellipse, 160.0, 100.0, light, "Ellipse")),
		(
			DVec2::new(420.0, 0.0),
			0.0,
			geo(Form::Diamond, 140.0, 110.0, Some(Color::Swatch(Swatch::BLUE)), "Blue"),
		),
		(DVec2::new(600.0, 20.0), 0.25, geo(Form::Rect, 150.0, 80.0, None, "Rotated label")),
		(DVec2::new(40.0, 190.0), 0.0, arrow(DVec2::new(260.0, 30.0), "calls", Route::Straight)),
		(DVec2::new(380.0, 170.0), 0.0, arrow(DVec2::new(200.0, 90.0), "", Route::Curve)),
		(DVec2::new(20.0, 280.0), 0.0, text("A text box with a few words that wrap", 220.0, 18.0)),
		(
			DVec2::new(300.0, 280.0),
			0.0,
			ink_kind(scribble(&mut rng, 220, 140.0), Color::Swatch(Swatch::INK), 6.0, Pen::Ink),
		),
		(
			DVec2::new(480.0, 290.0),
			0.0,
			ink_kind(scribble(&mut rng, 160, 140.0), Color::Swatch(Swatch::RED), 4.0, Pen::Ink),
		),
		(DVec2::new(10.0, 40.0), 0.0, {
			let pts = (0..60)
				.map(|i| aiden_canvas::model::InkPoint {
					x:        i as f32 * 3.0,
					y:        0.0,
					pressure: 0.5,
				})
				.collect();
			ink_kind(pts, Color::Swatch(Swatch::YELLOW), 24.0, Pen::Highlighter)
		}),
		(
			DVec2::new(660.0, 260.0),
			-0.1,
			Kind::Image(Image { asset: asset.id, w: 160.0, h: 120.0, crop: None }),
		),
		(DVec2::new(20.0, 400.0), 0.0, text("tiny text greeks at low zoom", 200.0, 2.0)),
	];
	let shapes = place(kinds, 11);
	let first = shapes[0].clone();
	let faded = shapes[8].id;
	let meta = Meta { look, paper: Paper::Dots };
	let snapshot = Snapshot { meta, shapes, assets: vec![asset], ..Snapshot::default() };
	let doc = Doc::new(snapshot);
	let frame = DRect::new(first.x, first.y, 180.0, 100.0);
	let Kind::Ink(wet_ink) =
		ink_kind(scribble(&mut rng, 120, 120.0), Color::Swatch(Swatch::GREEN), 5.0, Pen::Ink)
	else {
		unreachable!("ink_kind makes ink")
	};
	let mut preview =
		place(vec![(DVec2::new(300.0, 420.0), 0.0, geo(Form::Rect, 120.0, 60.0, pale, "ghost"))], 99)
			.remove(0);
	preview.opacity = 1.0;
	let overlay = Overlay {
		selection: Some(Selection {
			corners:  frame.corners(),
			resize:   true,
			wrap:     false,
			rotate:   true,
			ends:     None,
			bend:     None,
			vertices: Vec::new(),
			adds:     Vec::new(),
			clones:   false,
		}),
		selected: vec![first.id],
		hover: Some(doc.paint_order()[1]),
		marquee: Some(DRect::new(560.0, 380.0, 120.0, 70.0)),
		guides: vec![
			Guide::Line(DVec2::new(0.0, 100.0), DVec2::new(600.0, 100.0)),
			Guide::Gap(DVec2::new(180.0, 50.0), DVec2::new(220.0, 50.0)),
		],
		wet: Some(Wet {
			transform: DAffine2::from_translation(DVec2::new(120.0, 440.0)),
			color:     Color::Swatch(Swatch::GREEN),
			pen:       Pen::Ink,
			chunks:    vec![Arc::new(ink::outline(&wet_ink))],
			tail:      aiden_canvas::geom::Path::default(),
		}),
		faded: vec![faded],
		previews: vec![Preview { shape: preview, alpha: 0.4 }],
		tip: Some(Tip { at: DVec2::new(520.0, 360.0), radius: 14.0, kind: TipKind::Eraser }),
		progress: Some((DVec2::new(760.0, 440.0), 0.6)),
		pill: Some(Pill { text: "180 × 100".to_owned(), at: DVec2::new(130.0, 165.0) }),
		..Overlay::default()
	};
	(doc, overlay)
}
