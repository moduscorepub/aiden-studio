//! AMF (Additive Manufacturing File Format, ISO/ASTM 52915 / ASTM F2915)
//! parser: plain UTF-8 XML or ZIP-compressed XML (`PK\x03\x04`), `<material>`
//! colors, `<object><mesh>` vertices (coordinates, optional normals and vertex
//! colors) and `<volume>` triangles, and `<constellation><instance>`
//! translation/rotation transforms.
//!
//! AMF is Z-up (build plate on XY, +Z up); coordinates are scaled to meters
//! according to `<amf unit="...">` (default `"millimeter"`) and rotated into
//! Y-up model space (+Z → +Y, +Y → −Z). Vertices with explicit `<normal>` keep
//! their transformed unit normal; others receive computed flat face normals.

use std::{borrow::Cow, collections::hash_map::Entry as MapEntry};

use aiden_archive::{Limits, zip::Archive};
use aiden_color::Rgba8;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{DVec3, Mat4, Vec3, Vec4};
use aiden_xml::{Document, Node, ParsingOptions};

use crate::{
	Error, Input,
	mesh::{Groups, Material, Mesh, Primitive, Stats},
};

/// Maximum XML nodes allowed in a single AMF document.
const MAX_XML_NODES: u32 = 4_000_000;
/// Maximum constellation nesting depth (guards against hostile recursion).
const MAX_CONSTELLATION_DEPTH: usize = 32;
/// Maximum instances emitted (guards against DAG blowup).
const MAX_INSTANCES: usize = 65_536;
/// Maximum vertices emitted across the final mesh.
const MAX_VERTICES: usize = 1 << 24;
/// Default vertex color when no per-vertex color applies.
const WHITE: Rgba8 = Rgba8([255; 4]);

/// Z-up to Y-up right-handed rotation (+Z → +Y, +Y → −Z).
const Z_UP_TO_Y_UP: Mat4 = Mat4::from_cols(
	Vec4::new(1.0, 0.0, 0.0, 0.0),
	Vec4::new(0.0, 0.0, -1.0, 0.0),
	Vec4::new(0.0, 1.0, 0.0, 0.0),
	Vec4::new(0.0, 0.0, 0.0, 1.0),
);

/// Parses an AMF document (plain XML or ZIP-compressed XML) into a [`Mesh`].
///
/// An [`Input::Partial`] prefix whose XML or ZIP archive is still incomplete
/// returns an empty mesh; a complete corrupt or truncated file returns an
/// error.
pub fn parse(bytes: &[u8], input: Input) -> Result<Mesh, Error> {
	let Some(xml_bytes) = extract_xml_bytes(bytes, input)? else {
		return Ok(Mesh::default());
	};
	let raw = xml_bytes
		.strip_prefix(b"\xef\xbb\xbf")
		.unwrap_or(&xml_bytes);
	let text = match std::str::from_utf8(raw) {
		Ok(text) => text,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(err) => return Err(Error::Malformed(err.to_string())),
	};
	let doc = match Document::parse_with_options(text, xml_options()) {
		Ok(doc) => doc,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(err) => return Err(Error::Malformed(err.to_string())),
	};
	let root = doc.root_element();
	if !root.tag_name().name().eq_ignore_ascii_case("amf") {
		return Err(Error::Malformed(String::from("AMF root element is not <amf>")));
	}

	let scene = parse_scene(root);
	let mut builder = Builder::new();
	builder.stats.skipped += scene.skipped;
	let root_xf = Z_UP_TO_Y_UP * Mat4::from_scale(Vec3::splat(scene.unit_scale));
	let mut visiting = HashSet::default();

	for id in &scene.constellation_order {
		if !scene.referenced.contains(id) {
			emit_constellation(&scene, &mut builder, id, root_xf, 0, &mut visiting);
		}
	}
	for id in &scene.object_order {
		if !scene.referenced.contains(id) {
			emit_object(&scene, &mut builder, id, root_xf);
		}
	}

	Ok(builder.finish())
}

/// XML parser options used for AMF documents.
const fn xml_options() -> ParsingOptions {
	ParsingOptions {
		allow_dtd:              false,
		allow_unbound_prefixes: true,
		nodes_limit:            MAX_XML_NODES,
	}
}

