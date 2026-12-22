use std::sync::Arc;

use serde_json::{Value, json};
use aiden_color::{Rgba8, linear_to_srgb};
use aiden_encoding::base64::{Engine as _, STANDARD};
use aiden_math::{DVec3, Vec2, Vec3};

use super::*;
use crate::{
	AlphaMode, Channel, Error, Format, Map, MapSource, Primitive, Wrap, parse as parse_any,
};

/// Builds a document's binary buffer, views and accessors.
#[derive(Default)]
struct Doc {
	bin:       Vec<u8>,
	views:     Vec<Value>,
	accessors: Vec<Value>,
}

impl Doc {
	fn view(&mut self, bytes: &[u8], stride: Option<usize>) -> usize {
		while !self.bin.len().is_multiple_of(4) {
			self.bin.push(0);
		}
		let mut view =
			json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
		if let Some(stride) = stride {
			view["byteStride"] = json!(stride);
		}
		self.bin.extend_from_slice(bytes);
		self.views.push(view);
		self.views.len() - 1
	}

	fn accessor(&mut self, accessor: Value) -> usize {
		self.accessors.push(accessor);
		self.accessors.len() - 1
	}

	fn floats(&mut self, kind: &str, values: &[f32]) -> usize {
		let width = match kind {
			"SCALAR" => 1,
			"VEC2" => 2,
			"VEC3" => 3,
			"VEC4" => 4,
			_ => 16,
		};
		let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
		let view = self.view(&bytes, None);
		self.accessor(json!({
			"bufferView": view, "componentType": 5126, "count": values.len() / width, "type": kind
		}))
	}

	fn indices(&mut self, values: &[u16]) -> usize {
		let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
		let view = self.view(&bytes, None);
		self.accessor(json!({
			"bufferView": view, "componentType": 5123, "count": values.len(), "type": "SCALAR"
		}))
	}

	fn document(&self, mut root: Value) -> Value {
		root["asset"] = json!({ "version": "2.0" });
		root["bufferViews"] = json!(self.views);
		root["accessors"] = json!(self.accessors);
		if root.get("buffers").is_none() {
			root["buffers"] = json!([{ "byteLength": self.bin.len() }]);
		}
		root
	}

	fn glb(&self, root: Value) -> Vec<u8> {
		let json = serde_json::to_vec(&self.document(root)).unwrap();
		glb(&json, Some(&self.bin))
	}

	fn embedded(&self, root: Value) -> Vec<u8> {
		let mut root = self.document(root);
		let data = STANDARD.encode(&self.bin);
		root["buffers"] = json!([{
			"byteLength": self.bin.len(),
			"uri": format!("data:application/octet-stream;base64,{data}"),
		}]);
		serde_json::to_vec(&root).unwrap()
	}
}

fn glb(json: &[u8], bin: Option<&[u8]>) -> Vec<u8> {
	let mut json = json.to_vec();
	while !json.len().is_multiple_of(4) {
		json.push(b' ');
	}
	let mut chunks = Vec::new();
	chunks.extend((json.len() as u32).to_le_bytes());
	chunks.extend(JSON.to_le_bytes());
	chunks.extend(&json);
	if let Some(bin) = bin {
		let mut bin = bin.to_vec();
		while !bin.len().is_multiple_of(4) {
			bin.push(0);
		}
		chunks.extend((bin.len() as u32).to_le_bytes());
		chunks.extend(BIN.to_le_bytes());
		chunks.extend(&bin);
	}
	let mut out = b"glTF".to_vec();
	out.extend(2u32.to_le_bytes());
	out.extend((12 + chunks.len() as u32).to_le_bytes());
	out.extend(chunks);
	out
}

/// One node placing one mesh with `primitives`.
fn scene(primitives: Value) -> Value {
	json!({
		"scenes": [{ "nodes": [0] }],
		"nodes": [{ "mesh": 0 }],
		"meshes": [{ "primitives": primitives }],
	})
}

fn load(bytes: &[u8]) -> Mesh {
	parse(bytes, Input::Complete, &Files::default()).unwrap()
}

const TRIANGLE: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

#[track_caller]
fn near(a: &[f32], b: &[f32]) {
	assert!(
		a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4),
		"{a:?} vs {b:?}"
	);
}

fn flat(points: &[Vec3]) -> Vec<f32> {
	points.iter().flat_map(|p| p.to_array()).collect()
}

