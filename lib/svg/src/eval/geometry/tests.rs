use aiden_xml::{Document, Node};

use super::*;

impl Attrs for Node<'_, '_> {
	fn attr(&self, name: Attr) -> Option<Cow<'_, str>> {
		self.attribute(name.text()).map(Cow::Borrowed)
	}
}

#[test]
fn live_lengths_keep_svg_pixel_and_font_bases() {
	let units = css_units(Size::new(300.0, 100.0), 10.0);
	for (text, expected) in [
		("50%", Some(150.0)),
		(" 2em", Some(20.0)),
		("2ex", Some(10.0)),
		("2ch", Some(10.0)),
		("2rem", Some(20.0)),
		("3pt", Some(4.0)),
		("10foo", None),
	] {
		assert_eq!(parse_length(text, Axis::X, &units), expected, "{text}");
	}
}

#[test]
fn rounded_rect_copies_auto_radius_then_clamps_both_axes() {
	let doc = Document::parse(r#"<rect width="50%" height="6"/>"#).unwrap();
	let mut path = PathBuilder::default();
	let input = Outline {
		shape:    Shape::Rect,
		size:     [None; 2],
		radii:    [None, Some(99.0)],
		position: Vec2::new(1.0, 2.0),
		radius:   0.0,
		data:     None,
		units:    css_units(Size::new(20.0, 100.0), 16.0),
	};
	assert!(outline(&doc.root_element(), input, &mut path));
	assert_eq!(path.segs[0], Seg::Move(Vec2::new(6.0, 2.0)));
	assert!(matches!(path.segs[2], Seg::Cubic(_, _, end) if end == Vec2::new(11.0, 5.0)));
	assert_eq!(path.tight_bounds(), Some(Rect::new(1.0, 2.0, 10.0, 6.0)));
}

#[test]
fn paint_server_templates_stop_at_active_and_incompatible_targets() {
	let mut nodes = vec![9];
	template_chain(0, TemplateKind::Linear, &mut nodes, |_| Some((9, TemplateKind::Radial)))
		.unwrap();
	assert_eq!(nodes, [9, 0]);
	nodes.truncate(1);
	template_chain(0, TemplateKind::Linear, &mut nodes, |key| {
		Some(match key {
			0 => (1, TemplateKind::Radial),
			_ => (2, TemplateKind::Pattern),
		})
	})
	.unwrap();
	assert_eq!(nodes, [9, 0, 1]);
}

#[test]
fn gradients_inherit_common_attributes_but_not_other_kinds_coordinates() {
	let doc = Document::parse(r#"<svg><linearGradient x1="25%"/><radialGradient x2="70%" gradientUnits="userSpaceOnUse" spreadMethod="reflect"><stop offset="80%"/><stop offset="0.5"/><stop offset="200%"/></radialGradient></svg>"#).unwrap();
	let mut children = doc.root_element().children();
	let nodes = [children.next().unwrap(), children.next().unwrap()];
	let template = Template::new(&[0, 1], |key| nodes[key]);
	let units = css_units(Size::new(200.0, 100.0), 16.0);
	let geometry = || {
		gradient_geometry(
			&template,
			TemplateKind::Linear,
			None,
			units,
			|node| node.has_tag_name("linearGradient"),
			|_, matrix| matrix,
		)
	};
	let stops = nodes[1]
		.children()
		.enumerate()
		.map(|(i, node)| (stop_offset(&node), i));
	let resolved = gradient::<_, Vec<_>, _>(stops, geometry, |offset, _| offset).unwrap();
	let Gradient::Paint { kind: GradientKind::Linear(from, to), spread, stops, .. } = resolved
	else {
		panic!("expected a linear gradient");
	};
	assert_eq!((from, to), (Vec2::new(50.0, 0.0), Vec2::new(200.0, 0.0)));
	assert_eq!(spread, SpreadMethod::Reflect);
	assert_eq!(stops, [0.8, 0.8, 1.0]);

	let only = gradient::<_, Vec<_>, _>(
		[(0.0, 42)].into_iter(),
		|| panic!("a solid stop needs no geometry"),
		|_, c| c,
	);
	assert!(matches!(only, Some(Gradient::Solid(42))));
	let empty = gradient::<_, Vec<_>, _>([].into_iter(), || panic!("no stops"), |_, c: u8| c);
	assert!(empty.is_none());
}

#[test]
fn radial_focus_is_not_clamped_to_the_outer_circle() {
	let doc = Document::parse(r#"<radialGradient fx="2" fy="0.5"/>"#).unwrap();
	let template = Template::new(&[0], |_| doc.root_element());
	let bbox = Rect::new(10.0, 20.0, 100.0, 50.0);
	let geometry = gradient_geometry(
		&template,
		TemplateKind::Radial,
		Some(bbox),
		css_units(bbox.size(), 16.0),
		|_| true,
		|_, matrix| matrix,
	)
	.unwrap();
	let Some(GradientKind::Radial { center, radius, focus, .. }) = geometry.kind else {
		panic!("expected a radial gradient");
	};
	assert_eq!(radius, 0.5);
	assert_eq!(focus, Vec2::new(2.0, center.y));
	assert_eq!(geometry.transform.transform_point2(center), Vec2::new(60.0, 45.0));
}

#[test]
fn pattern_viewbox_overrides_content_units_but_not_tile_units() {
	let doc = Document::parse(r#"<svg><pattern x="25%" width="50%" height="50%" patternContentUnits="objectBoundingBox"/><pattern viewBox="0 0 20 10" preserveAspectRatio="none"/></svg>"#).unwrap();
	let mut children = doc.root_element().children();
	let nodes = [children.next().unwrap(), children.next().unwrap()];
	let template = Template::new(&[0, 1], |key| nodes[key]);
	let bbox = Rect::new(10.0, 20.0, 80.0, 80.0);
	let tile = pattern_tile(&template, Some(bbox), css_units(bbox.size(), 16.0), |_, matrix| matrix)
		.unwrap();
	assert_eq!(tile.rect, Rect::new(30.0, 20.0, 40.0, 40.0));
	assert_eq!(
		tile
			.content
			.transform
			.transform_point2(Vec2::new(20.0, 10.0)),
		Vec2::new(40.0, 40.0)
	);
	assert_eq!(tile.content.clip, Some(Rect::new(0.0, 0.0, 40.0, 40.0)));
}

#[test]
fn masks_and_clips_supply_independent_region_and_content_spaces() {
	let doc = Document::parse(
		r#"<mask maskContentUnits="objectBoundingBox" clipPathUnits="objectBoundingBox"/>"#,
	)
	.unwrap();
	let node = doc.root_element();
	let bbox = Rect::new(20.0, 40.0, 100.0, 50.0);
	let units = css_units(Size::new(200.0, 120.0), 16.0);
	let mask = mask_geometry(&node, &units, || Some(bbox)).unwrap();
	let object = object_units(&node, Attr::ClipPathUnits, false);
	let clip = clip_space(object, units.viewport, || Some(bbox)).unwrap();
	assert_eq!(mask.region.origin(), Vec2::new(10.0, 35.0));
	assert!((mask.region.w - 120.0).abs() < 0.001 && (mask.region.h - 60.0).abs() < 0.001);
	assert_eq!(mask.content.viewport, Size::splat(1.0));
	assert_eq!(mask.content.transform, clip.transform);
	assert_eq!(clip.transform.transform_point2(Vec2::ONE), Vec2::new(120.0, 90.0));
	assert!(mask_geometry(&node, &units, || Some(Rect::default())).is_none());
}

#[test]
fn marker_percentage_references_without_a_viewbox_use_the_referencing_viewport() {
	let doc =
		Document::parse(r#"<marker markerWidth="10%" markerHeight="20%" refX="5%" refY="10%"/>"#)
			.unwrap();
	let marker =
		marker(&doc.root_element(), 1.0, css_units(Size::new(200.0, 100.0), 16.0), true).unwrap();
	let point = Vec2::new(30.0, 40.0);
	let vertex = MarkerVertex { position: MarkerPosition::Start, point, angle_rad: 0.0 };
	assert_eq!(marker.viewport.vp, Size::splat(20.0));
	assert_eq!(marker.place(vertex).transform_point2(Vec2::new(10.0, 10.0)), point);
}

#[test]
fn marker_anchors_a_nonzero_viewbox_at_the_vertex_and_reverses_only_at_start() {
	for (x, y) in [("center", "top"), ("50%", "0%"), ("20", "10")] {
		let xml = format!(
			r#"<marker markerWidth="20" markerHeight="10" viewBox="10 10 20 10" refX="{x}" refY="{y}" orient="auto-start-reverse"/>"#
		);
		let doc = Document::parse(&xml).unwrap();
		let marker =
			marker(&doc.root_element(), 2.0, css_units(Size::splat(100.0), 16.0), true).unwrap();
		let mut vertex = MarkerVertex {
			position:  MarkerPosition::Start,
			point:     Vec2::new(80.0, 40.0),
			angle_rad: 0.0,
		};
		let anchor = Vec2::new(20.0, 10.0);
		let start = marker.place(vertex) * marker.viewport.transform;
		assert!(start.transform_point2(anchor).distance(vertex.point) < 0.001);
		assert!(start.transform_point2(anchor + Vec2::X).x < vertex.point.x);
		vertex.position = MarkerPosition::End;
		let end = marker.place(vertex) * marker.viewport.transform;
		assert_eq!(end.transform_point2(anchor + Vec2::X), vertex.point + Vec2::new(2.0, 0.0));
		assert_eq!(marker.viewport.clip, Some(Rect::new(0.0, 0.0, 20.0, 10.0)));
	}
}

#[test]
fn path_length_only_measures_dashes_for_positive_authored_lengths() {
	let doc = Document::parse(r#"<path pathLength="20"/>"#).unwrap();
	assert_eq!(dash_scale(&doc.root_element(), 3.0, || 100.0), 15.0);
	let doc = Document::parse(r#"<path pathLength="0"/>"#).unwrap();
	assert_eq!(dash_scale(&doc.root_element(), 3.0, || panic!("measure without pathLength")), 3.0);
}

#[test]
fn stroke_padding_covers_square_caps_and_miter_joins() {
	assert_eq!(stroke_padding(2.0, true, Some(4.0)), 4.0);
	assert_eq!(stroke_padding(2.0, true, None), SQRT_2);
	assert_eq!(stroke_padding(2.0, false, None), 1.0);
}