/// Extracts raw XML bytes from either a plain XML slice or a ZIP-compressed AMF
/// container. Returns `Ok(None)` when `input == Input::Partial` and a ZIP
/// archive is not yet complete.
fn extract_xml_bytes(bytes: &[u8], input: Input) -> Result<Option<Cow<'_, [u8]>>, Error> {
	if !bytes.starts_with(b"PK\x03\x04") {
		return Ok(Some(Cow::Borrowed(bytes)));
	}
	let archive = match Archive::open_with_limits(bytes, Limits::DEFAULT) {
		Ok(archive) => archive,
		Err(_) if input == Input::Partial => return Ok(None),
		Err(err) => return Err(err.into()),
	};
	let entry = archive
		.entries()
		.iter()
		.find(|e| has_ext(&e.name, "amf"))
		.or_else(|| archive.entries().iter().find(|e| has_ext(&e.name, "xml")))
		.or_else(|| archive.first());
	let Some(entry) = entry else {
		if input == Input::Partial {
			return Ok(None);
		}
		return Err(Error::Malformed(String::from("AMF archive contains no XML entry")));
	};
	let data = archive.read_with_limits(entry, Limits::DEFAULT)?;
	Ok(Some(Cow::Owned(data.into_owned())))
}

/// Whether `name` ends with `.{ext}` (ASCII case-insensitive).
fn has_ext(name: &str, ext: &str) -> bool {
	name
		.rsplit_once('.')
		.is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
}

/// Scale factor from AMF `<amf unit="...">` to meters.
fn unit_scale(unit: Option<&str>) -> f32 {
	match unit.map(str::trim) {
		Some(u)
			if u.eq_ignore_ascii_case("micron")
				|| u.eq_ignore_ascii_case("micrometer")
				|| u.eq_ignore_ascii_case("micrometre")
				|| u.eq_ignore_ascii_case("um") =>
		{
			1e-6
		},
		Some(u)
			if u.eq_ignore_ascii_case("centimeter")
				|| u.eq_ignore_ascii_case("centimetre")
				|| u.eq_ignore_ascii_case("cm") =>
		{
			1e-2
		},
		Some(u) if u.eq_ignore_ascii_case("inch") || u.eq_ignore_ascii_case("in") => 0.0254,
		Some(u)
			if u.eq_ignore_ascii_case("feet")
				|| u.eq_ignore_ascii_case("foot")
				|| u.eq_ignore_ascii_case("ft") =>
		{
			0.3048
		},
		Some(u)
			if u.eq_ignore_ascii_case("meter")
				|| u.eq_ignore_ascii_case("metre")
				|| u.eq_ignore_ascii_case("m") =>
		{
			1.0
		},
		_ => 1e-3,
	}
}

/// A parsed `<material>` definition.
struct AmfMaterial {
	/// Display name from `<metadata type="name">` or fallback.
	name:  String,
	/// Optional RGBA color in `0.0..=1.0`.
	color: Option<[f32; 4]>,
}

/// A parsed `<vertex>` inside `<mesh><vertices>`.
struct AmfVertex {
	/// Position in object-local coordinates (`NaN` if malformed).
	position: Vec3,
	/// Optional explicit vertex normal.
	normal:   Option<Vec3>,
	/// Optional per-vertex color.
	color:    Option<Rgba8>,
}

/// A parsed `<triangle>` inside `<volume>`.
struct AmfTriangle {
	/// Zero-based indices into the owning `<mesh>`'s vertices.
	v:     [usize; 3],
	/// Optional per-triangle color override.
	color: Option<Rgba8>,
}

/// A parsed `<volume>` inside `<mesh>`.
struct AmfVolume {
	/// Optional `<material id="...">` reference.
	material_id: Option<String>,
	/// Optional volume-level color override.
	color:       Option<Rgba8>,
	/// Triangles belonging to this volume.
	triangles:   Vec<AmfTriangle>,
}

/// A parsed `<mesh>` inside `<object>`.
struct AmfMesh {
	/// Vertices in document order.
	vertices: Vec<AmfVertex>,
	/// Volumes referencing `vertices`.
	volumes:  Vec<AmfVolume>,
}

/// A parsed `<object>` element.
struct AmfObject {
	/// Optional object-level color fallback.
	color:  Option<Rgba8>,
	/// Meshes contained in this object.
	meshes: Vec<AmfMesh>,
}

/// A parsed `<instance>` inside `<constellation>`.
struct AmfInstance {
	/// Target `<object>` or `<constellation>` ID.
	object_id: String,
	/// Instance transform (`T * Rz * Ry * Rx`).
	transform: Mat4,
}