#[test]
fn positions_in_every_component_type() {
	let cases: [(u32, bool, Vec<u8>, [f32; 9]); 6] = [
		(5120, true, [0i8, 0, 0, 127, 0, 0, 0, -128, 0].map(|v| v as u8).to_vec(), [
			0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0,
		]),
		(5120, false, [0i8, 0, 0, 3, 0, 0, 0, -2, 0].map(|v| v as u8).to_vec(), [
			0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, -2.0, 0.0,
		]),
		(5121, true, vec![0, 0, 0, 255, 0, 0, 0, 51, 0], [
			0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.2, 0.0,
		]),
		(
			5122,
			true,
			[0i16, 0, 0, 32767, 0, 0, 0, -32768, 0]
				.iter()
				.flat_map(|v| v.to_le_bytes())
				.collect(),
			[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0],
		),
		(
			5123,
			false,
			[0u16, 0, 0, 1000, 0, 0, 0, 7, 0]
				.iter()
				.flat_map(|v| v.to_le_bytes())
				.collect(),
			[0.0, 0.0, 0.0, 1000.0, 0.0, 0.0, 0.0, 7.0, 0.0],
		),
		(5126, false, TRIANGLE.iter().flat_map(|v| v.to_le_bytes()).collect(), TRIANGLE),
	];
	for (component_type, normalized, bytes, expected) in cases {
		let mut doc = Doc::default();
		let view = doc.view(&bytes, None);
		let position = doc.accessor(json!({
			"bufferView": view, "componentType": component_type, "normalized": normalized,
			"count": 3, "type": "VEC3"
		}));
		let mesh = load(&doc.glb(scene(json!([{ "attributes": { "POSITION": position } }]))));
		near(&flat(&mesh.positions), &expected);
		assert_eq!(mesh.stats.triangles, 1, "component type {component_type}");
	}
}

#[test]
fn matrix_columns_are_padded_to_four_bytes() {
	// MAT2 of bytes: each 2-byte column padded to 4.
	let mut doc = Doc::default();
	let view = doc.view(&[1, 2, 0, 0, 3, 4, 0, 0], None);
	let accessor = doc.accessor(json!({
		"bufferView": view, "componentType": 5121, "count": 1, "type": "MAT2"
	}));
	let root: json::Root = serde_json::from_value(doc.document(json!({}))).unwrap();
	let files = Files::default();
	let data = data::Data::new(&root, Some(&doc.bin), &files, 0);
	let values = data.floats(accessor).unwrap();
	assert_eq!((values.width, values.data), (4, vec![1.0, 2.0, 3.0, 4.0]));
}

#[test]
fn interleaved_view_with_stride() {
	let mut doc = Doc::default();
	let mut bytes = Vec::new();
	for p in TRIANGLE.as_chunks::<3>().0 {
		for v in p.iter().chain(&[0.0, 0.0, 1.0]) {
			bytes.extend(v.to_le_bytes());
		}
	}
	let view = doc.view(&bytes, Some(24));
	let position = doc
		.accessor(json!({ "bufferView": view, "componentType": 5126, "count": 3, "type": "VEC3" }));
	let normal = doc.accessor(json!({
		"bufferView": view, "byteOffset": 12, "componentType": 5126, "count": 3, "type": "VEC3"
	}));
	let mesh = load(&doc.embedded(scene(json!([{
		"attributes": { "POSITION": position, "NORMAL": normal }
	}]))));
	near(&flat(&mesh.positions), &TRIANGLE);
	assert_eq!(mesh.normals, [Vec3::new(0.0, 0.0, 1.0); 3]);
}

#[test]
fn sparse_accessors_substitute_elements() {
	let mut doc = Doc::default();
	let dense = doc.floats("VEC3", &TRIANGLE);
	let indices = doc.view(&[1], None);
	let values = doc.view(
		&[5f32, 5.0, 5.0]
			.iter()
			.flat_map(|v| v.to_le_bytes())
			.collect::<Vec<_>>(),
		None,
	);
	let sparse = json!({
		"count": 1,
		"indices": { "bufferView": indices, "componentType": 5121 },
		"values": { "bufferView": values },
	});
	doc.accessors[dense]["sparse"] = sparse.clone();
	// Without a view: zeros, then the sparse values.
	let zeros =
		doc.accessor(json!({ "componentType": 5126, "count": 3, "type": "VEC3", "sparse": sparse }));
	let mesh = load(&doc.glb(scene(json!([
		{ "attributes": { "POSITION": dense } },
		{ "attributes": { "POSITION": zeros }, "mode": 0 },
	]))));
	near(&flat(&mesh.positions), &[
		0.0, 0.0, 0.0, 5.0, 5.0, 5.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 5.0, 5.0, 5.0, 0.0, 0.0, 0.0,
	]);
}

#[test]
fn every_mode_draws_as_lists() {
	let mut doc = Doc::default();
	let quad = doc.floats("VEC3", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]);
	let loop_indices = doc.indices(&[0, 1, 3]);
	let primitives: Vec<Value> = (0..7)
		.map(|mode| {
			if mode == 2 {
				json!({ "attributes": { "POSITION": quad }, "indices": loop_indices, "mode": 2 })
			} else {
				json!({ "attributes": { "POSITION": quad }, "mode": mode })
			}
		})
		.collect();
	let mesh = load(&doc.glb(scene(json!(primitives))));
	// Points 4; lines 2, loop 3, strip 3; triangles 1, strip 2, fan 2.
	assert_eq!(mesh.stats.points, 4);
	assert_eq!(mesh.stats.lines, 2 + 3 + 3);
	assert_eq!(mesh.stats.triangles, 1 + 2 + 2);
	let kinds: Vec<Primitive> = mesh.parts.iter().map(|p| p.primitive).collect();
	assert_eq!(kinds, [Primitive::Points, Primitive::Lines, Primitive::Triangles]);
	// The strip keeps the winding: both of its triangles face +z.
	let strip = &mesh.indices[mesh.parts[2].range.start as usize + 3..][..6];
	for tri in strip.as_chunks::<3>().0 {
		let [a, b, c] = tri.map(|i| mesh.positions[i as usize]);
		assert!((b - a).cross(c - a).z > 0.0, "{tri:?}");
	}
}

