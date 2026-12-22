//! Headless render smoke test: page CSS rules, real fonts, GPU readback.

use std::path::Path;

use aiden_color::{Rgba, Rgba8};
use aiden_media::{Look, Svg, Tint, TintPaints};
use aiden_ui::{Document, ImageKey, NodeId, PaintCx, Painted, Tag, gfx};

const CSS: &str = r#"
:root{
  --bg-2:#efefec; --bg-4:#ffffff; --l1:rgba(24,26,44,.06); --l2:rgba(24,26,44,.09); --l3:rgba(24,26,44,.14);
  --t1:#1b1c20; --t2:#55575f; --a1:#44cfff; --a2:#3b6cff;
  --accent-rgb:61,111,255; --accent-ink:#2448c4;
  --sans:"Geist",-apple-system,system-ui,sans-serif;
  --mono:"Ioskeley Mono Term",ui-monospace,Menlo,monospace;
  --tile-a:rgba(255,255,255,.86); --tile-b:rgba(250,251,254,.72); --glass-hi:#fff;
}
*,*::before,*::after{box-sizing:border-box}
body{margin:0;font:400 14px/1.5 var(--sans);color:var(--t1);background:var(--bg-2)}
.row{display:flex;gap:12px;align-items:center;padding:40px}
.kbd{display:inline-flex;align-items:center;justify-content:center;min-width:20px;height:20px;padding:0 5px;border-radius:5px;font:500 11px/1 var(--mono);color:var(--t2);background:var(--l1);box-shadow:inset 0 0 0 1px var(--l2),inset 0 -1px 0 var(--l1)}
.btn{height:32px;padding:0 12px;border-radius:8px;display:inline-flex;align-items:center;gap:7px;font-size:13.5px;font-weight:500;color:var(--t1);background:var(--bg-4);box-shadow:inset 0 0 0 1px var(--l2),0 1px 2px rgba(0,0,0,.05);white-space:nowrap}
.btn.accent{color:#fff;background:linear-gradient(135deg,var(--a1),var(--a2));box-shadow:inset 0 1px 0 rgba(255,255,255,.35),0 6px 18px -6px rgba(59,108,255,.55)}
.badge{height:18px;padding:0 6px;border-radius:999px;display:inline-flex;align-items:center;font:500 11px/1 var(--sans);color:var(--accent-ink);background:rgba(var(--accent-rgb),.1);box-shadow:inset 0 0 0 1px rgba(var(--accent-rgb),.18)}
.tile{position:relative;width:200px;height:168px;z-index:180;border-radius:12px;display:flex;flex-direction:column;overflow:hidden;
  background:linear-gradient(180deg,var(--tile-a),var(--tile-b));
  box-shadow:inset 0 1px 0 var(--glass-hi),0 0 0 1px var(--l2),0 14px 34px -16px rgba(30,42,90,.32)}
"#;

#[test]
fn a_dense_svg_background_repeats_to_its_far_edge() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"dense-background.css",
		r#"body{margin:0}
		 .grid{width:144px;height:144px;background-size:2px 2px;
		 background-image:url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='2' height='2'><rect width='2' height='2' fill='red'/></svg>");}"#,
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(144.0, 144.0, 1.0);
	let grid = doc.create(Tag::Div);
	doc.add_class(grid, "grid");
	doc.append(doc.body(), grid);
	doc.update(doc.now);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 144, 144, 1.0, Rgba::WHITE);
	assert_eq!(image.pixel(20, 20), Rgba8([255, 0, 0, 255]));
	assert_eq!(image.pixel(141, 141), Rgba8([255, 0, 0, 255]));
}

#[test]
fn renders_page_components() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut doc = Document::new();
	let fonts = Path::new("../text/tests/fixtures");
	doc.fonts
		.add_face("Geist", &fonts.join("GeistVariable.ttf"), (100.0, 900.0), false)
		.unwrap();
	doc.fonts
		.add_face(
			"Ioskeley Mono Term",
			&fonts.join("IoskeleyMonoTerm-Regular.ttf"),
			(400.0, 400.0),
			false,
		)
		.unwrap();
	doc.fonts
		.add_face(
			"Ioskeley Mono Term",
			&fonts.join("IoskeleyMonoTerm-Medium.ttf"),
			(500.0, 600.0),
			false,
		)
		.unwrap();
	let errors = doc.add_sheet("page.css", CSS);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(600.0, 400.0, 2.0);

	let body = doc.body();
	let row = doc.create(Tag::Div);
	doc.add_class(row, "row");
	doc.append(body, row);
	let btn = doc.create(Tag::Button);
	doc.add_class(btn, "btn");
	doc.append_text(btn, "Cancel");
	doc.append(row, btn);
	let accent = doc.create(Tag::Button);
	doc.add_class(accent, "btn");
	doc.add_class(accent, "accent");
	doc.append_text(accent, "Send to agent");
	doc.append(row, accent);
	let badge = doc.create(Tag::Span);
	doc.add_class(badge, "badge");
	doc.append_text(badge, "4");
	doc.append(row, badge);
	let kbd = doc.create(Tag::Span);
	doc.add_class(kbd, "kbd");
	doc.append_text(kbd, "⌘K");
	doc.append(row, kbd);
	let tile = doc.create(Tag::Div);
	doc.add_class(tile, "tile");
	doc.append(row, tile);

	doc.update(0.0);
	let mut renderer = gfx::Renderer::new(&gpu);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 1200, 800, 2.0, Rgba::WHITE);
	let out = Path::new("../../target/ui-render.png");
	std::fs::create_dir_all(out.parent().expect("render output directory")).unwrap();
	aiden_image::write_png(out, image.width, image.height, &image.pixels).unwrap();

	let r = doc.rect(accent).raw();
	assert!(r.w > 40.0 && r.h > 30.0, "accent button laid out: {r:?}");
	// Sample inside the accent button, off the text: bluish.
	let Rgba8([red, _, blue, _]) =
		image.pixel(((r.x + 4.0) * 2.0) as u32, ((r.y + r.h - 5.0) * 2.0) as u32);
	assert!(blue > 200 && red < 150, "accent interior is blue: {red} {blue}");
	// Page background shows at the top-left.
	assert_eq!(image.pixel(4, 4), Rgba8([0xef, 0xef, 0xec, 255]));
	// The body background propagates to the whole canvas, below the body box.
	assert_eq!(image.pixel(1190, 790), Rgba8([0xef, 0xef, 0xec, 255]));
	assert_eq!(doc.canvas_color(), Rgba::from_u32(0xefefec));
	// Hit testing finds the button.
	let hit = doc.hit_test(r.x + r.w * 0.5, r.y + r.h * 0.5);
	assert_eq!(hit, Some(accent));
}