/// Full parsed AMF document before geometry emission.
struct Scene {
	/// Scale factor from AMF units to meters.
	unit_scale:          f32,
	/// Materials keyed by `id`.
	materials:           HashMap<String, AmfMaterial>,
	/// Objects keyed by `id`.
	objects:             HashMap<String, AmfObject>,
	/// Object IDs in document order.
	object_order:        Vec<String>,
	/// Constellations keyed by `id`.
	constellations:      HashMap<String, Vec<AmfInstance>>,
	/// Constellation IDs in document order.
	constellation_order: Vec<String>,
	/// Object/constellation IDs referenced by any `<constellation><instance>`.
	referenced:          HashSet<String>,
	/// Malformed records skipped while parsing the XML.
	skipped:             usize,
}

/// Parses the `<amf>` root element into a [`Scene`].
fn parse_scene(root: Node<'_, '_>) -> Scene {
	let unit_scale = unit_scale(root.attribute("unit"));
	let mut materials = HashMap::default();
	let mut objects = HashMap::default();
	let mut object_order = Vec::new();
	let mut constellations = HashMap::default();
	let mut constellation_order = Vec::new();
	let mut referenced = HashSet::default();
	let mut skipped = 0usize;
	let mut anon = 0usize;

	for child in root.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("material") {
			let Some(id) = child
				.attribute("id")
				.map(str::trim)
				.filter(|s| !s.is_empty())
			else {
				skipped += 1;
				continue;
			};
			let mat = parse_material(child, id);
			materials.insert(id.to_owned(), mat);
		} else if tag.eq_ignore_ascii_case("object") {
			let id = child
				.attribute("id")
				.map(str::trim)
				.filter(|s| !s.is_empty())
				.map_or_else(
					|| {
						let key = format!("__obj_{anon}");
						anon += 1;
						key
					},
					str::to_owned,
				);
			let object = parse_object(child, &mut skipped);
			match objects.entry(id.clone()) {
				MapEntry::Vacant(slot) => {
					slot.insert(object);
					object_order.push(id);
				},
				MapEntry::Occupied(mut slot) => {
					slot.insert(object);
				},
			}
		} else if tag.eq_ignore_ascii_case("constellation") {
			let id = child
				.attribute("id")
				.map(str::trim)
				.filter(|s| !s.is_empty())
				.map_or_else(
					|| {
						let key = format!("__const_{anon}");
						anon += 1;
						key
					},
					str::to_owned,
				);
			let instances = parse_constellation(child, &mut referenced, &mut skipped);
			match constellations.entry(id.clone()) {
				MapEntry::Vacant(slot) => {
					slot.insert(instances);
					constellation_order.push(id);
				},
				MapEntry::Occupied(mut slot) => {
					slot.insert(instances);
				},
			}
		}
	}

	Scene {
		unit_scale,
		materials,
		objects,
		object_order,
		constellations,
		constellation_order,
		referenced,
		skipped,
	}
}

/// Parses one `<material>` element.
fn parse_material(node: Node<'_, '_>, id: &str) -> AmfMaterial {
	let mut name = None;
	let mut color = None;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("metadata")
			&& child
				.attribute("type")
				.is_some_and(|t| t.trim().eq_ignore_ascii_case("name"))
		{
			let text = child.child_text();
			let trimmed = text.trim();
			if !trimmed.is_empty() {
				name = Some(trimmed.to_owned());
			}
		} else if tag.eq_ignore_ascii_case("color") {
			color = parse_color_rgba(child);
		}
	}
	AmfMaterial { name: name.unwrap_or_else(|| format!("material_{id}")), color }
}

/// Parses one `<object>` element.
fn parse_object(node: Node<'_, '_>, skipped: &mut usize) -> AmfObject {
	let mut color = None;
	let mut meshes = Vec::new();
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("color") {
			color = parse_color_rgba(child).map(rgba_to_u8);
		} else if tag.eq_ignore_ascii_case("mesh") {
			meshes.push(parse_mesh(child, skipped));
		}
	}
	AmfObject { color, meshes }
}

/// Parses one `<mesh>` element (`<vertices>` and `<volume>` children).
fn parse_mesh(node: Node<'_, '_>, skipped: &mut usize) -> AmfMesh {
	let mut vertices = Vec::new();
	let mut volumes = Vec::new();
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("vertices") {
			for v in child.children().filter(Node::is_element) {
				if v.tag_name().name().eq_ignore_ascii_case("vertex") {
					vertices.push(parse_vertex(v, skipped));
				}
			}
		} else if tag.eq_ignore_ascii_case("volume") {
			volumes.push(parse_volume(child, skipped));
		}
	}
	AmfMesh { vertices, volumes }
}