#[test]
fn morph_targets_apply_default_weights() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let up = doc.floats("VEC3", &[0.0, 2.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 0.0]);
	let out = doc.floats("VEC3", &[0.0, 0.0, 4.0, 0.0, 0.0, 4.0, 0.0, 0.0, 4.0]);
	let mesh = load(&doc.glb(json!({
		"scenes": [{ "nodes": [0, 1] }],
		"nodes": [
			{ "mesh": 0 },
			{ "mesh": 0, "weights": [0.0, 1.0], "translation": [10.0, 0.0, 0.0] },
		],
		"meshes": [{
			"primitives": [{
				"attributes": { "POSITION": position },
				"targets": [{ "POSITION": up }, { "POSITION": out }],
			}],
			"weights": [0.5, 0.0],
		}],
	})));
	near(&flat(&mesh.positions[..3]), &[0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.0]);
	near(&flat(&mesh.positions[3..]), &[10.0, 0.0, 4.0, 11.0, 0.0, 4.0, 10.0, 1.0, 4.0]);
}

#[test]
fn skins_apply_at_the_stored_pose() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let joints = doc.view(&[0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0], None);
	let joints = doc
		.accessor(json!({ "bufferView": joints, "componentType": 5121, "count": 3, "type": "VEC4" }));
	let weights = doc.floats("VEC4", &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0]);
	let mut inverse = aiden_math::Mat4::IDENTITY.to_cols_array().to_vec();
	inverse.extend(
		aiden_math::Mat4::from_translation(aiden_math::Vec3::new(0.0, -2.0, 0.0)).to_cols_array(),
	);
	let inverse = doc.floats("MAT4", &inverse);
	let mesh = load(&doc.glb(json!({
		"scenes": [{ "nodes": [0, 1] }],
		"nodes": [
			// The skinned mesh's own transform does not apply.
			{ "mesh": 0, "skin": 0, "translation": [100.0, 0.0, 0.0] },
			{ "children": [2] },
			// Bound at y 2, posed at y 3.
			{ "translation": [0.0, 3.0, 0.0] },
		],
		"skins": [{ "joints": [1, 2], "inverseBindMatrices": inverse }],
		"meshes": [{ "primitives": [{
			"attributes": { "POSITION": position, "JOINTS_0": joints, "WEIGHTS_0": weights },
		}] }],
	})));
	near(&flat(&mesh.positions), &[0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.5, 0.0]);
}

#[test]
fn hierarchy_instancing_and_mirroring() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let normal = doc.floats("VEC3", &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
	let offsets = doc.floats("VEC3", &[0.0, 0.0, 5.0, 0.0, 0.0, -5.0]);
	let mesh = load(&doc.glb(json!({
		"scenes": [{ "nodes": [0, 3] }],
		"nodes": [
			{ "translation": [10.0, 0.0, 0.0], "children": [1, 2] },
			{ "mesh": 0 },
			{ "mesh": 0, "scale": [-1.0, 1.0, 1.0] },
			{ "mesh": 0, "extensions": {
				"EXT_mesh_gpu_instancing": { "attributes": { "TRANSLATION": offsets } }
			} },
		],
		"meshes": [{ "primitives": [{ "attributes": { "POSITION": position, "NORMAL": normal } }] }],
	})));
	assert_eq!(mesh.positions.len(), 12);
	near(&flat(&mesh.positions[..6]), &[
		10.0, 0.0, 0.0, 11.0, 0.0, 0.0, 10.0, 1.0, 0.0, 10.0, 0.0, 0.0, 9.0, 0.0, 0.0, 10.0, 1.0, 0.0,
	]);
	near(&flat(&mesh.positions[6..]), &[
		0.0, 0.0, 5.0, 1.0, 0.0, 5.0, 0.0, 1.0, 5.0, 0.0, 0.0, -5.0, 1.0, 0.0, -5.0, 0.0, 1.0, -5.0,
	]);
	assert_eq!(mesh.indices, [0, 1, 2, 3, 5, 4, 6, 7, 8, 9, 10, 11], "the mirror rewinds");
	assert!(mesh.normals.iter().all(|n| *n == Vec3::new(0.0, 0.0, 1.0)));
}

