use std::f32::consts::FRAC_PI_2;

use aiden_math::{Vec2, Vec3};

use crate::{
	Blend, Channel, Error, Files, Format, Input, Map, MapSource, Material, Mesh, Primitive, Wrap,
	parse,
};

// Byte builders.

fn chunk(id: u16, parts: &[&[u8]]) -> Vec<u8> {
	let body = parts.concat();
	let mut out = id.to_le_bytes().to_vec();
	out.extend(u32::try_from(body.len() + 6).unwrap().to_le_bytes());
	out.extend(body);
	out
}

fn f32s(values: &[f32]) -> Vec<u8> {
	values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u16s(values: &[u16]) -> Vec<u8> {
	values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u32s(values: &[u32]) -> Vec<u8> {
	values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn cstr(text: &str) -> Vec<u8> {
	let mut bytes = text.as_bytes().to_vec();
	bytes.push(0);
	bytes
}

fn points(points: &[[f32; 3]]) -> Vec<u8> {
	chunk(0x4110, &[&u16s(&[points.len() as u16]), &f32s(points.as_flattened())])
}

fn faces(faces: &[[u16; 3]], flags: u16, sub: &[&[u8]]) -> Vec<u8> {
	let mut body = u16s(&[faces.len() as u16]);
	for f in faces {
		body.extend(u16s(&[f[0], f[1], f[2], flags]));
	}
	chunk(0x4120, &[&body, &sub.concat()])
}

fn mat_group(name: &str, faces: &[u16]) -> Vec<u8> {
	chunk(0x4130, &[&cstr(name), &u16s(&[faces.len() as u16]), &u16s(faces)])
}

fn smoothing(masks: &[u32]) -> Vec<u8> {
	chunk(0x4150, &[&u32s(masks)])
}

fn tex_verts(uvs: &[[f32; 2]]) -> Vec<u8> {
	chunk(0x4140, &[&u16s(&[uvs.len() as u16]), &f32s(uvs.as_flattened())])
}

fn mesh_matrix(columns: [[f32; 3]; 4]) -> Vec<u8> {
	chunk(0x4160, &[&f32s(columns.as_flattened())])
}

fn object(name: &str, mesh: &[&[u8]]) -> Vec<u8> {
	chunk(0x4000, &[&cstr(name), &chunk(0x4100, mesh)])
}

fn camera(name: &str, position: [f32; 3], target: [f32; 3], roll: f32, lens: f32) -> Vec<u8> {
	let body = f32s(&[position, target].concat());
	chunk(0x4000, &[&cstr(name), &chunk(0x4700, &[&body, &f32s(&[roll, lens])])])
}

fn file(editor: &[&[u8]], keyframer: &[&[u8]]) -> Vec<u8> {
	let mut parts = vec![chunk(0x0002, &[&u32s(&[3])]), chunk(0x3d3d, editor)];
	if !keyframer.is_empty() {
		parts.push(chunk(0xb000, keyframer));
	}
	chunk(0x4d4d, &[&parts.concat()])
}

fn material(name: &str, props: &[&[u8]]) -> Vec<u8> {
	chunk(0xafff, &[&chunk(0xa000, &[&cstr(name)]), &props.concat()])
}

fn color(id: u16, sub: &[&[u8]]) -> Vec<u8> {
	chunk(id, sub)
}

fn rgb24(id: u16, c: [u8; 3]) -> Vec<u8> {
	chunk(id, &[&c])
}

fn rgbf(id: u16, c: impl Into<Vec3>) -> Vec<u8> {
	chunk(id, &[&f32s(&c.into().to_array())])
}

fn int_pct(p: i16) -> Vec<u8> {
	chunk(0x0030, &[&p.to_le_bytes()])
}

fn float_pct(p: f32) -> Vec<u8> {
	chunk(0x0031, &[&p.to_le_bytes()])
}

fn map(id: u16, name: &str, params: &[&[u8]]) -> Vec<u8> {
	chunk(id, &[&chunk(0xa300, &[&cstr(name)]), &params.concat()])
}

fn float(id: u16, v: f32) -> Vec<u8> {
	chunk(id, &[&v.to_le_bytes()])
}

fn node(tag: u16, id: u16, name: &str, parent: u16, flags: u16, extra: &[&[u8]]) -> Vec<u8> {
	chunk(tag, &[
		&chunk(0xb030, &[&u16s(&[id])]),
		&chunk(0xb010, &[&cstr(name), &u16s(&[flags, 0, parent])]),
		&extra.concat(),
	])
}

/// A track of keys (frame, key flags, value); each flag bit announces one
/// spline parameter float, written as 0.5.
fn track(id: u16, keys: &[(i32, u16, &[f32])]) -> Vec<u8> {
	let mut body = vec![0u8; 10];
	body.extend(u32s(&[keys.len() as u32]));
	for &(frame, flags, value) in keys {
		body.extend(frame.to_le_bytes());
		body.extend(flags.to_le_bytes());
		body.extend(f32s(&vec![0.5; flags.count_ones() as usize]));
		body.extend(f32s(value));
	}
	chunk(id, &[&body])
}

fn load(bytes: &[u8]) -> Mesh {
	parse(Format::ThreeDs, bytes, Input::Complete, &Files::default()).unwrap()
}

#[track_caller]
fn assert_near(actual: impl Into<Vec3>, expected: impl Into<Vec3>) {
	let (actual, expected) = (actual.into(), expected.into());
	let close = actual
		.to_array()
		.iter()
		.zip(expected.to_array())
		.all(|(a, e)| (a - e).abs() < 1e-4);
	assert!(close, "{actual:?} != {expected:?}");
}

const CUBE_POINTS: [[f32; 3]; 8] = [
	[0.0, 0.0, 0.0],
	[1.0, 0.0, 0.0],
	[1.0, 1.0, 0.0],
	[0.0, 1.0, 0.0],
	[0.0, 0.0, 1.0],
	[1.0, 0.0, 1.0],
	[1.0, 1.0, 1.0],
	[0.0, 1.0, 1.0],
];

/// Counterclockwise from outside: bottom, top, front, back, left, right.
const CUBE_FACES: [[u16; 3]; 12] = [
	[0, 2, 1],
	[0, 3, 2],
	[4, 5, 6],
	[4, 6, 7],
	[0, 1, 5],
	[0, 5, 4],
	[3, 7, 6],
	[3, 6, 2],
	[0, 4, 7],
	[0, 7, 3],
	[1, 2, 6],
	[1, 6, 5],
];

fn cube(face_sub: &[&[u8]]) -> Vec<u8> {
	object("cube", &[&points(&CUBE_POINTS), &faces(&CUBE_FACES, 7, face_sub)])
}

/// The materials a triangle per definition uses, in order.
fn materials_of(defs: &[(&str, Vec<u8>)]) -> Vec<Material> {
	let tris: Vec<[u16; 3]> = defs.iter().map(|_| [0, 1, 2]).collect();
	let groups: Vec<Vec<u8>> = defs
		.iter()
		.enumerate()
		.map(|(i, (name, _))| mat_group(name, &[i as u16]))
		.collect();
	let groups: Vec<&[u8]> = groups.iter().map(Vec::as_slice).collect();
	let tri = object("t", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&tris, 7, &groups),
	]);
	let mut editor: Vec<&[u8]> = defs.iter().map(|(_, def)| def.as_slice()).collect();
	editor.push(&tri);
	load(&file(&editor, &[])).materials
}

// Tests.

#[test]
fn cube_smoothing_groups_choose_flat_or_smooth_normals() {
	let flat = load(&file(&[&cube(&[])], &[]));
	assert_eq!(flat.stats.triangles, 12);
	assert_eq!(flat.positions.len(), 8);
	assert!(flat.normals.iter().all(|n| *n == Vec3::ZERO), "no smoothing group: faceted");

	let smooth = load(&file(&[&cube(&[&smoothing(&[1; 12])])], &[]));
	assert_eq!(smooth.positions.len(), 8);
	// Z-up (0.5, 0.5, 0.5) is Y-up (0.5, 0.5, -0.5).
	let center = Vec3::new(0.5, 0.5, -0.5);
	for (p, n) in smooth.positions.iter().zip(&smooth.normals) {
		assert_near(*n, ((*p) - center).normalize().to_array());
	}

	let sides = [1, 1, 2, 2, 4, 4, 8, 8, 16, 16, 32, 32];
	let split = load(&file(&[&cube(&[&smoothing(&sides)])], &[]));
	assert_eq!(split.positions.len(), 24, "a corner splits per side");
	// The third triangle is on top (+Z), now +Y.
	for &i in &split.indices[6..9] {
		assert_near(split.normals[i as usize], [0.0, 1.0, 0.0]);
	}
	// The fifth is in front (−Y), now +Z.
	for &i in &split.indices[12..15] {
		assert_near(split.normals[i as usize], [0.0, 0.0, 1.0]);
	}
}

#[test]
fn faces_smooth_together_only_when_their_masks_share_a_bit() {
	// A floor (facing +Z, Y-up +Y) and a wall (facing +Y, Y-up −Z) meeting
	// at a right angle along the x axis: masks sharing a bit smooth.
	let quad = object("q", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
		&faces(&[[0, 1, 2], [0, 3, 1]], 7, &[&smoothing(&[1, 3])]),
	]);
	let mesh = load(&file(&[&quad], &[]));
	let shared = (Vec3::Y - Vec3::Z).normalize().to_array();
	assert_near(mesh.normals[mesh.indices[0] as usize], shared);
	assert_near(mesh.normals[mesh.indices[3] as usize], shared);
	let apart = object("q", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
		&faces(&[[0, 1, 2], [0, 3, 1]], 7, &[&smoothing(&[1, 2])]),
	]);
	let mesh = load(&file(&[&apart], &[]));
	assert_eq!(mesh.positions.len(), 6, "different groups split the shared edge");
	assert_near(mesh.normals[mesh.indices[0] as usize], [0.0, 1.0, 0.0]);
	assert_near(mesh.normals[mesh.indices[3] as usize], [0.0, 0.0, -1.0]);
}