/// Parses one `<vertex>` element (`<coordinates>`, optional `<normal>`,
/// optional `<color>`).
fn parse_vertex(node: Node<'_, '_>, skipped: &mut usize) -> AmfVertex {
	let mut position = None;
	let mut normal = None;
	let mut color = None;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("coordinates") {
			position = parse_coordinates(child);
		} else if tag.eq_ignore_ascii_case("normal") {
			normal = parse_normal(child);
		} else if tag.eq_ignore_ascii_case("color") {
			color = parse_color_rgba(child).map(rgba_to_u8);
		}
	}
	let position = position.unwrap_or_else(|| {
		*skipped += 1;
		Vec3::NAN
	});
	AmfVertex { position, normal, color }
}

/// Parses `<coordinates><x><y><z>`.
fn parse_coordinates(node: Node<'_, '_>) -> Option<Vec3> {
	let mut x = None;
	let mut y = None;
	let mut z = None;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		let val = parse_finite_f32(&child.child_text());
		if tag.eq_ignore_ascii_case("x") {
			x = val;
		} else if tag.eq_ignore_ascii_case("y") {
			y = val;
		} else if tag.eq_ignore_ascii_case("z") {
			z = val;
		}
	}
	Some(Vec3::new(x?, y?, z?))
}

/// Parses `<normal><nx><ny><nz>`.
fn parse_normal(node: Node<'_, '_>) -> Option<Vec3> {
	let mut nx = None;
	let mut ny = None;
	let mut nz = None;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		let val = parse_finite_f32(&child.child_text());
		if tag.eq_ignore_ascii_case("nx") {
			nx = val;
		} else if tag.eq_ignore_ascii_case("ny") {
			ny = val;
		} else if tag.eq_ignore_ascii_case("nz") {
			nz = val;
		}
	}
	let n = Vec3::new(nx?, ny?, nz?);
	(n.length_squared() > 0.0).then_some(n)
}

/// Parses one `<volume>` element.
fn parse_volume(node: Node<'_, '_>, skipped: &mut usize) -> AmfVolume {
	let material_id = node
		.attribute("materialid")
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned);
	let mut color = None;
	let mut triangles = Vec::new();
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("color") {
			color = parse_color_rgba(child).map(rgba_to_u8);
		} else if tag.eq_ignore_ascii_case("triangle") {
			if let Some(tri) = parse_triangle(child) {
				triangles.push(tri);
			} else {
				*skipped += 1;
			}
		}
	}
	AmfVolume { material_id, color, triangles }
}

/// Parses one `<triangle>` element (`<v1>`, `<v2>`, `<v3>`, optional
/// `<color>`).
fn parse_triangle(node: Node<'_, '_>) -> Option<AmfTriangle> {
	let mut v1 = None;
	let mut v2 = None;
	let mut v3 = None;
	let mut color = None;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("v1") {
			v1 = child.child_text().trim().parse::<usize>().ok();
		} else if tag.eq_ignore_ascii_case("v2") {
			v2 = child.child_text().trim().parse::<usize>().ok();
		} else if tag.eq_ignore_ascii_case("v3") {
			v3 = child.child_text().trim().parse::<usize>().ok();
		} else if tag.eq_ignore_ascii_case("color") {
			color = parse_color_rgba(child).map(rgba_to_u8);
		}
	}
	Some(AmfTriangle { v: [v1?, v2?, v3?], color })
}

/// Parses one `<constellation>` element's `<instance>` children.
fn parse_constellation(
	node: Node<'_, '_>,
	referenced: &mut HashSet<String>,
	skipped: &mut usize,
) -> Vec<AmfInstance> {
	let mut instances = Vec::new();
	for child in node.children().filter(Node::is_element) {
		if !child.tag_name().name().eq_ignore_ascii_case("instance") {
			continue;
		}
		let Some(object_id) = child
			.attribute("objectid")
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(str::to_owned)
		else {
			*skipped += 1;
			continue;
		};
		let (mut dx, mut dy, mut dz) = (0.0f32, 0.0f32, 0.0f32);
		let (mut rx, mut ry, mut rz) = (0.0f32, 0.0f32, 0.0f32);
		for prop in child.children().filter(Node::is_element) {
			let tag = prop.tag_name().name();
			let Some(val) = parse_finite_f32(&prop.child_text()) else {
				continue;
			};
			if tag.eq_ignore_ascii_case("deltax") {
				dx = val;
			} else if tag.eq_ignore_ascii_case("deltay") {
				dy = val;
			} else if tag.eq_ignore_ascii_case("deltaz") {
				dz = val;
			} else if tag.eq_ignore_ascii_case("rx") {
				rx = val;
			} else if tag.eq_ignore_ascii_case("ry") {
				ry = val;
			} else if tag.eq_ignore_ascii_case("rz") {
				rz = val;
			}
		}
		// Per ASTM F2915 §7.2: rotate rx, then ry, then rz (degrees), then
		// translate.
		let transform = Mat4::from_translation(Vec3::new(dx, dy, dz))
			* Mat4::from_rotation_z(rz.to_radians())
			* Mat4::from_rotation_y(ry.to_radians())
			* Mat4::from_rotation_x(rx.to_radians());
		referenced.insert(object_id.clone());
		instances.push(AmfInstance { object_id, transform });
	}
	instances
}