#[test]
fn inline_hits_discard_obsolete_anonymous_paragraphs() {
	let mut doc = Document::new();
	let fonts = Path::new("../text/tests/fixtures");
	doc.fonts
		.add_face("Geist", &fonts.join("GeistVariable.ttf"), (100.0, 900.0), false)
		.unwrap();
	assert!(
		doc.add_sheet("inline.css", "body{margin:0;font:14px/20px Geist}")
			.is_empty()
	);
	let block = doc.create(Tag::Div);
	doc.append(doc.body(), block);
	let label = doc.create(Tag::Span);
	doc.append(block, label);
	doc.append_text(label, "same text");
	doc.update(0.0);
	let r = doc.rect(label).raw();
	let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
	assert_eq!(doc.hit_test(x, y), Some(label));

	// Mixed block/inline content publishes anonymous paragraphs instead.
	let sibling = doc.create(Tag::Div);
	doc.append_text(sibling, "block sibling");
	doc.append(block, sibling);
	doc.update(doc.now);
	assert_eq!(doc.hit_test(x, y), Some(label));

	// Returning to a single inline context must retire the anonymous output.
	doc.remove(sibling);
	let old_text = doc.children(label)[0];
	doc.remove(old_text);
	doc.append_text(label, "replacement text");
	doc.update(doc.now);
	assert_eq!(doc.hit_test(x, y), Some(label));
}

#[test]
fn nested_transforms_compose_with_origins() {
	const SHEET: &str = "
		*{box-sizing:border-box}
		body{margin:0}
		#panel{position:absolute;left:250px;top:56px;width:1000px;height:800px;transform-origin:50% \
	                     0;transform:scale(.992)}
		#sec{position:absolute;inset:0;overflow:hidden}
		#wrap{position:absolute;inset:0}
		#world{position:absolute;left:0;top:0;width:0;height:0;transform-origin:0 \
	                     0;transform:translate(100px,50px) scale(.8)}
		#label{position:absolute;left:10px;top:20px;width:50px;height:10px}
	";
	let mut doc = Document::new();
	assert!(doc.add_sheet("t.css", SHEET).is_empty());
	doc.set_viewport(1440.0, 900.0, 1.0);
	let mut parent = doc.body();
	let mut ids = Vec::new();
	for id in ["panel", "sec", "wrap", "world", "label"] {
		let n = doc.create(Tag::Div);
		doc.set_attr(n, "id", id);
		doc.append(parent, n);
		ids.push(n);
		parent = n;
	}
	doc.update(0.0);
	let label = ids[4];
	let r = doc.rect(label).raw();
	// label (10,20) → world: (100 + 8, 50 + 16) → panel: scale .992 about (500,
	// 0).
	let x = 250.0 + 500.0 + (108.0 - 500.0) * 0.992;
	let y = 56.0 + 66.0 * 0.992;
	assert!((r.x - x).abs() < 0.01 && (r.y - y).abs() < 0.01, "{r:?} vs ({x}, {y})");
	assert!((r.w - 50.0 * 0.8 * 0.992).abs() < 0.01, "{r:?}");
	let cx = r.x + r.w * 0.5;
	let cy = r.y + r.h * 0.5;
	assert_eq!(doc.hit_test(cx, cy), Some(label));
}

#[test]
fn wrapped_inline_client_rect_unions_fragments() {
	let mut doc = Document::new();
	let fonts = Path::new("../text/tests/fixtures");
	doc.fonts
		.add_face("Geist", &fonts.join("GeistVariable.ttf"), (100.0, 900.0), false)
		.unwrap();
	assert!(
		doc.add_sheet(
			"t.css",
			"body{margin:0;font:14px/20px Geist} p{width:120px;margin:0} \
			 .tk{filter:blur(0);opacity:1}",
		)
		.is_empty()
	);
	let body = doc.body();
	let p = doc.create(Tag::P);
	doc.append(body, p);
	doc.append_text(p, "Start ");
	let tk = doc.create(Tag::Span);
	doc.add_class(tk, "tk");
	doc.append_text(tk, "a run of words that wraps across several lines");
	doc.append(p, tk);
	doc.update(0.0);
	let r = doc.rect(tk).raw();
	assert!(r.h >= 50.0, "spans at least three lines: {r:?}");
	assert!(r.x < 5.0 && r.w > 100.0, "covers the full line width: {r:?}");
}

