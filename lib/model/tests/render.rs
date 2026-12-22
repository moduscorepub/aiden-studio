//! Headless renders of [`ModelNode`]s, checked pixel by pixel.

use std::sync::Arc;

use aiden_color::{Rgba, Rgba8};
use aiden_gfx as gfx;
use aiden_gfx::{
	GlyphImage, GlyphKey, GlyphSource, Gpu, Image, ImageData, ImageFormat, Radii, Rect, Renderer,
	Scene,
};
use aiden_math::{Affine2, Mat3, Mat4, Vec2, Vec3, Vec4};
use aiden_model::{
	Model, ModelAlpha, ModelBackground, ModelChannel, ModelFog, ModelLight, ModelLightKind,
	ModelLighting, ModelMap, ModelMaterial, ModelNode, ModelPart, ModelPbr, ModelSlot, ModelState,
	ModelVertex, ModelView, ModelWrap, Topology,
};

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

const SIZE: u32 = 64;

/// Camera 2 units in front of the origin looking down −Z, orthographic over
/// x, y ∈ −1..=1.
fn view() -> ModelView {
	let view = Mat4::from_translation(Vec3::new(0.0, 0.0, -2.0));
	let clip =
		aiden_math::camera::rh::proj::directx::orthographic(-1.0, 1.0, -1.0, 1.0, 0.1, 10.0) * view;
	ModelView { clip, view, base: Rgba::new(0.5, 0.5, 0.5, 1.0), point_size: 1.0 }
}

fn vertex(position: Vec3, normal: Vec3) -> ModelVertex {
	ModelVertex { position, normal, color: Rgba8::new(255, 255, 255, 255), ..Default::default() }
}

fn material(diffuse: Rgba, opacity: f32) -> ModelMaterial {
	ModelMaterial { diffuse: Some(diffuse), shininess: 32.0, opacity, ..ModelMaterial::default() }
}

/// `m` with `map` in `slot`.
const fn mapped(mut m: ModelMaterial, slot: ModelSlot, map: ModelMap) -> ModelMaterial {
	*m.map_mut(slot) = Some(map);
	m
}

/// One part per `(topology, vertices, material)`, indexing its own vertices.
fn model(parts: &[(Topology, Vec<ModelVertex>, ModelMaterial)]) -> Arc<Model> {
	textured(parts, Vec::new())
}

/// [`model`] with `textures` for the materials to name.
fn textured(
	parts: &[(Topology, Vec<ModelVertex>, ModelMaterial)],
	textures: Vec<ImageData>,
) -> Arc<Model> {
	Arc::new(assemble(parts, textures))
}

/// The model [`textured`] shares.
fn assemble(
	parts: &[(Topology, Vec<ModelVertex>, ModelMaterial)],
	textures: Vec<ImageData>,
) -> Model {
	let (mut vertices, mut indices, mut out, mut materials) =
		(Vec::new(), Vec::new(), Vec::new(), Vec::new());
	for (topology, verts, material) in parts {
		let start = indices.len() as u32;
		for v in verts {
			indices.push(vertices.len() as u32);
			vertices.push(*v);
		}
		out.push(ModelPart {
			topology: *topology,
			range:    start..indices.len() as u32,
			material: materials.len() as u32,
		});
		materials.push(material.clone());
	}
	Model::new(vertices, indices, out, materials, textures.into_iter().map(Arc::new).collect())
}

/// Premultiplied texels in a row.
fn row(texels: &[[u8; 4]]) -> ImageData {
	ImageData {
		width:  texels.len() as u32,
		height: 1,
		format: ImageFormat::Rgba8Premul,
		bytes:  texels.concat(),
	}
}

/// A quad over the whole render at depth `z`, its texture coordinates from
/// `uv(p)` at each corner `p`.
fn quad(z: f32, uv: impl Fn(Vec2) -> Vec2) -> Vec<ModelVertex> {
	[
		Vec2::new(-1.0, -1.0),
		Vec2::new(1.0, -1.0),
		Vec2::new(1.0, 1.0),
		Vec2::new(-1.0, -1.0),
		Vec2::new(1.0, 1.0),
		Vec2::new(-1.0, 1.0),
	]
	.into_iter()
	.map(|p| ModelVertex { uv: uv(p), ..vertex(p.extend(z), Vec3::Z) })
	.collect()
}

/// A triangle covering the center but not the corners, at depth `z`.
fn triangle(z: f32, normal: Vec3) -> Vec<ModelVertex> {
	vec![
		vertex(Vec3::new(-0.6, -0.6, z), normal),
		vertex(Vec3::new(0.6, -0.6, z), normal),
		vertex(Vec3::new(0.0, 0.7, z), normal),
	]
}

fn scene(model: &Arc<Model>, view: &ModelView, rect: Rect) -> Scene {
	staged(&ModelNode::new(), model, view, &Arc::default(), rect)
}

/// [`scene`] under `state`.
fn staged(
	node: &Arc<ModelNode>,
	model: &Arc<Model>,
	view: &ModelView,
	state: &Arc<ModelState>,
	rect: Rect,
) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	node.draw(&mut scene, rect, Radii::ZERO, model, view, state);
	scene
}

fn draw(renderer: &mut Renderer, gpu: &Gpu, scene: &Scene, scale: f32) -> Image {
	let size = (SIZE as f32 * scale) as u32;
	renderer.render_to_image(gpu, scene, &mut NoGlyphs, size, size, scale, Rgba::TRANSPARENT)
}

#[path = "../../gfx/tests/support/device.rs"]
mod test_gpu;

/// The renderer is reused within a comparison, never across test cases.
struct ModelPainter {
	renderer: std::cell::RefCell<Renderer>,
	gpu:      Gpu,
}

impl ModelPainter {
	fn new() -> Self {
		let gpu = test_gpu::device().expect("GPU");
		Self { renderer: std::cell::RefCell::new(Renderer::new(&gpu)), gpu }
	}

	fn render(&self, model: &Arc<Model>, view: &ModelView) -> Image {
		self.render_in(model, view, ModelState::default())
	}

	fn render_in(&self, model: &Arc<Model>, view: &ModelView, state: ModelState) -> Image {
		let full = Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
		let scene = staged(&ModelNode::new(), model, view, &Arc::new(state), full);
		draw(&mut self.renderer.borrow_mut(), &self.gpu, &scene, 1.0)
	}
}

/// A state lit by VRML's model with `lights` (and the headlight when
/// `headlight`).
fn vrml(lights: Vec<ModelLight>, headlight: bool) -> ModelState {
	ModelState { lighting: ModelLighting::Vrml { lights, headlight }, ..ModelState::default() }
}

/// A white light of `intensity` at `kind`, in model space.
const fn lamp(intensity: f32, kind: ModelLightKind) -> ModelLight {
	ModelLight { color: [1.0; 3], intensity, ambient: 0.0, kind, frame: Mat4::IDENTITY }
}

/// A light shining along `direction` (the way its rays travel).
const fn sun(intensity: f32, direction: Vec3) -> ModelLight {
	lamp(intensity, ModelLightKind::Directional { direction })
}

/// The opaque gray whose channels hold `value` (0..=1) as written.
fn value(v: f32) -> Rgba8 {
	let c = (v * 255.0).round() as u8;
	Rgba8::new(c, c, c, 255)
}

fn center(image: &Image) -> Rgba8 {
	image.pixel(image.width / 2, image.height / 2)
}

fn close(a: Rgba8, b: Rgba8, tolerance: u8) -> bool {
	a.0.iter().zip(b.0).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

const RED: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);
const GREEN: Rgba = Rgba::new(0.0, 1.0, 0.0, 1.0);
const BLUE: Rgba = Rgba::new(0.0, 0.0, 1.0, 1.0);

#[cfg_attr(not(target_os = "macos"), test)]
fn a_lit_triangle_facing_the_camera_covers_the_center_only() {
	let painter = ModelPainter::new();
	let image = painter.render(
		&model(&[(Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0))]),
		&view(),
	);
	let Rgba8([r, g, b, a]) = center(&image);
	assert_eq!(a, 255);
	assert!(r > 150 && g < 30 && b < 30, "lit red, got {:?}", center(&image));
	assert!(r < 255 || g > 0, "shaded, not the raw diffuse alone");
	assert_eq!(image.pixel(0, 0).0[3], 0, "corner stays transparent");
	assert_eq!(image.pixel(SIZE - 1, 0).0[3], 0);
}

/// A normal facing the eye (at the center) but away from the key and fill
/// lights: only the ambient light reaches it.
const AWAY: Vec3 = Vec3::new(-0.4, -0.5, 0.1);