#[test]
fn far_scenes_rebase_onto_the_origin() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let mut root = scene(json!([{ "attributes": { "POSITION": position } }]));
	root["nodes"][0]["translation"] = json!([4_000_000.0, 0.0, 0.0]);
	let mesh = load(&doc.glb(root));
	assert_eq!(mesh.origin, DVec3::new(4_000_000.0, 0.0, 0.0));
	near(&flat(&mesh.positions), &TRIANGLE);
}

#[test]
fn first_camera_is_the_viewpoint() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &[-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0]);
	let document = |camera: Value| {
		json!({
			"scenes": [{ "nodes": [0, 1, 2] }],
			"nodes": [
				{ "camera": 0, "translation": [0.0, 0.0, 10.0] },
				{ "mesh": 0 },
				{ "camera": 1, "translation": [5.0, 5.0, 5.0] },
			],
			"cameras": [camera, { "type": "perspective", "perspective": { "yfov": 1.0 } }],
			"meshes": [{ "primitives": [{ "attributes": { "POSITION": position } }] }],
		})
	};
	let mesh = load(&doc.glb(document(
		json!({ "type": "perspective", "perspective": { "yfov": 0.8, "aspectRatio": 1.5 } }),
	)));
	let v = mesh.viewpoint.unwrap();
	assert_eq!(
		(v.position.to_array(), v.direction.to_array(), v.up.to_array()),
		([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0])
	);
	assert_eq!(v.fov, 0.8);
	// Portrait: the narrower axis is the horizontal one.
	let mesh = load(&doc.glb(document(
		json!({ "type": "perspective", "perspective": { "yfov": 0.8, "aspectRatio": 0.5 } }),
	)));
	near(&[mesh.viewpoint.unwrap().fov], &[2.0 * (0.4f32.tan() * 0.5).atan()]);
	// Orthographic: a narrow perspective spanning ymag at the model's depth.
	let mesh = load(&doc.glb(document(json!({
		"type": "orthographic",
		"orthographic": { "xmag": 2.0, "ymag": 1.0, "znear": 0.1, "zfar": 100.0 }
	}))));
	let v = mesh.viewpoint.unwrap();
	assert_eq!(v.fov, ORTHO_FOV);
	near(&v.position.to_array(), &[0.0, 0.0, 1.0 / (ORTHO_FOV * 0.5).tan()]);
}

/// The stand-in field of view for orthographic cameras.
const ORTHO_FOV: f32 = 0.5;

#[test]
fn materials_map_onto_the_contract() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let uv = doc.floats("VEC2", &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
	let tangent = doc.floats("VEC4", &[1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]);
	let attributes =
		json!({ "POSITION": position, "TEXCOORD_0": uv, "TEXCOORD_1": uv, "TANGENT": tangent });
	let mesh = load(&doc.glb(json!({
		"scenes": [{ "nodes": [0] }],
		"nodes": [{ "mesh": 0 }],
		"meshes": [{ "primitives": [
			{ "attributes": attributes, "material": 0 },
			{ "attributes": attributes, "material": 1 },
			{ "attributes": attributes },
		] }],
		"materials": [
			{
				"name": "painted",
				"pbrMetallicRoughness": {
					"baseColorFactor": [0.5, 0.2, 1.0, 0.5],
					"baseColorTexture": { "index": 0, "texCoord": 1 },
					"metallicFactor": 0.25,
					"roughnessFactor": 0.75,
					"metallicRoughnessTexture": { "index": 0 },
				},
				"normalTexture": { "index": 0, "scale": 0.5 },
				"occlusionTexture": { "index": 0, "strength": 0.3 },
				"emissiveFactor": [1.0, 0.5, 0.0],
				"extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 4.0 } },
				"alphaMode": "MASK",
				"alphaCutoff": 0.3,
				"doubleSided": true,
			},
			{
				"alphaMode": "BLEND",
				"emissiveTexture": { "index": 0 },
				"extensions": {
					"KHR_materials_unlit": {},
					"KHR_materials_transmission": { "transmissionFactor": 1.0 },
					"KHR_materials_volume": {
						"thicknessFactor": 1.0,
						"attenuationDistance": 1.0,
						"attenuationColor": [0.25, 1.0, 1.0],
					},
					"KHR_materials_ior": { "ior": 1.33 },
				},
			},
		],
		"textures": [{ "source": 0, "sampler": 0 }],
		"samplers": [{ "wrapS": 33071, "wrapT": 33648 }],
		"images": [{ "uri": "tex/wood%20grain.png" }],
	})));
	assert_eq!(mesh.materials.len(), 3);
	let painted = &mesh.materials[0];
	assert_eq!(painted.name, "painted");
	near(&painted.diffuse.unwrap(), &[linear_to_srgb(0.5), linear_to_srgb(0.2), 1.0]);
	assert_eq!(painted.opacity, 0.5);
	let pbr = painted.pbr.unwrap();
	assert_eq!((pbr.metallic, pbr.roughness), (0.25, 0.75));
	let map = painted.diffuse_map.as_ref().unwrap();
	assert_eq!(
		map.source,
		MapSource::Files(vec!["tex/wood grain.png".into(), "wood grain.png".into()])
	);
	assert_eq!((map.wrap, map.uv_set, map.channel), ([Wrap::Clamp, Wrap::Mirror], 1, None));
	assert_eq!(painted.metallic_map.as_ref().unwrap().channel, Some(Channel::B));
	assert_eq!(painted.roughness_map.as_ref().unwrap().channel, Some(Channel::G));
	assert_eq!(painted.occlusion_map.as_ref().unwrap().channel, Some(Channel::R));
	assert_eq!((painted.normal_scale, painted.occlusion_strength), (Vec2::splat(0.5), 0.3));
	near(&painted.emissive.unwrap(), &[linear_to_srgb(4.0), linear_to_srgb(2.0), 0.0]);
	assert_eq!(painted.alpha_mode, AlphaMode::Mask(0.3));
	assert!(!painted.one_sided && !painted.unlit);

	let glass = &mesh.materials[1];
	assert_eq!(glass.alpha_mode, AlphaMode::Blend);
	assert!(glass.unlit && glass.one_sided);
	assert_eq!((glass.emissive, &glass.emissive_map), (None, &None), "no emission without a factor");
	let pbr = glass.pbr.unwrap();
	assert_eq!((pbr.transmission, pbr.ior), (1.0, 1.33));
	near(&glass.diffuse.unwrap(), &[linear_to_srgb(0.25), 1.0, 1.0]);

	let fallback = &mesh.materials[2];
	assert_eq!(fallback.alpha_mode, AlphaMode::Opaque);
	assert!(fallback.one_sided);
	assert_eq!(fallback.diffuse, Some([1.0; 3]));
	assert!(mesh.tangents.is_some(), "normal-mapped primitives brought tangents");
	assert!(mesh.parts.iter().all(|p| p.mapped));
}