#[test]
fn material_groups_become_parts_in_first_use_order() {
	let blue = material("blue", &[&color(0xa020, &[&rgb24(0x11, [0, 0, 255])])]);
	let red = material("red", &[&color(0xa020, &[&rgb24(0x11, [255, 0, 0])])]);
	let groups = [
		mat_group("red", &[0, 1, 2, 3]),
		mat_group("blue", &[4, 5, 6, 7]),
		mat_group("ghost", &[8, 9]),
	];
	let mesh = load(&file(&[&blue, &red, &cube(&[&groups[0], &groups[1], &groups[2]])], &[]));
	let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
	assert_eq!(names, ["red", "blue"]);
	assert_eq!(mesh.materials[0].diffuse, Some([1.0, 0.0, 0.0]));
	let parts: Vec<(Option<usize>, u32)> = mesh
		.parts
		.iter()
		.map(|p| (p.material, p.range.end - p.range.start))
		.collect();
	// Faces of an undefined material and faces in no group draw without.
	assert_eq!(parts, [(Some(0), 12), (Some(1), 12), (None, 12)]);
	assert!(mesh.materials.iter().all(|m| m.defined && m.one_sided));
}

#[test]
fn color_chunks_prefer_gamma_corrected_values() {
	let diffuse = |name, sub: &[&[u8]]| (name, material(name, &[&color(0xa020, sub)]));
	let materials = materials_of(&[
		diffuse("a", &[&rgb24(0x11, [255, 0, 0]), &rgb24(0x12, [0, 255, 0])]),
		diffuse("b", &[&rgb24(0x12, [0, 0, 255]), &rgb24(0x11, [255, 255, 0])]),
		diffuse("c", &[&rgbf(0x13, [0.25, 0.5, 0.75])]),
		diffuse("d", &[&rgb24(0x11, [0, 0, 0]), &rgbf(0x10, [0.5, 0.5, 0.5])]),
		diffuse("e", &[&rgb24(0x12, [51, 102, 153])]),
		diffuse("f", &[&rgbf(0x10, [2.0, -1.0, f32::NAN])]),
	]);
	let diffuse: Vec<[f32; 3]> = materials.iter().map(|m| m.diffuse.unwrap()).collect();
	assert_eq!(diffuse[0], [1.0, 0.0, 0.0]);
	assert_eq!(diffuse[1], [1.0, 1.0, 0.0]);
	assert_eq!(diffuse[2], [0.25, 0.5, 0.75]);
	assert_eq!(diffuse[3], [0.5, 0.5, 0.5]);
	assert_eq!(diffuse[4], [0.2, 0.4, 0.6]);
	assert_eq!(diffuse[5], [1.0, 0.0, 0.0], "out of range floats clamp");
}

