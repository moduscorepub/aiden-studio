//! 3MF (3D Manufacturing Format) parser: ZIP packages containing XML meshes
//! (`_rels/.rels` → `3D/3dmodel.model`), base materials, color groups,
//! component hierarchies with 3×4 affine transforms, and unit scaling.
//!
//! 3MF is Z-up (build plate on XY, +Z up); coordinates are scaled to meters
//! according to `<model unit="...">` (default `"millimeter"`) and rotated into
//! Y-up model space (+Z → +Y, +Y → −Z). Triangles receive computed flat unit
//! normals, with mirrored transforms flipping winding so outward normals stay
//! outward.

use std::collections::hash_map::Entry as MapEntry;

use aiden_archive::{
	Limits, normalize_path,
	zip::{Archive, Entry},
};
use aiden_color::Rgba8;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{DVec3, Mat3, Mat4, Vec3, Vec4};
use aiden_xml::{Document, Node, ParsingOptions};

use crate::{
	Error, Input,
	mesh::{Groups, Material, Mesh, Primitive, Stats},
};

/// Maximum XML nodes allowed in a single `.model` part.
const MAX_XML_NODES: u32 = 4_000_000;
/// Maximum component nesting depth (guards against hostile recursion).
const MAX_COMPONENT_DEPTH: usize = 32;
/// Maximum object instances emitted (guards against DAG blowup).
const MAX_INSTANCES: usize = 65_536;
/// Maximum vertices emitted across the final mesh.
const MAX_VERTICES: usize = 1 << 24;
/// Maximum external submodel `.model` parts loaded via `p:path`.
const MAX_SUBMODELS: usize = 64;
/// Default vertex color when no per-vertex color applies.
const WHITE: Rgba8 = Rgba8([255; 4]);

/// Z-up to Y-up right-handed rotation (+Z → +Y, +Y → −Z).
const Z_UP_TO_Y_UP: Mat4 = Mat4::from_cols(
	Vec4::new(1.0, 0.0, 0.0, 0.0),
	Vec4::new(0.0, 0.0, -1.0, 0.0),
	Vec4::new(0.0, 1.0, 0.0, 0.0),
	Vec4::new(0.0, 0.0, 0.0, 1.0),
);

/// Parses a 3MF ZIP package `bytes` into a [`Mesh`].
///
/// A [`Input::Partial`] prefix whose ZIP directory has not arrived yet returns
/// an empty mesh; a complete corrupt or truncated package returns an error.
pub fn parse(bytes: &[u8], input: Input) -> Result<Mesh, Error> {
	let archive = match Archive::open_with_limits(bytes, Limits::DEFAULT) {
		Ok(archive) => archive,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(err) => return Err(err.into()),
	};
	let Some(root_path) = find_root_model(&archive) else {
		if input == Input::Partial {
			return Ok(Mesh::default());
		}
		return Err(Error::Malformed(String::from("3MF archive contains no .model entry")));
	};
	let root_model = load_model(&archive, &root_path)?;
	let root_scale = root_model.unit_scale;
	let has_build = root_model.has_build;
	let build_items = root_model.build_items.clone();
	let object_order = root_model.object_order.clone();

	let mut package = Package::new(&archive, root_path, root_model);
	let mut builder = Builder::new();
	builder.stats.skipped += package.models[0].skipped;
	let root_xf = Z_UP_TO_Y_UP * Mat4::from_scale(Vec3::splat(root_scale));
	let mut visiting = HashSet::default();

	if has_build {
		for item in &build_items {
			let target_model = if let Some(path) = &item.path {
				let Some(idx) = package.resolve_model(path, &mut builder.stats) else {
					builder.stats.skipped += 1;
					continue;
				};
				idx
			} else {
				0
			};
			let xf = root_xf * item.transform;
			emit_object(
				&mut package,
				&mut builder,
				target_model,
				item.object_id,
				xf,
				0,
				&mut visiting,
			);
		}
	} else {
		for &id in &object_order {
			emit_object(&mut package, &mut builder, 0, id, root_xf, 0, &mut visiting);
		}
	}

	Ok(builder.finish())
}

/// XML parser options used for 3MF `.rels` and `.model` parts.
const fn xml_options() -> ParsingOptions {
	ParsingOptions {
		allow_dtd:              false,
		allow_unbound_prefixes: true,
		nodes_limit:            MAX_XML_NODES,
	}
}