#[test]
fn normal_maps_without_tangents_leave_them_to_the_build() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let tangent = doc.floats("VEC4", &[1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]);
	let mut root = scene(json!([
		{ "attributes": { "POSITION": position, "TANGENT": tangent } },
		{ "attributes": { "POSITION": position }, "material": 0 },
	]));
	root["materials"] = json!([{ "normalTexture": { "index": 0 } }]);
	root["textures"] = json!([{ "source": 0 }]);
	root["images"] = json!([{ "uri": "n.png" }]);
	assert!(load(&doc.glb(root)).tangents.is_none());
}

#[test]
fn texture_transform_is_conjugated_to_bottom_left() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let (offset, rotation, scale) = ([0.1f32, 0.2], 0.3f32, [2.0f32, 3.0]);
	let mut root = scene(json!([{ "attributes": { "POSITION": position }, "material": 0 }]));
	root["materials"] = json!([{ "pbrMetallicRoughness": { "baseColorTexture": {
		"index": 0,
		"extensions": { "KHR_texture_transform": {
			"offset": offset, "rotation": rotation, "scale": scale, "texCoord": 1
		} },
	} } }]);
	root["textures"] = json!([{ "source": 0 }]);
	root["images"] = json!([{ "uri": "t.png" }]);
	let mesh = load(&doc.glb(root));
	let map: &Map = mesh.materials[0].diffuse_map.as_ref().unwrap();
	assert_eq!(map.uv_set, 1);
	let (sin, cos) = rotation.sin_cos();
	for [u, v] in [[0.0f32, 0.0], [1.0, 0.0], [0.25, 0.75], [-2.0, 3.5]] {
		// glTF (reference viewers): rotation then offset on scaled UVs,
		// top-left origin.
		let (su, sv) = (u * scale[0], v * scale[1]);
		let expected = [cos * su + sin * sv + offset[0], -sin * su + cos * sv + offset[1]];
		// The contract: bottom-left UVs, CCW rotation.
		let (a, b) = (u * map.scale[0], (1.0 - v) * map.scale[1]);
		let (s, c) = map.rotation.sin_cos();
		let ours = [c * a - s * b + map.offset[0], s * a + c * b + map.offset[1]];
		near(&[ours[0], 1.0 - ours[1]], &expected);
	}
}