#[test]
fn percentages_set_shininess_specular_opacity_and_glow() {
	let m = material("m", &[
		&color(0xa020, &[&rgb24(0x11, [255, 128, 0])]),
		&color(0xa030, &[&rgbf(0x10, [1.0, 1.0, 1.0])]),
		&chunk(0xa040, &[&int_pct(50)]),
		&chunk(0xa041, &[&float_pct(0.5)]),
		&chunk(0xa050, &[&int_pct(25)]),
		&chunk(0xa084, &[&int_pct(100)]),
		&chunk(0xa081, &[]),
	]);
	let n = material("n", &[
		&color(0xa020, &[&rgbf(0x10, [1.0, 1.0, 1.0])]),
		&color(0xa030, &[&rgbf(0x10, [0.0, 0.0, 1.0])]),
		&chunk(0xa050, &[&float_pct(40.0)]),
		&chunk(0xa100, &[&u16s(&[4])]),
		&chunk(0xa084, &[&int_pct(50)]),
	]);
	let materials = materials_of(&[("m", m), ("n", n)]);
	let m = &materials[0];
	assert_eq!(m.shininess, Some(32.0));
	assert_eq!(m.specular, Some([0.5; 3]));
	assert_eq!(m.opacity, 0.75);
	assert_near(m.emissive.unwrap(), m.diffuse.unwrap());
	assert!(!m.one_sided, "TWO_SIDE");
	let n = &materials[1];
	assert!((n.opacity - 0.6).abs() < 1e-6, "float percent above 1 counts percent");
	assert_eq!(n.specular, Some([1.0; 3]), "metal highlights take the diffuse color");
	assert!(n.one_sided);
	// Half of white's light, in sRGB.
	assert_near(n.emissive.unwrap(), [1.055 * 0.5f32.powf(1.0 / 2.4) - 0.055; 3]);
}