/// Locates the root `.model` entry inside `archive`: first via `_rels/.rels`
/// (`Type` ending in `/3dmodel`), then `3D/3dmodel.model`, then the first
/// `.model` entry in the archive.
fn find_root_model(archive: &Archive<'_>) -> Option<String> {
	if let Some(rels_entry) = archive.find("_rels/.rels")
		&& let Ok(rels_bytes) = archive.read_with_limits(rels_entry, Limits::DEFAULT)
		&& let Some(target) = root_target_from_rels(&rels_bytes)
		&& let Some(entry) = archive.find(&target)
	{
		return Some(entry.name.clone());
	}
	if let Some(entry) = archive.find("3D/3dmodel.model") {
		return Some(entry.name.clone());
	}
	archive
		.entries()
		.iter()
		.find(|entry| has_ext(&entry.name, "model"))
		.map(|entry| entry.name.clone())
}

/// Extracts the normalized target path of the 3MF `3dmodel` relationship from
/// `_rels/.rels` XML bytes.
fn root_target_from_rels(bytes: &[u8]) -> Option<String> {
	let text = utf8_text(bytes).ok()?;
	let doc = Document::parse_with_options(text, xml_options()).ok()?;
	for node in doc.descendants() {
		if !node.is_element() || !node.tag_name().name().eq_ignore_ascii_case("Relationship") {
			continue;
		}
		let rel_type = attr_ci(node, "Type")?.as_bytes();
		if rel_type.len() >= 8 && rel_type[rel_type.len() - 8..].eq_ignore_ascii_case(b"/3dmodel") {
			let target = attr_ci(node, "Target")?;
			let normalized = normalize_path(target);
			if !normalized.is_empty() {
				return Some(normalized);
			}
		}
	}
	None
}

/// Whether `name` ends with `.{ext}` (ASCII case-insensitive).
fn has_ext(name: &str, ext: &str) -> bool {
	name
		.rsplit_once('.')
		.is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
}

/// Decodes UTF-8 XML bytes, stripping an optional UTF-8 BOM.
fn utf8_text(bytes: &[u8]) -> Result<&str, Error> {
	let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	std::str::from_utf8(bytes).map_err(|err| Error::Malformed(err.to_string()))
}

/// Reads an attribute by ASCII case-insensitive local name.
fn attr_ci<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
	node
		.attributes()
		.find(|a| a.name().eq_ignore_ascii_case(name))
		.map(|a| a.value())
}

/// Scale factor from 3MF `<model unit="...">` to meters.
fn unit_scale(unit: Option<&str>) -> f32 {
	match unit.map(str::trim) {
		Some(u) if u.eq_ignore_ascii_case("micron") => 1e-6,
		Some(u) if u.eq_ignore_ascii_case("centimeter") => 1e-2,
		Some(u) if u.eq_ignore_ascii_case("inch") => 0.0254,
		Some(u) if u.eq_ignore_ascii_case("foot") => 0.3048,
		Some(u) if u.eq_ignore_ascii_case("meter") => 1.0,
		_ => 1e-3,
	}
}

/// Parses a 3MF 3×4 affine transform string:
/// `m00 m01 m02 m10 m11 m12 m20 m21 m22 m30 m31 m32`.
fn parse_transform(text: &str) -> Option<Mat4> {
	let mut values = [0.0f32; 12];
	let mut count = 0usize;
	for token in text.split_ascii_whitespace() {
		if count >= 12 {
			return None;
		}
		let v: f32 = token.parse().ok()?;
		if !v.is_finite() {
			return None;
		}
		values[count] = v;
		count += 1;
	}
	if count != 12 {
		return None;
	}
	Some(Mat4::from_cols(
		Vec4::new(values[0], values[1], values[2], 0.0),
		Vec4::new(values[3], values[4], values[5], 0.0),
		Vec4::new(values[6], values[7], values[8], 0.0),
		Vec4::new(values[9], values[10], values[11], 1.0),
	))
}

/// A parsed `<base>` entry inside `<basematerials>`.
struct BaseMaterial {
	/// Display name (or synthetic fallback).
	name:  String,
	/// Straight sRGB RGBA8 color from `displaycolor`.
	color: Rgba8,
}

/// A 3MF property resource referenced by `pid`.
enum PropertyGroup {
	/// `<basematerials>` group of named base materials.
	BaseMaterials(Vec<BaseMaterial>),
	/// `<m:colorgroup>` list of sRGB RGBA8 colors.
	ColorGroup(Vec<Rgba8>),
}

/// A parsed `<triangle>` inside `<mesh><triangles>`.
#[derive(Clone, Copy)]
struct Tri {
	/// Vertex indices into the owning `<mesh>`'s `<vertices>`.
	v:   [usize; 3],
	/// Optional property resource override.
	pid: Option<u32>,
	/// Optional corner property indices.
	p1:  Option<usize>,
	/// Optional second corner property index.
	p2:  Option<usize>,
	/// Optional third corner property index.
	p3:  Option<usize>,
}

/// A parsed `<mesh>` inside `<object>`.
struct ObjectMesh {
	/// Vertices in object-local coordinates (`NaN` for malformed `<vertex>`).
	vertices:  Vec<Vec3>,
	/// Triangles referencing `vertices`.
	triangles: Vec<Tri>,
}