#[test]
fn images_from_glb_views_data_uris_and_extensions() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let png = doc.view(b"\x89PNG fake", None);
	let mut root = scene(json!([
		{ "attributes": { "POSITION": position }, "material": 0 },
		{ "attributes": { "POSITION": position }, "material": 1 },
		{ "attributes": { "POSITION": position }, "material": 2 },
	]));
	let textured =
		|index: usize| json!({ "pbrMetallicRoughness": { "baseColorTexture": { "index": index } } });
	root["materials"] = json!([textured(0), textured(1), textured(2)]);
	root["textures"] = json!([
		{ "source": 0 },
		{ "source": 1 },
		{ "source": 2, "extensions": { "KHR_texture_basisu": { "source": 3 } } },
	]);
	root["images"] = json!([
		{ "bufferView": png, "mimeType": "image/png" },
		{ "uri": "data:image/jpeg;base64,/9j/4A==" },
		{ "uri": "fallback.png" },
		{ "uri": "textures/best.ktx2" },
	]);
	let mesh = load(&doc.glb(root));
	let source = |m: usize| {
		mesh.materials[m]
			.diffuse_map
			.as_ref()
			.unwrap()
			.source
			.clone()
	};
	assert_eq!(source(0), MapSource::Encoded {
		name:  "image/png".into(),
		bytes: Arc::from(&b"\x89PNG fake"[..]),
	});
	assert_eq!(source(1), MapSource::Encoded {
		name:  "image/jpeg".into(),
		bytes: Arc::from(&[0xff, 0xd8, 0xff, 0xe0][..]),
	});
	assert_eq!(
		source(2),
		MapSource::Files(vec![
			"textures/best.ktx2".into(),
			"best.ktx2".into(),
			"fallback.png".into()
		])
	);
}

#[test]
fn external_buffers_load_through_files() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let mut root = doc.document(scene(json!([{ "attributes": { "POSITION": position } }])));
	root["buffers"] = json!([{ "byteLength": doc.bin.len(), "uri": "data%20dir/./tri.bin" }]);
	let text = serde_json::to_vec(&root).unwrap();
	let mut files = Files::default();
	let waiting = parse_any(Format::Gltf, &text, Input::Complete, &files).unwrap();
	assert_eq!(waiting.requires, ["data dir/tri.bin"]);
	assert!(waiting.is_empty());
	files.insert("data dir/tri.bin", Arc::from(doc.bin.as_slice()));
	let mesh = parse_any(Format::Gltf, &text, Input::Complete, &files).unwrap();
	assert!(mesh.requires.is_empty());
	near(&flat(&mesh.positions), &TRIANGLE);
	let mut absent = Files::default();
	absent.mark_absent("data dir/tri.bin");
	assert!(matches!(parse_any(Format::Gltf, &text, Input::Complete, &absent), Err(Error::Empty)));
}

/// Khronos glTF-Sample-Assets `Box/glTF-Draco/Box.bin`: a unit cube
/// (24 vertices, 12 triangles) with normals, encoded by the C++ Draco
/// library.
const DRACO_BOX: [u8; 120] = [
	0x44, 0x52, 0x41, 0x43, 0x4f, 0x02, 0x02, 0x01, 0x01, 0x00, 0x00, 0x00, 0x08, 0x0c, 0x01, 0x0b,
	0x00, 0x00, 0x03, 0x5f, 0x5b, 0x0a, 0x01, 0x01, 0x10, 0x55, 0x04, 0x5c, 0xe3, 0x8d, 0x46, 0x02,
	0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x09, 0x03, 0x00, 0x01, 0x02, 0x01, 0x01, 0x09,
	0x03, 0x00, 0x00, 0x03, 0x01, 0x01, 0x01, 0x00, 0x03, 0x03, 0x01, 0x30, 0x01, 0x10, 0x03, 0x00,
	0x24, 0x96, 0x13, 0x0a, 0x24, 0x04, 0x00, 0x00, 0x00, 0x00, 0xff, 0x07, 0x00, 0x00, 0x00, 0x00,
	0x00, 0xbf, 0x00, 0x00, 0x00, 0xbf, 0x00, 0x00, 0x00, 0xbf, 0x00, 0x00, 0x80, 0x3f, 0x0b, 0x06,
	0x03, 0x01, 0x01, 0x01, 0x01, 0x01, 0x40, 0x01, 0x00, 0xff, 0x00, 0x00, 0x00, 0x7f, 0x00, 0x00,
	0x00, 0xff, 0x02, 0xa1, 0x41, 0x08, 0x00, 0x00,
];

