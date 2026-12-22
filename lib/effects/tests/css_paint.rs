//! CSS-only native effects through `aiden_effects::Effects`: real
//! Document scenes, GPU pixels and retained images. No `Painted` or kit setup
//! participates in these cases.

use aiden_color::{Rgba, Rgba8};
use aiden_ui::{Document, NodeId, Tag, gfx};

#[path = "../../gfx/tests/support/device.rs"]
mod test_gpu;

test_gpu::batch!(shared_device_regressions:
	shape_stroke_paints_the_band_inside_the_union_contour_and_its_neck,
	hard_union_rounds_a_crossing_but_keeps_equal_shapes_and_gaps_exact,
	outside_shape_stroke_hugs_the_union_past_the_border_box,
	css_bridge_follows_and_releases_a_partner_in_another_fragment,
	css_bridge_follows_scaled_partner_and_drops_at_zero_opacity,
	css_ripple_matrix_and_warp_have_identity_and_visible_nonidentity_pixels,
	shape_union_shapes_backdrop_glass,
	procedural_background_space_round_and_text_no_repeat_keep_css_clipping,
	variable_blur_masks_are_spatial_and_survive_class_change_and_source_removal,
	a_masked_blur_band_matches_separate_post_filter_coverage,
	island_moves_the_panel_its_contents_and_its_neck_between_tools,
);

