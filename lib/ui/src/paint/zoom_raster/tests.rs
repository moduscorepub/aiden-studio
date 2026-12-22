use std::time::Duration;

use aiden_media::Svg;

use super::*;
use crate::{Document, NodeId, Painted, Tag, gfx, headless};

struct Figure {
	svg:  Svg,
	pose: Rect,
	ink:  Rgba,
}

impl Painted for Figure {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		cx.zoom_svg(self.svg.drawing(), self.ink, self.pose, cx.content.raw());
	}
}

const SIZE: [u32; 2] = [128, 32];
const SOURCE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 32"><rect width="256" height="32" fill="currentColor" opacity=".5"/><g fill="blue"><rect x="176" width="4" height="32"/><rect x="40.25" width=".18" height="32"/></g></svg>"#;

struct Page {
	doc:      Document,
	node:     NodeId,
	gpu:      gfx::Gpu,
	renderer: gfx::Renderer,
	wakes:    flume::Receiver<()>,
	now:      f64,
}

impl Page {
	fn new() -> Self {
		let gpu = gfx::Gpu::new().expect("GPU");
		let renderer = gfx::Renderer::new(&gpu);
		let mut doc = Document::new();
		let (wake, wakes) = flume::bounded(1);
		doc.work_wake.set(Wake::Channel(wake));
		assert!(
			doc.add_sheet("test.css", "body{margin:0}div{width:128px;height:32px;overflow:hidden}")
				.is_empty()
		);
		let node = doc.create(Tag::Div);
		doc.append(doc.body(), node);
		doc.set_painted(node, Figure {
			svg:  Svg::parse(SOURCE, None).unwrap(),
			pose: Rect::new(0.0, 0.0, 256.0, 32.0),
			ink:  Rgba::new(1.0, 0.0, 0.0, 1.0),
		});
		doc.set_viewport(SIZE[0] as f32, SIZE[1] as f32, 1.0);
		Self { doc, node, gpu, renderer, wakes, now: 0.0 }
	}

	fn pose(&mut self, x: f32, zoom: f32) {
		self
			.doc
			.update_painted::<Figure, _>(self.node, |f| {
				f.pose = Rect::new(x, 0.0, zoom * 256.0, zoom * 32.0);
			})
			.unwrap();
	}

	fn frame(&mut self) {
		self.now += 16.0;
		self.doc.update(self.now);
		self.paint();
	}

	fn paint(&mut self) {
		self.doc.scene(&self.gpu, &mut self.renderer);
		let (scene, fonts) = self.doc.last_frame();
		self.renderer.render_offscreen(
			&self.gpu,
			scene,
			fonts,
			SIZE[0],
			SIZE[1],
			1.0,
			Rgba::TRANSPARENT,
		);
		assert_eq!(
			self.renderer.frame_timings().side_renders,
			0,
			"even a cold paint must not bake on the foreground renderer"
		);
		assert!(!self.doc.paint().animating, "waiting for GPU work must not drive a paint loop");
	}

	/// Capture's loop: a completion invalidates the appropriate node even if
	/// no virtual time or application frames pass while the GPU works.
	fn settle(&mut self) {
		while headless::settle(headless::Phase::Scene) {
			self.paint();
		}
	}

	fn pixels(&mut self) -> gfx::Image {
		let (scene, fonts) = self.doc.last_frame();
		let image = self.renderer.render_to_image(
			&self.gpu,
			scene,
			fonts,
			SIZE[0],
			SIZE[1],
			1.0,
			Rgba::TRANSPARENT,
		);
		// Consume the test's readback so only the next paint counts against its
		// budget.
		self.renderer.render_offscreen(
			&self.gpu,
			scene,
			fonts,
			SIZE[0],
			SIZE[1],
			1.0,
			Rgba::TRANSPARENT,
		);
		image
	}
}

#[test]
fn background_detail_wakes_an_idle_view_and_refines_the_visible_pixels() {
	let mut page = Page::new();
	page.frame();
	page
		.wakes
		.recv_timeout(Duration::from_secs(10))
		.expect("the overview wakes an idle window");
	page.settle();
	let (x, y) = (92, 16);
	page.pose(-230.0, 8.0);
	page.frame();
	// The retained scene immediately shows the magnified overview. Its blue
	// hairline is less than half an overview texel but over one screen pixel.
	let held = page.pixels().pixel(x, y);
	assert!(held.a() >= 125, "a missing detail tile must not leave a hole: {held:?}");
	page.settle();
	let sharp = page.pixels().pixel(x, y);
	assert!(
		sharp.0[2] > 235 && i16::from(sharp.0[2]) - i16::from(held.0[2]) > 20,
		"{held:?} → {sharp:?}"
	);
	page.pose(2.0, 0.5);
	page.frame();
	assert!(!headless::settle(headless::Phase::Scene), "zoom-out requests no GPU work");
	assert!(page.pixels().pixel(10, 4).0[0] > 245, "whole-image coverage on zoom-out");
}

#[test]
fn adjacent_ready_tiles_preserve_uvs_and_alpha_and_old_jobs_cannot_replace_new_ink() {
	let mut page = Page::new();
	page.frame();
	page.settle();
	page.pose(-282.5, 2.0);
	page.frame();
	page.settle();
	page.pose(-283.5, 2.0);
	page.frame();
	assert!(!headless::settle(headless::Phase::Scene), "warm pan");
	let image = page.pixels();
	let sample = image.pixel(96, 16);
	assert!(sample.0[0] > 245 && (125..=130).contains(&sample.a()), "{sample:?}");
	for x in 97..105 {
		assert_eq!(image.pixel(x, 16), sample, "fractional tile join at 100.5px");
	}
	assert_eq!(image.pixel(72, 16).0[2], 255, "source UVs survive cropping");
	// Replace a source's demand before its deeper viewport has settled.
	page.pose(-230.0, 8.0);
	page.frame();
	page
		.doc
		.update_painted::<Figure, _>(page.node, |f| f.ink = Rgba::new(0.0, 1.0, 0.0, 1.0))
		.unwrap();
	page.frame();
	page.settle();
	let green = page.pixels().pixel(10, 4);
	assert!(green.0[1] > 245 && green.0[0] < 5, "a previous generation won the race: {green:?}");
}