/// A parsed `<component>` inside `<object><components>`.
#[derive(Clone)]
struct ComponentRef {
	/// Referenced `<object id="...">`.
	object_id: u32,
	/// Local affine transform.
	transform: Mat4,
	/// Optional external `.model` path (3MF Production Extension `p:path`).
	path:      Option<String>,
}

/// A parsed `<object>` inside `<resources>`.
struct ModelObject {
	/// Default property resource ID for triangles in this object.
	pid:        Option<u32>,
	/// Default property index for triangles in this object.
	pindex:     Option<usize>,
	/// Optional triangle mesh.
	mesh:       Option<ObjectMesh>,
	/// Optional component references.
	components: Vec<ComponentRef>,
}

/// A parsed `<item>` inside `<build>`.
#[derive(Clone)]
struct BuildItem {
	/// Referenced `<object id="...">`.
	object_id: u32,
	/// Placement affine transform.
	transform: Mat4,
	/// Optional external `.model` path (3MF Production Extension `p:path`).
	path:      Option<String>,
}

/// A single parsed `.model` XML part inside the 3MF package.
struct ModelFile {
	/// Scale factor from model units to meters.
	unit_scale:   f32,
	/// Property resources (`<basematerials>`, `<colorgroup>`) keyed by `id`.
	properties:   HashMap<u32, PropertyGroup>,
	/// Objects keyed by `id`.
	objects:      HashMap<u32, ModelObject>,
	/// Object IDs in document order (used when `<build>` is absent).
	object_order: Vec<u32>,
	/// Whether a `<build>` element was present in the document.
	has_build:    bool,
	/// Items listed inside `<build>`.
	build_items:  Vec<BuildItem>,
	/// Malformed records skipped while parsing this `.model` XML.
	skipped:      usize,
}

/// Opened 3MF archive plus cached parsed `.model` parts.
struct Package<'a, 'b> {
	/// Underlying ZIP archive.
	archive:     &'a Archive<'b>,
	/// Loaded `.model` parts (index 0 is the root model).
	models:      Vec<ModelFile>,
	/// Normalized archive path → index in `models` (`None` = failed to load).
	model_index: HashMap<String, Option<usize>>,
}

impl<'a, 'b> Package<'a, 'b> {
	/// Creates a package cache seeded with the root model at index 0.
	fn new(archive: &'a Archive<'b>, root_path: String, root_model: ModelFile) -> Self {
		let mut model_index = HashMap::default();
		model_index.insert(normalize_path(&root_path), Some(0));
		Self { archive, models: vec![root_model], model_index }
	}

	/// Resolves and caches an external `.model` part by path (Production
	/// Extension `p:path`).
	fn resolve_model(&mut self, path: &str, stats: &mut Stats) -> Option<usize> {
		let normalized = normalize_path(path);
		if let Some(&cached) = self.model_index.get(&normalized) {
			return cached;
		}
		if self.models.len() >= MAX_SUBMODELS {
			self.model_index.insert(normalized, None);
			return None;
		}
		if let Ok(model) = load_model(self.archive, &normalized) {
			stats.skipped += model.skipped;
			let idx = self.models.len();
			self.models.push(model);
			self.model_index.insert(normalized, Some(idx));
			Some(idx)
		} else {
			self.model_index.insert(normalized, None);
			None
		}
	}
}

/// Reads and parses the `.model` entry at `path` inside `archive`.
fn load_model(archive: &Archive<'_>, path: &str) -> Result<ModelFile, Error> {
	let entry: &Entry = archive
		.find(path)
		.ok_or_else(|| Error::Malformed(format!("missing 3MF model entry: {path}")))?;
	let bytes = archive.read_with_limits(entry, Limits::DEFAULT)?;
	let text = utf8_text(&bytes)?;
	let doc = Document::parse_with_options(text, xml_options())
		.map_err(|err| Error::Malformed(err.to_string()))?;
	let root = doc.root_element();
	if !root.tag_name().name().eq_ignore_ascii_case("model") {
		return Err(Error::Malformed(String::from("3MF root element is not <model>")));
	}

	let scale = unit_scale(root.attribute("unit"));
	let mut properties = HashMap::default();
	let mut objects = HashMap::default();
	let mut object_order = Vec::new();
	let mut has_build = false;
	let mut build_items = Vec::new();
	let mut skipped = 0usize;

	for child in root.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("resources") {
			parse_resources(child, &mut properties, &mut objects, &mut object_order, &mut skipped);
		} else if tag.eq_ignore_ascii_case("build") {
			has_build = true;
			parse_build(child, &mut build_items, &mut skipped);
		}
	}

	Ok(ModelFile {
		unit_scale: scale,
		properties,
		objects,
		object_order,
		has_build,
		build_items,
		skipped,
	})
}

