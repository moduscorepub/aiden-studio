//! Repeating and conic gradients as backgrounds and masks: real Document
//! scenes and GPU pixels.

use aiden_color::Rgba;
use aiden_ui::{Document, NodeId, Tag, gfx};

fn document(css: &str, width: f32, height: f32) -> Document {
	let mut doc = Document::new();
	assert!(
		doc.add_sheet("native-css.css", &format!("body{{margin:0}}*{{box-sizing:border-box}}{css}"))
			.is_empty()
	);
	doc.set_viewport(width, height, 1.0);
	doc
}

fn element(doc: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let node = doc.create(Tag::Div);
	doc.add_class(node, class);
	doc.append(parent, node);
	node
}

fn frame(
	doc: &mut Document,
	gpu: &gfx::Gpu,
	renderer: &mut gfx::Renderer,
	width: u32,
	height: u32,
) -> gfx::Image {
	doc.update(doc.now);
	let scene = doc.scene(gpu, renderer).clone();
	renderer.render_to_image(gpu, &scene, &mut doc.fonts, width, height, 1.0, Rgba::WHITE)
}

#[test]
fn repeating_radial_gradient_repeats_its_rings_out_to_the_box_edge() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		".box{position:absolute;left:0;top:0;width:120px;height:120px;background:\
		 repeating-radial-gradient(circle,red 0 4px,transparent 4px 9px)}",
		120.0,
		120.0,
	);
	let body = doc.body();
	element(&mut doc, body, "box");
	doc.update(0.0);
	let image = frame(&mut doc, &gpu, &mut renderer, 120, 120);
	let red = |x: u32, y: u32| {
		let [r, g, b, _] = image.pixel(x, y).0;
		r > 240 && g < 16 && b < 16
	};
	let white = |x: u32, y: u32| image.pixel(x, y).0.iter().all(|&c| c > 240);
	// Pixel centers sit 1.5 px (red band) or 6.5 px (gap) past a 9 px period
	// boundary measured from the box center (60, 60).
	assert!(red(61, 60), "first cycle: red core");
	assert!(white(66, 60), "first cycle: transparent gap");
	assert!(red(70, 60), "second ring repeats the red band");
	assert!(white(75, 60), "second ring repeats the gap");
	assert!(red(60, 88), "fourth ring repeats vertically");
	assert!(red(31, 60), "rings repeat on the near side too");
}

/// The point `r` px from `center` at `deg` degrees clockwise from up.
fn polar(center: gfx::Vec2, r: f32, deg: f32) -> (u32, u32) {
	let a = deg.to_radians();
	((center.x + r * a.sin()) as u32, (center.y - r * a.cos()) as u32)
}

#[test]
fn conic_gradient_sweeps_clockwise_from_its_start_angle_around_its_center() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// Quarters from 90deg (pointing right) clockwise, about (30, 60); the first
	// stop ends at an angle, the rest at percentages of the turn.
	let mut doc = document(
		".box{position:absolute;left:0;top:0;width:120px;height:120px;background:\
		 conic-gradient(from 90deg at 25% 50%,red 0 90deg,lime 0 50%,blue 0 75%,black 0)}",
		120.0,
		120.0,
	);
	let body = doc.body();
	element(&mut doc, body, "box");
	doc.update(0.0);
	let image = frame(&mut doc, &gpu, &mut renderer, 120, 120);
	let is = |(x, y): (u32, u32), want: [u8; 3]| {
		let px = image.pixel(x, y).0;
		(0..3).all(|c| px[c].abs_diff(want[c]) < 16)
	};
	let c = gfx::Vec2::new(30.0, 60.0);
	assert!(is(polar(c, 25.0, 110.0), [255, 0, 0]), "right, a little down: the first quarter");
	assert!(is(polar(c, 25.0, 200.0), [0, 255, 0]), "down, a little left: the second");
	assert!(is(polar(c, 25.0, 290.0), [0, 0, 255]), "left, a little up: the third");
	assert!(is(polar(c, 25.0, 20.0), [0, 0, 0]), "up, a little right: the last");
}