#[test]
fn map_parameters_become_the_map_transform_and_wrap() {
	let textured = material("m", &[
		&color(0xa020, &[&rgb24(0x11, [10, 20, 30])]),
		&map(0xa200, "C:\\MAPS\\Wood.gif", &[
			&chunk(0xa351, &[&u16s(&[0x0002])]),
			&float(0xa354, 2.0),
			&float(0xa356, 3.0),
			&float(0xa358, 0.25),
			&float(0xa35a, 0.5),
			&float(0xa35c, 90.0),
		]),
		&map(0xa210, "mask.tga", &[&chunk(0xa351, &[&u16s(&[0x0010 | 0x0040])])]),
		&map(0xa230, "bump.gif", &[&int_pct(30)]),
		&map(0xa204, "spec.gif", &[&int_pct(0)]),
	]);
	let half = material("h", &[
		&color(0xa020, &[&rgbf(0x10, [0.2, 0.4, 0.6])]),
		&map(0xa200, "wood.gif", &[&int_pct(50)]),
	]);
	let materials = materials_of(&[("m", textured), ("h", half)]);
	let m = &materials[0];
	let diffuse = m.diffuse_map.as_ref().unwrap();
	assert_eq!(
		diffuse.source,
		MapSource::Files(
			[
				"C:/MAPS/Wood.gif",
				"Wood.gif",
				"c:/maps/wood.gif",
				"C:/MAPS/WOOD.GIF",
				"wood.gif",
				"WOOD.GIF",
				"textures/Wood.gif",
				"textures/wood.gif",
			]
			.map(String::from)
			.to_vec()
		)
	);
	assert_eq!(diffuse.scale, Vec2::new(2.0, 3.0));
	assert_eq!(diffuse.offset, Vec2::new(0.25, 0.5));
	assert!((diffuse.rotation - FRAC_PI_2).abs() < 1e-6);
	assert_eq!(diffuse.wrap, [Wrap::Mirror; 2]);
	assert_eq!(diffuse.blend, Blend::Vrml, "a full-strength map replaces the color");
	assert_eq!(m.diffuse, Some([10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]));
	let opacity = m.opacity_map.as_ref().unwrap();
	assert_eq!(opacity.wrap, [Wrap::Once; 2]);
	assert_eq!(opacity.channel, Some(Channel::A));
	let bump = m.bump_map.as_ref().unwrap();
	assert_eq!(bump.channel, Some(Channel::Luminance));
	assert_eq!(m.bump_scale, 0.3 / 256.0);
	assert_eq!(m.specular_map, None, "a 0% map does nothing");

	let h = &materials[1];
	let Some(Map { blend, .. }) = &h.diffuse_map else {
		panic!("map");
	};
	assert_eq!(*blend, Blend::Modulate);
	assert_near(h.diffuse.unwrap(), [0.6, 0.7, 0.8]);
}