/// Parses `<color><r><g><b>[<a>]` into clamped `[r, g, b, a]` floats.
fn parse_color_rgba(node: Node<'_, '_>) -> Option<[f32; 4]> {
	let mut r = None;
	let mut g = None;
	let mut b = None;
	let mut a = 1.0f32;
	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		let val = parse_finite_f32(&child.child_text());
		if tag.eq_ignore_ascii_case("r") {
			r = val;
		} else if tag.eq_ignore_ascii_case("g") {
			g = val;
		} else if tag.eq_ignore_ascii_case("b") {
			b = val;
		} else if tag.eq_ignore_ascii_case("a")
			&& let Some(alpha) = val
		{
			a = alpha;
		}
	}
	Some([r?.clamp(0.0, 1.0), g?.clamp(0.0, 1.0), b?.clamp(0.0, 1.0), a.clamp(0.0, 1.0)])
}

/// Parses a finite `f32` from trimmed text.
fn parse_finite_f32(text: &str) -> Option<f32> {
	text.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Converts normalized RGBA floats in `0.0..=1.0` into straight sRGB `Rgba8`.
fn rgba_to_u8(rgba: [f32; 4]) -> Rgba8 {
	let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
	Rgba8([to_u8(rgba[0]), to_u8(rgba[1]), to_u8(rgba[2]), to_u8(rgba[3])])
}

/// Recursively emits a `<constellation>` under `transform`, guarding against
/// cycles, deep nesting, and instance blowup.
fn emit_constellation<'a>(
	scene: &'a Scene,
	builder: &mut Builder,
	id: &'a str,
	transform: Mat4,
	depth: usize,
	visiting: &mut HashSet<&'a str>,
) {
	if depth >= MAX_CONSTELLATION_DEPTH || builder.instances >= MAX_INSTANCES {
		builder.stats.skipped += 1;
		return;
	}
	if !visiting.insert(id) {
		builder.stats.skipped += 1;
		return;
	}
	builder.instances += 1;

	if let Some(instances) = scene.constellations.get(id) {
		for inst in instances {
			let next_xf = transform * inst.transform;
			if scene.constellations.contains_key(&inst.object_id) {
				emit_constellation(scene, builder, &inst.object_id, next_xf, depth + 1, visiting);
			} else if scene.objects.contains_key(&inst.object_id) {
				emit_object(scene, builder, &inst.object_id, next_xf);
			} else {
				builder.stats.skipped += 1;
			}
		}
	}

	visiting.remove(id);
}

/// Emits one `<object>` under `transform`.
fn emit_object(scene: &Scene, builder: &mut Builder, id: &str, transform: Mat4) {
	if builder.instances >= MAX_INSTANCES {
		builder.stats.skipped += 1;
		return;
	}
	builder.instances += 1;
	let Some(object) = scene.objects.get(id) else {
		builder.stats.skipped += 1;
		return;
	};
	for mesh in &object.meshes {
		for volume in &mesh.volumes {
			emit_volume(scene, builder, object.color, mesh, volume, transform);
		}
	}
}