#[test]
fn repeating_conic_gradients_and_conic_masks_sweep_around_their_center() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.spokes{position:absolute;left:0;top:0;width:120px;height:120px;
		 background:repeating-conic-gradient(red 0 10%,transparent 0 20%)}
		.half{position:absolute;left:0;top:120px;width:120px;height:120px;background:blue;
		 mask-image:conic-gradient(black 0 50%,transparent 0)}
	",
		120.0,
		240.0,
	);
	let body = doc.body();
	element(&mut doc, body, "spokes");
	element(&mut doc, body, "half");
	doc.update(0.0);
	let image = frame(&mut doc, &gpu, &mut renderer, 120, 240);
	let shown = |(x, y): (u32, u32), channel: usize| {
		let px = image.pixel(x, y).0;
		px[channel] > 240 && (0..3).filter(|&c| c != channel).all(|c| px[c] < 16)
	};
	let white = |(x, y): (u32, u32)| image.pixel(x, y).0.iter().all(|&c| c > 240);
	// Spokes: a 72° period, red for its first 36°.
	let c = gfx::Vec2::new(60.0, 60.0);
	assert!(shown(polar(c, 40.0, 18.0), 0), "first spoke");
	assert!(white(polar(c, 40.0, 54.0)), "first gap");
	assert!(shown(polar(c, 40.0, 90.0), 0), "the spoke repeats a period on");
	assert!(white(polar(c, 40.0, 342.0)), "the last gap closes the turn");
	// The mask keeps the half swept first: the right one.
	assert!(shown((100, 180), 2), "right half shows the box");
	assert!(white((20, 180)), "left half is masked out");
}

/// The border and the gradient must clip the result of the blur, not
/// remove the source pixels it samples outside the visible half.
#[test]
fn a_gradient_clips_blur_spill_after_filtering() {
	let Ok(gpu) = gfx::Gpu::new() else { return };
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.box { position:absolute; inset:12px; border-radius:12px; filter:blur(4px);
			background:linear-gradient(90deg,black 0 25%,transparent 25% 50%,black 50%);
			mask-image:linear-gradient(90deg,black 50%,transparent 50%) }
		",
		96.0,
		64.0,
	);
	let body = doc.body();
	element(&mut doc, body, "box");
	let image = frame(&mut doc, &gpu, &mut renderer, 96, 64);
	let gray = |x, y| image.pixel(x, y).0[0];
	assert_eq!(gray(11, 32), 255, "no spill outside the border");
	assert_eq!(gray(12, 12), 255, "the round corner clips the blur");
	assert!(gray(47, 32) < 180, "masked ink still contributes across the cut");
	assert_eq!(gray(48, 32), 255, "no ink on the hidden half");
}

#[test]
fn repeating_gradient_mask_images_repeat_their_cycle() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.stripes{position:absolute;left:0;top:0;width:120px;height:40px;background:blue;
		 mask-image:repeating-linear-gradient(90deg,black 0 4px,transparent 4px 10px)}
		.rings{position:absolute;left:0;top:40px;width:120px;height:120px;background:red;
		 mask-image:repeating-radial-gradient(circle,black 0 4px,transparent 4px 9px)}
	",
		120.0,
		160.0,
	);
	let body = doc.body();
	element(&mut doc, body, "stripes");
	element(&mut doc, body, "rings");
	doc.update(0.0);
	let image = frame(&mut doc, &gpu, &mut renderer, 120, 160);
	let shown = |x: u32, y: u32, channel: usize| {
		let px = image.pixel(x, y).0;
		px[channel] > 240 && (0..3).filter(|&c| c != channel).all(|c| px[c] < 16)
	};
	let white = |x: u32, y: u32| image.pixel(x, y).0.iter().all(|&c| c > 240);
	// Stripes: pixel centers 1.5 px (opaque) or 6.5 px (masked out) into a
	// 10 px period.
	assert!(shown(1, 20, 2), "first stripe shows the box");
	assert!(white(6, 20), "first gap masks the box out");
	assert!(shown(11, 20, 2), "second stripe repeats the opaque band");
	assert!(white(16, 20), "second gap repeats");
	assert!(shown(51, 20, 2), "sixth stripe still repeats");
	// Rings: 9 px period measured from the box center (60, 100).
	assert!(shown(61, 100, 0), "first ring shows the box");
	assert!(white(66, 100), "first gap masks the box out");
	assert!(shown(70, 100, 0), "second ring repeats the opaque band");
	assert!(white(75, 100), "second ring repeats the gap");
	assert!(shown(60, 128, 0), "fourth ring repeats vertically");
}