#[test]
fn pointer_events_none_is_inherited_by_hit_testing() {
	let mut doc = Document::new();
	assert!(
		doc.add_sheet(
			"t.css",
			"html,body{margin:0;height:100%} #cv{position:absolute;inset:0} \
			 #wrap{position:absolute;inset:0}
			.hud{position:absolute;right:16px;bottom:16px;z-index:70;display:flex;height:34px;padding:0 3px}
			.icon-btn{width:28px;height:28px;display:grid}
			#cv.reviewing .hud{opacity:0;pointer-events:none}",
		)
		.is_empty()
	);
	let body = doc.body();
	let cv = doc.create(Tag::Section);
	doc.set_attr(cv, "id", "cv");
	doc.append(body, cv);
	let wrap = doc.create(Tag::Div);
	doc.set_attr(wrap, "id", "wrap");
	doc.append(cv, wrap);
	let hud = doc.create(Tag::Div);
	doc.add_class(hud, "hud");
	doc.append(cv, hud);
	let zo = doc.create(Tag::Button);
	doc.add_class(zo, "icon-btn");
	doc.append(hud, zo);
	let svg = doc.create(Tag::Svg);
	doc.append(zo, svg);
	doc.update(0.0);
	let r = doc.rect(zo).raw();
	let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
	let hit = doc.hit_test(x, y);
	assert!(hit == Some(zo) || hit == Some(svg), "{hit:?}");
	doc.add_class(cv, "reviewing");
	doc.update(16.0);
	assert_eq!(doc.hit_test(x, y), Some(wrap), "falls through to #wrap");
}

#[test]
fn renders_textarea_lines_clipped_to_the_box() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"t.css",
		"body{margin:0;background:#fff}
		textarea{display:block;font:20px/30px \
		 monospace;color:#000;padding:0;border:0;width:200px;height:60px}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(240.0, 100.0, 1.0);
	let body = doc.body();
	let area = doc.create(Tag::Textarea);
	doc.append(body, area);
	doc.set_input_value(area, "MMMM\nMMMM\nMMMM");
	doc.update(0.0);
	let mut renderer = gfx::Renderer::new(&gpu);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 240, 100, 1.0, Rgba::WHITE);
	// Rows of the 30px line band starting at `top` holding ink.
	let inked = |top: u32| {
		(top..top + 30)
			.filter(|&y| (0..200).any(|x| image.pixel(x, y).0[0] < 128))
			.count()
	};
	assert!(inked(0) > 5, "first line painted");
	assert!(inked(30) > 5, "second line painted below it");
	assert_eq!(inked(60), 0, "the third line overflows and is clipped");
}

#[test]
fn hidden_elements_paint_no_backdrop() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"t.css",
		"body{margin:0;background:#fff}
		#line{position:absolute;left:0;top:40px;width:200px;height:4px;background:#000}
		#glass{position:absolute;left:20px;top:10px;width:160px;height:60px;backdrop-filter:blur(12px)}
		.off{visibility:hidden}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(200.0, 80.0, 1.0);
	let body = doc.body();
	let line = doc.create(Tag::Div);
	doc.set_attr(line, "id", "line");
	doc.append(body, line);
	// The glass hides through an ancestor, as a covered pane's layer does.
	let wrap = doc.create(Tag::Div);
	doc.append(body, wrap);
	let glass = doc.create(Tag::Div);
	doc.set_attr(glass, "id", "glass");
	doc.append(wrap, glass);
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut line_at = |doc: &mut Document, at: f64| {
		doc.update(at);
		let scene = doc.scene(&gpu, &mut renderer).clone();
		let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 200, 80, 1.0, Rgba::WHITE);
		image.pixel(100, 41)
	};
	assert_ne!(line_at(&mut doc, 0.0), Rgba8([0, 0, 0, 255]), "a shown glass blurs the line");
	doc.add_class(wrap, "off");
	assert_eq!(line_at(&mut doc, 16.0), Rgba8([0, 0, 0, 255]), "a hidden glass leaves it sharp");
}

/// `backdrop-filter: glass()` changes the backdrop under the element's
/// rounded box alone, in its appearance; unformed, or as a `filter`, it
/// changes nothing.
#[test]
fn backdrop_glass_changes_only_the_backdrop_under_its_box() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"t.css",
		"body{margin:0}
		.stripes{position:absolute;left:0;top:0;width:272px;height:120px;
			background:repeating-linear-gradient(90deg,red 0 4px,blue 4px 8px)}
		.pane{position:absolute;left:32px;top:24px;width:160px;height:64px;border-radius:32px}
		.glass{backdrop-filter:glass()}
		.dark{color-scheme:dark}
		.unformed{backdrop-filter:glass(regular 0%)}
		.inert{filter:glass()}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(272.0, 120.0, 1.0);
	let body = doc.body();
	let stripes = doc.create(Tag::Div);
	doc.add_class(stripes, "stripes");
	doc.append(body, stripes);
	let pane = doc.create(Tag::Div);
	doc.add_class(pane, "pane");
	doc.append(body, pane);
	let mut frame = |doc: &mut Document| {
		doc.update(0.0);
		let scene = doc.scene(&gpu, &mut renderer).clone();
		renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 272, 120, 1.0, Rgba::WHITE)
	};
	let plain = frame(&mut doc);
	doc.add_class(pane, "inert");
	assert_eq!(plain.pixels, frame(&mut doc).pixels, "as a filter, glass() changes nothing");
	doc.remove_class(pane, "inert");
	doc.add_class(pane, "unformed");
	assert_eq!(plain.pixels, frame(&mut doc).pixels, "unformed glass leaves the backdrop");
	doc.remove_class(pane, "unformed");
	doc.add_class(pane, "glass");
	let glass = frame(&mut doc);
	let changed = plain
		.pixels
		.iter()
		.zip(&glass.pixels)
		.filter(|(a, b)| a != b)
		.count();
	assert!(changed > 1000, "glass changes the backdrop under the pane: {changed}");
	assert_ne!(glass.pixel(112, 56), plain.pixel(112, 56), "the face is not the backdrop");
	for (x, y) in [(33, 25), (190, 86), (8, 8), (240, 100)] {
		assert_eq!(glass.pixel(x, y), plain.pixel(x, y), "({x}, {y}) lies outside the box");
	}
	doc.add_class(pane, "dark");
	assert_ne!(frame(&mut doc).pixel(112, 56), glass.pixel(112, 56), "dark glass tints darker");
}