/// Emits all triangles of one `<volume>` under `transform`.
fn emit_volume(
	scene: &Scene,
	builder: &mut Builder,
	obj_color: Option<Rgba8>,
	mesh: &AmfMesh,
	volume: &AmfVolume,
	transform: Mat4,
) {
	let vol_mat = volume
		.material_id
		.as_deref()
		.and_then(|mid| scene.materials.get(mid).map(|m| (mid, m)));
	let mat_rgba = vol_mat.and_then(|(_, m)| m.color.map(rgba_to_u8));
	let base_override = volume.color.or(obj_color);

	for tri in &volume.triangles {
		let (Some(v0), Some(v1), Some(v2)) =
			(mesh.vertices.get(tri.v[0]), mesh.vertices.get(tri.v[1]), mesh.vertices.get(tri.v[2]))
		else {
			builder.stats.skipped += 1;
			continue;
		};
		if tri.v[0] == tri.v[1] || tri.v[1] == tri.v[2] || tri.v[0] == tri.v[2] {
			builder.stats.skipped += 1;
			continue;
		}
		let corners = [
			clean_vec3(transform.transform_point3(v0.position)),
			clean_vec3(transform.transform_point3(v1.position)),
			clean_vec3(transform.transform_point3(v2.position)),
		];
		if degenerate(corners) {
			builder.stats.skipped += 1;
			continue;
		}

		let face_normal = clean_vec3(
			(corners[1] - corners[0])
				.cross(corners[2] - corners[0])
				.normalize_or_zero(),
		);
		let normals = [v0.normal, v1.normal, v2.normal].map(|n| {
			n.map_or(face_normal, |v| {
				let transformed = transform.transform_vector3(v).normalize_or_zero();
				if transformed.is_finite() && transformed != Vec3::ZERO {
					clean_vec3(transformed)
				} else {
					face_normal
				}
			})
		});

		let has_color_override = tri.color.is_some()
			|| base_override.is_some()
			|| v0.color.is_some()
			|| v1.color.is_some()
			|| v2.color.is_some();

		if has_color_override {
			let fallback = tri.color.or(base_override).or(mat_rgba).unwrap_or(WHITE);
			let colors = [
				v0.color.unwrap_or(fallback),
				v1.color.unwrap_or(fallback),
				v2.color.unwrap_or(fallback),
			];
			builder.triangle(corners, normals, colors, true, None);
		} else {
			let material = vol_mat.map(|(mid, mat)| builder.register_material(mid, mat));
			builder.triangle(corners, normals, [WHITE; 3], false, material);
		}
	}
}

/// Strips negative zeros so identical coordinates weld identically.
const fn clean_vec3(v: Vec3) -> Vec3 {
	Vec3::new(v.x + 0.0, v.y + 0.0, v.z + 0.0)
}

/// Whether `corners` contains any non-finite component or has zero area.
fn degenerate(corners: [Vec3; 3]) -> bool {
	if corners.iter().any(|c| !c.is_finite()) {
		return true;
	}
	let [a, b, c] = corners.map(DVec3::from);
	(b - a).cross(c - a) == DVec3::ZERO
}

/// Vertex weld key: `(position_bits, normal_bits, rgba)`.
type WeldKey = ([u32; 3], [u32; 3], [u8; 4]);

/// Welds vertices (by position, normal, color) and builds the output [`Mesh`].
struct Builder {
	/// Welded vertex positions in Y-up meters.
	positions: Vec<Vec3>,
	/// Per-vertex unit normals.
	normals:   Vec<Vec3>,
	/// Per-vertex colors when `colored` is true.
	colors:    Vec<Rgba8>,
	/// Whether any triangle uses per-vertex colors.
	colored:   bool,
	/// `(position_bits, normal_bits, rgba)` → vertex index.
	welds:     HashMap<WeldKey, u32>,
	/// Index groups by `(primitive, material)`.
	groups:    Groups,
	/// Registered AMF materials in first-use order.
	materials: Vec<Material>,
	/// AMF material `id` → index in `materials`.
	mat_map:   HashMap<String, usize>,
	/// Emitted counts and skips.
	stats:     Stats,
	/// Number of object/constellation visits.
	instances: usize,
}

impl Builder {
	/// Creates an empty builder.
	fn new() -> Self {
		Self {
			positions: Vec::new(),
			normals:   Vec::new(),
			colors:    Vec::new(),
			colored:   false,
			welds:     HashMap::default(),
			groups:    Groups::default(),
			materials: Vec::new(),
			mat_map:   HashMap::default(),
			stats:     Stats::default(),
			instances: 0,
		}
	}

	/// Registers `amf_mat` by its ID (once) and returns its [`Mesh::materials`]
	/// index.
	fn register_material(&mut self, id: &str, amf_mat: &AmfMaterial) -> usize {
		if let Some(&idx) = self.mat_map.get(id) {
			return idx;
		}
		let idx = self.materials.len();
		let mut mat = Material::defined(amf_mat.name.clone());
		if let Some([r, g, b, a]) = amf_mat.color {
			mat.diffuse = Some([r, g, b]);
			mat.opacity = a;
		}
		self.materials.push(mat);
		self.mat_map.insert(id.to_owned(), idx);
		idx
	}

	/// Enables per-vertex colors, backfilling prior vertices with opaque white.
	fn enable_colors(&mut self) {
		if !self.colored {
			self.colored = true;
			self.colors.resize(self.positions.len(), WHITE);
		}
	}