#[cfg_attr(not(target_os = "macos"), test)]
fn unlit_triangles_show_their_exact_albedo() {
	let painter = ModelPainter::new();
	let color = Rgba8::new(200, 120, 40, 255);
	let [r, g, b, _] = color.0.map(|c| f32::from(c) / 255.0);
	let diffuse = Rgba::new(r, g, b, 1.0);
	let normal = AWAY.normalize();
	let with = |unlit: bool| {
		let mut m = material(diffuse, 1.0);
		m.unlit = unlit;
		center(&painter.render(&model(&[(Topology::Triangles, triangle(0.0, normal), m)]), &view()))
	};
	let unlit = with(true);
	assert!(close(unlit, color, 1), "unlit shows {color:?} as is, got {unlit:?}");
	let lit = with(false);
	assert!(lit.0[0] < 150, "lit, the same triangle is in the shade, got {lit:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn emissive_materials_brighten_ambient_only_triangles() {
	let painter = ModelPainter::new();
	let normal = AWAY.normalize();
	let with = |emissive: Rgba| {
		let mut m = material(Rgba::new(0.4, 0.4, 0.4, 1.0), 1.0);
		m.emissive = emissive;
		center(&painter.render(&model(&[(Topology::Triangles, triangle(0.0, normal), m)]), &view()))
	};
	let dark = with(Rgba::TRANSPARENT);
	let glowing = with(Rgba::new(0.5, 0.25, 0.0, 1.0));
	assert_eq!(glowing.0[3], 255);
	assert!(glowing.0[0] > dark.0[0] + 60, "red glows: {dark:?} → {glowing:?}");
	assert!(glowing.0[1] > dark.0[1] + 20, "green glows less: {dark:?} → {glowing:?}");
	assert!(close(Rgba8([glowing.0[2], 0, 0, 0]), Rgba8([dark.0[2], 0, 0, 0]), 1), "no blue added");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn vrml_lights_replace_the_studio_with_vrml_falloff_and_cones() {
	let painter = ModelPainter::new();
	// A white triangle facing the eye through the origin; its material
	// reflects `ambient` of the lights' ambient light.
	let lit = |lights: Vec<ModelLight>, headlight: bool, ambient: f32| {
		let m = ModelMaterial { ambient, ..material(Rgba::WHITE, 1.0) };
		let model = model(&[tri(triangle(0.0, Vec3::Z), m)]);
		center(&painter.render_in(&model, &view(), vrml(lights, headlight)))
	};
	let light = |kind: ModelLightKind| lamp(1.0, kind);
	let bulb = |radius: f32| {
		light(ModelLightKind::Point { position: Vec3::Z, radius, attenuation: [0.0, 0.0, 4.0] })
	};
	// A spot far above the origin, its axis 60° off it.
	let spot = |beam: f32, cutoff: f32| {
		let tilt = 60f32.to_radians();
		light(ModelLightKind::Spot {
			position:    Vec3::new(0.0, 0.0, 10.0),
			radius:      100.0,
			attenuation: [1.0, 0.0, 0.0],
			direction:   Vec3::new(tilt.sin(), 0.0, -tilt.cos()),
			beam:        beam.to_radians(),
			cutoff:      cutoff.to_radians(),
		})
	};
	let cases = [
		(lit(Vec::new(), true, 1.0), value(1.0), "the headlight alone: the diffuse as is"),
		(lit(Vec::new(), false, 1.0), value(0.0), "no light: black"),
		(lit(vec![bulb(0.9)], false, 1.0), value(0.0), "out of a point light's reach"),
		(lit(vec![bulb(1.5)], false, 1.0), value(0.25), "1 / (4 d²) at d = 1"),
		(lit(vec![spot(30.0, 45.0)], false, 1.0), value(0.0), "outside the cone"),
		(lit(vec![spot(30.0, 90.0)], false, 1.0), value(0.5), "halfway from beam to cutoff"),
		(
			lit(
				vec![ModelLight {
					ambient: 1.0,
					..light(ModelLightKind::Directional { direction: Vec3::Z })
				}],
				false,
				0.5,
			),
			value(0.5),
			"a light from behind gives only its ambient share",
		),
	];
	for (got, want, case) in cases {
		assert!(close(got, want, 2), "{case}: got {got:?}, want {want:?}");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn the_nearer_triangle_wins_regardless_of_order() {
	let painter = ModelPainter::new();
	let near = (Topology::Triangles, triangle(0.5, Vec3::Z), material(GREEN, 1.0));
	let far = (Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0));
	for parts in [[near.clone(), far.clone()], [far, near]] {
		let Rgba8([r, g, _, a]) = center(&painter.render(&model(&parts), &view()));
		assert_eq!(a, 255);
		assert!(g > 150 && r < 30, "near green over far red, got r {r} g {g}");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn zero_normals_shade_like_the_explicit_face_normal() {
	let painter = ModelPainter::new();
	// A tilted triangle: its face normal is not the view axis.
	let p = [Vec3::new(-0.7, -0.7, 0.0), Vec3::new(0.7, -0.6, 0.5), Vec3::new(0.0, 0.8, -0.2)];
	let face = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
	let with = |normal: Vec3| {
		let verts = p.iter().map(|&q| vertex(q, normal)).collect();
		center(
			&painter
				.render(&model(&[(Topology::Triangles, verts, material(Rgba::WHITE, 1.0))]), &view()),
		)
	};
	let flat = with(Vec3::ZERO);
	let explicit = with(face);
	let flipped = with(-face);
	assert_eq!(flat.0[3], 255);
	assert!(close(flat, explicit, 3), "flat {flat:?} vs explicit {explicit:?}");
	assert!(close(flipped, explicit, 3), "two-sided: {flipped:?} vs {explicit:?}");
	let facing = with(Vec3::Z);
	assert!(!close(facing, explicit, 3), "the tilt shows in the lighting");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn points_splat_point_size_css_px_at_the_device_scale() {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let model =
		model(&[(Topology::Points, vec![vertex(Vec3::ZERO, Vec3::ZERO)], material(BLUE, 1.0))]);
	let mut view = view();
	view.point_size = 10.0;
	let rect = Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
	let image = draw(&mut renderer, &gpu, &scene(&model, &view, rect), 2.0);
	let row = image.height / 2;
	let covered = (0..image.width)
		.filter(|&x| image.pixel(x, row).0[3] > 127)
		.count();
	assert!((18..=22).contains(&covered), "a 20 device px splat, got {covered}");
	let Rgba8([r, _, b, a]) = image.pixel(image.width / 2, row);
	assert_eq!((r, b, a), (0, 255, 255), "points are unlit");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn lines_draw_unlit_across_the_render() {
	let painter = ModelPainter::new();
	let line = vec![
		vertex(Vec3::new(-0.9, 0.0, 0.0), Vec3::ZERO),
		vertex(Vec3::new(0.9, 0.0, 0.0), Vec3::ZERO),
	];
	let image = painter.render(&model(&[(Topology::Lines, line, material(GREEN, 1.0))]), &view());
	let lit = (0..SIZE)
		.filter(|&y| image.pixel(SIZE / 2, y).0[1] > 0)
		.count();
	assert!((1..=2).contains(&lit), "about one device px wide, got {lit}");
	assert_eq!(image.pixel(0, SIZE / 2).0[3], 0, "the segment ends inside");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn translucent_parts_blend_over_opaque_ones() {
	let painter = ModelPainter::new();
	// Listed first: still drawn after the opaque part, over it.
	let glass = (Topology::Triangles, triangle(0.5, Vec3::Z), material(BLUE, 0.5));
	let solid = (Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0));
	let Rgba8([r, _, b, a]) = center(&painter.render(&model(&[glass.clone(), solid]), &view()));
	assert_eq!(a, 255);
	assert!(r > 60 && b > 60, "both show through, got r {r} b {b}");
	let Rgba8([_, _, _, a]) = center(&painter.render(&model(&[glass]), &view()));
	assert!((110..=145).contains(&a), "half opacity alone, got {a}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn maps_repeat_clamp_or_show_once_outside_their_coordinates() {
	let painter = ModelPainter::new();
	// Left texel red, right blue; u runs −1..=2 across the render, v stays
	// inside. Column 16 is at u ≈ −0.23, column 48 at u ≈ 1.27.
	let map = row(&[[255, 0, 0, 255], [0, 0, 255, 255]]);
	// Column 4 is at u ≈ −0.79.
	let at = |wrap: ModelWrap| {
		let mut m = material(Rgba::WHITE, 1.0);
		m.unlit = true;
		let addressed = ModelMap { wrap: [wrap, ModelWrap::Repeat], ..ModelMap::new(0) };
		let m = mapped(m, ModelSlot::Diffuse, addressed);
		let verts = quad(0.0, |p| Vec2::new(1.5 * p.x + 0.5, 0.5));
		let image =
			painter.render(&textured(&[(Topology::Triangles, verts, m)], vec![map.clone()]), &view());
		(image.pixel(16, SIZE / 2), image.pixel(48, SIZE / 2), image.pixel(4, SIZE / 2))
	};
	let red = |p: Rgba8| p.0[0] > 200 && p.0[2] < 60;
	let blue = |p: Rgba8| p.0[2] > 200 && p.0[0] < 60;
	let (left, right, far) = at(ModelWrap::Repeat);
	assert!(blue(left) && red(right) && red(far), "tiles: {left:?} {right:?} {far:?}");
	let (left, right, far) = at(ModelWrap::Clamp);
	assert!(red(left) && blue(right) && red(far), "edges stretch: {left:?} {right:?} {far:?}");
	let (left, right, far) = at(ModelWrap::Mirror);
	assert!(
		red(left) && blue(right) && blue(far),
		"every other copy flips: {left:?} {right:?} {far:?}"
	);
	let (left, right, _) = at(ModelWrap::Once);
	let white = Rgba8::new(255, 255, 255, 255);
	assert!(close(left, white, 1) && close(right, white, 1), "no map: {left:?} {right:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn texture_and_vertex_alpha_blend_the_part_over_what_is_behind() {
	let painter = ModelPainter::new();
	let far = (Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0));
	// A cutout map: a transparent texel everywhere this quad samples.
	let cutout = mapped(material(GREEN, 1.0), ModelSlot::Diffuse, ModelMap::new(0));
	let near = (Topology::Triangles, quad(0.5, |_| Vec2::new(0.25, 0.5)), cutout);
	let map = row(&[[0, 0, 0, 0], [0, 255, 0, 255]]);
	for parts in [[near.clone(), far.clone()], [far.clone(), near.clone()]] {
		let Rgba8([r, g, _, a]) =
			center(&painter.render(&textured(&parts, vec![map.clone()]), &view()));
		assert!(a == 255 && r > 150 && g < 30, "red through the cutout, got r {r} g {g} a {a}");
	}
	// Half-transparent texels: listed first, the part still blends over the
	// far one rather than hiding it.
	let half = row(&[[0, 128, 0, 128], [0, 255, 0, 255]]);
	let Rgba8([r, g, _, a]) =
		center(&painter.render(&textured(&[near, far.clone()], vec![half]), &view()));
	assert!(a == 255 && r > 60 && g > 60, "green over red, got r {r} g {g} a {a}");
	let mut clear = triangle(0.5, Vec3::Z);
	for v in &mut clear {
		v.color = Rgba8::new(0, 255, 0, 0);
	}
	let invisible = (Topology::Triangles, clear, material(GREEN, 1.0));
	let Rgba8([r, g, _, a]) = center(&painter.render(&model(&[invisible, far]), &view()));
	assert!(a == 255 && r > 150 && g < 30, "red through zero vertex alpha, got r {r} g {g}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn fragments_with_zero_alpha_never_hide_what_is_behind() {
	let painter = ModelPainter::new();
	// Opaque by opacity (drawn first, with depth writes) yet its diffuse
	// alpha is zero: discarded, so the far triangle still shows.
	let ghost =
		(Topology::Triangles, triangle(0.5, Vec3::Z), material(Rgba::new(0.0, 1.0, 0.0, 0.0), 1.0));
	let far = (Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0));
	let Rgba8([r, g, _, a]) = center(&painter.render(&model(&[ghost, far]), &view()));
	assert!(a == 255 && r > 150 && g < 30, "red behind the ghost, got r {r} g {g}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn one_sided_triangles_show_their_front_only_lit_as_authored() {
	let painter = ModelPainter::new();
	let facing = triangle(0.0, Vec3::Z);
	let mut away = facing.clone();
	away.swap(1, 2);
	let with = |verts: Vec<ModelVertex>, one_sided: bool| {
		let mut m = material(RED, 1.0);
		m.one_sided = one_sided;
		center(&painter.render(&model(&[(Topology::Triangles, verts, m)]), &view()))
	};
	assert_eq!(with(facing.clone(), true).0[3], 255, "the front shows");
	assert_eq!(with(away.clone(), true).0[3], 0, "the back is culled");
	assert_eq!(with(away, false).0[3], 255, "two-sided shows the back");
	// A front face whose normal points away from the eye: two-sided lights
	// the side facing the eye, one-sided keeps the normal (ambient only).
	let inward: Vec<ModelVertex> = facing
		.iter()
		.map(|v| ModelVertex { normal: Vec3::new(0.0, 0.0, -1.0), ..*v })
		.collect();
	let (one, two) = (with(inward.clone(), true), with(inward, false));
	assert!(
		u16::from(one.0[0]) + 40 < u16::from(two.0[0]),
		"one-sided {one:?} darker than two-sided {two:?}"
	);
}

#[test]
fn unchanged_views_reuse_the_render_and_new_views_redraw_it() {
	let gpu = Gpu::new().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let model = model(&[(Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0))]);
	let rect = Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
	let (node, studio) = (ModelNode::new(), Arc::default());
	let first = draw(&mut renderer, &gpu, &staged(&node, &model, &view(), &studio, rect), 1.0);
	let again = draw(&mut renderer, &gpu, &staged(&node, &model, &view(), &studio, rect), 1.0);
	assert_eq!(first, again);
	assert_eq!(renderer.frame_timings().passes, 0, "nothing changed: no GPU pass at all");
	let mut turned = view();
	let spin = Mat4::from_rotation_z(1.0);
	turned.view *= spin;
	turned.clip *= spin;
	let moved = draw(&mut renderer, &gpu, &staged(&node, &model, &turned, &studio, rect), 1.0);
	assert_ne!(moved, first, "a new view shows new pixels");
	let fresh = draw(&mut Renderer::new(&gpu), &gpu, &scene(&model, &turned, rect), 1.0);
	assert_eq!(moved, fresh, "redrawn in place like a fresh render");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn one_model_drawn_twice_in_a_frame_keeps_both_views() {
	let gpu = test_gpu::device().expect("GPU");
	let model = model(&[(Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0))]);
	let mut flipped = view();
	let flip = Mat4::from_rotation_z(std::f32::consts::PI);
	flipped.view *= flip;
	flipped.clip *= flip;
	let (left, right) = (Rect::new(0.0, 0.0, 32.0, 32.0), Rect::new(32.0, 0.0, 32.0, 32.0));
	let mut both = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let studio = Arc::default();
	ModelNode::new().draw(&mut both, left, Radii::ZERO, &model, &view(), &studio);
	ModelNode::new().draw(&mut both, right, Radii::ZERO, &model, &flipped, &studio);
	let mut renderer = Renderer::new(&gpu);
	let together = draw(&mut renderer, &gpu, &both, 1.0);
	for (rect, view) in [(left, view()), (right, flipped)] {
		let alone = draw(&mut Renderer::new(&gpu), &gpu, &scene(&model, &view, rect), 1.0);
		for y in 0..32 {
			for x in rect.x as u32..rect.x as u32 + 32 {
				assert_eq!(together.pixel(x, y), alone.pixel(x, y), "at {x},{y}");
			}
		}
	}
	// Apex up on the left (narrow near the top), down on the right (its
	// base near the top).
	assert_eq!(together.pixel(22, 8).0[3], 0);
	assert_eq!(together.pixel(54, 8).0[3], 255);
}

/// A streamed fence: the model sits in the streaming tail's opacity layer,
/// is replaced by a fresh parse every few frames (the old `Arc` dropped),
/// while text in the layer and content outside it change, the layer's
/// content sometimes stays put (its raster reused) and snapshots at another
/// scale plan the same scene between window frames. The model never goes
/// missing from the window.
#[cfg_attr(not(target_os = "macos"), test)]
fn a_model_streaming_inside_an_opacity_layer_never_blanks() {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	renderer.set_options(&gpu, &aiden_gfx::RenderOptions { msaa: 4, ..Default::default() });
	let parse = |n: usize| {
		let mut parts = vec![(Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0))];
		let points = (0..n)
			.map(|i| vertex(Vec3::new(-0.9 + 0.05 * (i % 36) as f32, 0.8, 0.0), Vec3::ZERO))
			.collect();
		parts.push((Topology::Points, points, material(BLUE, 1.0)));
		model(&parts)
	};
	let figure = Rect::new(8.0, 24.0, 48.0, 48.0);
	let mut current = parse(1);
	// The fence's stage draws every frame through its one node.
	let node = ModelNode::new();
	for frame in 0..8_usize {
		if frame % 4 == 3 {
			current = parse(frame);
		}
		// The tail's text changes every other frame.
		let text = (frame / 2 * 2) as f32;
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		let other = aiden_gfx::Paint::Solid(GREEN);
		scene.fill(Rect::new(frame as f32 % 60.0, 0.0, 4.0, 4.0), Radii::ZERO, &other);
		let mut tail = aiden_gfx::Layer::new(Rect::new(0.0, 8.0, 64.0, 72.0));
		tail.opacity = 0.86;
		scene.push_layer(tail);
		let paint = aiden_gfx::Paint::Solid(Rgba::new(0.2, 0.2, 0.2, 1.0));
		scene.fill(Rect::new(4.0, 10.0, 4.0 + text % 50.0, 8.0), Radii::ZERO, &paint);
		node.draw(&mut scene, figure, Radii::all(6.0), &current, &view(), &Arc::default());
		scene.pop_layer();
		if frame % 3 == 1 {
			let snapshot = renderer.render_to_texture(
				&gpu,
				&scene,
				&mut NoGlyphs,
				128,
				160,
				2.0,
				Rgba::TRANSPARENT,
			);
			renderer.remove_image(snapshot);
		}
		let image =
			renderer.render_to_image(&gpu, &scene, &mut NoGlyphs, SIZE, 80, 1.0, Rgba::TRANSPARENT);
		let Rgba8([r, g, b, a]) = image.pixel(32, 48);
		assert!(
			a > 200 && r > 120 && g < 40 && b < 40,
			"frame {frame}: the model's center shows red, got {:?}",
			image.pixel(32, 48)
		);
	}
}

/// A window and its snapshots plan the same unchanged model at two device
/// sizes in turn: after the first of each, they cost the GPU no more passes
/// than an uploaded image drawn in its place.
#[test]
fn alternating_window_and_snapshot_plans_keep_their_renders() {
	let gpu = Gpu::new().expect("GPU");
	let model = model(&[(Topology::Triangles, triangle(0.0, Vec3::Z), material(RED, 1.0))]);
	let figure = Rect::new(8.0, 8.0, 48.0, 48.0);
	let mut image = Renderer::new(&gpu);
	let stand_in = image.upload_image(&gpu, &aiden_gfx::ImageData {
		width:  48,
		height: 48,
		format: aiden_gfx::ImageFormat::Rgba8Premul,
		bytes:  vec![255; 48 * 48 * 4],
	});
	let mut with_image = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	with_image.image(figure, Radii::ZERO, stand_in, 1.0, aiden_gfx::Sampling::Linear);
	let with_model = scene(&model, &view(), figure);
	let passes = |renderer: &mut Renderer, scene: &Scene| {
		let mut round = || {
			let snapshot = renderer.render_to_texture(
				&gpu,
				scene,
				&mut NoGlyphs,
				2 * SIZE,
				2 * SIZE,
				2.0,
				Rgba::TRANSPARENT,
			);
			renderer.remove_image(snapshot);
			let snapshot_passes = renderer.frame_timings().passes;
			renderer.render_offscreen(&gpu, scene, &mut NoGlyphs, SIZE, SIZE, 1.0, Rgba::TRANSPARENT);
			(snapshot_passes, renderer.frame_timings().passes)
		};
		round();
		round()
	};
	let expected = passes(&mut image, &with_image);
	assert_eq!(passes(&mut Renderer::new(&gpu), &with_model), expected);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn renders_clip_to_their_radii_inside_offset_rects() {
	let model = model(&[(
		Topology::Triangles,
		vec![
			vertex(Vec3::new(-1.0, -1.0, 0.0), Vec3::Z),
			vertex(Vec3::new(1.0, -1.0, 0.0), Vec3::Z),
			vertex(Vec3::new(1.0, 1.0, 0.0), Vec3::Z),
			vertex(Vec3::new(-1.0, -1.0, 0.0), Vec3::Z),
			vertex(Vec3::new(1.0, 1.0, 0.0), Vec3::Z),
			vertex(Vec3::new(-1.0, 1.0, 0.0), Vec3::Z),
		],
		material(RED, 1.0),
	)]);
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let rect = Rect::new(16.0, 16.0, 32.0, 32.0);
	ModelNode::new().draw(&mut scene, rect, Radii::all(12.0), &model, &view(), &Arc::default());
	let image = draw(&mut renderer, &gpu, &scene, 1.0);
	assert_eq!(image.pixel(32, 32).0[3], 255, "the rect is filled");
	assert_eq!(image.pixel(17, 17).0[3], 0, "rounded corner clipped");
	assert_eq!(image.pixel(8, 32).0[3], 0, "nothing outside the rect");
}

/// The key light's direction (eye space; the test view only translates).
const KEY: Vec3 = Vec3::new(-0.4558, 0.6838, 0.5698);

/// Halfway between the key light and the eye at the center: a normal there
/// shows the key's highlight.
fn highlight_normal() -> Vec3 {
	(KEY + Vec3::Z).normalize()
}

fn pbr(base: Rgba, pbr: ModelPbr) -> ModelMaterial {
	ModelMaterial { pbr: Some(pbr), ..material(base, 1.0) }
}

fn unlit(diffuse: Rgba) -> ModelMaterial {
	ModelMaterial { unlit: true, ..material(diffuse, 1.0) }
}

/// A map of texture 0 clamped at its edges.
const fn clamped() -> ModelMap {
	ModelMap { wrap: [ModelWrap::Clamp; 2], ..ModelMap::new(0) }
}

/// A quad over the render at depth `z` whose first texture coordinates run
/// with the image: u right, v down (identity map transforms).
fn image_quad(z: f32) -> Vec<ModelVertex> {
	quad(z, |p| Vec2::new(f32::midpoint(p.x, 1.0), (1.0 - p.y) / 2.0))
}

/// Sum of a pixel's color channels.
fn brightness(p: Rgba8) -> u32 {
	p.0[..3].iter().map(|&c| u32::from(c)).sum()
}

const fn tri(
	verts: Vec<ModelVertex>,
	m: ModelMaterial,
) -> (Topology, Vec<ModelVertex>, ModelMaterial) {
	(Topology::Triangles, verts, m)
}

#[cfg_attr(not(target_os = "macos"), test)]
fn normal_maps_turn_the_shading_normal_in_the_surface_frame() {
	let painter = ModelPainter::new();
	let shade = |texel: [u8; 4], tangent: Vec4| {
		let m = mapped(material(Rgba::WHITE, 1.0), ModelSlot::Normal, ModelMap::new(0));
		let verts = image_quad(0.0)
			.into_iter()
			.map(|v| ModelVertex { tangent: tangent.to_array(), ..v })
			.collect();
		center(&painter.render(&textured(&[tri(verts, m)], vec![row(&[texel])]), &view()))
	};
	let derived = Vec4::ZERO;
	let flat = shade([128, 128, 255, 255], derived);
	let plain =
		center(&painter.render(&model(&[tri(image_quad(0.0), material(Rgba::WHITE, 1.0))]), &view()));
	assert!(close(flat, plain, 2), "a flat normal map changes nothing: {flat:?} vs {plain:?}");
	// Up and left in the image: toward the key light. Down and right: away.
	let toward = shade([64, 192, 200, 255], derived);
	let away = shade([192, 64, 200, 255], derived);
	assert!(brightness(toward) > brightness(flat) + 20, "{toward:?} vs flat {flat:?}");
	assert!(brightness(away) + 60 < brightness(toward), "{away:?} vs {toward:?}");
	// The same frame from vertex tangents: +u along +x; v runs down the
	// image, so the bitangent (w · n × t = w · +y) points down: w = −1.
	let given = shade([64, 192, 200, 255], Vec4::new(1.0, 0.0, 0.0, -1.0));
	assert!(close(given, toward, 3), "given {given:?} vs derived {toward:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn a_negative_normal_scale_axis_flips_that_axis_of_the_map() {
	let painter = ModelPainter::new();
	let shade = |texel: [u8; 4], normal_scale: Vec2| {
		let mut m = mapped(material(Rgba::WHITE, 1.0), ModelSlot::Normal, ModelMap::new(0));
		m.normal_scale = normal_scale;
		center(&painter.render(&textured(&[tri(image_quad(0.0), m)], vec![row(&[texel])]), &view()))
	};
	// Tilted left and up: toward the key light. The same tilt with y down
	// (a DirectX-style map) read through a y scale of −1 lights alike.
	let toward = shade([64, 192, 200, 255], Vec2::ONE);
	let flipped_map = shade([64, 64, 200, 255], Vec2::ONE);
	let flipped_back = shade([64, 64, 200, 255], Vec2::new(1.0, -1.0));
	assert!(brightness(flipped_map) + 20 < brightness(toward), "{flipped_map:?} vs {toward:?}");
	assert!(close(flipped_back, toward, 2), "{flipped_back:?} vs {toward:?}");
	// Flipping y of the original map lights it like the y-flipped map.
	let flipped_scale = shade([64, 192, 200, 255], Vec2::new(1.0, -1.0));
	assert!(close(flipped_scale, flipped_map, 2), "{flipped_scale:?} vs {flipped_map:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn mirrored_texture_coordinates_mirror_the_normal_map() {
	let painter = ModelPainter::new();
	// Left half u 0 → 1 along x, right half 1 → 0: a mirror seam at x = 0.
	let half = |x0: f32, mirrored: bool, tangent: Vec4| -> Vec<ModelVertex> {
		[
			Vec2::new(0.0, -1.0),
			Vec2::new(1.0, -1.0),
			Vec2::new(1.0, 1.0),
			Vec2::new(0.0, -1.0),
			Vec2::new(1.0, 1.0),
			Vec2::new(0.0, 1.0),
		]
		.into_iter()
		.map(|p| {
			let u = if mirrored { 1.0 - p.x } else { p.x };
			let position = Vec3::new(x0 + p.x, p.y, 0.0);
			ModelVertex {
				uv: Vec2::new(u, (1.0 - p.y) / 2.0),
				tangent: tangent.to_array(),
				..vertex(position, Vec3::Z)
			}
		})
		.collect()
	};
	// A normal map tilting toward the image's right.
	let shade = |left: Vec4, right: Vec4| {
		let m = mapped(material(Rgba::WHITE, 1.0), ModelSlot::Normal, ModelMap::new(0));
		let parts = [tri(half(-1.0, false, left), m.clone()), tri(half(0.0, true, right), m)];
		let image = painter.render(&textured(&parts, vec![row(&[[192, 128, 200, 255]])]), &view());
		(image.pixel(16, SIZE / 2), image.pixel(48, SIZE / 2))
	};
	let (left, right) = shade(Vec4::ZERO, Vec4::ZERO);
	// Left tilts toward +x (the fill), right toward −x (the key).
	assert!(brightness(right) > brightness(left) + 40, "mirrored: {left:?} {right:?}");
	// Generated-style tangents: +u is +x on the left (w −1, v runs down)
	// and −x on the right, where the frame's handedness flips (w +1).
	let (given_left, given_right) =
		shade(Vec4::new(1.0, 0.0, 0.0, -1.0), Vec4::new(-1.0, 0.0, 0.0, 1.0));
	assert!(
		close(given_left, left, 3) && close(given_right, right, 3),
		"{given_left:?} {given_right:?}"
	);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn bump_maps_tilt_the_normal_down_their_slope() {
	let painter = ModelPainter::new();
	let shade = |texels: &[[u8; 4]]| {
		let map = ModelMap { channel: Some(ModelChannel::R), ..clamped() };
		let mut m = mapped(material(Rgba::WHITE, 1.0), ModelSlot::Bump, map);
		// The ramp rises the full range over half the quad (1 world unit
		// here, 2 per texture coordinate unit): a slope of 2.
		m.bump_scale = 1.0;
		center(&painter.render(&textured(&[tri(image_quad(0.0), m)], vec![row(texels)]), &view()))
	};
	let plain =
		center(&painter.render(&model(&[tri(image_quad(0.0), material(Rgba::WHITE, 1.0))]), &view()));
	let level = shade(&[[128, 128, 128, 255], [128, 128, 128, 255]]);
	assert!(close(level, plain, 2), "no slope, no change: {level:?} vs {plain:?}");
	// Rising toward +x tilts the normal toward −x (the key light).
	let rising = shade(&[[0, 0, 0, 255], [255, 255, 255, 255]]);
	let falling = shade(&[[255, 255, 255, 255], [0, 0, 0, 255]]);
	assert!(brightness(rising) > brightness(falling) + 60, "{rising:?} vs {falling:?}");
	assert!(brightness(level).abs_diff(brightness(rising)) > 20, "{rising:?} vs {level:?}");
	assert!(brightness(level).abs_diff(brightness(falling)) > 20, "{falling:?} vs {level:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn occlusion_maps_darken_ambient_light_only() {
	let painter = ModelPainter::new();
	let black = row(&[[0, 0, 0, 255]]);
	let with = |normal: Vec3, strength: Option<f32>| {
		let mut m = material(Rgba::WHITE, 1.0);
		if let Some(strength) = strength {
			m = mapped(m, ModelSlot::Occlusion, ModelMap::new(0));
			m.occlusion_strength = strength;
		}
		center(
			&painter.render(&textured(&[tri(triangle(0.0, normal), m)], vec![black.clone()]), &view()),
		)
	};
	let shade = AWAY.normalize();
	let open = with(shade, None);
	let occluded = with(shade, Some(1.0));
	let half = with(shade, Some(0.5));
	assert!(open.0[0] > 60, "ambient light reaches the shade: {open:?}");
	assert!(occluded.0[0] < 10, "fully occluded, the shade goes black: {occluded:?}");
	assert!(occluded.0[0] < half.0[0] && half.0[0] < open.0[0], "{occluded:?} {half:?} {open:?}");
	assert!(close(with(shade, Some(0.0)), open, 1), "strength 0 applies none of it");
	let lit = with(Vec3::Z, Some(1.0));
	assert!(lit.0[0] > 190, "direct light is not occluded: {lit:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn metals_tint_their_highlights_and_dielectrics_keep_them_white() {
	let painter = ModelPainter::new();
	let with = |metallic: f32| {
		let m = pbr(RED, ModelPbr { metallic, roughness: 0.3, ..ModelPbr::default() });
		center(&painter.render(&model(&[tri(triangle(0.0, highlight_normal()), m)]), &view()))
	};
	let metal = with(1.0);
	let dielectric = with(0.0);
	assert!(metal.0[0] > 200 && metal.0[1] < 100 && metal.0[2] < 100, "red metal: {metal:?}");
	assert!(dielectric.0[1] > 200 && dielectric.0[2] > 200, "white on red plastic: {dielectric:?}");
	// A metal facing away from the lights still reflects the studio.
	let reflecting =
		pbr(Rgba::WHITE, ModelPbr { metallic: 1.0, roughness: 0.2, ..ModelPbr::default() });
	let shade = AWAY.normalize();
	let mirror = center(&painter.render(&model(&[tri(triangle(0.0, shade), reflecting)]), &view()));
	assert!(mirror.0[0] > 40, "metals are never black: {mirror:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn rougher_surfaces_spread_dimmer_highlights() {
	let painter = ModelPainter::new();
	let h = highlight_normal();
	// Normals sweep about the highlight's across the quad.
	let verts: Vec<ModelVertex> = quad(0.0, |_| Vec2::ZERO)
		.into_iter()
		.map(|v| {
			let (x, y) = (v.position.x, v.position.y);
			ModelVertex { normal: (h + Vec3::new(x, y, 0.0)).normalize(), ..v }
		})
		.collect();
	let spread = |roughness: f32| {
		let black = Rgba::new(0.0, 0.0, 0.0, 1.0);
		let m = pbr(black, ModelPbr { metallic: 0.0, roughness, ..ModelPbr::default() });
		let image = painter.render(&model(&[tri(verts.clone(), m)]), &view());
		let line: Vec<u32> = (0..SIZE)
			.map(|x| brightness(image.pixel(x, SIZE / 2)))
			.collect();
		// The highlight's width: the run around the peak brighter than half
		// way up from the darkest pixel (grazing reflections brighten the
		// line's ends, outside the run).
		let (peak, hi) = line
			.iter()
			.copied()
			.enumerate()
			.max_by_key(|&(_, b)| b)
			.unwrap_or_default();
		let half = u32::midpoint(line.iter().copied().min().unwrap_or(0), hi);
		let left = line[..peak].iter().rev().take_while(|&&b| b > half).count();
		let right = line[peak..].iter().take_while(|&&b| b > half).count();
		(left + right, hi)
	};
	let (sharp, sharp_peak) = spread(0.15);
	let (broad, broad_peak) = spread(0.6);
	assert!(broad > sharp + 4, "rough {broad} px wide vs smooth {sharp} px");
	assert!(sharp_peak > broad_peak, "smooth peak {sharp_peak} vs rough {broad_peak}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn clear_coats_add_a_sharp_highlight_over_a_rough_base() {
	let painter = ModelPainter::new();
	let with = |clearcoat: f32| {
		let m = pbr(Rgba::new(0.2, 0.2, 0.2, 1.0), ModelPbr {
			metallic: 0.0,
			roughness: 1.0,
			clearcoat,
			clearcoat_roughness: 0.1,
			..ModelPbr::default()
		});
		center(&painter.render(&model(&[tri(triangle(0.0, highlight_normal()), m)]), &view()))
	};
	let (bare, coated) = (with(0.0), with(1.0));
	assert!(brightness(coated) > brightness(bare) + 150, "{bare:?} → {coated:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn emissive_maps_color_the_glow_per_texel() {
	let painter = ModelPainter::new();
	let mut m = material(Rgba::new(0.0, 0.0, 0.0, 1.0), 1.0);
	m.emissive = Rgba::WHITE;
	let m = mapped(m, ModelSlot::Emissive, clamped());
	let map = row(&[[255, 0, 0, 255], [0, 0, 255, 255]]);
	let image = painter.render(&textured(&[tri(image_quad(0.0), m)], vec![map]), &view());
	let (left, right) = (image.pixel(12, SIZE / 2), image.pixel(52, SIZE / 2));
	assert!(left.0[0] > 230 && left.0[2] < 30, "red glow: {left:?}");
	assert!(right.0[2] > 230 && right.0[0] < 30, "blue glow: {right:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn masked_parts_cut_at_the_cutoff_and_hide_what_is_behind() {
	let painter = ModelPainter::new();
	// Left texel alpha 0.3, right 0.7 (premultiplied green).
	let map = row(&[[0, 77, 0, 77], [0, 179, 0, 179]]);
	let mut cut = mapped(unlit(Rgba::WHITE), ModelSlot::Diffuse, clamped());
	cut.alpha = ModelAlpha::Mask(0.5);
	// Listed first: the far part drawn after it loses the depth test where
	// the mask shows.
	let model = textured(&[tri(image_quad(0.5), cut), tri(image_quad(0.0), unlit(RED))], vec![map]);
	assert!(!model.translucent(0), "masked parts draw with the opaque ones");
	let image = painter.render(&model, &view());
	let (left, right) = (image.pixel(8, SIZE / 2), image.pixel(56, SIZE / 2));
	assert!(close(left, Rgba8::new(255, 0, 0, 255), 2), "below the cutoff: discarded, {left:?}");
	assert!(close(right, Rgba8::new(0, 255, 0, 255), 2), "above: opaque, unblended, {right:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn opaque_parts_ignore_every_alpha() {
	let painter = ModelPainter::new();
	let mut clear = triangle(0.5, Vec3::Z);
	for v in &mut clear {
		v.color = Rgba8::new(0, 255, 0, 0);
	}
	let mut m = unlit(Rgba::new(0.0, 1.0, 0.0, 0.0));
	m.opacity = 0.2;
	m.alpha = ModelAlpha::Opaque;
	let model = model(&[tri(triangle(0.0, Vec3::Z), unlit(RED)), tri(clear, m)]);
	assert!(!model.translucent(1));
	let c = center(&painter.render(&model, &view()));
	assert!(close(c, Rgba8::new(0, 255, 0, 255), 2), "opaque green over red, got {c:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn opacity_maps_multiply_alpha_by_their_channel() {
	let painter = ModelPainter::new();
	// Red: opaque on the left, clear on the right; green clear throughout.
	let map = row(&[[255, 0, 0, 255], [0, 0, 0, 255]]);
	let at = |channel: Option<ModelChannel>| {
		let m = mapped(unlit(GREEN), ModelSlot::Opacity, ModelMap { channel, ..clamped() });
		let parts = [tri(image_quad(0.5), m), tri(image_quad(0.0), unlit(RED))];
		let model = textured(&parts, vec![map.clone()]);
		assert!(model.translucent(0));
		let image = painter.render(&model, &view());
		(image.pixel(8, SIZE / 2), image.pixel(56, SIZE / 2))
	};
	let green = Rgba8::new(0, 255, 0, 255);
	let red = Rgba8::new(255, 0, 0, 255);
	for channel in [Some(ModelChannel::R), None] {
		let (left, right) = at(channel);
		assert!(close(left, green, 2) && close(right, red, 2), "{channel:?}: {left:?} {right:?}");
	}
	let (left, right) = at(Some(ModelChannel::G));
	assert!(close(left, red, 2) && close(right, red, 2), "green reads clear: {left:?} {right:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn maps_read_the_coordinate_set_they_name() {
	let painter = ModelPainter::new();
	let map = row(&[[255, 0, 0, 255], [0, 0, 255, 255]]);
	let verts: Vec<ModelVertex> = quad(0.0, |_| Vec2::new(0.1, 0.5))
		.into_iter()
		.map(|v| ModelVertex { uv1: Vec2::new(0.9, 0.5), ..v })
		.collect();
	let at = |uv_set: u8| {
		let m = mapped(unlit(Rgba::WHITE), ModelSlot::Diffuse, ModelMap { uv_set, ..clamped() });
		center(&painter.render(&textured(&[tri(verts.clone(), m)], vec![map.clone()]), &view()))
	};
	assert!(close(at(0), Rgba8::new(255, 0, 0, 255), 2), "first set: red, {:?}", at(0));
	assert!(close(at(1), Rgba8::new(0, 0, 255, 255), 2), "second set: blue, {:?}", at(1));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn each_map_applies_its_own_transform() {
	let painter = ModelPainter::new();
	let colors = row(&[[255, 0, 0, 255], [0, 0, 255, 255]]);
	// Opaque on the left, clear on the right.
	let cover = row(&[[255; 4], [0; 4]]);
	let flipped = ModelMap {
		transform: Affine2::from_cols(Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0)),
		..clamped()
	};
	let m = mapped(unlit(Rgba::WHITE), ModelSlot::Diffuse, flipped);
	let opacity = ModelMap { texture: 1, channel: Some(ModelChannel::A), ..clamped() };
	let m = mapped(m, ModelSlot::Opacity, opacity);
	let image = painter.render(&textured(&[tri(image_quad(0.0), m)], vec![colors, cover]), &view());
	let (left, right) = (image.pixel(8, SIZE / 2), image.pixel(56, SIZE / 2));
	assert!(
		close(left, Rgba8::new(0, 0, 255, 255), 2),
		"colors flipped: blue on the left, {left:?}"
	);
	assert_eq!(right.0[3], 0, "the opacity map is not flipped: clear on the right");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn mirroring_views_keep_one_sided_fronts_and_their_lighting() {
	let painter = ModelPainter::new();
	let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
	let mut mirrored = view();
	mirrored.view *= mirror;
	mirrored.clip *= mirror;
	let facing = triangle(0.0, Vec3::Z);
	let mut away = facing.clone();
	away.swap(1, 2);
	let with = |verts: Vec<ModelVertex>| {
		let m = ModelMaterial { one_sided: true, ..material(RED, 1.0) };
		center(&painter.render(&model(&[tri(verts, m)]), &mirrored))
	};
	let front = with(facing.clone());
	assert_eq!(front.0[3], 255, "the front still shows");
	assert_eq!(with(away).0[3], 0, "the back is still culled");
	let flat: Vec<ModelVertex> = facing
		.iter()
		.map(|v| ModelVertex { normal: Vec3::ZERO, ..*v })
		.collect();
	let lit = with(flat);
	assert!(close(lit, front, 3), "a flat front is lit from its side: {lit:?} vs {front:?}");
}

/// `verts` hung from node `node`.
fn on(node: u32, verts: Vec<ModelVertex>) -> Vec<ModelVertex> {
	verts
		.into_iter()
		.map(|v| ModelVertex { node, ..v })
		.collect()
}

/// A state with `nodes` and nothing else.
fn posed(nodes: Vec<Option<Mat4>>) -> ModelState {
	ModelState { nodes, ..ModelState::default() }
}

#[cfg_attr(not(target_os = "macos"), test)]
fn hidden_nodes_vanish_and_moved_nodes_move() {
	let painter = ModelPainter::new();
	let shell = |verts: Vec<ModelVertex>| on(1, verts);
	// A pixel center: the point covers pixel (57, 57) whole.
	let corner = 57.5 / 32.0 - 1.0;
	let parts = [
		// A blue wall on node 0, behind node 1's triangle.
		tri(quad(-0.5, |_| Vec2::ZERO), unlit(BLUE)),
		tri(shell(triangle(0.0, Vec3::Z)), unlit(RED)),
		(
			Topology::Lines,
			shell(vec![
				vertex(Vec3::new(-0.9, 0.8, 0.0), Vec3::ZERO),
				vertex(Vec3::new(0.9, 0.8, 0.0), Vec3::ZERO),
			]),
			unlit(GREEN),
		),
		(
			Topology::Points,
			shell(vec![vertex(Vec3::new(corner, -corner, 0.0), Vec3::ZERO)]),
			unlit(GREEN),
		),
	];
	let model = model(&parts);
	let red = |p: Rgba8| close(p, Rgba8::new(255, 0, 0, 255), 2);
	let blue = |p: Rgba8| close(p, Rgba8::new(0, 0, 255, 255), 2);
	let green = |p: Rgba8| p.0[1] > 200 && p.0[2] < 60;
	// Row 6 holds the line (y = 0.8), the point sits at column 57, row 57.
	let line = |image: &Image| (0..SIZE).any(|y| (4..9).contains(&y) && green(image.pixel(32, y)));
	let shown = painter.render_in(&model, &view(), posed(Vec::new()));
	assert!(red(center(&shown)) && line(&shown) && green(shown.pixel(57, 57)), "every node shows");
	let hidden = painter.render_in(&model, &view(), posed(vec![Some(Mat4::IDENTITY), None]));
	assert!(blue(center(&hidden)), "a hidden node's triangle is gone: {:?}", center(&hidden));
	assert!(!line(&hidden), "and its line");
	assert!(blue(hidden.pixel(57, 57)), "and its point: {:?}", hidden.pixel(57, 57));
	let left = Mat4::from_translation(Vec3::new(-0.5, 0.0, 0.0));
	let moved = painter.render_in(&model, &view(), posed(vec![Some(Mat4::IDENTITY), Some(left)]));
	assert!(red(moved.pixel(16, 32)), "moved left: {:?}", moved.pixel(16, 32));
	assert!(blue(center(&moved)), "off the center: {:?}", center(&moved));
	// Half a unit is 16 px.
	assert!(green(moved.pixel(41, 57)), "the point moved too: {:?}", moved.pixel(41, 57));
	let alone = painter.render_in(&model, &view(), posed(vec![None]));
	assert_eq!(alone.pixel(2, 2).0[3], 0, "node 0 hidden: the wall is gone");
	assert!(red(center(&alone)), "nodes past the list stay in place");
	// Without nodes in the state, the model's own (from load) apply.
	let loaded = Arc::new(assemble(&parts, Vec::new()).with_nodes(vec![Some(Mat4::IDENTITY), None]));
	assert!(blue(center(&painter.render(&loaded, &view()))), "nodes at load hide too");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn node_normals_turn_by_the_inverse_transpose() {
	let painter = ModelPainter::new();
	let tilted = Vec3::new(1.0, 0.0, 1.0).normalize();
	let m = material(Rgba::WHITE, 1.0);
	let model = model(&[tri(on(1, triangle(0.0, tilted)), m)]);
	let stretched = Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
	let state = ModelState { nodes: vec![None, Some(stretched)], ..vrml(Vec::new(), true) };
	// The surface's normal ∝ (1/2, 0, 1): its z is 2/√5 (not the stretched
	// normal's 1/√5), all the headlight gives.
	let want = value(2.0 / 5f32.sqrt());
	let got = center(&painter.render_in(&model, &view(), state));
	assert!(close(got, want, 2), "got {got:?}, want {want:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn mirroring_nodes_keep_one_sided_fronts() {
	let painter = ModelPainter::new();
	let facing = triangle(0.0, Vec3::Z);
	let mut away = facing.clone();
	away.swap(1, 2);
	let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
	let with = |verts: Vec<ModelVertex>| {
		let m = ModelMaterial { one_sided: true, ..unlit(RED) };
		let model = model(&[tri(on(1, verts), m)]);
		center(&painter.render_in(&model, &view(), posed(vec![None, Some(mirror)])))
	};
	assert_eq!(with(facing).0[3], 255, "the mirrored front still shows");
	assert_eq!(with(away).0[3], 0, "the mirrored back is still culled");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn vrml_lighting_works_on_colors_as_written() {
	let painter = ModelPainter::new();
	let lit = |m: ModelMaterial, lights: Vec<ModelLight>| {
		let model = model(&[tri(triangle(0.0, Vec3::Z), m)]);
		center(&painter.render_in(&model, &view(), vrml(lights, false)))
	};
	let gray = |v: f32| Rgba::new(v, v, v, 1.0);
	let toward = |intensity| sun(intensity, Vec3::new(0.0, 0.0, -1.0));
	let cases = [
		// 0.8 × 0.5 at normal incidence: 0.40, 102/255 (not 0.59 in linear
		// light).
		(lit(material(gray(0.8), 1.0), vec![toward(0.5)]), value(0.4), "diffuse"),
		// Ambient only: 1 × 0.8 × 0.2.
		(
			lit(ModelMaterial { ambient: 0.2, ..material(gray(0.8), 1.0) }, vec![ModelLight {
				ambient: 1.0,
				..toward(0.0)
			}]),
			value(0.16),
			"ambient",
		),
		// Emissive 0.5 plus diffuse 0.5 × 1: clamped at 1.
		(
			lit(ModelMaterial { emissive: gray(0.5), ..material(gray(0.5), 1.0) }, vec![toward(1.0)]),
			value(1.0),
			"emissive adds before the clamp",
		),
	];
	for (got, want, case) in cases {
		assert!(close(got, want, 1), "{case}: got {got:?}, want {want:?}");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn vrml_highlights_need_no_direct_light_and_take_exponent_zero() {
	let painter = ModelPainter::new();
	// Black diffuse, white highlights: only the specular term shows.
	let shiny = |exponent: f32| ModelMaterial {
		specular: Rgba::WHITE,
		shininess: exponent,
		..material(Rgba::new(0.0, 0.0, 0.0, 1.0), 1.0)
	};
	let lit = |exponent: f32, toward: Vec3, intensity: f32| {
		let model = model(&[tri(triangle(0.0, Vec3::Z), shiny(exponent))]);
		let light = sun(intensity, -toward);
		center(&painter.render_in(&model, &view(), vrml(vec![light], false)))
	};
	let at = |degrees: f32| {
		let a = degrees.to_radians();
		Vec3::new(a.sin(), 0.0, a.cos())
	};
	// 100° from the normal: N·L < 0, yet N·H > 0 toward the eye at +z.
	let behind = at(100.0);
	let nh = (behind + Vec3::Z).normalize().z;
	let got = lit(2.0, behind, 1.0);
	assert!(close(got, value(nh * nh), 2), "turned from the light: {got:?} vs {nh}²");
	// Exponent 0: (N·H)⁰ = 1, the light's full intensity, at any angle.
	for degrees in [0.0, 60.0] {
		let got = lit(0.0, at(degrees), 0.5);
		assert!(close(got, value(0.5), 1), "exponent 0 at {degrees}°: {got:?}");
	}
	let narrower = lit(1.0, at(60.0), 0.5);
	assert!(close(narrower, value(0.5 * 30f32.to_radians().cos()), 2), "exponent 1: {narrower:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn scoped_lights_light_only_the_materials_that_name_them() {
	let painter = ModelPainter::new();
	// 36 lights, all dark but number 35 (word 1, bit 3 of a mask).
	let lights: Vec<ModelLight> = (0..36)
		.map(|i| sun(if i == 35 { 1.0 } else { 0.0 }, Vec3::new(0.0, 0.0, -1.0)))
		.collect();
	let named = ModelMaterial { lights: [0, 1 << 3, 0, 0], ..material(Rgba::WHITE, 1.0) };
	let others = ModelMaterial { lights: [u32::MAX, !(1 << 3), 0, 0], ..material(Rgba::WHITE, 1.0) };
	// The quad squeezed into x0..x0 + 1.
	let half = |x0: f32| -> Vec<ModelVertex> {
		quad(0.0, |_| Vec2::ZERO)
			.into_iter()
			.map(|v| {
				let (x, y) = (v.position.x, v.position.y);
				ModelVertex { position: Vec3::new(x0 + f32::midpoint(x, 1.0), y, 0.0), ..v }
			})
			.collect()
	};
	let model = model(&[tri(half(-1.0), named), tri(half(0.0), others)]);
	let image = painter.render_in(&model, &view(), vrml(lights.clone(), false));
	let (left, right) = (image.pixel(16, 32), image.pixel(48, 32));
	assert!(close(left, value(1.0), 1), "light 35 reaches the material naming it: {left:?}");
	assert!(close(right, value(0.0), 1), "and not the other: {right:?}");
	// The headlight reaches both, masks or not.
	let image = painter.render_in(&model, &view(), vrml(lights, true));
	assert!(close(image.pixel(48, 32), value(1.0), 1), "{:?}", image.pixel(48, 32));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn more_than_eight_lights_all_shine() {
	let painter = ModelPainter::new();
	let model = model(&[tri(triangle(0.0, Vec3::Z), material(Rgba::WHITE, 1.0))]);
	let lights = vec![sun(0.05, Vec3::new(0.0, 0.0, -1.0)); 12];
	let got = center(&painter.render_in(&model, &view(), vrml(lights, false)));
	assert!(close(got, value(0.6), 1), "12 × 0.05: {got:?}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn light_reach_and_falloff_are_measured_in_the_light_frame() {
	let painter = ModelPainter::new();
	let model = model(&[tri(triangle(0.0, Vec3::Z), material(Rgba::WHITE, 1.0))]);
	// A point light at its frame's origin, the frame 1 unit in front of the
	// triangle and scaled per axis.
	let lit = |scale: Vec3, radius: f32, attenuation: [f32; 3]| {
		let frame = Mat4::from_translation(Vec3::Z) * Mat4::from_scale(scale);
		let kind = ModelLightKind::Point { position: Vec3::ZERO, radius, attenuation };
		let light = ModelLight { frame, ..lamp(1.0, kind) };
		center(&painter.render_in(&model, &view(), vrml(vec![light], false)))
	};
	let cases = [
		// Widened along x: still 1 away in its frame, out of reach.
		(lit(Vec3::new(3.0, 1.0, 1.0), 0.9, [1.0, 0.0, 0.0]), value(0.0), "beyond the radius"),
		// Stretched along z: ⅓ away in its frame, within reach.
		(lit(Vec3::new(1.0, 1.0, 3.0), 0.5, [1.0, 0.0, 0.0]), value(1.0), "within the radius"),
		// 1 / (36 d²) at d = ⅓: a quarter.
		(lit(Vec3::new(1.0, 1.0, 3.0), 10.0, [0.0, 0.0, 36.0]), value(0.25), "falloff"),
	];
	for (got, want, case) in cases {
		assert!(close(got, want, 1), "{case}: got {got:?}, want {want:?}");
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn fog_mixes_by_distance_in_its_frame_and_spares_the_backdrop() {
	let painter = ModelPainter::new();
	// An unlit red triangle 2 units from the eye and a green line across
	// the top, 2 units away too.
	let line = vec![
		vertex(Vec3::new(-0.9, 0.2, 0.0), Vec3::ZERO),
		vertex(Vec3::new(0.9, 0.2, 0.0), Vec3::ZERO),
	];
	let model =
		model(&[tri(triangle(0.0, Vec3::Z), unlit(RED)), (Topology::Lines, line, unlit(GREEN))]);
	let fogged = |exponential: bool, range: f32, scale: f32| {
		let fog = ModelFog {
			color: [1.0; 3],
			exponential,
			range,
			frame: Mat4::from_scale(Vec3::splat(scale)),
		};
		let state = ModelState {
			fog: Some(fog),
			background: Some(ModelBackground::default()),
			..vrml(Vec::new(), false)
		};
		painter.render_in(&model, &view(), state)
	};
	// `f` of the way from red to the fog's white.
	let red_toward_white = |f: f32| {
		let c = (f * 255.0).round() as u8;
		Rgba8::new(255, c, c, 255)
	};
	// Near the triangle's center: 2 units from the eye.
	let at = |image: &Image| image.pixel(32, 34);
	let image = fogged(false, 4.0, 1.0);
	let cases = [
		(at(&fogged(false, 0.0, 1.0)), red_toward_white(0.0), "range 0: no fog"),
		(at(&image), red_toward_white(0.5), "linear: (4 − 2) / 4 stays"),
		(at(&fogged(false, 1.9, 1.0)), red_toward_white(1.0), "beyond the range: the fog's color"),
		(at(&fogged(true, 4.0, 1.0)), red_toward_white(1.0 - (-1.0f32).exp()), "exp(−2 / (4 − 2))"),
		(at(&fogged(false, 4.0, 2.0)), red_toward_white(0.25), "1 unit away in the fog's frame"),
		(at(&fogged(true, 1.9, 1.0)), red_toward_white(1.0), "exponential beyond the range"),
	];
	for (got, want, case) in cases {
		assert!(close(got, want, 2), "{case}: got {got:?}, want {want:?}");
	}
	// The line's most covered pixel over the black backdrop, d from the eye
	// (column 48 at x ≈ 0.52, y 0.2): d / 4 of its green in red and blue,
	// whatever its coverage.
	let line = (20..32)
		.map(|y| image.pixel(48, y))
		.max_by_key(|p| p.0[1])
		.unwrap_or_default();
	let d = Vec3::new(48.5 / 32.0 - 1.0, 0.2, 2.0).length();
	let fog = f32::from(line.0[1]) * d / 4.0;
	assert!(
		line.0[1] > 100 && (f32::from(line.0[0]) - fog).abs() <= 3.0 && line.0[0] == line.0[2],
		"lines fog too: {line:?}, want {fog} in red and blue"
	);
	assert!(close(image.pixel(0, 0), Rgba8::new(0, 0, 0, 255), 0), "the backdrop stays black");
}

/// A 90° perspective from the origin through `view`, square.
fn looking(view: Mat4) -> ModelView {
	let clip =
		aiden_math::camera::rh::proj::directx::perspective(90f32.to_radians(), 1.0, 0.1, 100.0);
	ModelView { clip: clip * view, view, base: Rgba::WHITE, point_size: 1.0 }
}

/// A model that never shows in [`looking`] views (behind the eye), for the
/// backdrop to stand alone, with `textures` for faces.
fn backdrop_only(textures: Vec<ImageData>) -> Arc<Model> {
	textured(&[tri(triangle(5.0, Vec3::Z), unlit(RED))], textures)
}

#[cfg_attr(not(target_os = "macos"), test)]
fn backdrops_band_sky_and_ground_by_angle() {
	let painter = ModelPainter::new();
	let sky = [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
	let background = ModelBackground {
		sky_colors: sky.to_vec(),
		sky_angles: vec![1.0, 1.2],
		ground_colors: vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
		ground_angles: vec![0.9],
		..ModelBackground::default()
	};
	let state = ModelState { background: Some(background), ..ModelState::default() };
	let image = painter.render_in(&backdrop_only(Vec::new()), &looking(Mat4::IDENTITY), state);
	// Row y looks along (0, 1 − (2y + 1) / 64, −1): this far from the zenith.
	let zenith = |y: u32| {
		let up = 1.0 - (2.0 * y as f32 + 1.0) / SIZE as f32;
		(up / (1.0 + up * up).sqrt()).acos()
	};
	let rgb = |r: f32, g: f32, b: f32| {
		let c = |v: f32| (v * 255.0).round() as u8;
		Rgba8::new(c(r), c(g), c(b), 255)
	};
	let row = |y: u32| image.pixel(32, y);
	assert!(close(row(0), rgb(1.0, 0.0, 0.0), 1), "the zenith's band: {:?}", row(0));
	let t = (zenith(15) - 1.0) / 0.2;
	assert!(close(row(15), rgb(1.0 - t, t, 0.0), 3), "between two angles: {:?} vs {t}", row(15));
	assert!(close(row(32), rgb(0.0, 1.0, 0.0), 1), "below the last angle: {:?}", row(32));
	assert!(std::f32::consts::PI - zenith(55) > 0.9, "row 55 is above the ground's edge");
	assert!(close(row(55), rgb(0.0, 1.0, 0.0), 1), "sky above the ground: {:?}", row(55));
	assert!(close(row(60), rgb(0.0, 0.0, 1.0), 1), "the ground over the sky: {:?}", row(60));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn a_model_without_primitives_draws_its_backdrop_with_equal_angle_runs() {
	let painter = ModelPainter::new();
	// Bands at 1.0: red, blue, yellow; only the run's first and last show.
	let background = ModelBackground {
		sky_colors: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [
			0.0, 1.0, 0.0,
		]],
		sky_angles: vec![1.0, 1.0, 1.0, 1.2],
		..ModelBackground::default()
	};
	let state = ModelState { background: Some(background), ..ModelState::default() };
	let empty = Arc::new(Model::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()));
	assert!(empty.is_empty());
	let image = painter.render_in(&empty, &looking(Mat4::IDENTITY), state);
	let zenith = |y: u32| {
		let up = 1.0 - (2.0 * y as f32 + 1.0) / SIZE as f32;
		(up / (1.0 + up * up).sqrt()).acos()
	};
	let rgb = |r: f32, g: f32, b: f32| {
		let c = |v: f32| (v * 255.0).round() as u8;
		Rgba8::new(c(r), c(g), c(b), 255)
	};
	let row = |y: u32| image.pixel(32, y);
	assert!(close(row(0), rgb(1.0, 0.0, 0.0), 1), "the zenith's band: {:?}", row(0));
	let t = (zenith(15) - 1.0) / 0.2;
	assert!(close(row(15), rgb(1.0 - t, 1.0, 0.0), 3), "from the run's last: {:?} vs {t}", row(15));
	assert!(close(row(32), rgb(0.0, 1.0, 0.0), 1), "below the last angle: {:?}", row(32));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn panorama_faces_stand_upright_as_seen_from_the_center() {
	let painter = ModelPainter::new();
	// Top left red, top right green, bottom left blue, bottom right clear.
	let image = ImageData {
		width:  2,
		height: 2,
		format: ImageFormat::Rgba8Premul,
		bytes:  [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]].concat(),
	};
	let shot = |face: usize, view: Mat4, rotation: Mat3| {
		let mut faces = [None; 6];
		faces[face] = Some(0);
		let background = ModelBackground {
			sky_colors: vec![[1.0, 1.0, 1.0]],
			faces,
			rotation,
			..ModelBackground::default()
		};
		let state = ModelState { background: Some(background), ..ModelState::default() };
		painter.render_in(&backdrop_only(vec![image.clone()]), &looking(view), state)
	};
	let quadrants = |image: &Image| {
		[image.pixel(16, 16), image.pixel(48, 16), image.pixel(16, 48), image.pixel(48, 48)]
	};
	let want = [
		Rgba8::new(255, 0, 0, 255),
		Rgba8::new(0, 255, 0, 255),
		Rgba8::new(0, 0, 255, 255),
		Rgba8::new(255, 255, 255, 255),
	];
	// Quadrant centers sit a hair off texel centers: filtering bleeds a
	// little of the neighbors in.
	let upright = |name: &str, image: &Image| {
		let got = quadrants(image);
		for (got, want) in got.into_iter().zip(want) {
			assert!(close(got, want, 10), "{name}: {got:?} vs {want:?} (clear shows the sky)");
		}
	};
	upright("front, looking down −z", &shot(0, Mat4::IDENTITY, Mat3::IDENTITY));
	// Looking up +y with +z up the screen.
	let up = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
	upright("top, looking up", &shot(4, up, Mat3::IDENTITY));
	// The backdrop turned half way round: looking down −z meets its back.
	let turned = Mat3::from_rotation_y(std::f32::consts::PI);
	upright("back, turned to face the view", &shot(1, Mat4::IDENTITY, turned));
}

#[test]
fn renders_follow_the_state_version() {
	let gpu = Gpu::new().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let model = model(&[tri(triangle(0.0, Vec3::Z), material(RED, 1.0))]);
	let rect = Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
	let studio = Arc::new(ModelState { version: 1, ..ModelState::default() });
	let node = ModelNode::new();
	let first = draw(&mut renderer, &gpu, &staged(&node, &model, &view(), &studio, rect), 1.0);
	// Dark, but under the same version: still the render drawn before.
	let dark = ModelState { version: 1, ..vrml(Vec::new(), false) };
	let dark_scene = staged(&node, &model, &view(), &Arc::new(dark.clone()), rect);
	let stale = draw(&mut renderer, &gpu, &dark_scene, 1.0);
	assert_eq!((renderer.frame_timings().passes, &stale), (0, &first), "the version keys renders");
	let bumped = Arc::new(ModelState { version: 2, ..dark });
	let redrawn = draw(&mut renderer, &gpu, &staged(&node, &model, &view(), &bumped, rect), 1.0);
	assert!(close(center(&redrawn), value(0.0), 0), "a new version redraws: {:?}", center(&redrawn));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn states_edit_materials_and_vertices() {
	let painter = ModelPainter::new();
	// Pixel centers: (48, 48), and (48, 15) once moved.
	let at = 48.5 / 32.0 - 1.0;
	let points = vec![vertex(Vec3::new(at, -at, 0.0), Vec3::ZERO)];
	let model =
		model(&[tri(triangle(0.0, Vec3::Z), unlit(RED)), (Topology::Points, points, unlit(GREEN))]);
	// Material 0 turns blue; the triangle's vertices move left, the point
	// (vertex 3) up.
	let left: Vec<ModelVertex> = triangle(0.0, Vec3::Z)
		.into_iter()
		.map(|v| ModelVertex { position: Vec3::new(v.position.x - 0.5, v.position.y, 0.0), ..v })
		.collect();
	let state = ModelState {
		version: 1,
		materials: vec![(0, unlit(BLUE)), (9, unlit(GREEN))],
		vertices: vec![(0, left), (3, vec![vertex(Vec3::new(at, at, 0.0), Vec3::ZERO); 2])],
		..ModelState::default()
	};
	let image = painter.render_in(&model, &view(), state);
	let blue = Rgba8::new(0, 0, 255, 255);
	assert!(close(image.pixel(16, 32), blue, 2), "recolored, moved left: {:?}", image.pixel(16, 32));
	assert_eq!(image.pixel(44, 40).0[3], 0, "gone from where it was");
	let green = |p: Rgba8| p.0[1] > 200;
	assert!(green(image.pixel(48, 15)), "the point moved up: {:?}", image.pixel(48, 15));
	assert!(!green(image.pixel(48, 48)), "and left its old place");
}

test_gpu::batch!(shared_device_regressions:
	a_lit_triangle_facing_the_camera_covers_the_center_only,
	unlit_triangles_show_their_exact_albedo,
	emissive_materials_brighten_ambient_only_triangles,
	vrml_lights_replace_the_studio_with_vrml_falloff_and_cones,
	the_nearer_triangle_wins_regardless_of_order,
	zero_normals_shade_like_the_explicit_face_normal,
	points_splat_point_size_css_px_at_the_device_scale,
	lines_draw_unlit_across_the_render,
	translucent_parts_blend_over_opaque_ones,
	maps_repeat_clamp_or_show_once_outside_their_coordinates,
	texture_and_vertex_alpha_blend_the_part_over_what_is_behind,
	fragments_with_zero_alpha_never_hide_what_is_behind,
	one_sided_triangles_show_their_front_only_lit_as_authored,
	one_model_drawn_twice_in_a_frame_keeps_both_views,
	a_model_streaming_inside_an_opacity_layer_never_blanks,
	renders_clip_to_their_radii_inside_offset_rects,
	normal_maps_turn_the_shading_normal_in_the_surface_frame,
	a_negative_normal_scale_axis_flips_that_axis_of_the_map,
	mirrored_texture_coordinates_mirror_the_normal_map,
	bump_maps_tilt_the_normal_down_their_slope,
	occlusion_maps_darken_ambient_light_only,
	metals_tint_their_highlights_and_dielectrics_keep_them_white,
	rougher_surfaces_spread_dimmer_highlights,
	clear_coats_add_a_sharp_highlight_over_a_rough_base,
	emissive_maps_color_the_glow_per_texel,
	masked_parts_cut_at_the_cutoff_and_hide_what_is_behind,
	opaque_parts_ignore_every_alpha,
	opacity_maps_multiply_alpha_by_their_channel,
	maps_read_the_coordinate_set_they_name,
	each_map_applies_its_own_transform,
	mirroring_views_keep_one_sided_fronts_and_their_lighting,
	hidden_nodes_vanish_and_moved_nodes_move,
	node_normals_turn_by_the_inverse_transpose,
	mirroring_nodes_keep_one_sided_fronts,
	vrml_lighting_works_on_colors_as_written,
	vrml_highlights_need_no_direct_light_and_take_exponent_zero,
	scoped_lights_light_only_the_materials_that_name_them,
	more_than_eight_lights_all_shine,
	light_reach_and_falloff_are_measured_in_the_light_frame,
	fog_mixes_by_distance_in_its_frame_and_spares_the_backdrop,
	backdrops_band_sky_and_ground_by_angle,
	a_model_without_primitives_draws_its_backdrop_with_equal_angle_runs,
	panorama_faces_stand_upright_as_seen_from_the_center,
	states_edit_materials_and_vertices
);