#[test]
fn ordinary_meter_fill_clip_agrees_with_hit_testing() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"meter.css",
		"body{margin:0}
		 .track{width:80px;height:20px;background:#000}
		 .fill{width:100%;height:100%;background:#fff;clip-path:inset(0 50% 0 0)}
		 .path{clip-path:polygon(0 0,50% 0,50% 100%,0 100%)}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(80.0, 40.0, 1.0);
	for is_path in [false, true] {
		let track = doc.create(Tag::Div);
		let fill = doc.create(Tag::Div);
		doc.add_class(track, "track");
		doc.add_class(fill, "fill");
		if is_path {
			doc.add_class(fill, "path");
		}
		doc.append(doc.body(), track);
		doc.append(track, fill);
		doc.update(doc.now);
		let y = if is_path { 30.0 } else { 10.0 };
		assert_eq!(doc.hit_test(20.0, y), Some(fill));
		assert_eq!(doc.hit_test(60.0, y), Some(track));
	}
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 80, 40, 1.0, Rgba::WHITE);
	for y in [10, 30] {
		assert_eq!(image.pixel(20, y), Rgba8([255; 4]));
		assert_eq!(image.pixel(60, y), Rgba8([0, 0, 0, 255]));
	}
}

/// A round glass at fractional positions over a translucent page leaves the
/// corners of its box as the page: its filtered backdrop replaces the page
/// under the disc only.
#[test]
fn round_glass_leaves_its_box_corners_alone_at_fractional_positions() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// Fractions on both axes that round the box's edges different ways.
	for (x, y) in [(20.3, 10.95), (20.5, 10.5), (20.91, 10.91), (20.7, 10.05)] {
		let mut doc = Document::new();
		let errors = doc.add_sheet(
			"t.css",
			&format!(
				"body{{margin:0;background:rgb(40 44 60/60%)}}
				#glass{{position:absolute;left:{x}px;top:{y}px;width:28px;height:28px;
					border-radius:999px;clip-path:inset(0 round 14px);backdrop-filter:brightness(2)}}"
			),
		);
		assert!(errors.is_empty(), "{errors:?}");
		doc.set_viewport(64.0, 48.0, 1.0);
		let glass = doc.create(Tag::Div);
		doc.set_attr(glass, "id", "glass");
		let body = doc.body();
		doc.append(body, glass);
		doc.update(0.0);
		let scene = doc.scene(&gpu, &mut renderer).clone();
		let image =
			renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 64, 48, 1.0, Rgba::TRANSPARENT);
		let page = image.pixel(2, 2);
		let (cx, cy) = (x + 14.0, y + 14.0);
		for py in 0..48_u32 {
			for px in 0..64_u32 {
				let (fx, fy) = (f64::from(px) + 0.5, f64::from(py) + 0.5);
				let in_box = fx > x + 1.0 && fx < x + 27.0 && fy > y + 1.0 && fy < y + 27.0;
				if in_box && (fx - cx).hypot(fy - cy) > 15.5 {
					assert_eq!(
						image.pixel(px, py),
						page,
						"glass at ({x}, {y}): box corner pixel ({px}, {py}) changed"
					);
				}
			}
		}
	}
}

#[test]
fn renders_outlines_with_offsets() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"t.css",
		"body{margin:0;background:#fff}
		div{position:absolute;top:20px;width:40px;height:20px}
		.inset{left:20px;outline:2px solid #f00;outline-offset:-2px}
		.outset{left:100px;outline:3px solid #00f;outline-offset:2px}
		.none{left:180px;outline:3px none #0f0}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(240.0, 60.0, 1.0);
	let body = doc.body();
	for class in ["inset", "outset", "none"] {
		let d = doc.create(Tag::Div);
		doc.add_class(d, class);
		doc.append(body, d);
	}
	doc.update(0.0);
	let mut renderer = gfx::Renderer::new(&gpu);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 240, 60, 1.0, Rgba::WHITE);
	let px = |x: u32, y: u32| image.pixel(x, y);
	// Negative offset: the 2px ring lies inside the border box.
	assert_eq!(px(20, 30), Rgba8([255, 0, 0, 255]));
	assert_eq!(px(21, 30), Rgba8([255, 0, 0, 255]));
	assert_eq!(px(22, 30), Rgba8([255, 255, 255, 255]));
	// Positive offset: a 3px ring 2px outside the border box (x 95..98).
	assert_eq!(px(96, 30), Rgba8([0, 0, 255, 255]));
	assert_eq!(px(98, 30), Rgba8([255, 255, 255, 255]));
	assert_eq!(px(94, 30), Rgba8([255, 255, 255, 255]));
	// `outline-style: none` paints nothing.
	assert_eq!(px(178, 30), Rgba8([255, 255, 255, 255]));
}

#[test]
fn renders_dashed_and_dotted_outlines() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"t.css",
		"body{margin:0;background:#fff}
		div{position:absolute;top:20px;width:60px;height:20px}
		.dashed{left:20px;outline:2px dashed #f00}
		.dotted{left:120px;outline:4px dotted #00f}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(240.0, 60.0, 1.0);
	let body = doc.body();
	for class in ["dashed", "dotted"] {
		let d = doc.create(Tag::Div);
		doc.add_class(d, class);
		doc.append(body, d);
	}
	doc.update(0.0);
	let mut renderer = gfx::Renderer::new(&gpu);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 240, 60, 1.0, Rgba::WHITE);
	let px = |x: u32, y: u32| image.pixel(x, y);
	let white = Rgba8([255, 255, 255, 255]);
	let red = Rgba8([255, 0, 0, 255]);
	let blue = Rgba8([0, 0, 255, 255]);
	// Dashed: 2px ring over x 18..82, y 18..42; the 62px top centerline fits
	// five 12.4px periods, a dash centered on each corner.
	assert_eq!(px(18, 18), red);
	assert_eq!(px(19, 18), red);
	assert_eq!(px(25, 18), white);
	assert_eq!(px(31, 18), red);
	assert_eq!(px(37, 18), white);
	// The 22px right side: two 11px periods, dashes at its ends and middle.
	assert_eq!(px(81, 30), red);
	assert_eq!(px(81, 25), white);
	// Dotted: 4px dots every 8px along the top centerline (y 18, from x 118).
	assert_eq!(px(118, 18), blue);
	assert_eq!(px(126, 18), blue);
	assert_eq!(px(130, 18), white);
	assert_eq!(px(122, 18), white);
}

/// Size of the image the update tests rewrite, and of their page.
const IMG: [u32; 2] = [16, 12];

/// The pixel the update tests' image starts with.
const RED8: [u8; 4] = [255, 0, 0, 255];

/// Pixel `(x, y)` of an update, relative to its region: opaque, distinct per
/// position.
const fn texel(x: u32, y: u32) -> [u8; 4] {
	[(x * 20 + 10) as u8, (y * 30 + 5) as u8, 200, 255]
}

/// `region`'s pixels as rows `stride` bytes apart, padded with bytes no
/// pixel has.
fn rows(region: gfx::ImageRegion, stride: usize) -> Vec<u8> {
	let mut bytes = vec![0x7f; stride * region.height as usize];
	for y in 0..region.height {
		for x in 0..region.width {
			let at = y as usize * stride + x as usize * 4;
			bytes[at..at + 4].copy_from_slice(&texel(x, y));
		}
	}
	bytes
}

/// Writes `region`'s pixels into `model`, an [`IMG`]-sized image.
fn patched(model: &mut [[u8; 4]], region: gfx::ImageRegion) {
	for y in region.y..region.y + region.height {
		for x in region.x..region.x + region.width {
			model[(y * IMG[0] + x) as usize] = texel(x - region.x, y - region.y);
		}
	}
}

/// Draws image `.0` over its content box, texel for pixel.
struct ImagePaint(ImageKey);

impl Painted for ImagePaint {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		if let Some(image) = cx.image(self.0) {
			cx.scene
				.image(cx.content.raw(), gfx::Radii::ZERO, image, 1.0, gfx::Sampling::Nearest);
		}
	}
}