#[test]
fn draco_primitives_decode() {
	let root = json!({
		"asset": { "version": "2.0" },
		"scene": 0,
		"scenes": [{ "nodes": [0] }],
		"nodes": [
			{ "children": [1], "matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1] },
			{ "mesh": 0 },
		],
		"meshes": [{ "primitives": [{
			"attributes": { "NORMAL": 1, "POSITION": 2 },
			"indices": 0,
			"mode": 4,
			"extensions": { "KHR_draco_mesh_compression": {
				"bufferView": 0, "attributes": { "NORMAL": 0, "POSITION": 1 }
			} },
		}] }],
		"accessors": [
			{ "componentType": 5123, "count": 36, "type": "SCALAR" },
			{ "componentType": 5126, "count": 24, "type": "VEC3" },
			{ "componentType": 5126, "count": 24, "type": "VEC3" },
		],
		"bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 118 }],
		"buffers": [{ "byteLength": 120 }],
		"extensionsRequired": ["KHR_draco_mesh_compression"],
		"extensionsUsed": ["KHR_draco_mesh_compression"],
	});
	let mesh = load(&glb(&serde_json::to_vec(&root).unwrap(), Some(&DRACO_BOX)));
	assert_eq!((mesh.positions.len(), mesh.stats.triangles, mesh.stats.skipped), (24, 12, 0));
	let bounds = mesh.bounds().unwrap();
	near(&bounds.min.to_array(), &[-0.5; 3]);
	near(&bounds.max.to_array(), &[0.5; 3]);
	for n in &mesh.normals {
		assert_eq!(
			n.to_array().iter().filter(|c| c.abs() > 0.999).count(),
			1,
			"axis-aligned unit normal {n:?}"
		);
	}
	// Every face points out of the cube.
	for tri in mesh.indices.as_chunks::<3>().0 {
		let [a, b, c] = tri.map(|i| mesh.positions[i as usize]);
		assert!((b - a).cross(c - a).dot(a + b + c) > 0.0);
	}
	// A broken stream drops the primitive.
	let mut broken = DRACO_BOX;
	broken[0] = b'X';
	assert!(
		parse(
			&glb(&serde_json::to_vec(&root).unwrap(), Some(&broken)),
			Input::Complete,
			&Files::default()
		)
		.unwrap()
		.is_empty()
	);
}

#[test]
fn meshopt_views_decode() {
	// meshoptimizer's reference vertex streams (v0 and v1) of four
	// 12-byte vertices: u16 position, two normal bytes, u16 UV.
	let v0: &[u8] = &[
		0xa0, 0x01, 0x3f, 0x00, 0x00, 0x00, 0x58, 0x57, 0x58, 0x01, 0x26, 0x00, 0x00, 0x00, 0x01,
		0x0c, 0x00, 0x00, 0x00, 0x58, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
		0x3f, 0x00, 0x00, 0x00, 0x17, 0x18, 0x17, 0x01, 0x26, 0x00, 0x00, 0x00, 0x01, 0x0c, 0x00,
		0x00, 0x00, 0x17, 0x01, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
	];
	let v1: &[u8] = &[
		0xa1, 0xee, 0xaa, 0xee, 0x00, 0x4b, 0x4b, 0x4b, 0x00, 0x00, 0x4b, 0x00, 0x00, 0x7d, 0x7d,
		0x7d, 0x00, 0x00, 0x7d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x62, 0x00, 0x62,
	];
	// Indices 0 1 2 2 1 3 as an index sequence: zigzag deltas from one
	// baseline.
	let sequence: &[u8] = &[0xd1, 0x00, 0x04, 0x04, 0x00, 0x02, 0x08, 0x00, 0x00, 0x00, 0x00];
	let mut doc = Doc::default();
	let compressed =
		|doc: &mut Doc, bytes: &[u8], ext: &str, mode: &str, count: usize, stride: usize| {
			let at = doc.view(bytes, None);
			let offset = doc.views[at]["byteOffset"].clone();
			let mut extensions = serde_json::Map::new();
			extensions.insert(
				ext.to_owned(),
				json!({
					"buffer": 0, "byteOffset": offset, "byteLength": bytes.len(),
					"byteStride": stride, "count": count, "mode": mode,
				}),
			);
			let mut view = json!({
				"buffer": 1, "byteOffset": 0, "byteLength": count * stride, "extensions": extensions,
			});
			if mode == "ATTRIBUTES" {
				view["byteStride"] = json!(stride);
			}
			doc.views[at] = view;
			at
		};
	let vertices0 = compressed(&mut doc, v0, "EXT_meshopt_compression", "ATTRIBUTES", 4, 12);
	let vertices1 = compressed(&mut doc, v1, "KHR_meshopt_compression", "ATTRIBUTES", 4, 12);
	let indices = compressed(&mut doc, sequence, "EXT_meshopt_compression", "INDICES", 6, 2);
	let primitive = |doc: &mut Doc, view: usize| {
		let position = doc.accessor(json!({
			"bufferView": view, "componentType": 5123, "count": 4, "type": "VEC3"
		}));
		let uv = doc.accessor(json!({
			"bufferView": view, "byteOffset": 8, "componentType": 5123, "count": 4, "type": "VEC2"
		}));
		let index = doc.accessor(json!({
			"bufferView": indices, "componentType": 5123, "count": 6, "type": "SCALAR"
		}));
		json!({ "attributes": { "POSITION": position, "TEXCOORD_0": uv }, "indices": index })
	};
	let primitives = json!([primitive(&mut doc, vertices0), primitive(&mut doc, vertices1)]);
	let mut root = scene(primitives);
	root["buffers"] = json!([
		{ "byteLength": doc.bin.len() },
		{ "byteLength": 64, "extensions": { "EXT_meshopt_compression": { "fallback": true } } },
	]);
	root["extensionsRequired"] = json!(["EXT_meshopt_compression", "KHR_meshopt_compression"]);
	let mesh = load(&doc.glb(root));
	let quad: [Vec3; 4] = [
		Vec3::ZERO,
		Vec3::new(300.0, 0.0, 0.0),
		Vec3::new(0.0, 300.0, 0.0),
		Vec3::new(300.0, 300.0, 0.0),
	];
	assert_eq!(mesh.positions, [quad, quad].concat());
	assert_eq!(mesh.indices, [0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7]);
	assert_eq!(mesh.uvs.as_ref().unwrap()[1], Vec2::new(500.0, 1.0));
	assert_eq!(mesh.stats.skipped, 0);
}

#[test]
fn vertex_colors_flat_normals_and_flipped_uvs() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let colors = doc.view(&[255, 0, 0, 0, 0, 128, 0, 0, 0, 0, 255, 0], Some(4));
	let colors = doc.accessor(json!({
		"bufferView": colors, "componentType": 5121, "normalized": true, "count": 3, "type": "VEC3"
	}));
	let uv = doc.floats("VEC2", &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
	let mesh = load(&doc.glb(scene(json!([{
		"attributes": { "POSITION": position, "COLOR_0": colors, "TEXCOORD_0": uv }
	}]))));
	let half = (linear_to_srgb(128.0f32 / 255.0) * 255.0).round() as u8;
	assert_eq!(mesh.colors.unwrap(), [
		Rgba8([255, 0, 0, 255]),
		Rgba8([0, half, 0, 255]),
		Rgba8([0, 0, 255, 255])
	]);
	assert_eq!(mesh.normals, [Vec3::ZERO; 3], "no normals: flat");
	assert_eq!(mesh.uvs.unwrap(), [Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::ZERO]);
	assert!(mesh.parts[0].mapped);
}

#[test]
fn unknown_required_extensions_count_and_hidden_nodes_skip() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let mesh = load(&doc.glb(json!({
		"extensionsRequired": ["EXT_from_the_future", "KHR_materials_unlit"],
		"scenes": [{ "nodes": [0, 1] }],
		"nodes": [
			{ "mesh": 0 },
			{ "children": [2], "extensions": { "KHR_node_visibility": { "visible": false } } },
			{ "mesh": 0 },
		],
		"meshes": [{ "primitives": [{ "attributes": { "POSITION": position } }] }],
	})));
	assert_eq!(mesh.stats.skipped, 1);
	assert_eq!(mesh.stats.triangles, 1);
}

