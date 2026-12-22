use aiden_math::Vec2;
use aiden_path::{PathBuilder, Seg};
use aiden_svg::eval::{Evaluator, RootViewport, Shape};

use super::*;
use crate::{
	SvgElement, Tag,
	paint::svg::{scene::Scratch, units},
};

/// A document with an `svg` holding one `tag` element with `attrs`.
fn document(tag: Tag, attrs: &[(&'static str, &'static str)]) -> (Document, NodeId, NodeId) {
	let mut doc = Document::new();
	doc.set_viewport(200.0, 200.0, 1.0);
	let svg = doc.create(Tag::Svg);
	let body = doc.body();
	doc.append(body, svg);
	let node = doc.create(tag);
	for &(name, value) in attrs {
		doc.set_attr(node, name, value);
	}
	doc.append(svg, node);
	doc.update(0.0);
	(doc, svg, node)
}

/// The outline kept after evaluating the node at viewport `vp`.
fn outlined(kept: &Paths, doc: &Document, node: NodeId, vp: Size) -> Vec<Seg> {
	let cursor = Cursor::default();
	let svg = doc.parent(node).expect("an SVG parent");
	let host = Dom::new(doc, svg, kept, &cursor, FontSource::Document(&doc.fonts));
	let evaluator = Evaluator::new(&host, svg, units(vp, 16.0)).expect("an SVG root");
	let viewport = RootViewport::new(Rect::from_origin_size(Vec2::ZERO, vp));
	let mut sink = Scratch::default();
	evaluator
		.evaluate(&mut sink, viewport, None)
		.expect("SVG evaluation");
	kept.borrow()[&node]
		.shape
		.as_ref()
		.and_then(|shape| shape.path.as_ref())
		.expect("a kept outline")
		.segs()
		.to_vec()
}

/// The outline of shape `node` built with nothing kept.
fn fresh(doc: &Document, node: NodeId, vp: Size) -> Vec<Seg> {
	outlined(&Paths::default(), doc, node, vp)
}

#[test]
fn a_changed_geometry_attribute_rebuilds_the_outline() {
	type Attrs = &'static [(&'static str, &'static str)];
	let cases: [(Tag, Attrs, Attrs); 4] = [
		(Tag::SvgElement(SvgElement::Circle), &[("r", "5"), ("cx", "10"), ("cy", "10")], &[
			("r", "6"),
			("cx", "50%"),
			("cy", "2em"),
		]),
		(
			Tag::SvgElement(SvgElement::Rect),
			&[("width", "8"), ("height", "6"), ("x", "1"), ("y", "2")],
			&[("width", "9"), ("height", "7"), ("x", "3"), ("y", "4")],
		),
		(
			Tag::SvgElement(SvgElement::Line),
			&[("x1", "0"), ("y1", "0"), ("x2", "8"), ("y2", "8")],
			&[("x1", "1"), ("y1", "2"), ("x2", "9"), ("y2", "10")],
		),
		(Tag::SvgElement(SvgElement::Path), &[("d", "M0 0h8v8z")], &[("d", "M0 0h9v9z")]),
	];
	let vp = Size::new(100.0, 100.0);
	for (tag, attrs, changes) in cases {
		let (mut doc, svg, node) = document(tag, attrs);
		let kept = Paths::default();
		let mut before = outlined(&kept, &doc, node, vp);
		for &(name, value) in changes {
			doc.set_attr(node, name, value);
			doc.update(0.0);
			let now = outlined(&kept, &doc, node, vp);
			assert_eq!(now, fresh(&doc, node, vp), "{tag:?} {name}");
			assert_ne!(now, before, "{tag:?} {name} kept the outline before");
			before = now;
		}
		let cursor = Cursor::default();
		let dom = Dom::new(&doc, svg, &kept, &cursor, FontSource::Document(&doc.fonts));
		let bases = units(vp, 16.0);
		let root_style = dom.style(svg, None, &bases, false);
		let style = dom.style(node, Some(&root_style), &bases, false);
		let shape = match tag {
			Tag::SvgElement(SvgElement::Circle) => Shape::Circle,
			Tag::SvgElement(SvgElement::Rect) => Shape::Rect,
			Tag::SvgElement(SvgElement::Line) => Shape::Line,
			Tag::SvgElement(SvgElement::Path) => Shape::Path,
			_ => unreachable!("the retained outline cases above"),
		};
		let font_size = style.font_size();
		let bases = if shape == Shape::Path {
			units(Size::ZERO, 0.0)
		} else {
			UnitsContext {
				font_size,
				root_font_size: root_style.font_size(),
				x_height: font_size * 0.5,
				font_style: Some(&style),
				root_style: Some(&root_style),
				..bases
			}
		};
		let input = Outline::new(shape, &style, bases);
		let mut scratch = PathBuilder::default();
		let path = dom
			.outline(node, input, || {
				scratch.segs.push(Seg::Move(Vec2::ZERO));
				None
			})
			.expect("an unchanged shape");
		assert_eq!(path.segs(), before);
		assert!(scratch.segs.is_empty(), "{tag:?} was built again");
	}
}