	/// Welds or appends one vertex with `(pos, normal, color)`.
	fn vertex(&mut self, pos: Vec3, normal: Vec3, color: Rgba8) -> Option<u32> {
		let key = (pos.to_array().map(f32::to_bits), normal.to_array().map(f32::to_bits), color.0);
		match self.welds.entry(key) {
			MapEntry::Occupied(e) => Some(*e.get()),
			MapEntry::Vacant(e) => {
				if self.positions.len() >= MAX_VERTICES {
					return None;
				}
				let at = u32::try_from(self.positions.len()).ok()?;
				e.insert(at);
				self.positions.push(pos);
				self.normals.push(normal);
				if self.colored {
					self.colors.push(color);
				}
				Some(at)
			},
		}
	}

	/// Emits one triangle.
	fn triangle(
		&mut self,
		corners: [Vec3; 3],
		normals: [Vec3; 3],
		colors: [Rgba8; 3],
		use_colors: bool,
		material: Option<usize>,
	) {
		if use_colors {
			self.enable_colors();
		}
		let mut indices = [0u32; 3];
		for (((slot, corner), normal), color) in
			indices.iter_mut().zip(corners).zip(normals).zip(colors)
		{
			let Some(at) = self.vertex(corner, normal, color) else {
				self.stats.skipped += 1;
				return;
			};
			*slot = at;
		}
		self
			.groups
			.target_unmapped(Primitive::Triangles, material)
			.extend(indices);
		self.stats.faces += 1;
		self.stats.triangles += 1;
	}

	/// Finalizes the built [`Mesh`].
	fn finish(self) -> Mesh {
		let (indices, parts) = self.groups.finish();
		let vertices = self.positions.len();
		Mesh {
			positions: self.positions,
			normals: self.normals,
			colors: self.colored.then_some(self.colors),
			indices,
			parts,
			materials: self.materials,
			stats: Stats { vertices, ..self.stats },
			..Mesh::default()
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_archive::zip::Builder as ZipBuilder;

	use super::*;
	use crate::{Files, Format};

	const SAMPLE_AMF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<amf unit="millimeter" version="1.1">
	<material id="1">
		<metadata type="name">Orange ABS</metadata>
		<color><r>1.0</r><g>0.5</g><b>0.0</b><a>1.0</a></color>
	</material>
	<object id="0">
		<mesh>
			<vertices>
				<vertex>
					<coordinates><x>0</x><y>0</y><z>0</z></coordinates>
					<normal><nx>0</nx><ny>0</ny><nz>1</nz></normal>
				</vertex>
				<vertex>
					<coordinates><x>10</x><y>0</y><z>0</z></coordinates>
					<normal><nx>0</nx><ny>0</ny><nz>1</nz></normal>
				</vertex>
				<vertex>
					<coordinates><x>0</x><y>10</y><z>0</z></coordinates>
					<normal><nx>0</nx><ny>0</ny><nz>1</nz></normal>
				</vertex>
				<vertex>
					<coordinates><x>10</x><y>10</y><z>0</z></coordinates>
					<color><r>0.0</r><g>0.0</g><b>1.0</b><a>1.0</a></color>
				</vertex>
			</vertices>
			<volume materialid="1">
				<triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle>
			</volume>
			<volume>
				<triangle><v1>1</v1><v2>3</v2><v3>2</v3></triangle>
			</volume>
		</mesh>
	</object>
</amf>"#;

	#[test]
	fn plain_xml_with_material_normals_and_vertex_colors() {
		let mesh =
			crate::parse(Format::Amf, SAMPLE_AMF.as_bytes(), Input::Complete, &Files::default())
				.unwrap();
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.skipped, 0);
		assert_eq!(mesh.materials.len(), 1);
		assert_eq!(mesh.materials[0].name, "Orange ABS");
		assert_eq!(mesh.materials[0].diffuse, Some([1.0, 0.5, 0.0]));
		let colors = mesh.colors.as_ref().expect("vertex colors");
		assert!(colors.contains(&Rgba8([0, 0, 255, 255])));
		for &n in &mesh.normals {
			assert!((n - Vec3::Y).length() < 1e-5, "expected +Y normal, got {n:?}");
		}
		let bounds = mesh.bounds().unwrap();
		assert!((bounds.max.x - 0.01).abs() < 1e-5);
		assert!((bounds.min.z + 0.01).abs() < 1e-5);
	}

	#[test]
	fn zip_compressed_amf() {
		let zip_bytes = ZipBuilder::new()
			.deflated("model.amf", SAMPLE_AMF.as_bytes())
			.finish(b"");
		let mesh = crate::parse(Format::Amf, &zip_bytes, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.materials.len(), 1);
		assert_eq!(mesh.materials[0].name, "Orange ABS");
	}

	#[test]
	fn constellation_instance_transforms() {
		let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<amf unit="meter">
	<object id="1">
		<mesh>
			<vertices>
				<vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
				<vertex><coordinates><x>1</x><y>0</y><z>0</z></coordinates></vertex>
				<vertex><coordinates><x>0</x><y>1</y><z>0</z></coordinates></vertex>
			</vertices>
			<volume>
				<triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle>
			</volume>
		</mesh>
	</object>
	<constellation id="c1">
		<instance objectid="1">
			<deltax>10</deltax>
		</instance>
		<instance objectid="1">
			<deltax>20</deltax>
			<rz>90</rz>
		</instance>
	</constellation>
</amf>"#;
		let mesh = parse(xml.as_bytes(), Input::Complete).unwrap();
		// Object 1 is referenced by constellation c1, so only the 2 instances
		// emit.
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.skipped, 0);
		let bounds = mesh.bounds().unwrap();
		// Instance 1: x in [10, 11];
		// Instance 2 rotated 90 deg around Z: (0,1)->(-1,0), +20 => [19, 20].
		assert!((bounds.min.x - 10.0).abs() < 1e-4, "min.x = {}", bounds.min.x);
		assert!((bounds.max.x - 20.0).abs() < 1e-4, "max.x = {}", bounds.max.x);
	}