fn document(css: &str, width: f32, height: f32) -> Document {
	<aiden_effects::Effects as aiden_ui::Plugin>::register();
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

fn changed(a: &gfx::Image, b: &gfx::Image) -> usize {
	a.pixels
		.iter()
		.zip(&b.pixels)
		.filter(|(a, b)| a != b)
		.count()
}

#[cfg_attr(not(target_os = "macos"), test)]
fn shape_stroke_paints_the_band_inside_the_union_contour_and_its_neck() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// Two 40px discs 4px apart: a 16px smooth union joins them with a neck.
	let mut doc = document(
		r"
		.goo { position:absolute; left:10px; top:10px; width:84px; height:40px; background:black;
			-aiden-shape:shape-union(16px, round-rect(0 0 40px 40px / 20px),
				round-rect(44px 0 40px 40px / 20px)) }
		.goo.ring { -aiden-shape-stroke:3px }
		.goo.none { -aiden-shape-stroke:0px }
		",
		104.0,
		60.0,
	);
	let root = doc.root();
	let goo = element(&mut doc, root, "goo");
	let filled = frame(&mut doc, &gpu, &mut renderer, 104, 60);
	doc.add_class(goo, "ring");
	let ring = frame(&mut doc, &gpu, &mut renderer, 104, 60);
	let dark = |image: &gfx::Image, x: u32, y: u32| image.pixel(x, y).0[0] < 128;
	// A disc's center and the neck's middle are interior: filled, then hollow.
	for (x, y) in [(30, 30), (52, 30)] {
		assert!(dark(&filled, x, y), "interior at {x},{y}");
		assert!(!dark(&ring, x, y), "hollow at {x},{y}");
	}
	// The band is as wide across the neck's flank, where the union's blended
	// distance is shallow, as across a disc's own edge.
	let flank = (0..30).filter(|&x| dark(&ring, x, 30)).count();
	let neck = (0..30).filter(|&y| dark(&ring, 52, y)).count();
	assert!((2..=4).contains(&flank), "a 3px band on the disc: {flank}");
	assert!((2..=4).contains(&neck), "a 3px band on the neck: {neck}");
	// The neck's band starts where the neck does, well under the discs' tops.
	let top = |image: &gfx::Image| (0..30).find(|&y| dark(image, 52, y));
	assert!(top(&filled).is_some_and(|y| y > 16));
	assert_eq!(top(&ring), top(&filled));
	// An outline without width shows nothing.
	doc.add_class(goo, "none");
	let none = frame(&mut doc, &gpu, &mut renderer, 104, 60);
	assert!(none.pixels.iter().all(|p| p.0[0] == 255));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn hard_union_rounds_a_crossing_but_keeps_equal_shapes_and_gaps_exact() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// `step`: two 20px capsule ends a pixel apart in height, unioned hard.
	// The left one's right arc falls through the right one's top (y 1) at
	// x ≈ 54.4, crossing it at ~26°: a hard union leaves the pixel at local
	// (54, 0) uncovered (both contours ~.5px below its center).
	// `same`: one rounded rect unioned with itself. `gap`: two squares 1px
	// apart, their facing sides parallel.
	let mut doc = document(
		r"
		.u { position:absolute; left:10px; top:10px; width:100px; height:21px; background:black }
		.step { -aiden-shape:shape-union(0px, round-rect(0 0 60px 20px / 10px),
			round-rect(40px 1px 60px 20px / 10px)) }
		.one { -aiden-shape:shape-union(0px, round-rect(0 0 60px 20px / 10px)) }
		.same { -aiden-shape:shape-union(0px, round-rect(0 0 60px 20px / 10px),
			round-rect(0 0 60px 20px / 10px)) }
		.gap { -aiden-shape:shape-union(0px, round-rect(0 0 20px 20px / 0px),
			round-rect(21px 0 20px 20px / 0px)) }
		",
		120.0,
		40.0,
	);
	let root = doc.root();
	let u = element(&mut doc, root, "u");
	doc.add_class(u, "step");
	let step = frame(&mut doc, &gpu, &mut renderer, 120, 40);
	let red = |image: &gfx::Image, x: u32, y: u32| image.pixel(x, y).0[0];
	// The crossing gets a fillet: its pixel is about half covered.
	assert!(red(&step, 64, 10) < 200, "crease pixel {}", red(&step, 64, 10));
	// Away from the crossing both tops stay where they were.
	assert!(red(&step, 30, 10) < 64 && red(&step, 30, 9) > 240);
	assert!(red(&step, 80, 11) < 64 && red(&step, 80, 10) > 240);
	doc.remove_class(u, "step");
	doc.add_class(u, "one");
	let one = frame(&mut doc, &gpu, &mut renderer, 120, 40);
	doc.remove_class(u, "one");
	doc.add_class(u, "same");
	let same = frame(&mut doc, &gpu, &mut renderer, 120, 40);
	// Contours meeting tangent keep a hard union: a shape unioned with
	// itself is that shape.
	let off = one
		.pixels
		.iter()
		.zip(&same.pixels)
		.flat_map(|(a, b)| a.0.iter().zip(&b.0).map(|(a, b)| a.abs_diff(*b)))
		.max();
	assert!(off.is_some_and(|d| d <= 1), "a shape unioned with itself moved by {off:?}");
	doc.remove_class(u, "same");
	doc.add_class(u, "gap");
	let gap = frame(&mut doc, &gpu, &mut renderer, 120, 40);
	// Facing sides across a gap keep it open.
	assert!(red(&gap, 30, 20) > 240, "gap column {}", red(&gap, 30, 20));
	assert!(red(&gap, 29, 20) < 64 && red(&gap, 31, 20) < 64);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn outside_shape_stroke_hugs_the_union_past_the_border_box() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// The discs of the inside-stroke test, filling their box edge to edge.
	let mut doc = document(
		r"
		.goo { position:absolute; left:10px; top:10px; width:84px; height:40px; background:black;
			-aiden-shape:shape-union(16px, round-rect(0 0 40px 40px / 20px),
				round-rect(44px 0 40px 40px / 20px)) }
		.goo.edge { -aiden-shape-stroke:2px outside }
		",
		104.0,
		60.0,
	);
	let root = doc.root();
	let goo = element(&mut doc, root, "goo");
	let filled = frame(&mut doc, &gpu, &mut renderer, 104, 60);
	doc.add_class(goo, "edge");
	let edge = frame(&mut doc, &gpu, &mut renderer, 104, 60);
	let dark = |image: &gfx::Image, x: u32, y: u32| image.pixel(x, y).0[0] < 128;
	// Interior (a disc's center, the neck's middle) is left out.
	for (x, y) in [(30, 30), (52, 30)] {
		assert!(dark(&filled, x, y), "interior at {x},{y}");
		assert!(!dark(&edge, x, y), "hollow at {x},{y}");
	}
	// Past the border box (x, y < 10) the band shows, 2px wide, ending at
	// the contour: the box clips nothing of it.
	let above: Vec<_> = (0..30).filter(|&y| dark(&edge, 30, y)).collect();
	let left: Vec<_> = (0..30).filter(|&x| dark(&edge, x, 30)).collect();
	assert_eq!(above, [8, 9], "the band above the disc");
	assert_eq!(left, [8, 9], "the band left of the disc");
	// Over the neck the band sits just above where the fill starts.
	let top = (0..30)
		.find(|&y| dark(&filled, 52, y))
		.expect("the neck fills");
	let neck: Vec<_> = (0..30).filter(|&y| dark(&edge, 52, y)).collect();
	assert!(top > 16, "the neck dips under the discs' tops: {top}");
	assert!(
		(1..=3).contains(&neck.len())
			&& neck
				.last()
				.is_some_and(|&y| y + 1 >= top - 1 && y < top + 1),
		"a 2px band just above the neck at {top}: {neck:?}"
	);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn css_bridge_follows_and_releases_a_partner_in_another_fragment() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.dock, .sheet { position:absolute; background:black; border-radius:10px }
		.dock { left:20px; top:60px; width:100px; height:24px;
			-aiden-bridge:bridge(--menu top 10px 12px) }
		.sheet { left:44px; top:20px; width:52px; height:32px;
			-aiden-bridge-name:--menu }
		.sheet.raised { top:8px }
		.shell { position:absolute; inset:0 }
	",
		140.0,
		100.0,
	);
	let body = doc.body();
	let shell = element(&mut doc, body, "shell");
	let sheet = element(&mut doc, shell, "sheet");
	doc.set_retention(shell, aiden_ui::Retention::FRAGMENT);
	let chrome = element(&mut doc, body, "shell");
	doc.set_retention(chrome, aiden_ui::Retention::FRAGMENT);
	element(&mut doc, chrome, "dock");
	let black = Rgba8([0, 0, 0, 255]);
	let white = Rgba8([255, 255, 255, 255]);
	let joined = frame(&mut doc, &gpu, &mut renderer, 140, 100);
	assert_eq!(joined.pixel(55, 55), black, "the open gap becomes ink");
	assert_eq!(joined.pixel(39, 51), white, "the shoulder does not swell");
	doc.add_class(sheet, "raised");
	assert_eq!(frame(&mut doc, &gpu, &mut renderer, 140, 100).pixel(55, 55), white);
	doc.remove_class(sheet, "raised");
	assert_eq!(frame(&mut doc, &gpu, &mut renderer, 140, 100).pixel(55, 55), black);
	doc.remove(shell);
	assert_eq!(frame(&mut doc, &gpu, &mut renderer, 140, 100).pixel(55, 55), white);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn css_bridge_follows_scaled_partner_and_drops_at_zero_opacity() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.dock, .sheet { position:absolute; background:black; border-radius:10px }
		.dock { left:20px; top:60px; width:100px; height:24px;
			-aiden-bridge:bridge(--menu top 10px 12px) }
		.sheet { left:30px; top:20px; width:80px; height:36px;
			transform-origin:50% 100%;
			-aiden-bridge-name:--menu }
		.sheet.scaled { transform:scale(0.5, 0.5) }
		.sheet.hidden { opacity:0 }
	",
		140.0,
		100.0,
	);
	let body = doc.body();
	element(&mut doc, body, "dock");
	let sheet = element(&mut doc, body, "sheet");
	let black = Rgba8([0, 0, 0, 255]);
	let white = Rgba8([255, 255, 255, 255]);
	doc.add_class(sheet, "scaled");
	let scaled = frame(&mut doc, &gpu, &mut renderer, 140, 100);
	// Scaled width is 40px centered at x=70 (x=50..90), bottom still at y=56
	// (gap 4px to y=60).
	assert_eq!(scaled.pixel(70, 58), black, "scaled partner bridges across the gap");
	assert_eq!(scaled.pixel(35, 57), white, "outside the scaled partner's fillet stays clear");
	doc.add_class(sheet, "hidden");
	let hidden = frame(&mut doc, &gpu, &mut renderer, 140, 100);
	assert_eq!(hidden.pixel(70, 58), white, "zero-opacity partner drops the bridge");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn css_ripple_matrix_and_warp_have_identity_and_visible_nonidentity_pixels() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.box{position:absolute;left:16px;top:16px;width:112px;height:80px;border-radius:18px;background:repeating-linear-gradient(90deg,red 0 4px,blue 4px 8px)}
		.ripple{filter:ripple(50% 50%,8px,24,1,180);-aiden-time:.3s}
		.zero{filter:ripple(50% 50%,8px,24,1,180);-aiden-time:0s}
		.matrix{background:#4080c0;filter:color-matrix(0 0 1 0 0 0 1 0 0 0 1 0 0 0 0 0 0 0 1 0)}
		.warp{background:red;filter:snapshot-warp(.5,144px 0 32px 40px,-.4)}
		.gone{filter:dissolve(1,9)}
	",
		272.0,
		120.0,
	);
	let body = doc.body();
	let node = element(&mut doc, body, "box");
	doc.update(0.0);
	let plain = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	doc.add_class(node, "zero");
	let zero = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert_eq!(plain.pixels, zero.pixels, "native identity filters leave static pixels unchanged");
	doc.remove_class(node, "zero");
	doc.add_class(node, "ripple");
	let ripple = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert!(changed(&plain, &ripple) > 100, "CSS normalized center and seconds drive ripple");
	doc.remove_class(node, "ripple");
	doc.add_class(node, "matrix");
	let matrix = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert_eq!(matrix.pixel(60, 50), Rgba8([192, 128, 64, 255]));
	doc.remove_class(node, "matrix");
	doc.add_class(node, "warp");
	let warp = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert!(
		(130..230).any(|x| warp.pixel(x, 40).0[1] < 100),
		"external warp target is not cropped to source box"
	);
	doc.remove_class(node, "warp");
	doc.add_class(node, "gone");
	let gone = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert_eq!(gone.pixel(60, 50), Rgba8([255, 255, 255, 255]));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn shape_union_shapes_backdrop_glass() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.stripes{position:absolute;left:0;top:0;width:272px;height:120px;background:repeating-linear-gradient(90deg,red 0 4px,blue 4px 8px)}
		.pane{position:absolute;left:32px;top:24px;width:160px;height:64px;-aiden-shape:shape-union(0px,round-rect(0 0 100% 100% / 32px))}
		.glass{backdrop-filter:glass()}
	",
		272.0,
		120.0,
	);
	let body = doc.body();
	element(&mut doc, body, "stripes");
	let pane = element(&mut doc, body, "pane");
	doc.update(0.0);
	let plain = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	doc.add_class(pane, "glass");
	let glass = frame(&mut doc, &gpu, &mut renderer, 272, 120);
	assert!(changed(&plain, &glass) > 1000, "glass changes the backdrop under the shape");
	assert_ne!(glass.pixel(112, 56), plain.pixel(112, 56), "the face is not the backdrop");
	for (x, y) in [(33, 25), (190, 86), (8, 8), (240, 100)] {
		assert_eq!(glass.pixel(x, y), plain.pixel(x, y), "({x}, {y}) lies outside the shape");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn procedural_background_space_round_and_text_no_repeat_keep_css_clipping() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.tile{position:absolute;left:8px;width:100px;height:40px;
		 background-image:mesh-gradient(vertices(vertex(red,0 0),vertex(red,100% 0),vertex(red,0 100%),vertex(red,100% 100%)),triangles(triangle(0 1 2),triangle(1 3 2)));
		 background-size:30px 40px}
		.space{top:8px;background-repeat:space no-repeat}
		.round{top:56px;background-repeat:round no-repeat}
		.text{top:104px;width:150px;height:48px;font:40px/48px Geist;color:transparent;
		 background-clip:text;background-repeat:no-repeat;background-size:24px 48px}
	",
		180.0,
		164.0,
	);
	let fonts = std::path::Path::new("../text/tests/fixtures");
	doc.fonts
		.add_face("Geist", &fonts.join("GeistVariable.ttf"), (100.0, 900.0), false)
		.unwrap();
	let body = doc.body();
	for class in ["space", "round"] {
		let n = element(&mut doc, body, "tile");
		doc.add_class(n, class);
	}
	let text = element(&mut doc, body, "tile");
	doc.add_class(text, "text");
	doc.append_text(text, "HHHH");
	doc.update(0.0);
	let image = frame(&mut doc, &gpu, &mut renderer, 180, 164);
	assert_eq!(image.pixel(20, 24), Rgba8([255, 0, 0, 255]));
	assert_eq!(
		image.pixel(40, 24),
		Rgba8([255, 255, 255, 255]),
		"space creates an actual transparent gap"
	);
	assert_eq!(
		image.pixel(40, 72),
		Rgba8([255, 0, 0, 255]),
		"round resizes tiles instead of inserting a gap"
	);
	assert!(
		(104..152).any(|y| (8..32).any(|x| image.pixel(x, y).0[1] < 128)),
		"procedural paint reaches shaped glyphs"
	);
	assert!(
		(104..152).all(|y| (33..158).all(|x| image.pixel(x, y) == Rgba8([255, 255, 255, 255]))),
		"no-repeat never repeats procedural glyph paint beyond its image tile"
	);
}