#[test]
fn malformed_input_errors() {
	let mut header = glb(b"{\"asset\":{\"version\":\"2.0\"}}", None);
	header[4] = 1;
	assert!(matches!(load_err(&header), Error::Unsupported(_)));
	let mut long = glb(b"{\"asset\":{\"version\":\"2.0\"}}", None);
	long[8] = 0xff;
	assert!(matches!(load_err(&long), Error::Truncated));
	let mut chunk = glb(b"{\"asset\":{\"version\":\"2.0\"}}", None);
	chunk[12] = 0xf0;
	assert!(matches!(load_err(&chunk), Error::Truncated));
	assert!(matches!(load_err(b"glTF\x02\x00"), Error::Truncated));
	// A binary chunk without the JSON one.
	let mut only_bin = b"glTF".to_vec();
	only_bin.extend(2u32.to_le_bytes());
	only_bin.extend(24u32.to_le_bytes());
	only_bin.extend(4u32.to_le_bytes());
	only_bin.extend(BIN.to_le_bytes());
	only_bin.extend([0; 4]);
	assert!(matches!(load_err(&only_bin), Error::Malformed(_)));
	assert!(matches!(load_err(b"{\"asset\": [}"), Error::Malformed(_)));
	assert!(matches!(
		load_err(b"{\"asset\":{\"version\":\"1.0\"},\"meshes\":{\"box\":{}}}"),
		Error::Unsupported(_)
	));
	// An accessor past its buffer: skipped, nothing to draw.
	let root = json!({
		"asset": { "version": "2.0" },
		"scenes": [{ "nodes": [0] }],
		"nodes": [{ "mesh": 0 }],
		"meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
		"accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
		"bufferViews": [{ "buffer": 0, "byteOffset": 4, "byteLength": 36 }],
		"buffers": [{ "byteLength": 36 }],
	});
	let bytes = glb(&serde_json::to_vec(&root).unwrap(), Some(&[0; 36]));
	assert!(matches!(
		parse_any(Format::Gltf, &bytes, Input::Complete, &Files::default()),
		Err(Error::Empty)
	));
}

fn load_err(bytes: &[u8]) -> Error {
	parse(bytes, Input::Complete, &Files::default()).unwrap_err()
}

#[test]
fn partial_json_waits_for_the_whole_document() {
	let mut doc = Doc::default();
	let position = doc.floats("VEC3", &TRIANGLE);
	let text = doc.embedded(scene(json!([{ "attributes": { "POSITION": position } }])));
	let half = &text[..text.len() / 2];
	let mesh = parse_any(Format::Gltf, half, Input::Partial, &Files::default()).unwrap();
	assert!(mesh.is_empty());
	let mesh = parse_any(Format::Gltf, &text, Input::Partial, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
}