/// Parses `<resources>`: `<basematerials>`, `<colorgroup>`, and `<object>`.
fn parse_resources(
	resources: Node<'_, '_>,
	properties: &mut HashMap<u32, PropertyGroup>,
	objects: &mut HashMap<u32, ModelObject>,
	object_order: &mut Vec<u32>,
	skipped: &mut usize,
) {
	for node in resources.children().filter(Node::is_element) {
		let tag = node.tag_name().name();
		if tag.eq_ignore_ascii_case("basematerials") {
			let Some(id) = node
				.attribute("id")
				.and_then(|s| s.trim().parse::<u32>().ok())
			else {
				*skipped += 1;
				continue;
			};
			let mut bases = Vec::new();
			for base in node.children().filter(Node::is_element) {
				if !base.tag_name().name().eq_ignore_ascii_case("base") {
					continue;
				}
				let idx = bases.len();
				let name = base
					.attribute("name")
					.map(str::trim)
					.filter(|s| !s.is_empty())
					.map_or_else(|| format!("base_{idx}"), str::to_owned);
				let color = base
					.attribute("displaycolor")
					.and_then(|s| Rgba8::parse_hex(s.trim()))
					.unwrap_or(WHITE);
				bases.push(BaseMaterial { name, color });
			}
			properties.insert(id, PropertyGroup::BaseMaterials(bases));
		} else if tag.eq_ignore_ascii_case("colorgroup") {
			let Some(id) = node
				.attribute("id")
				.and_then(|s| s.trim().parse::<u32>().ok())
			else {
				*skipped += 1;
				continue;
			};
			let mut colors = Vec::new();
			for color_node in node.children().filter(Node::is_element) {
				if !color_node.tag_name().name().eq_ignore_ascii_case("color") {
					continue;
				}
				let color = color_node
					.attribute("color")
					.and_then(|s| Rgba8::parse_hex(s.trim()))
					.unwrap_or(WHITE);
				colors.push(color);
			}
			properties.insert(id, PropertyGroup::ColorGroup(colors));
		} else if tag.eq_ignore_ascii_case("object") {
			let Some(id) = node
				.attribute("id")
				.and_then(|s| s.trim().parse::<u32>().ok())
			else {
				*skipped += 1;
				continue;
			};
			let object = parse_object(node, skipped);
			match objects.entry(id) {
				MapEntry::Vacant(slot) => {
					slot.insert(object);
					object_order.push(id);
				},
				MapEntry::Occupied(mut slot) => {
					slot.insert(object);
				},
			}
		}
	}
}

/// Parses one `<object>` element: its optional `<mesh>` and `<components>`.
fn parse_object(node: Node<'_, '_>, skipped: &mut usize) -> ModelObject {
	let pid = node
		.attribute("pid")
		.and_then(|s| s.trim().parse::<u32>().ok());
	let pindex = node
		.attribute("pindex")
		.and_then(|s| s.trim().parse::<usize>().ok());
	let mut mesh = None;
	let mut components = Vec::new();

	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("mesh") {
			mesh = Some(parse_mesh(child, skipped));
		} else if tag.eq_ignore_ascii_case("components") {
			for comp in child.children().filter(Node::is_element) {
				if !comp.tag_name().name().eq_ignore_ascii_case("component") {
					continue;
				}
				let Some(object_id) = comp
					.attribute("objectid")
					.and_then(|s| s.trim().parse::<u32>().ok())
				else {
					*skipped += 1;
					continue;
				};
				let transform = match comp.attribute("transform") {
					Some(raw) => parse_transform(raw).unwrap_or_else(|| {
						*skipped += 1;
						Mat4::IDENTITY
					}),
					None => Mat4::IDENTITY,
				};
				let path = attr_ci(comp, "path").map(str::to_owned);
				components.push(ComponentRef { object_id, transform, path });
			}
		}
	}

	ModelObject { pid, pindex, mesh, components }
}