/// On a retained scroller the alpha ramp still applies *after* blurring,
/// even where the samples reach into the transparent part of the mask.
#[cfg_attr(not(target_os = "macos"), test)]
fn a_masked_blur_band_matches_separate_post_filter_coverage() {
	let gpu = test_gpu::device().unwrap();
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.box { position:absolute; inset:8px; overflow:hidden;
			background:repeating-linear-gradient(90deg,black 0 4px,white 4px 8px);
			filter:variable-blur(3px,linear-gradient(180deg,transparent 12px,black 24px,transparent 48px));
			mask-image:linear-gradient(180deg,black 20px,transparent 28px) }
		.stack { mask-image:linear-gradient(180deg,black 20px,transparent 28px),none }
		",
		96.0,
		80.0,
	);
	let body = doc.body();
	let node = element(&mut doc, body, "box");
	doc.set_retention(node, aiden_ui::Retention::FRAGMENT);
	let direct = frame(&mut doc, &gpu, &mut renderer, 96, 80);
	assert!(direct.pixel(10, 12).0[0] < 5);
	assert!((140..240).contains(&direct.pixel(26, 32).0[0]));
	assert_eq!(direct.pixel(26, 38), Rgba8([255; 4]));
	doc.add_class(node, "stack");
	let stacked = frame(&mut doc, &gpu, &mut renderer, 96, 80);
	for (i, (a, b)) in direct.pixels.iter().zip(&stacked.pixels).enumerate() {
		assert!(a.0[0].abs_diff(b.0[0]) <= 2, "pixel {i}: {a:?} vs {b:?}");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn variable_blur_masks_are_spatial_and_survive_class_change_and_source_removal() {
	let Ok(gpu) = test_gpu::device() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r#"
		.box{position:absolute;left:8px;top:8px;width:64px;height:32px;background:repeating-linear-gradient(90deg,black 0 4px,white 4px 8px)}
		.gradient{filter:variable-blur(6px,linear-gradient(90deg,transparent 0 40%,black 60% 100%))}
		.url{filter:variable-blur(6px,url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16'%3E%3Crect width='16' height='16' fill='black'/%3E%3C/svg%3E"))}
		.luminance{mask-mode:luminance}
	"#,
		80.0,
		48.0,
	);
	let body = doc.body();
	let node = element(&mut doc, body, "box");
	doc.update(0.0);
	let plain = frame(&mut doc, &gpu, &mut renderer, 80, 48);
	doc.add_class(node, "gradient");
	let gradient = frame(&mut doc, &gpu, &mut renderer, 80, 48);
	assert_eq!(
		gradient.pixel(18, 24),
		plain.pixel(18, 24),
		"zero mask coverage preserves sharp source"
	);
	let blurred = gradient.pixel(50, 24).0[0];
	assert!((70..190).contains(&blurred), "opaque mask computes local Gaussian, got {blurred}");
	let retained = doc.scene(&gpu, &mut renderer).clone();
	doc.remove_class(node, "gradient");
	doc.add_class(node, "url");
	let alpha = frame(&mut doc, &gpu, &mut renderer, 80, 48);
	assert!(alpha.pixel(18, 24).0[0] > 70, "URL image alpha actually feeds a GPU blur mask");
	doc.add_class(node, "luminance");
	let luminance = frame(&mut doc, &gpu, &mut renderer, 80, 48);
	assert_eq!(
		luminance.pixel(18, 24),
		plain.pixel(18, 24),
		"opaque black has alpha one but luminance zero"
	);
	doc.remove(node);
	doc.update(doc.now);
	doc.scene(&gpu, &mut renderer);
	let replay = renderer.render_to_image(&gpu, &retained, &mut doc.fonts, 80, 48, 1.0, Rgba::WHITE);
	assert_eq!(gradient.pixels, replay.pixels, "scene lease outlives removed CSS mask/node");
}

/// A new tool takes the old tool's presented rectangle. The intervening
/// frames contain one moving hit target and an independently traveling neck,
/// not a closing panel at one end plus an opening panel at the other.
#[cfg_attr(not(target_os = "macos"), test)]
fn island_moves_the_panel_its_contents_and_its_neck_between_tools() {
	let Ok(gpu) = test_gpu::device() else { return };
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = document(
		r"
		.dock { position:absolute;left:10px;top:180px;width:340px;height:36px;border-radius:18px;
		 background:black;-aiden-bridge:bridge(--tools top 18px 24px) }
		.card { position:absolute; border-radius:14px; background:black;overflow:hidden;
		 -aiden-bridge-name:--tools; -aiden-island:open 30px 30px 400ms }
		.left {left:30px;top:70px;width:130px;height:110px}
		.right {left:185px;top:115px;width:140px;height:65px;-aiden-island:open 105px 28px 400ms}
		.left.close {-aiden-island:close 30px 30px 260ms}
		.right.close {-aiden-island:close 105px 28px 260ms}
		.detail {position:absolute;left:30px;top:20px;width:12px;height:8px;background:lime;-aiden-island:content}
		.off {display:none}
		",
		360.0,
		225.0,
	);
	let body = doc.body();
	element(&mut doc, body, "dock");
	let a = element(&mut doc, body, "card");
	doc.add_class(a, "left");
	let b = element(&mut doc, body, "card");
	doc.add_class(b, "right");
	doc.add_class(b, "off");
	let detail = element(&mut doc, b, "detail");
	doc.update(0.0);
	doc.update(500.0);
	let first = doc.rect_now(a).raw();
	assert_eq!(first, gfx::Rect::new(30.0, 60.0, 130.0, 110.0));
	let black = Rgba8([0, 0, 0, 255]);
	let white = Rgba8([255; 4]);
	let before = frame(&mut doc, &gpu, &mut renderer, 360, 225);
	assert_eq!(before.pixel(60, 175), black, "attached to the first tool");
	assert_eq!(before.pixel(136, 175), white, "the neck doesn't span the whole panel");
	doc.add_class(a, "close");
	doc.remove_class(b, "off");
	doc.update(500.0);
	assert_eq!(
		doc.rect_now(b).raw(),
		first,
		"the replacement starts exactly where its predecessor stood"
	);
	assert!(doc.rect_now(a).raw().is_empty(), "only the incoming surface is visible");
	doc.update(650.0);
	let midway = doc.rect_now(b).raw();
	assert!(
		midway.x > first.x + 10.0 && midway.x < 180.0 && midway.h < first.h && midway.h > 65.0,
		"{midway:?}"
	);
	let live = doc.rect_now(detail).raw();
	assert!(
		(live.w - 12.0).abs() < 0.01 && (live.h - 8.0).abs() < 0.01,
		"contents move without stretching"
	);
	let mid = frame(&mut doc, &gpu, &mut renderer, 360, 225);
	assert_eq!(
		mid.pixel(live.center().x as u32, live.center().y as u32),
		Rgba8([0, 255, 0, 255]),
		"actual painted child travels with its box"
	);
	assert_eq!(mid.pixel(40, 115), white, "no old panel is left behind");
	doc.update(1000.0);
	let after = frame(&mut doc, &gpu, &mut renderer, 360, 225);
	assert_eq!(after.pixel(60, 175), white);
	assert_eq!(after.pixel(290, 175), black, "neck has moved to the other tool");
	doc.add_class(b, "close");
	doc.update(1000.0);
	doc.update(1100.0);
	let closing = doc.rect_now(b).raw();
	assert!(closing.h > 0.0 && closing.h < 65.0);
	doc.remove_class(b, "close");
	doc.update(1100.0);
	assert!(
		(doc.rect_now(b).raw().w - closing.w).abs() < 0.01,
		"reopening does not restart from the dock"
	);
	doc.update(1600.0);
	doc.add_class(b, "close");
	doc.update(1600.0);
	doc.update(1900.0);
	assert!(doc.rect_now(b).raw().is_empty());
	assert_eq!(
		frame(&mut doc, &gpu, &mut renderer, 360, 225).pixel(290, 175),
		white,
		"the neck leaves with its panel"
	);
}