#[test]
fn keyframer_places_instances_under_parents_with_pivots() {
	let tri = [[10.0, 0.0, 0.0], [11.0, 0.0, 0.0], [10.0, 1.0, 0.0]];
	let boxed = object("box", &[
		&points(&tri),
		&faces(&[[0, 1, 2]], 7, &[]),
		&mesh_matrix([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [10.0, 0.0, 0.0]]),
	]);
	let loose = object("loose", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 7, &[]),
	]);
	let gone = object("gone", &[&points(&tri), &faces(&[[0, 1, 2]], 7, &[])]);
	let dummy = node(0xb002, 0, "$$$DUMMY", 0xffff, 0, &[
		&track(0xb020, &[(0, 0, &[0.0, 0.0, 5.0])]),
		// −90° in 3DS's clockwise sense turns x toward y; the key carries a
		// tension parameter.
		&track(0xb021, &[(0, 1, &[-FRAC_PI_2, 0.0, 0.0, 1.0])]),
	]);
	let child = node(0xb002, 1, "box", 0, 0, &[
		&chunk(0xb013, &[&f32s(&[0.5, 0.0, 0.0])]),
		&track(0xb020, &[(0, 0, &[1.0, 0.0, 0.0]), (10, 0, &[9.0, 9.0, 9.0])]),
	]);
	let instance = node(0xb002, 2, "box", 0xffff, 0, &[
		&chunk(0xb011, &[&cstr("copy")]),
		&track(0xb020, &[(0, 0, &[20.0, 0.0, 0.0])]),
	]);
	let hidden = node(0xb002, 3, "gone", 0xffff, 0x0800, &[]);
	let mesh = load(&file(&[&boxed, &loose, &gone], &[&dummy, &child, &instance, &hidden]));
	assert_eq!(mesh.stats.triangles, 3);
	let expected = [
		[0.0, 5.0, -0.5],
		[0.0, 5.0, -1.5],
		[-1.0, 5.0, -0.5],
		[20.0, 0.0, 0.0],
		[21.0, 0.0, 0.0],
		[20.0, 0.0, -1.0],
		[0.0, 0.0, 0.0],
		[1.0, 0.0, 0.0],
		[0.0, 0.0, -1.0],
	];
	assert_eq!(mesh.positions.len(), expected.len());
	for (p, e) in mesh.positions.iter().zip(expected) {
		assert_near(*p, e);
	}
}