#[test]
fn animated_css_path_moves_its_retained_outline_and_hit_bounds() {
	let tag = Tag::SvgElement(SvgElement::Path);
	let (mut doc, svg, node) = document(tag, &[("d", "M0 0 H10 V10 H0 Z")]);
	doc.set_style(doc.body(), "margin:0");
	doc.set_style(svg, "display:block;width:100px;height:30px");
	let errors = doc.add_sheet(
		"morph.css",
		r#"
		@keyframes morph { to { d:path("M80 0 H90 V10 H80 Z") } }
	"#,
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_style(node, "animation: morph 1s linear both");
	let paths = Paths::default();
	let vp = Size::new(100.0, 30.0);
	doc.update(0.0);
	assert_eq!(doc.hit_test(5.0, 5.0), Some(node));
	assert_eq!(outlined(&paths, &doc, node, vp)[0], Seg::Move(Vec2::ZERO));
	doc.update(500.0);
	assert_eq!(doc.hit_test(45.0, 5.0), Some(node));
	assert_ne!(doc.hit_test(5.0, 5.0), Some(node));
	assert_eq!(outlined(&paths, &doc, node, vp)[0], Seg::Move(Vec2::new(40.0, 0.0)));
}

#[test]
fn a_retained_svg_outline_uses_the_current_faces_zero_advance() {
	use std::path::Path;

	let (mut doc, _, line) = document(Tag::SvgElement(SvgElement::Line), &[
		("x1", "1ch"),
		("y1", "2"),
		("x2", "3ch"),
		("y2", "4"),
	]);
	let fixtures = Path::new("../text/tests/fixtures");
	let paths = Paths::default();
	let viewport = Size::new(200.0, 100.0);
	let mut previous = None;
	for (family, file) in
		[("SVG Mono", "IoskeleyMonoTerm-Regular.ttf"), ("SVG Sans", "web/Inter-Fallback.ttf")]
	{
		doc.fonts
			.add_face(family, &fixtures.join(file), (400.0, 400.0), false)
			.expect("a fixture face");
		doc.set_style(line, format!("font-size:20px;font-family:'{family}'"));
		let ch = doc.font_metrics(line).unwrap().ch;
		let path = outlined(&paths, &doc, line, viewport);
		let [Seg::Move(from), Seg::Line(to)] = path.as_slice() else {
			panic!("expected one line, got {path:?}");
		};
		assert_eq!(*from, Vec2::new(ch, 2.0));
		assert!((to.x - 3.0 * ch).abs() < 0.001 && to.y == 4.0);
		if let Some(previous) = previous {
			assert_ne!(path, previous);
		}
		previous = Some(path);
	}
}

#[test]
fn raw_svg_lengths_follow_the_document_root_and_local_viewbox() {
	let (mut doc, svg, line) = document(Tag::SvgElement(SvgElement::Line), &[
		("x1", "1rem"),
		("y1", "1rlh"),
		("x2", "calc(1rem + 10vi)"),
		("y2", "calc(1rlh + 10vb)"),
	]);
	let root = doc.root();
	doc.set_style(root, "font-size:8px;line-height:12px");
	doc.set_style(svg, "font-size:30px;line-height:40px");
	doc.set_attr(svg, "viewBox", "0 0 100 40");
	doc.update(1.0);
	let paths = Paths::default();
	let viewport = Size::new(200.0, 200.0);
	assert_eq!(outlined(&paths, &doc, line, viewport), [
		Seg::Move(Vec2::new(8.0, 12.0)),
		Seg::Line(Vec2::new(18.0, 16.0)),
	]);
	doc.set_style(root, "font-size:10px;line-height:16px;writing-mode:vertical-rl");
	doc.update(2.0);
	assert_eq!(outlined(&paths, &doc, line, viewport), [
		Seg::Move(Vec2::new(10.0, 16.0)),
		Seg::Line(Vec2::new(14.0, 26.0)),
	]);
}

#[test]
fn svg_client_rect_projects_the_local_box_without_enlarging_hits() {
	let (mut doc, svg, ellipse) = document(Tag::SvgElement(SvgElement::Ellipse), &[
		("cx", "20"),
		("cy", "20"),
		("rx", "10"),
		("ry", "5"),
	]);
	doc.set_style(doc.body(), "margin:0");
	doc.set_style(svg, "display:block;width:100px;height:80px");
	doc.set_style(ellipse, "transform-origin:0 0;transform:skewX(45deg)");
	doc.update(0.0);

	let rect = doc.rect(ellipse).raw();
	assert!((rect.x - 25.0).abs() < 0.001 && (rect.w - 30.0).abs() < 0.001, "{rect:?}");
	assert_eq!((rect.y, rect.h), (15.0, 10.0));
	assert_eq!(doc.hit_test(40.0, 20.0), Some(ellipse));
	assert_ne!(doc.hit_test(26.0, 16.0), Some(ellipse));
}

#[test]
fn anonymous_use_instances_measure_their_inherited_strokes_separately() {
	let (mut doc, svg, defs) = document(Tag::SvgElement(SvgElement::Defs), &[]);
	doc.set_style(doc.body(), "margin:0");
	doc.set_style(svg, "display:block;width:160px;height:80px");
	let symbol = doc.create(Tag::SvgElement(SvgElement::G));
	doc.set_attr(symbol, "id", "tile");
	doc.append(defs, symbol);
	let group = doc.create(Tag::SvgElement(SvgElement::G));
	doc.set_style(group, "transform-box:stroke-box;transform:translateX(100%)");
	doc.append(symbol, group);
	let rect = doc.create(Tag::SvgElement(SvgElement::Rect));
	doc.set_attr(rect, "y", "10");
	doc.set_attr(rect, "width", "20");
	doc.set_attr(rect, "height", "10");
	doc.append(group, rect);
	let [thin, thick] = [("0", "2"), ("60", "10")].map(|(x, width)| {
		let node = doc.create(Tag::SvgElement(SvgElement::Use));
		doc.set_attr(node, "href", "#tile");
		doc.set_attr(node, "x", x);
		doc.set_attr(node, "stroke", "red");
		doc.set_attr(node, "stroke-width", width);
		doc.set_attr(node, "pointer-events", "fill");
		doc.append(svg, node);
		node
	});
	doc.update(0.0);

	assert_eq!(doc.rect(thin).raw(), Rect::new(22.0, 10.0, 20.0, 10.0));
	assert_eq!(doc.rect(thick).raw(), Rect::new(90.0, 10.0, 20.0, 10.0));
	assert_eq!(doc.hit_test(24.0, 15.0), Some(thin));
	assert_eq!(doc.hit_test(106.0, 15.0), Some(thick));
	assert_ne!(doc.hit_test(84.0, 15.0), Some(thick));
}

#[test]
fn svg_transform_box_changes_positions_for_hits_and_bounds() {
	let (mut doc, svg, node) = document(Tag::SvgElement(SvgElement::Rect), &[
		("x", "20"),
		("y", "10"),
		("width", "20"),
		("height", "10"),
	]);
	doc.set_style(doc.body(), "margin:0");
	doc.set_style(svg, "display:block;width:100px;height:80px");
	doc.set_style(
		node,
		"transform-box:fill-box;transform-origin:0 0;transform:scale(2) translateX(50%)",
	);
	doc.update(0.0);
	assert_eq!(doc.rect(node).raw(), Rect::new(40.0, 10.0, 40.0, 20.0));
	assert_eq!(doc.hit_test(41.0, 11.0), Some(node));

	doc.set_style(
		node,
		"stroke:red;stroke-width:4px;transform-box:stroke-box;transform-origin:0 \
		 0;transform:scale(2) translateX(50%)",
	);
	doc.update(1.0);
	assert_eq!(doc.rect(node).raw(), Rect::new(46.0, 12.0, 40.0, 20.0));
	assert_ne!(doc.hit_test(41.0, 11.0), Some(node));
	assert_eq!(doc.hit_test(49.0, 15.0), Some(node));
}

#[test]
fn an_outline_follows_the_viewport_and_the_computed_radii() {
	let (mut doc, _, node) =
		document(Tag::SvgElement(SvgElement::Rect), &[("width", "50%"), ("height", "10")]);
	let kept = Paths::default();
	let narrow = outlined(&kept, &doc, node, Size::new(100.0, 100.0));
	let wide = outlined(&kept, &doc, node, Size::new(200.0, 100.0));
	assert_ne!(wide, narrow);
	assert_eq!(wide, fresh(&doc, node, Size::new(200.0, 100.0)));
	doc.set_style(node, "rx: 3px");
	doc.update(1.0);
	let round = outlined(&kept, &doc, node, Size::new(200.0, 100.0));
	assert_ne!(round, wide);
	assert_eq!(round, fresh(&doc, node, Size::new(200.0, 100.0)));
}

#[test]
fn a_changed_view_or_transform_attribute_parses_again() {
	let (mut doc, svg, node) =
		document(Tag::SvgElement(SvgElement::G), &[("transform", "translate(4 2)")]);
	let kept = Paths::default();
	let cursor = Cursor::default();
	let view = |doc: &Document| {
		let host = Dom::new(doc, svg, &kept, &cursor, FontSource::Document(&doc.fonts));
		Evaluator::new(&host, svg, units(Size::new(200.0, 200.0), 16.0)).expect("an SVG root");
		host.view(svg, || panic!("the evaluator retained the view"))
	};
	let meet = PreserveAspectRatio::default();
	assert_eq!(view(&doc), None);
	doc.set_attr(svg, "viewBox", "0 0 16 8");
	assert_eq!(view(&doc), Some((Rect::new(0.0, 0.0, 16.0, 8.0), meet)));
	assert_eq!(view(&doc), Some((Rect::new(0.0, 0.0, 16.0, 8.0), meet)));
	doc.set_attr(svg, "viewBox", "0 0 32 8");
	assert_eq!(view(&doc), Some((Rect::new(0.0, 0.0, 32.0, 8.0), meet)));
	doc.set_attr(svg, "preserveAspectRatio", "none");
	let stretch =
		PreserveAspectRatio { defer: false, align: aiden_svg::Align::None, slice: false };
	assert_eq!(view(&doc), Some((Rect::new(0.0, 0.0, 32.0, 8.0), stretch)));
	doc.remove_attr(svg, "viewBox");
	assert_eq!(view(&doc), None);

	let origin = |doc: &mut Document, time| {
		doc.update(time);
		let host = Dom::new(doc, svg, &kept, &cursor, FontSource::Document(&doc.fonts));
		let units = units(Size::new(200.0, 200.0), 16.0);
		let style = host.style(node, None, &units, false);
		let reference = Rect::from_origin_size(Vec2::ZERO, units.viewport);
		aiden_svg::eval::transform(&style, host.attribute_transform(node, &style), reference)
			.unwrap_or(Affine2::IDENTITY)
			.transform_point2(Vec2::ZERO)
	};
	assert_eq!(origin(&mut doc, 0.0), Vec2::new(4.0, 2.0));
	doc.set_attr(node, "transform", "translate(1 3)");
	assert_eq!(origin(&mut doc, 1.0), Vec2::new(1.0, 3.0));
	doc.set_style(node, "transform: none");
	assert_eq!(origin(&mut doc, 2.0), Vec2::ZERO);
	doc.set_style(node, "");
	doc.remove_attr(node, "transform");
	assert_eq!(origin(&mut doc, 3.0), Vec2::ZERO);
}