/// A page showing a red [`IMG`]-sized image pixel for pixel, its owner and the
/// image.
fn image_page() -> (Document, NodeId, ImageKey) {
	let mut doc = Document::new();
	let css = "body{margin:0} div{width:16px;height:12px}";
	assert!(doc.add_sheet("image.css", css).is_empty());
	let node = doc.create(Tag::Div);
	doc.append(doc.body(), node);
	let key = doc.add_image_for(node, gfx::ImageData {
		width:  IMG[0],
		height: IMG[1],
		format: gfx::ImageFormat::Rgba8Premul,
		bytes:  [RED8; (IMG[0] * IMG[1]) as usize].concat(),
	});
	doc.set_painted(node, ImagePaint(key));
	doc.set_viewport(IMG[0] as f32, IMG[1] as f32, 1.0);
	(doc, node, key)
}

/// Updates, paints and renders `doc` at `now`.
fn image_frame(
	doc: &mut Document,
	gpu: &gfx::Gpu,
	renderer: &mut gfx::Renderer,
	now: f64,
) -> gfx::Image {
	doc.update(now);
	let scene = doc.scene(gpu, renderer).clone();
	renderer.render_to_image(gpu, &scene, &mut doc.fonts, IMG[0], IMG[1], 1.0, Rgba::BLACK)
}

/// Asserts `img` shows `model` pixel for pixel.
fn assert_shows(img: &gfx::Image, model: &[[u8; 4]], what: &str) {
	for y in 0..img.height {
		for x in 0..img.width {
			let want = Rgba8(model[(y * img.width + x) as usize]);
			assert_eq!(img.pixel(x, y), want, "{what}: ({x}, {y})");
		}
	}
}

#[test]
fn image_updates_repaint_in_order_without_layout() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let (mut doc, _, key) = image_page();
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut model = vec![RED8; (IMG[0] * IMG[1]) as usize];
	assert_shows(&image_frame(&mut doc, &gpu, &mut renderer, 0.0), &model, "uploaded");
	assert!(!doc.needs_paint());
	// Three updates before the next frame land in order: the second
	// overlaps the first, the third covers it.
	for region in [
		gfx::ImageRegion { x: 3, y: 2, width: 5, height: 4 },
		gfx::ImageRegion { x: 6, y: 4, width: 6, height: 5 },
		gfx::ImageRegion { x: 2, y: 1, width: 7, height: 6 },
	] {
		let stride = (region.width as usize + 3) * 4;
		doc.update_image(key, region, &rows(region, stride), stride);
		patched(&mut model, region);
	}
	assert!(doc.needs_paint(), "an update asks for a paint");
	doc.take_flush_times();
	let img = image_frame(&mut doc, &gpu, &mut renderer, 16.0);
	assert_eq!(
		(doc.flush_times().restyled, doc.flush_times().laid_out),
		(0, 0),
		"no restyle or layout"
	);
	assert_shows(&img, &model, "updated");
}

#[test]
fn image_updates_before_the_upload_patch_the_pending_pixels() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let (mut doc, _, key) = image_page();
	let mut model = vec![RED8; (IMG[0] * IMG[1]) as usize];
	let region = gfx::ImageRegion { x: 10, y: 6, width: 4, height: 3 };
	let stride = region.width as usize * 4 + 8;
	doc.update_image(key, region, &rows(region, stride), stride);
	patched(&mut model, region);
	let pending = &doc.images[&key].pending;
	assert_eq!(pending.as_ref().map(|data| &data.bytes), Some(&model.concat()), "patched");
	let mut renderer = gfx::Renderer::new(&gpu);
	assert_shows(&image_frame(&mut doc, &gpu, &mut renderer, 0.0), &model, "uploaded");
}