#[test]
fn rotation_keys_accumulate_up_to_frame_zero() {
	let tri = object("t", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 7, &[]),
	]);
	// Two keys at frame 0 make a half turn; the later key is animation.
	let spin = node(0xb002, 0, "t", 0xffff, 0, &[&track(0xb021, &[
		(0, 0, &[FRAC_PI_2, 0.0, 0.0, 1.0]),
		(0, 0, &[FRAC_PI_2, 0.0, 0.0, 1.0]),
		(30, 0, &[FRAC_PI_2, 0.0, 0.0, 1.0]),
	])]);
	let mesh = load(&file(&[&tri], &[&spin]));
	assert_near(mesh.positions[1], [-1.0, 0.0, 0.0]);
	assert_near(mesh.positions[2], [0.0, 0.0, 1.0]);
}

#[test]
fn mirrored_mesh_matrix_is_flipped_like_lib3ds() {
	// 3ds Max stores a mirrored object's vertices mirrored in world space
	// and its node transform unmirrored.
	let mirrored = object("m", &[
		&points(&[[-1.0, 0.0, 0.0], [-2.0, 0.0, 0.0], [-1.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 7, &[]),
		&mesh_matrix([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]]),
	]);
	let moved = node(0xb002, 0, "m", 0xffff, 0, &[&track(0xb020, &[(0, 0, &[5.0, 0.0, 0.0])])]);
	let mesh = load(&file(&[&mirrored], &[&moved]));
	assert_near(mesh.positions[0], [4.0, 0.0, 0.0]);
	assert_near(mesh.positions[1], [3.0, 0.0, 0.0]);
	assert_near(mesh.positions[2], [4.0, 0.0, -1.0]);
	assert_eq!(mesh.indices, [0, 1, 2]);
}

#[test]
fn mirroring_node_scale_rewinds_triangles() {
	let tri = object("t", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 7, &[&smoothing(&[1])]),
	]);
	let flip = node(0xb002, 0, "t", 0xffff, 0, &[&track(0xb022, &[(0, 0, &[-1.0, 1.0, 1.0])])]);
	let mesh = load(&file(&[&tri], &[&flip]));
	assert_near(mesh.positions[1], [-1.0, 0.0, 0.0]);
	assert_eq!(mesh.indices, [0, 2, 1]);
	let [a, b, c] = [0, 2, 1].map(|i| mesh.positions[i]);
	let front = (b - a).cross(c - a).normalize();
	assert_near(front.to_array(), [0.0, 1.0, 0.0]);
	assert_near(mesh.normals[0], [0.0, 1.0, 0.0]);
}