	#[test]
	fn units_millimeter_meter_inch() {
		let make = |unit: &str| {
			let xml = format!(
				r#"<amf unit="{unit}"><object id="1"><mesh>
					<vertices>
						<vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>1</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>0</x><y>1</y><z>0</z></coordinates></vertex>
					</vertices>
					<volume><triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle></volume>
				</mesh></object></amf>"#
			);
			parse(xml.as_bytes(), Input::Complete)
				.unwrap()
				.bounds()
				.unwrap()
				.max
				.x
		};
		assert!((make("millimeter") - 0.001).abs() < 1e-6);
		assert!((make("meter") - 1.0).abs() < 1e-6);
		assert!((make("inch") - 0.0254).abs() < 1e-6);
	}

	#[test]
	fn cycle_and_out_of_bounds_are_safely_skipped() {
		let xml = r#"<amf unit="meter">
			<object id="1">
				<mesh>
					<vertices>
						<vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>1</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>0</x><y>1</y><z>0</z></coordinates></vertex>
					</vertices>
					<volume>
						<triangle><v1>0</v1><v2>1</v2><v3>42</v3></triangle>
						<triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle>
					</volume>
				</mesh>
			</object>
			<constellation id="c1">
				<instance objectid="c2"/>
				<instance objectid="1"/>
			</constellation>
			<constellation id="c2">
				<instance objectid="c1"/>
			</constellation>
		</amf>"#;
		// Even with c1 <-> c2 cyclic, parser never panics or loops.
		let _ = parse(xml.as_bytes(), Input::Complete).unwrap();

		let xml_rooted = r#"<amf unit="meter">
			<object id="1">
				<mesh>
					<vertices>
						<vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>1</x><y>0</y><z>0</z></coordinates></vertex>
						<vertex><coordinates><x>0</x><y>1</y><z>0</z></coordinates></vertex>
					</vertices>
					<volume>
						<triangle><v1>0</v1><v2>1</v2><v3>42</v3></triangle>
						<triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle>
					</volume>
				</mesh>
			</object>
			<constellation id="root">
				<instance objectid="loop"/>
				<instance objectid="1"/>
			</constellation>
			<constellation id="loop">
				<instance objectid="loop"/>
			</constellation>
		</amf>"#;
		let mesh = parse(xml_rooted.as_bytes(), Input::Complete).unwrap();
		assert_eq!(mesh.stats.triangles, 1);
		assert!(mesh.stats.skipped >= 2);
	}

	#[test]
	fn malformed_truncated_and_empty_amf() {
		assert!(matches!(parse(b"<amf><unclosed>", Input::Complete), Err(Error::Malformed(_))));
		assert!(
			parse(b"<amf><unclosed>", Input::Partial)
				.unwrap()
				.is_empty()
		);

		assert!(matches!(parse(b"<model/>", Input::Complete), Err(Error::Malformed(_))));

		let zip_bytes = ZipBuilder::new()
			.deflated("model.amf", SAMPLE_AMF.as_bytes())
			.finish(b"");
		let truncated = &zip_bytes[..zip_bytes.len() / 2];
		assert!(matches!(parse(truncated, Input::Complete), Err(Error::Malformed(_))));
		assert!(parse(truncated, Input::Partial).unwrap().is_empty());

		assert!(matches!(
			crate::parse(Format::Amf, b"<amf/>", Input::Complete, &Files::default()),
			Err(Error::Empty)
		));
	}
}