/// Parses `<mesh>`: `<vertices>` and `<triangles>`.
fn parse_mesh(node: Node<'_, '_>, skipped: &mut usize) -> ObjectMesh {
	let mut vertices = Vec::new();
	let mut triangles = Vec::new();

	for child in node.children().filter(Node::is_element) {
		let tag = child.tag_name().name();
		if tag.eq_ignore_ascii_case("vertices") {
			for v in child.children().filter(Node::is_element) {
				if !v.tag_name().name().eq_ignore_ascii_case("vertex") {
					continue;
				}
				let x = v.attribute("x").and_then(|s| s.trim().parse::<f32>().ok());
				let y = v.attribute("y").and_then(|s| s.trim().parse::<f32>().ok());
				let z = v.attribute("z").and_then(|s| s.trim().parse::<f32>().ok());
				if let (Some(x), Some(y), Some(z)) = (x, y, z) {
					vertices.push(Vec3::new(x, y, z));
				} else {
					// Push a sentinel NaN so subsequent vertex indices remain
					// aligned.
					vertices.push(Vec3::NAN);
					*skipped += 1;
				}
			}
		} else if tag.eq_ignore_ascii_case("triangles") {
			for t in child.children().filter(Node::is_element) {
				if !t.tag_name().name().eq_ignore_ascii_case("triangle") {
					continue;
				}
				let v1 = t
					.attribute("v1")
					.and_then(|s| s.trim().parse::<usize>().ok());
				let v2 = t
					.attribute("v2")
					.and_then(|s| s.trim().parse::<usize>().ok());
				let v3 = t
					.attribute("v3")
					.and_then(|s| s.trim().parse::<usize>().ok());
				let (Some(v1), Some(v2), Some(v3)) = (v1, v2, v3) else {
					*skipped += 1;
					continue;
				};
				let pid = t
					.attribute("pid")
					.and_then(|s| s.trim().parse::<u32>().ok());
				let p1 = t
					.attribute("p1")
					.and_then(|s| s.trim().parse::<usize>().ok());
				let p2 = t
					.attribute("p2")
					.and_then(|s| s.trim().parse::<usize>().ok());
				let p3 = t
					.attribute("p3")
					.and_then(|s| s.trim().parse::<usize>().ok());
				triangles.push(Tri { v: [v1, v2, v3], pid, p1, p2, p3 });
			}
		}
	}

	ObjectMesh { vertices, triangles }
}

/// Parses `<build>` items.
fn parse_build(node: Node<'_, '_>, items: &mut Vec<BuildItem>, skipped: &mut usize) {
	for item in node.children().filter(Node::is_element) {
		if !item.tag_name().name().eq_ignore_ascii_case("item") {
			continue;
		}
		let Some(object_id) = item
			.attribute("objectid")
			.and_then(|s| s.trim().parse::<u32>().ok())
		else {
			*skipped += 1;
			continue;
		};
		let transform = match item.attribute("transform") {
			Some(raw) => parse_transform(raw).unwrap_or_else(|| {
				*skipped += 1;
				Mat4::IDENTITY
			}),
			None => Mat4::IDENTITY,
		};
		let path = attr_ci(item, "path").map(str::to_owned);
		items.push(BuildItem { object_id, transform, path });
	}
}

/// Recursively emits an object (its mesh and any referenced components) under
/// `transform`, guarding against cycles, deep nesting, and instance blowup.
fn emit_object(
	package: &mut Package<'_, '_>,
	builder: &mut Builder,
	model_idx: usize,
	object_id: u32,
	transform: Mat4,
	depth: usize,
	visiting: &mut HashSet<(usize, u32)>,
) {
	if depth >= MAX_COMPONENT_DEPTH || builder.instances >= MAX_INSTANCES {
		builder.stats.skipped += 1;
		return;
	}
	if !visiting.insert((model_idx, object_id)) {
		builder.stats.skipped += 1;
		return;
	}
	builder.instances += 1;

	let components = {
		let model = &package.models[model_idx];
		let Some(object) = model.objects.get(&object_id) else {
			builder.stats.skipped += 1;
			visiting.remove(&(model_idx, object_id));
			return;
		};
		if let Some(mesh) = &object.mesh {
			emit_mesh(builder, model, model_idx, object.pid, object.pindex, mesh, transform);
		}
		object.components.clone()
	};

	for comp in &components {
		let child_model = if let Some(path) = &comp.path {
			let Some(idx) = package.resolve_model(path, &mut builder.stats) else {
				builder.stats.skipped += 1;
				continue;
			};
			idx
		} else {
			model_idx
		};
		emit_object(
			package,
			builder,
			child_model,
			comp.object_id,
			transform * comp.transform,
			depth + 1,
			visiting,
		);
	}

	visiting.remove(&(model_idx, object_id));
}