#[test]
fn first_camera_becomes_the_viewpoint() {
	let tri = cube(&[]);
	// 43.456 mm: 3ds Max's 45° lens.
	let cam = camera("cam", [0.0, -10.0, 0.0], [0.0; 3], 0.0, 43.456);
	let other = camera("other", [5.0, 5.0, 5.0], [0.0; 3], 0.0, 20.0);
	let v = load(&file(&[&tri, &cam, &other], &[])).viewpoint.unwrap();
	assert_near(v.position.to_array(), [0.0, 0.0, 10.0]);
	assert_near(v.direction.to_array(), [0.0, 0.0, -1.0]);
	assert_near(v.up.to_array(), [0.0, 1.0, 0.0]);
	let vertical = 2.0 * ((22.5f32.to_radians()).tan() * 0.75).atan();
	assert!((v.fov - vertical).abs() < 1e-3, "{} vs {vertical}", v.fov);

	let rolled = camera("cam", [0.0, -10.0, 0.0], [0.0; 3], 90.0, 43.456);
	let v = load(&file(&[&tri, &rolled], &[])).viewpoint.unwrap();
	assert_near(v.up.to_array(), [1.0, 0.0, 0.0]);

	let flying = node(0xb003, 0, "cam", 0xffff, 0, &[
		&track(0xb020, &[(0, 0, &[0.0, -20.0, 0.0])]),
		&track(0xb023, &[(0, 0, &[60.0])]),
	]);
	let aim = node(0xb004, 1, "cam", 0xffff, 0, &[&track(0xb020, &[(0, 0, &[0.0, 0.0, 20.0])])]);
	let v = load(&file(&[&tri, &cam], &[&flying, &aim]))
		.viewpoint
		.unwrap();
	assert_near(v.position.to_array(), [0.0, 0.0, 20.0]);
	let toward = Vec3::new(0.0, 20.0, -20.0).normalize().to_array();
	assert_near(v.direction.to_array(), toward);
	let vertical = 2.0 * ((30f32.to_radians()).tan() * 0.75).atan();
	assert!((v.fov - vertical).abs() < 1e-5);

	let hidden = chunk(0x4000, &[
		&cstr("cam"),
		&chunk(0x4010, &[]),
		&chunk(0x4700, &[&f32s(&[0.0, -10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 50.0])]),
	]);
	assert_eq!(load(&file(&[&tri, &hidden], &[])).viewpoint, None);
}

#[test]
fn objects_linked_to_a_camera_turn_with_its_aim() {
	let tri = object("t", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 7, &[]),
	]);
	let cam = camera("cam", [0.0, -10.0, 0.0], [0.0; 3], 0.0, 50.0);
	let eye = node(0xb003, 0, "cam", 0xffff, 0, &[&track(0xb020, &[(0, 0, &[0.0, -10.0, 0.0])])]);
	let aim = node(0xb004, 1, "cam", 0xffff, 0, &[]);
	// Five units ahead of the camera, which looks down its −Z with +Y up.
	let held = node(0xb002, 2, "t", 0, 0, &[&track(0xb020, &[(0, 0, &[0.0, 0.0, -5.0])])]);
	let mesh = load(&file(&[&tri, &cam], &[&eye, &aim, &held]));
	assert_near(mesh.positions[0], [0.0, 0.0, 5.0]);
	assert_near(mesh.positions[1], [1.0, 0.0, 5.0]);
	assert_near(mesh.positions[2], [0.0, 1.0, 5.0]);
}

#[test]
fn truncated_files_keep_what_was_read() {
	let whole = file(&[&cube(&[])], &[]);
	// The faces end the file: cut inside the sixth, five whole ones remain
	// while every enclosing chunk claims more than is there.
	let cut = &whole[..whole.len() - 50];
	assert_eq!(load(cut).stats.triangles, 5);

	let error = parse(Format::ThreeDs, &whole[..4], Input::Complete, &Files::default());
	assert!(matches!(error, Err(Error::Malformed(_))));
	let mut wrong = whole.clone();
	wrong[0] = 0x12;
	let error = parse(Format::ThreeDs, &wrong, Input::Complete, &Files::default());
	assert!(matches!(error, Err(Error::Malformed(_))));
}

#[test]
fn unknown_chunks_are_skipped() {
	let plain = load(&file(&[&cube(&[&smoothing(&[1; 12])])], &[]));
	let junk = chunk(0x1234, &[&[0xff; 13]]);
	let noisy_object = chunk(0x4000, &[
		&cstr("cube"),
		&junk,
		&chunk(0x4100, &[
			&junk,
			&points(&CUBE_POINTS),
			&chunk(0x4111, &[&u16s(&[8]), &u16s(&[0; 8])]),
			&faces(&CUBE_FACES, 7, &[&junk, &smoothing(&[1; 12])]),
			&chunk(0x4165, &[&[3]]),
		]),
	]);
	// A chunk too short to hold its own header ends the list it is in.
	let broken = [0x34, 0x12, 2, 0, 0, 0, 9, 9, 9];
	let noisy = chunk(0x4d4d, &[
		&junk,
		&chunk(0x3d3d, &[
			&chunk(0x3d3e, &[&u32s(&[3])]),
			&junk,
			&material("unused", &[&junk]),
			&noisy_object,
			&broken,
		]),
	]);
	let mesh = load(&noisy);
	assert_eq!(mesh.positions, plain.positions);
	assert_eq!(mesh.normals, plain.normals);
	assert_eq!(mesh.indices, plain.indices);
	assert!(mesh.materials.is_empty(), "unused materials are not listed");
}