#[test]
fn image_updates_clip_to_the_image() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let (mut doc, owner, key) = image_page();
	doc.set_retention(owner, aiden_ui::Retention::FRAGMENT);
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut model = vec![RED8; (IMG[0] * IMG[1]) as usize];
	// Past the bottom-right corner, before the upload: the 4 × 3 inside.
	let region = gfx::ImageRegion { x: 12, y: 9, width: 8, height: 8 };
	doc.update_image(key, region, &rows(region, 32), 32);
	patched(&mut model, gfx::ImageRegion { width: 4, height: 3, ..region });
	assert_shows(&image_frame(&mut doc, &gpu, &mut renderer, 0.0), &model, "pending");
	// Past the top-right corner, once uploaded: the 2 × 2 inside.
	let region = gfx::ImageRegion { x: 14, y: 0, width: 5, height: 2 };
	doc.update_image(key, region, &rows(region, 20), 20);
	patched(&mut model, gfx::ImageRegion { width: 2, ..region });
	assert_shows(&image_frame(&mut doc, &gpu, &mut renderer, 16.0), &model, "uploaded");
	// Wholly outside, or a removed image: nothing to paint.
	let region = gfx::ImageRegion { x: 0, y: IMG[1], width: 4, height: 4 };
	doc.update_image(key, region, &rows(region, 16), 16);
	assert!(!doc.needs_paint(), "nothing of the region is inside");
	assert!(doc.release_image_for(owner, key));
	assert!(doc.needs_paint(), "releasing the displayed image must replace its retained pixels");
	model.fill([0, 0, 0, 255]);
	assert_shows(&image_frame(&mut doc, &gpu, &mut renderer, 32.0), &model, "released");
	let region = gfx::ImageRegion { x: 0, y: 0, width: 4, height: 4 };
	doc.update_image(key, region, &rows(region, 16), 16);
	assert!(!doc.needs_paint(), "the image is gone");
}

/// Draws its SVG tinted black over its content box, as icons do.
struct DrawingPaint(Svg);

impl Painted for DrawingPaint {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let tint = gfx::Paint::Solid(Rgba::BLACK);
		self.0.drawing().draw(cx.scene, cx.content.raw(), &Look {
			tint: Some(Tint { paints: TintPaints::All(&tint), strokes_only: false }),
			..Look::default()
		});
	}
}

#[test]
fn icons_center_in_their_row_at_every_size() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	// The sparkle: symmetric about the viewBox center.
	let source = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.45" stroke-linecap="round"><path d="M8 2v3M8 11v3M2 8h3M11 8h3"/></svg>"#;
	let svg = Svg::parse(source, None).unwrap();
	for size in [12.0_f32, 13.0, 14.0, 15.0] {
		let mut doc = Document::new();
		// A 26px chip centering the icon: odd sizes land on half CSS px.
		let css = format!(
			"body{{margin:0}} .row{{display:flex;align-items:center;height:26px;margin:3px 4px}}
			.ico{{width:{size}px;height:{size}px}}"
		);
		assert!(doc.add_sheet("t.css", &css).is_empty());
		let row = doc.create(Tag::Div);
		doc.add_class(row, "row");
		doc.append(doc.body(), row);
		let icon = doc.create(Tag::Div);
		doc.add_class(icon, "ico");
		doc.append(row, icon);
		doc.set_painted(icon, DrawingPaint(svg.clone()));
		doc.set_viewport(24.0, 32.0, 2.0);
		doc.update(0.0);
		let scene = doc.scene(&gpu, &mut renderer).clone();
		let image =
			renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 48, 64, 2.0, Rgba::TRANSPARENT);
		let (mut ink, mut sx, mut sy) = (0.0_f64, 0.0_f64, 0.0_f64);
		for y in 0..image.height {
			for x in 0..image.width {
				let a = f64::from(image.pixel(x, y).a());
				ink += a;
				sx += a * (f64::from(x) + 0.5);
				sy += a * (f64::from(y) + 0.5);
			}
		}
		// Device px: the row's center is (4 + size / 2, 3 + 13) CSS px.
		let (dx, dy) = (sx / ink - f64::from(8.0 + size), sy / ink - 32.0);
		assert!(
			dx.abs() < 0.01 && dy.abs() < 0.01,
			"{size}px icon off center by ({dx}, {dy}) device px"
		);
	}
}

/// A `will-change: transform` card moved by fractional translations keeps
/// one raster: while it moves it composites snapped to device pixels, as
/// sharp as a card at rest there, and once it rests it draws exactly as a
/// card placed there from the start.
#[test]
fn a_will_change_card_moves_its_raster_and_settles_exact() {
	use aiden_ui::css::{Property, Transform};
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let card = |at: (f32, f32), scale: f32| {
		let mut doc = Document::new();
		doc.fonts.load_dir(Path::new("../text/tests/fixtures"));
		let errors = doc.add_sheet(
			"card.css",
			"body{margin:0;background:#111;font:600 12px/16px sans-serif}
			.card{will-change:transform;position:absolute;width:72px;height:44px;border-radius:10px;
			box-shadow:0 2px 8px rgba(0,0,0,.35);background:#3b82f6;color:#fff;display:flex;
			align-items:center;justify-content:center}",
		);
		assert!(errors.is_empty(), "{errors:?}");
		doc.set_viewport(160.0, 100.0, scale);
		let card = doc.create(Tag::Div);
		doc.add_class(card, "card");
		doc.append_text(card, "#17 Hg");
		doc.append(doc.body(), card);
		let place = move |doc: &mut Document, (x, y): (f32, f32)| {
			doc.style(card)
				.set(Property::Transform, Transform::translate(x, y));
		};
		place(&mut doc, at);
		(doc, place)
	};
	let frame = |doc: &mut Document, renderer: &mut gfx::Renderer, scale: f32| {
		doc.now += 16.0;
		doc.update(doc.now);
		let scene = doc.scene(&gpu, renderer).clone();
		let (w, h) = ((160.0 * scale) as u32, (100.0 * scale) as u32);
		let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, w, h, scale, Rgba::BLACK);
		(image, renderer.frame_timings().passes)
	};
	let still = |at, scale| {
		let (mut doc, _) = card(at, scale);
		frame(&mut doc, &mut gfx::Renderer::new(&gpu), scale).0
	};
	for scale in [1.0, 2.0] {
		let snap = |(x, y): (f32, f32)| ((x * scale).round() / scale, (y * scale).round() / scale);
		let (mut doc, place) = card((10.3, 20.6), scale);
		let mut renderer = gfx::Renderer::new(&gpu);
		frame(&mut doc, &mut renderer, scale);
		let path = [(11.7, 21.2), (13.15, 22.9), (15.45, 24.05), (17.8, 26.3)];
		for (k, at) in path.into_iter().enumerate() {
			place(&mut doc, at);
			let (moving, passes) = frame(&mut doc, &mut renderer, scale);
			if k > 0 {
				assert_eq!(passes, 1, "{scale}x step {k}: the raster is kept");
			}
			assert!(
				moving.pixels == still(snap(at), scale).pixels,
				"{scale}x step {k}: snapped, sharp"
			);
		}
		for _ in 0..3 {
			frame(&mut doc, &mut renderer, scale);
		}
		let (rest, _) = frame(&mut doc, &mut renderer, scale);
		assert!(rest.pixels == still((17.8, 26.3), scale).pixels, "{scale}x: settled exact");
	}
}