/// Emits all valid triangles of `mesh` under `transform`.
fn emit_mesh(
	builder: &mut Builder,
	model: &ModelFile,
	model_idx: usize,
	obj_pid: Option<u32>,
	obj_pindex: Option<usize>,
	mesh: &ObjectMesh,
	transform: Mat4,
) {
	let mirrored = Mat3::from_mat4(transform).determinant() < 0.0;
	for tri in &mesh.triangles {
		let (Some(&p0), Some(&p1), Some(&p2)) =
			(mesh.vertices.get(tri.v[0]), mesh.vertices.get(tri.v[1]), mesh.vertices.get(tri.v[2]))
		else {
			builder.stats.skipped += 1;
			continue;
		};
		if tri.v[0] == tri.v[1] || tri.v[1] == tri.v[2] || tri.v[0] == tri.v[2] {
			builder.stats.skipped += 1;
			continue;
		}
		let mut corners = [
			clean_vec3(transform.transform_point3(p0)),
			clean_vec3(transform.transform_point3(p1)),
			clean_vec3(transform.transform_point3(p2)),
		];
		let (material, mut colors, use_colors) =
			builder.resolve_triangle_style(model, model_idx, obj_pid, obj_pindex, tri);
		if mirrored {
			corners.swap(1, 2);
			colors.swap(1, 2);
		}
		builder.triangle(corners, colors, use_colors, material);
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

/// Converts straight sRGB `Rgba8` into a defined `Material` named `name`.
fn material_from_base(name: String, color: Rgba8) -> Material {
	let [r, g, b, a] = color.0;
	let mut mat = Material::defined(name);
	mat.diffuse = Some([f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0]);
	mat.opacity = f32::from(a) / 255.0;
	mat
}

/// Vertex weld key: `(position_bits, normal_bits, rgba)`.
type WeldKey = ([u32; 3], [u32; 3], [u8; 4]);

/// Welds vertices (by position, normal, color) and assembles the output
/// [`Mesh`].
struct Builder {
	/// Welded vertex positions in Y-up meters.
	positions:    Vec<Vec3>,
	/// Per-vertex flat unit normals.
	normals:      Vec<Vec3>,
	/// Per-vertex colors when `colored` is true.
	colors:       Vec<Rgba8>,
	/// Whether any triangle requested per-vertex colors.
	colored:      bool,
	/// `(position_bits, normal_bits, rgba)` → vertex index.
	welds:        HashMap<WeldKey, u32>,
	/// Index groups by `(primitive, material)`.
	groups:       Groups,
	/// Registered base materials in first-use order.
	materials:    Vec<Material>,
	/// `(model_idx, resource_id, base_idx)` → index into `materials`.
	base_mat_map: HashMap<(usize, u32, usize), usize>,
	/// Emitted counts and skips.
	stats:        Stats,
	/// Number of object instances visited.
	instances:    usize,
}

impl Builder {
	/// Creates an empty mesh builder.
	fn new() -> Self {
		Self {
			positions:    Vec::new(),
			normals:      Vec::new(),
			colors:       Vec::new(),
			colored:      false,
			welds:        HashMap::default(),
			groups:       Groups::default(),
			materials:    Vec::new(),
			base_mat_map: HashMap::default(),
			stats:        Stats::default(),
			instances:    0,
		}
	}

	/// Resolves the `(material, corner_colors, use_vertex_colors)` of `tri`.
	fn resolve_triangle_style(
		&mut self,
		model: &ModelFile,
		model_idx: usize,
		obj_pid: Option<u32>,
		obj_pindex: Option<usize>,
		tri: &Tri,
	) -> (Option<usize>, [Rgba8; 3], bool) {
		let Some(pid) = tri.pid.or(obj_pid) else {
			return (None, [WHITE; 3], false);
		};
		let p1 = tri
			.p1
			.or_else(|| if tri.pid.is_none() { obj_pindex } else { None })
			.unwrap_or(0);
		let p2 = tri.p2.unwrap_or(p1);
		let p3 = tri.p3.unwrap_or(p1);
		let Some(group) = model.properties.get(&pid) else {
			return (None, [WHITE; 3], false);
		};
		match group {
			PropertyGroup::BaseMaterials(bases) => {
				if p1 == p2 && p2 == p3 {
					let Some(base) = bases.get(p1) else {
						return (None, [WHITE; 3], false);
					};
					let key = (model_idx, pid, p1);
					let mat_idx = *self.base_mat_map.entry(key).or_insert_with(|| {
						let idx = self.materials.len();
						self
							.materials
							.push(material_from_base(base.name.clone(), base.color));
						idx
					});
					(Some(mat_idx), [WHITE; 3], false)
				} else {
					let c1 = bases.get(p1).map_or(WHITE, |b| b.color);
					let c2 = bases.get(p2).map_or(WHITE, |b| b.color);
					let c3 = bases.get(p3).map_or(WHITE, |b| b.color);
					(None, [c1, c2, c3], true)
				}
			},
			PropertyGroup::ColorGroup(colors) => {
				let c1 = colors.get(p1).copied().unwrap_or(WHITE);
				let c2 = colors.get(p2).copied().unwrap_or(WHITE);
				let c3 = colors.get(p3).copied().unwrap_or(WHITE);
				(None, [c1, c2, c3], true)
			},
		}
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

	/// Emits one triangle with computed flat normal.
	fn triangle(
		&mut self,
		corners: [Vec3; 3],
		colors: [Rgba8; 3],
		use_colors: bool,
		material: Option<usize>,
	) {
		if degenerate(corners) {
			self.stats.skipped += 1;
			return;
		}
		if use_colors {
			self.enable_colors();
		}
		let face_normal = (corners[1] - corners[0])
			.cross(corners[2] - corners[0])
			.normalize_or_zero();
		let normal = clean_vec3(face_normal);
		let mut indices = [0u32; 3];
		for ((slot, corner), color) in indices.iter_mut().zip(corners).zip(colors) {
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

	const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
	<Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#;

	fn pack_3mf(model_xml: &str) -> Vec<u8> {
		ZipBuilder::new()
			.stored("_rels/.rels", RELS.as_bytes())
			.deflated("3D/3dmodel.model", model_xml.as_bytes())
			.finish(b"")
	}

	#[test]
	fn basic_mesh_with_rels_and_basematerials() {
		let model = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
	<resources>
		<basematerials id="1">
			<base name="Red PLA" displaycolor="#FF0000"/>
			<base name="Blue Glass" displaycolor="#0080FF80"/>
		</basematerials>
		<object id="2" type="model" pid="1" pindex="0">
			<mesh>
				<vertices>
					<vertex x="0" y="0" z="0"/>
					<vertex x="10" y="0" z="0"/>
					<vertex x="10" y="10" z="0"/>
					<vertex x="0" y="10" z="0"/>
				</vertices>
				<triangles>
					<triangle v1="0" v2="1" v3="2"/>
					<triangle v1="0" v2="2" v3="3" pid="1" p1="1"/>
				</triangles>
			</mesh>
		</object>
	</resources>
	<build>
		<item objectid="2"/>
	</build>
</model>"##;
		let bytes = pack_3mf(model);
		let mesh = crate::parse(Format::ThreeMf, &bytes, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.skipped, 0);
		assert_eq!(mesh.materials.len(), 2);
		assert_eq!(mesh.materials[0].name, "Red PLA");
		assert_eq!(mesh.materials[0].diffuse, Some([1.0, 0.0, 0.0]));
		assert!((mesh.materials[0].opacity - 1.0).abs() < 1e-5);
		assert_eq!(mesh.materials[1].name, "Blue Glass");
		assert!((mesh.materials[1].opacity - (128.0 / 255.0)).abs() < 1e-3);
		assert_eq!(mesh.normals.len(), mesh.positions.len());
		// +Z normal in 3MF rotates to +Y in Y-up model space.
		for &n in &mesh.normals {
			assert!((n - Vec3::Y).length() < 1e-5, "expected +Y normal, got {n:?}");
		}
		let bounds = mesh.bounds().unwrap();
		assert!((bounds.max.x - 0.01).abs() < 1e-5);
		assert!((bounds.min.z + 0.01).abs() < 1e-5);
	}

	#[test]
	fn colorgroup_per_vertex_colors() {
		let model = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="meter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
	xmlns:m="http://schemas.microsoft.com/3dmanufacturing/material/2015/02">
	<resources>
		<m:colorgroup id="5">
			<m:color color="#FF0000"/>
			<m:color color="#00FF00"/>
			<m:color color="#0000FF"/>
		</m:colorgroup>
		<object id="1" type="model">
			<mesh>
				<vertices>
					<vertex x="0" y="0" z="0"/>
					<vertex x="1" y="0" z="0"/>
					<vertex x="0" y="1" z="0"/>
				</vertices>
				<triangles>
					<triangle v1="0" v2="1" v3="2" pid="5" p1="0" p2="1" p3="2"/>
				</triangles>
			</mesh>
		</object>
	</resources>
	<build>
		<item objectid="1"/>
	</build>
</model>"##;
		let bytes = pack_3mf(model);
		let mesh = parse(&bytes, Input::Complete).unwrap();
		assert_eq!(mesh.stats.triangles, 1);
		let colors = mesh.colors.as_ref().expect("per-vertex colors");
		assert_eq!(colors.len(), 3);
		assert!(colors.contains(&Rgba8([255, 0, 0, 255])));
		assert!(colors.contains(&Rgba8([0, 255, 0, 255])));
		assert!(colors.contains(&Rgba8([0, 0, 255, 255])));
	}

	#[test]
	fn components_and_build_affine_transforms() {
		let model = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="meter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
	<resources>
		<object id="1" type="model">
			<mesh>
				<vertices>
					<vertex x="0" y="0" z="0"/>
					<vertex x="1" y="0" z="0"/>
					<vertex x="0" y="1" z="0"/>
				</vertices>
				<triangles>
					<triangle v1="0" v2="1" v3="2"/>
				</triangles>
			</mesh>
		</object>
		<object id="2" type="model">
			<components>
				<component objectid="1"/>
				<component objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/>
			</components>
		</object>
	</resources>
	<build>
		<item objectid="2" transform="2 0 0 0 2 0 0 0 2 10 0 0"/>
	</build>
</model>"#;
		let bytes = pack_3mf(model);
		let mesh = parse(&bytes, Input::Complete).unwrap();
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.skipped, 0);
		// Component 1: x in [0, 1] -> scaled *2 +10 => [10, 12]
		// Component 2: x in [5, 6] -> scaled *2 +10 => [20, 22]
		let bounds = mesh.bounds().unwrap();
		assert!((bounds.min.x - 10.0).abs() < 1e-4, "min.x = {}", bounds.min.x);
		assert!((bounds.max.x - 22.0).abs() < 1e-4, "max.x = {}", bounds.max.x);
	}

	#[test]
	fn units_millimeter_meter_inch() {
		let make = |unit: &str| {
			let xml = format!(
				r#"<model unit="{unit}"><resources><object id="1"><mesh>
					<vertices>
						<vertex x="0" y="0" z="0"/>
						<vertex x="1" y="0" z="0"/>
						<vertex x="0" y="1" z="0"/>
					</vertices>
					<triangles><triangle v1="0" v2="1" v3="2"/></triangles>
				</mesh></object></resources><build><item objectid="1"/></build></model>"#
			);
			let bytes = pack_3mf(&xml);
			parse(&bytes, Input::Complete)
				.unwrap()
				.bounds()
				.unwrap()
				.max
				.x
		};
		let mm = make("millimeter");
		let m = make("meter");
		let inch = make("inch");
		assert!((mm - 0.001).abs() < 1e-6);
		assert!((m - 1.0).abs() < 1e-6);
		assert!((inch - 0.0254).abs() < 1e-6);
	}

	#[test]
	fn component_cycle_and_bad_indices_do_not_panic() {
		let model = r#"<model unit="meter">
			<resources>
				<object id="1"><components><component objectid="2"/></components></object>
				<object id="2"><components><component objectid="1"/></components></object>
				<object id="3"><mesh>
					<vertices>
						<vertex x="0" y="0" z="0"/>
						<vertex x="1" y="0" z="0"/>
						<vertex x="0" y="1" z="0"/>
					</vertices>
					<triangles>
						<triangle v1="0" v2="1" v3="99"/>
						<triangle v1="0" v2="1" v3="2"/>
					</triangles>
				</mesh></object>
			</resources>
			<build>
				<item objectid="1"/>
				<item objectid="3"/>
			</build>
		</model>"#;
		let bytes = pack_3mf(model);
		let mesh = parse(&bytes, Input::Complete).unwrap();
		assert_eq!(mesh.stats.triangles, 1);
		assert!(mesh.stats.skipped >= 2);
	}

	#[test]
	fn truncated_invalid_zip_and_empty_model_errors() {
		let valid = pack_3mf(
			r#"<model><resources><object id="1"><mesh>
				<vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices>
				<triangles><triangle v1="0" v2="1" v3="2"/></triangles>
			</mesh></object></resources><build><item objectid="1"/></build></model>"#,
		);
		let truncated = &valid[..valid.len() / 2];
		assert!(matches!(parse(truncated, Input::Complete), Err(Error::Malformed(_))));
		assert!(parse(truncated, Input::Partial).unwrap().is_empty());

		assert!(matches!(parse(b"not a zip archive", Input::Complete), Err(Error::Malformed(_))));

		let no_model = ZipBuilder::new().stored("readme.txt", b"hello").finish(b"");
		assert!(matches!(parse(&no_model, Input::Complete), Err(Error::Malformed(_))));

		let empty = pack_3mf("<model><resources/><build/></model>");
		assert!(matches!(
			crate::parse(Format::ThreeMf, &empty, Input::Complete, &Files::default()),
			Err(Error::Empty)
		));
	}

	#[test]
	fn fallback_without_rels_and_mirrored_transform() {
		let model = r#"<model unit="meter">
			<resources>
				<object id="1">
					<mesh>
						<vertices>
							<vertex x="0" y="0" z="0"/>
							<vertex x="1" y="0" z="0"/>
							<vertex x="0" y="1" z="0"/>
						</vertices>
						<triangles>
							<triangle v1="0" v2="1" v3="2"/>
						</triangles>
					</mesh>
				</object>
			</resources>
			<build>
				<item objectid="1" transform="-1 0 0 0 1 0 0 0 1 0 0 0"/>
			</build>
		</model>"#;
		let bytes = ZipBuilder::new()
			.deflated("3D/3dmodel.model", model.as_bytes())
			.finish(b"");
		let mesh = parse(&bytes, Input::Complete).unwrap();
		assert_eq!(mesh.stats.triangles, 1);
		// Winding flipped under negative determinant, so normal remains +Y.
		for &n in &mesh.normals {
			assert!((n - Vec3::Y).length() < 1e-5, "expected +Y normal, got {n:?}");
		}
	}
}