#[test]
fn master_scale_scales_the_model() {
	let plain = load(&file(&[&cube(&[])], &[]));
	let scaled = load(&file(&[&float(0x0100, 2.0), &cube(&[])], &[]));
	for (a, b) in plain.positions.iter().zip(&scaled.positions) {
		assert_eq!(a.map(|c| c * 2.0), *b);
	}
}

#[test]
fn seam_flags_shift_wrapped_texture_coordinates() {
	let tri = object("t", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]),
		&tex_verts(&[[0.9, 0.0], [0.1, 0.0], [0.9, 1.0], [0.1, 1.0]]),
		&faces(&[[0, 1, 2], [1, 3, 2]], 7 | 0x0008, &[]),
	]);
	let mesh = load(&file(&[&tri], &[]));
	let uvs = mesh.uvs.as_ref().unwrap();
	let at = |i: usize| uvs[mesh.indices[i] as usize];
	assert_eq!(at(0), Vec2::new(0.9, 0.0));
	assert!((at(1)[0] - 1.1).abs() < 1e-6, "{:?}", at(1));
	assert!((at(3)[0] - 1.1).abs() < 1e-6 && (at(4)[0] - 1.1).abs() < 1e-6);
	assert_eq!(at(5), Vec2::new(0.9, 1.0));
	assert!(mesh.parts.iter().all(|p| p.mapped));
}

#[test]
fn wire_flat_and_hidden() {
	let wire = material("wire", &[&chunk(0xa085, &[])]);
	let flat = material("flat", &[&chunk(0xa100, &[&u16s(&[1])])]);
	let edges = object("e", &[
		&points(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
		&faces(&[[0, 1, 2]], 0x0004 | 0x0002, &[&mat_group("wire", &[0])]),
	]);
	let faceted = cube(&[&smoothing(&[1; 12]), &mat_group("flat", &(0..12).collect::<Vec<_>>())]);
	let hidden = chunk(0x4000, &[
		&cstr("h"),
		&chunk(0x4010, &[]),
		&chunk(0x4100, &[&points(&CUBE_POINTS), &faces(&CUBE_FACES, 7, &[])]),
	]);
	let mesh = load(&file(&[&wire, &flat, &edges, &faceted, &hidden], &[]));
	assert_eq!(mesh.stats.lines, 2, "only the visible edges");
	assert_eq!(mesh.stats.triangles, 12, "the hidden cube is not drawn");
	let lines = mesh
		.parts
		.iter()
		.find(|p| p.primitive == Primitive::Lines)
		.unwrap();
	assert_eq!(&mesh.indices[lines.range.start as usize..lines.range.end as usize], [0, 1, 1, 2]);
	let solid = mesh
		.parts
		.iter()
		.find(|p| p.primitive == Primitive::Triangles)
		.unwrap();
	for &i in &mesh.indices[solid.range.start as usize..solid.range.end as usize] {
		assert_eq!(mesh.normals[i as usize], Vec3::ZERO, "flat shading ignores smoothing");
	}
}

#[test]
fn sniffs_and_reports_empty_scenes() {
	let bytes = file(&[&cube(&[])], &[]);
	assert_eq!(Format::sniff(&bytes), Some(Format::ThreeDs));
	let empty = file(&[&material("m", &[])], &[]);
	let error = parse(Format::ThreeDs, &empty, Input::Complete, &Files::default());
	assert!(matches!(error, Err(Error::Empty)));
}