/// Renders `doc` (`w × h` at 1×) after one more frame.
fn shot(
	gpu: &gfx::Gpu,
	doc: &mut Document,
	renderer: &mut gfx::Renderer,
	(w, h): (u32, u32),
) -> gfx::Image {
	doc.now += 16.0;
	doc.update(doc.now);
	let scene = doc.scene(gpu, renderer).clone();
	renderer.render_to_image(gpu, &scene, &mut doc.fonts, w, h, 1.0, Rgba::BLACK)
}

/// A `will-change: transform` box moved in a layer of its own snaps nowhere:
/// inside a filtered, scaled or retained parent, under a moving parent, or
/// over a backdrop filter it composites at its exact position while it
/// moves and, at rest, draws as a box placed there from the start.
#[test]
fn will_change_boxes_inside_other_rasters_settle_exact() {
	use aiden_ui::{
		Retention,
		css::{Property, Transform},
	};
	const SIZE: (u32, u32) = (200, 140);
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let parents = [
		"filter:saturate(.5)",
		"transform:scale(2);transform-origin:0 0",
		"",
		"will-change:transform",
		"will-change:transform;backdrop-filter:blur(2px)",
	];
	for (i, parent_css) in parents.iter().enumerate() {
		let build = |at: (f32, f32)| {
			let mut doc = Document::new();
			doc.fonts.load_dir(Path::new("../text/tests/fixtures"));
			let errors = doc.add_sheet(
				"nest.css",
				&format!(
					"body{{margin:0;background:#123}} \
					 .p{{position:absolute;left:3px;top:2px;width:90px;height:60px;{parent_css}}}
					.c{{will-change:transform;position:absolute;width:30px;height:20px;border-radius:5px;\
					 background:#f80;color:#fff;font:12px/16px sans-serif}}"
				),
			);
			assert!(errors.is_empty(), "{errors:?}");
			doc.set_viewport(200.0, 140.0, 1.0);
			let p = doc.create(Tag::Div);
			doc.add_class(p, "p");
			doc.append(doc.body(), p);
			if i == 2 {
				doc.set_retention(p, Retention::FRAGMENT);
			}
			let c = doc.create(Tag::Div);
			doc.add_class(c, "c");
			doc.append_text(c, "Hg");
			doc.append(p, c);
			let place = move |doc: &mut Document, (x, y): (f32, f32), parent: f32| {
				doc.style(c)
					.set(Property::Transform, Transform::translate(x, y));
				if i == 3 {
					doc.style(p)
						.set(Property::Transform, Transform::translate(parent, 0.0));
				}
			};
			place(&mut doc, at, 0.0);
			(doc, place)
		};
		let (mut doc, place) = build((10.2, 5.1));
		let mut renderer = gfx::Renderer::new(&gpu);
		shot(&gpu, &mut doc, &mut renderer, SIZE);
		for (k, at) in [(10.496, 5.3), (10.504, 5.7), (11.4, 6.4)]
			.into_iter()
			.enumerate()
		{
			// A moving parent (the last steps) moves the child with it.
			place(&mut doc, at, if k > 0 && i == 3 { 0.4 * k as f32 } else { 0.0 });
			shot(&gpu, &mut doc, &mut renderer, SIZE);
		}
		let parent_at = if i == 3 { 0.8 } else { 0.0 };
		for _ in 0..4 {
			shot(&gpu, &mut doc, &mut renderer, SIZE);
		}
		let rest = shot(&gpu, &mut doc, &mut renderer, SIZE);
		let (mut fresh, place) = build((11.4, 6.4));
		place(&mut fresh, (11.4, 6.4), parent_at);
		let expected = shot(&gpu, &mut fresh, &mut gfx::Renderer::new(&gpu), SIZE);
		assert!(rest.pixels == expected.pixels, "parent {parent_css:?}: settled exact");
	}
}

/// `will-change: transform` on a box with a mask, and on an inline SVG
/// group, takes no space of its own: it draws as without it.
#[test]
fn will_change_keeps_masked_boxes_and_svg_groups_as_they_were() {
	use aiden_ui::svg_mount;
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let render = |will: &str| {
		let mut doc = Document::new();
		let errors = doc.add_sheet(
			"m.css",
			&format!(
				"body{{margin:0;background:#fff}} svg{{display:block}}
				.m{{{will}position:absolute;left:4px;top:60px;width:20px;height:12px;background:#08f;
				transform:translate(.25px,.4px);mask-image:linear-gradient(90deg,#000,transparent)}}"
			),
		);
		assert!(errors.is_empty(), "{errors:?}");
		doc.set_viewport(120.0, 90.0, 1.0);
		let m = doc.create(Tag::Div);
		doc.add_class(m, "m");
		doc.append(doc.body(), m);
		let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="50"><g><rect x="3" y="4" width="20" height="13" fill="#c40"/></g></svg>"##;
		let xml = aiden_xml::Document::parse(svg).unwrap();
		let body = doc.body();
		let (root, _) = svg_mount::mount(&mut doc, body, None, &xml, None).unwrap();
		let g = doc.query_all_in(root, "g").unwrap()[0];
		doc.set_style(g, &format!("{will}transform:translate(.3px,.45px)"));
		let mut renderer = gfx::Renderer::new(&gpu);
		shot(&gpu, &mut doc, &mut renderer, (120, 90));
		shot(&gpu, &mut doc, &mut renderer, (120, 90)).pixels
	};
	assert!(render("will-change:transform;") == render(""), "as without will-change");
}

/// A page with `css`, a `.p` box holding a `.c` box, at 1×.
fn nested_page(css: &str) -> (Document, NodeId, NodeId) {
	let mut doc = Document::new();
	doc.fonts.load_dir(Path::new("../text/tests/fixtures"));
	let errors = doc.add_sheet("page.css", &format!("body{{margin:0;background:#fff}} {css}"));
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(120.0, 80.0, 1.0);
	let p = doc.create(Tag::Div);
	doc.add_class(p, "p");
	doc.append(doc.body(), p);
	let c = doc.create(Tag::Div);
	doc.add_class(c, "c");
	doc.append(p, c);
	(doc, p, c)
}

/// A masked or clipped box inside a `will-change: transform` box at a
/// fractional position masks on its own texels: it draws as inside a box
/// placed there without a layer of its own.
#[test]
fn a_mask_inside_a_moving_box_covers_its_texels() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let page = |will: &str, mask: &str| {
		let (mut doc, ..) = nested_page(&format!(
			".p{{{will}position:absolute;left:10px;top:10px;width:60px;height:40px;
			transform:translate(.25px,.4px)}}
			.c{{position:absolute;left:3px;top:4px;width:20px;height:12px;background:#08f;{mask}}}"
		));
		let mut renderer = gfx::Renderer::new(&gpu);
		shot(&gpu, &mut doc, &mut renderer, (120, 80));
		shot(&gpu, &mut doc, &mut renderer, (120, 80)).pixels
	};
	for mask in [
		"mask-image:linear-gradient(90deg,#000 50%,transparent 50%)",
		"mask-image:linear-gradient(90deg,#fff 50%,#000 50%);mask-mode:luminance",
		"mask-image:linear-gradient(transparent,transparent)",
		"clip-path:inset(2px round 3px)",
	] {
		assert!(page("will-change:transform;", mask) == page("", mask), "{mask}");
	}
}

/// A filtered `will-change: transform` box that moved snapped, then rests,
/// draws as one placed there from the start: the raster it moved with is
/// not taken for the one it settles on, a sixteenth of a texel apart.
#[test]
fn a_box_that_moved_snapped_settles_on_its_own_raster() {
	use aiden_ui::css::{Property, Transform};
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let css = ".c{will-change:transform;filter:saturate(.5);position:absolute;width:20.25px;height:\
	           12px;background:#f60}";
	let (mut doc, _, c) = nested_page(css);
	let mut renderer = gfx::Renderer::new(&gpu);
	for x in [10.56, 10.8, 11.02] {
		doc.style(c)
			.set(Property::Transform, Transform::translate(x, 5.0));
		shot(&gpu, &mut doc, &mut renderer, (120, 80));
	}
	for _ in 0..4 {
		shot(&gpu, &mut doc, &mut renderer, (120, 80));
	}
	let rest = shot(&gpu, &mut doc, &mut renderer, (120, 80));
	let (mut fresh, _, c) = nested_page(css);
	fresh
		.style(c)
		.set(Property::Transform, Transform::translate(11.02, 5.0));
	let expected = shot(&gpu, &mut fresh, &mut gfx::Renderer::new(&gpu), (120, 80));
	assert!(rest.pixels == expected.pixels, "settled exact");
}

/// A `will-change: transform` box that stays put draws exactly at once
/// when the device scale changes: a new density is no move to snap.
#[test]
fn a_still_box_keeps_its_place_across_a_scale_change() {
	use aiden_ui::css::{Property, Transform};
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let css = ".c{will-change:transform;position:absolute;width:20px;height:12px;background:#f60}";
	let (mut doc, _, c) = nested_page(css);
	doc.style(c)
		.set(Property::Transform, Transform::translate(10.25, 5.25));
	let mut renderer = gfx::Renderer::new(&gpu);
	shot(&gpu, &mut doc, &mut renderer, (120, 80));
	shot(&gpu, &mut doc, &mut renderer, (120, 80));
	doc.set_viewport(120.0, 80.0, 2.0);
	let scaled = shot2x(&gpu, &mut doc, &mut renderer);
	let (mut fresh, _, c) = nested_page(css);
	fresh
		.style(c)
		.set(Property::Transform, Transform::translate(10.25, 5.25));
	fresh.set_viewport(120.0, 80.0, 2.0);
	let expected = shot2x(&gpu, &mut fresh, &mut gfx::Renderer::new(&gpu));
	assert!(scaled.pixels == expected.pixels, "exact on the first frame at 2×");
}

/// [`shot`] at 2×.
fn shot2x(gpu: &gfx::Gpu, doc: &mut Document, renderer: &mut gfx::Renderer) -> gfx::Image {
	doc.now += 16.0;
	doc.update(doc.now);
	let scene = doc.scene(gpu, renderer).clone();
	renderer.render_to_image(gpu, &scene, &mut doc.fonts, 240, 160, 2.0, Rgba::BLACK)
}
