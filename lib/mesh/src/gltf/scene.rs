//! The scene graph baked into one [`Mesh`]: the default scene's nodes
//! (scene 0 without one, every root node without scenes, every mesh at the
//! origin without nodes), their transforms (matrix or TRS) composed down the
//! hierarchy, meshes placed once per node and per `EXT_mesh_gpu_instancing`
//! instance, morph targets at the node's (else the mesh's) weights, skins at
//! the stored pose, and the first camera as the viewpoint.

use std::rc::Rc;

use aiden_color::{Rgba8, linear_to_srgb};
use aiden_hash::HashMap;
use aiden_math::{DMat3, DMat4, DQuat, DVec3, Quat, Vec2, Vec3, Vec4};

use super::{
	data::{Data, Values},
	draco::Decoded,
	json::{self, Root},
	material::Materials,
};
use crate::{Bounds, Mesh, Primitive, Viewpoint, mesh::Groups};

/// Most vertices the expanded scene may have: node and GPU instancing
/// multiply a mesh's vertices, and a scene past this would not draw.
const MAX_VERTICES: usize = 1 << 26;

/// Field of view of the perspective standing in for an orthographic
/// camera, radians.
const ORTHOGRAPHIC_FOV: f32 = 0.5;

/// Coordinates beyond which positions are rebased onto [`Mesh::origin`].
const FAR: f64 = 65536.0;

/// A primitive's vertex data in mesh space, read once and placed per
/// instance.
struct Geometry {
	/// How the indices are assembled.
	primitive: Primitive,
	/// Assembled, in-range indices (triangles, segments or points).
	indices:   Vec<u32>,
	/// Vertex count.
	count:     usize,
	/// `POSITION`.
	positions: Values,
	/// `NORMAL`; None: flat shading.
	normals:   Option<Values>,
	/// `TANGENT`.
	tangents:  Option<Values>,
	/// `TEXCOORD_0` and `TEXCOORD_1`, top-left origin.
	uvs:       [Option<Values>; 2],
	/// `COLOR_0`, linear.
	colors:    Option<Values>,
	/// `JOINTS_n` with `WEIGHTS_n`, per set.
	skin:      Vec<(Values, Values)>,
	/// Morph targets.
	targets:   Vec<Target>,
	/// The glTF material.
	material:  Option<usize>,
}

/// A morph target's displacements.
#[derive(Default)]
struct Target {
	/// Position offsets.
	positions: Option<Values>,
	/// Normal offsets.
	normals:   Option<Values>,
	/// Tangent xyz offsets.
	tangents:  Option<Values>,
	/// Texture coordinate offsets.
	uvs:       [Option<Values>; 2],
	/// Color offsets.
	colors:    Option<Values>,
}

/// Where an instance's vertices go.
enum Place<'p> {
	/// One transform for all of them.
	Rigid(DMat4),
	/// Blended joint matrices per vertex, after the instance's own `local`
	/// transform; `fallback` places vertices without joint weights.
	Skinned {
		/// World × inverse bind matrix per joint.
		joints:   &'p [DMat4],
		/// The GPU instance's transform.
		local:    DMat4,
		/// The node's world transform.
		fallback: DMat4,
	},
}

/// Builds the mesh from the document.
pub struct Builder<'a, 'd> {
	/// The document.
	root:            &'a Root,
	/// Its binary data.
	data:            &'d Data<'a>,
	/// Its materials.
	materials:       Materials<'a>,
	/// Each node's world transform.
	world:           Vec<DMat4>,
	/// Decoded primitives by (mesh, primitive).
	geometry:        HashMap<(usize, usize), Option<Rc<Geometry>>>,
	/// Joint matrices by skin.
	skins:           HashMap<usize, Rc<Vec<DMat4>>>,
	/// Output material by glTF material (None: the default material).
	slots:           HashMap<Option<usize>, usize>,
	/// Where model space's origin is in the file's world.
	origin:          DVec3,
	/// The mesh being built.
	mesh:            Mesh,
	/// Its index runs.
	groups:          Groups,
	/// A normal-mapped primitive came without tangents: the build derives
	/// them all.
	derive_tangents: bool,
}

impl<'a, 'd> Builder<'a, 'd> {
	/// A builder over `root` and its `data`.
	pub fn new(root: &'a Root, data: &'d Data<'a>) -> Self {
		Self {
			root,
			data,
			materials: Materials::new(root),
			world: world_matrices(&root.nodes),
			geometry: HashMap::default(),
			skins: HashMap::default(),
			slots: HashMap::default(),
			origin: DVec3::ZERO,
			mesh: Mesh::default(),
			groups: Groups::default(),
			derive_tangents: false,
		}
	}

	/// Places every mesh of the scene and returns the result.
	pub fn build(mut self) -> Mesh {
		let (draws, camera) = self.traverse();
		if let Some(&(node, _)) = draws.first() {
			let t = node.map_or(DVec3::ZERO, |n| self.world[n].w_axis.truncate());
			if t.abs().max_element() > FAR {
				self.origin = t;
			}
		}
		for (node, mesh) in draws {
			self.place(node, mesh);
		}
		let (indices, parts) = std::mem::take(&mut self.groups).finish();
		let mut mesh = std::mem::take(&mut self.mesh);
		let total = mesh.positions.len();
		pad(&mut mesh.colors, total, Rgba8([255; 4]));
		pad(&mut mesh.uvs, total, Vec2::ZERO);
		pad(&mut mesh.uvs1, total, Vec2::ZERO);
		pad(&mut mesh.tangents, total, Vec4::new(1.0, 0.0, 0.0, 1.0));
		if self.derive_tangents {
			mesh.tangents = None;
		}
		mesh.indices = indices;
		mesh.parts = parts;
		mesh.origin = self.origin;
		mesh.stats.vertices = total;
		mesh.stats.faces = mesh.stats.triangles;
		mesh.viewpoint = camera.and_then(|node| self.viewpoint(node, mesh.bounds()));
		mesh
	}

	/// The nodes to draw (with their mesh) in scene order, and the first
	/// camera node.
	fn traverse(&self) -> (Vec<(Option<usize>, usize)>, Option<usize>) {
		let nodes = &self.root.nodes;
		if nodes.is_empty() {
			return ((0..self.root.meshes.len()).map(|m| (None, m)).collect(), None);
		}
		let scene = self
			.root
			.scene
			.and_then(|s| self.root.scenes.get(s))
			.or_else(|| self.root.scenes.first());
		let roots: Vec<usize> = if let Some(scene) = scene {
			scene.nodes.clone()
		} else {
			let mut child = vec![false; nodes.len()];
			for node in nodes {
				for &c in &node.children {
					if let Some(flag) = child.get_mut(c) {
						*flag = true;
					}
				}
			}
			(0..nodes.len()).filter(|&n| !child[n]).collect()
		};
		let mut visited = vec![false; nodes.len()];
		let mut stack: Vec<(usize, bool)> = roots.into_iter().rev().map(|n| (n, false)).collect();
		let (mut draws, mut camera) = (Vec::new(), None);
		while let Some((n, hidden)) = stack.pop() {
			// Each node once: the graph is a forest, cycles and shared
			// children are broken.
			if visited.get(n).is_none_or(|&v| v) {
				self.data.skip();
				continue;
			}
			visited[n] = true;
			let node = &nodes[n];
			if camera.is_none() && node.camera.is_some_and(|c| c < self.root.cameras.len()) {
				camera = Some(n);
			}
			let hidden = hidden
				|| node
					.extensions
					.visibility
					.as_ref()
					.is_some_and(|v| !v.visible);
			if let Some(mesh) = node.mesh.filter(|_| !hidden) {
				draws.push((Some(n), mesh));
			}
			stack.extend(node.children.iter().rev().map(|&c| (c, hidden)));
		}
		(draws, camera)
	}

	/// Places mesh `index` at `node` (None: the origin).
	fn place(&mut self, node: Option<usize>, index: usize) {
		let root = self.root;
		let Some(gltf_mesh) = root.meshes.get(index) else {
			self.data.skip();
			return;
		};
		let gltf_node = node.and_then(|n| root.nodes.get(n));
		let world = node.map_or(DMat4::IDENTITY, |n| self.world[n]);
		let weights = gltf_node
			.and_then(|n| n.weights.as_deref())
			.unwrap_or(&gltf_mesh.weights);
		let instances = gltf_node.map_or_else(|| vec![DMat4::IDENTITY], |n| self.instances(n));
		let joints = gltf_node
			.and_then(|n| n.skin)
			.and_then(|skin| self.joints(skin));
		for p in 0..gltf_mesh.primitives.len() {
			let Some(geometry) = self.geometry(index, p) else {
				continue;
			};
			for &local in &instances {
				let place = match &joints {
					Some(joints) if !geometry.skin.is_empty() => {
						Place::Skinned { joints, local, fallback: world }
					},
					_ => Place::Rigid(world * local),
				};
				self.emit(&geometry, weights, &place);
			}
		}
	}

	/// The `EXT_mesh_gpu_instancing` transforms of `node`, or one identity.
	fn instances(&self, node: &json::Node) -> Vec<DMat4> {
		let Some(instancing) = &node.extensions.instancing else {
			return vec![DMat4::IDENTITY];
		};
		let read = |name: &str| {
			instancing
				.attributes
				.get(name)
				.and_then(|&a| self.data.floats(a))
		};
		let (t, r, s) = (read("TRANSLATION"), read("ROTATION"), read("SCALE"));
		let count = [&t, &r, &s]
			.iter()
			.filter_map(|v| v.as_ref().map(Values::len))
			.min();
		let Some(count) = count.filter(|&c| c > 0) else {
			return vec![DMat4::IDENTITY];
		};
		(0..count)
			.map(|i| {
				let translation = t
					.as_ref()
					.map_or(Vec3::ZERO, |v| Vec3::from(v.get(i, [0.0; 3])));
				let rotation = r
					.as_ref()
					.map_or(Quat::IDENTITY, |v| Quat::from_array(v.get(i, [0.0, 0.0, 0.0, 1.0])));
				let scale = s
					.as_ref()
					.map_or(Vec3::ONE, |v| Vec3::from(v.get(i, [1.0; 3])));
				trs(translation, rotation, scale)
			})
			.collect()
	}

	/// Skin `index`'s joint matrices (world × inverse bind).
	fn joints(&mut self, index: usize) -> Option<Rc<Vec<DMat4>>> {
		if let Some(joints) = self.skins.get(&index) {
			return Some(Rc::clone(joints));
		}
		let skin = self.root.skins.get(index)?;
		let inverse = skin.inverse_bind_matrices.and_then(|a| self.data.floats(a));
		let joints: Vec<DMat4> = skin
			.joints
			.iter()
			.enumerate()
			.map(|(k, &joint)| {
				let world = self.world.get(joint).copied().unwrap_or(DMat4::IDENTITY);
				let bind = inverse.as_ref().map_or(DMat4::IDENTITY, |m| {
					let c = m.get::<16>(k, DMat4::IDENTITY.to_cols_array().map(|v| v as f32));
					DMat4::from_cols_array(&c.map(f64::from))
				});
				world * bind
			})
			.collect();
		let joints = Rc::new(joints);
		self.skins.insert(index, Rc::clone(&joints));
		Some(joints)
	}

	/// Primitive `p` of mesh `m`, decoded on first use.
	fn geometry(&mut self, m: usize, p: usize) -> Option<Rc<Geometry>> {
		if let Some(cached) = self.geometry.get(&(m, p)) {
			return cached.clone();
		}
		let root = self.root;
		let decoded = self.decode(&root.meshes[m].primitives[p]).map(Rc::new);
		if decoded.is_none() {
			self.data.skip();
		}
		self.geometry.insert((m, p), decoded.clone());
		decoded
	}

	/// Reads a primitive's vertex data and assembles its indices.
	fn decode(&self, prim: &json::Primitive) -> Option<Geometry> {
		let data = self.data;
		let draco = match &prim.extensions.draco {
			Some(ext) => Some((ext, Decoded::new(data.view(ext.buffer_view)?)?)),
			None => None,
		};
		let attribute = |name: &str| -> Option<Values> {
			if let Some((ext, decoded)) = &draco
				&& let Some(&id) = ext.attributes.get(name)
			{
				let normalized = name.starts_with("COLOR_")
					|| name.starts_with("WEIGHTS_")
					|| prim
						.attributes
						.get(name)
						.and_then(|&a| self.root.accessors.get(a))
						.is_some_and(|a| a.normalized);
				return decoded.attribute(id, normalized);
			}
			prim.attributes.get(name).and_then(|&a| data.floats(a))
		};
		let positions = attribute("POSITION")?;
		let count = positions.len();
		if count == 0 || positions.width < 3 {
			return None;
		}
		let (mode, raw) = match &draco {
			Some((_, decoded)) if !decoded.triangles.is_empty() => (4, decoded.triangles.clone()),
			Some((_, decoded)) => (0, (0..decoded.points().min(count) as u32).collect()),
			None => match prim.indices {
				Some(i) => (prim.mode, data.integers(i)?),
				None => (prim.mode, (0..count as u32).collect()),
			},
		};
		let (primitive, indices, bad) = assemble(mode, &raw, count)?;
		if bad > 0 {
			tracing::debug!(bad, "glTF primitive indices out of range");
			data.skip();
		}
		let mut skin = Vec::new();
		for set in 0.. {
			match (attribute(&format!("JOINTS_{set}")), attribute(&format!("WEIGHTS_{set}"))) {
				(Some(joints), Some(weights)) => skin.push((joints, weights)),
				_ => break,
			}
		}
		let targets = prim
			.targets
			.iter()
			.map(|target| {
				let read = |name: &str| target.get(name).and_then(|&a| data.floats(a));
				Target {
					positions: read("POSITION"),
					normals:   read("NORMAL"),
					tangents:  read("TANGENT"),
					uvs:       [read("TEXCOORD_0"), read("TEXCOORD_1")],
					colors:    read("COLOR_0"),
				}
			})
			.collect();
		Some(Geometry {
			primitive,
			indices,
			count,
			normals: attribute("NORMAL").filter(|v| v.width >= 3),
			tangents: attribute("TANGENT").filter(|v| v.width >= 3),
			uvs: [attribute("TEXCOORD_0"), attribute("TEXCOORD_1")],
			colors: attribute("COLOR_0").filter(|v| v.width >= 3),
			positions,
			skin,
			targets,
			material: prim.material,
		})
	}

	/// The output material for glTF material `index` (None or unknown: the
	/// default material).
	fn material(&mut self, index: Option<usize>) -> usize {
		let index = index.filter(|&i| i < self.root.materials.len());
		if let Some(&slot) = self.slots.get(&index) {
			return slot;
		}
		let material = match index {
			Some(i) => self.materials.material(i, self.data),
			None => Materials::fallback(),
		};
		let slot = self.mesh.materials.len();
		self.mesh.materials.push(material);
		self.slots.insert(index, slot);
		slot
	}

	/// Appends one instance of `geometry` morphed by `weights` at `place`.
	fn emit(&mut self, geometry: &Geometry, weights: &[f32], place: &Place) {
		let g = geometry;
		let start = self.mesh.positions.len();
		if start + g.count > MAX_VERTICES {
			self.data.skip();
			return;
		}
		let material = self.material(g.material);
		let has_normal_map = self.mesh.materials[material].normal_map.is_some();
		if has_normal_map && g.tangents.is_none() {
			self.derive_tangents = true;
		}
		let morphs: Vec<(f32, &Target)> = g
			.targets
			.iter()
			.zip(weights)
			.filter(|&(_, &w)| w != 0.0 && w.is_finite())
			.map(|(t, &w)| (w, t))
			.collect();
		let rigid = match *place {
			Place::Rigid(m) => Some(Linear::new(m)),
			Place::Skinned { .. } => None,
		};
		let mut flips = Vec::new();
		let mesh = &mut self.mesh;
		let origin = self.origin;
		mesh.positions.reserve(g.count);
		mesh.normals.reserve(g.count);
		for i in 0..g.count {
			let mut p = g.positions.get(i, [0.0; 3]);
			let mut n = g.normals.as_ref().map(|v| v.get(i, [0.0; 3]));
			let mut t = g.tangents.as_ref().map(|v| v.get(i, [1.0, 0.0, 0.0, 1.0]));
			for &(w, target) in &morphs {
				add(&mut p, target.positions.as_ref(), i, w);
				if let Some(n) = &mut n {
					add(n, target.normals.as_ref(), i, w);
				}
				if let Some(t) = &mut t {
					let mut xyz = [t[0], t[1], t[2]];
					add(&mut xyz, target.tangents.as_ref(), i, w);
					t[..3].copy_from_slice(&xyz);
				}
			}
			let skinned;
			let linear = match (&rigid, place) {
				(Some(linear), _) => linear,
				(None, Place::Skinned { joints, local, fallback }) => {
					skinned = Linear::new(blend(g, joints, i).unwrap_or(*fallback) * *local);
					flips.push(skinned.mirrored);
					&skinned
				},
				(None, Place::Rigid(_)) => continue,
			};
			let world = linear
				.matrix
				.transform_point3(DVec3::from(p.map(f64::from)))
				- origin;
			mesh.positions.push(world.as_vec3());
			mesh
				.normals
				.push(n.map_or_default(|n| linear.normal(Vec3::from(n))));
			if let Some(t) = t {
				let tangents = slot(&mut mesh.tangents, start + i, Vec4::new(1.0, 0.0, 0.0, 1.0));
				tangents.push(linear.tangent(Vec4::from(t)));
			}
			for set in 0..2 {
				if let Some(uv) = &g.uvs[set] {
					let mut uv = uv.get(i, [0.0; 2]);
					for &(w, target) in &morphs {
						add(&mut uv, target.uvs[set].as_ref(), i, w);
					}
					let uvs = if set == 0 {
						&mut mesh.uvs
					} else {
						&mut mesh.uvs1
					};
					slot(uvs, start + i, Vec2::ZERO).push(Vec2::new(uv[0], 1.0 - uv[1]));
				}
			}
			if let Some(c) = &g.colors {
				let mut c = c.get(i, [1.0; 4]);
				for &(w, target) in &morphs {
					add(&mut c, target.colors.as_ref(), i, w);
				}
				let srgb = |v: f32| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
				let alpha = (c[3].clamp(0.0, 1.0) * 255.0).round() as u8;
				slot(&mut mesh.colors, start + i, Rgba8([255; 4])).push(Rgba8([
					srgb(c[0]),
					srgb(c[1]),
					srgb(c[2]),
					alpha,
				]));
			}
		}
		let mapped = g.uvs.iter().any(Option::is_some);
		let primitive = g.primitive;
		let target = if mapped {
			self.groups.target(primitive, Some(material))
		} else {
			self.groups.target_unmapped(primitive, Some(material))
		};
		let base = start as u32;
		let stats = &mut self.mesh.stats;
		match primitive {
			Primitive::Triangles => {
				let mirrored = rigid.as_ref().map(|r| r.mirrored);
				for tri in g.indices.as_chunks::<3>().0 {
					let [a, b, c] = tri.map(|i| i + base);
					let flip =
						mirrored.unwrap_or_else(|| flips.get(tri[0] as usize).copied().unwrap_or(false));
					target.extend(if flip { [a, c, b] } else { [a, b, c] });
				}
				stats.triangles += g.indices.len() / 3;
			},
			Primitive::Lines => {
				target.extend(g.indices.iter().map(|&i| i + base));
				stats.lines += g.indices.len() / 2;
			},
			Primitive::Points => {
				target.extend(g.indices.iter().map(|&i| i + base));
				stats.points += g.indices.len();
			},
		}
	}

	/// The viewpoint camera `node` gives, framing `bounds` when it is
	/// orthographic.
	fn viewpoint(&self, node: usize, bounds: Option<Bounds>) -> Option<Viewpoint> {
		let camera = self.root.cameras.get(self.root.nodes.get(node)?.camera?)?;
		let world = self.world[node];
		let position = world.transform_point3(DVec3::ZERO) - self.origin;
		let direction = world.transform_vector3(DVec3::NEG_Z).normalize_or_zero();
		let up = world.transform_vector3(DVec3::Y).normalize_or_zero();
		let viewpoint = |position: DVec3, fov: f32| Viewpoint {
			position: position.as_vec3(),
			direction: direction.as_vec3(),
			up: up.as_vec3(),
			fov,
			ortho: None,
			..Viewpoint::default()
		};
		if let Some(o) = camera
			.orthographic
			.as_ref()
			.filter(|_| camera.kind != "perspective")
		{
			// No orthographic lens: a narrow perspective whose view, at the
			// depth of the bounds' center, spans the camera's extent.
			let half = f64::from(o.xmag.abs().min(o.ymag.abs()));
			let depth =
				bounds.map_or_default(|b| (b.center().as_dvec3() - position).dot(direction).max(0.0));
			let back = half / f64::from(ORTHOGRAPHIC_FOV * 0.5).tan();
			let eye = position + direction * (depth - back);
			return Some(viewpoint(eye, ORTHOGRAPHIC_FOV));
		}
		let p = camera.perspective.as_ref()?;
		// The viewpoint's field of view spans the narrower axis.
		let fov = match p.aspect_ratio {
			Some(aspect) if aspect > 0.0 && aspect < 1.0 => {
				2.0 * ((p.yfov * 0.5).tan() * aspect).atan()
			},
			_ => p.yfov,
		};
		Some(viewpoint(position, fov))
	}
}

/// A placement's matrix with what normals and tangents need.
struct Linear {
	/// Mesh space → model space.
	matrix:   DMat4,
	/// Its upper 3×3.
	basis:    DMat3,
	/// The inverse transpose of `basis`, for normals.
	normal:   DMat3,
	/// It mirrors: triangles rewind and tangent handedness flips.
	mirrored: bool,
}

impl Linear {
	/// The placement `matrix`.
	fn new(matrix: DMat4) -> Self {
		let basis = DMat3::from_mat4(matrix);
		let det = basis.determinant();
		let normal = if det == 0.0 {
			DMat3::ZERO
		} else {
			basis.inverse().transpose()
		};
		Self { matrix, basis, normal, mirrored: det < 0.0 }
	}

	/// Normal `n` placed, unit length (zero stays zero: flat).
	fn normal(&self, n: Vec3) -> Vec3 {
		(self.normal * n.as_dvec3()).normalize_or_zero().as_vec3()
	}

	/// Tangent `t` placed: direction unit, handedness flipped by mirrors.
	fn tangent(&self, t: Vec4) -> Vec4 {
		let along = (self.basis * t.truncate().as_dvec3()).normalize_or_zero();
		let w = if t.w < 0.0 { -1.0 } else { 1.0 };
		let w = if self.mirrored { -w } else { w };
		along.as_vec3().extend(w)
	}
}

/// Vertex `i`'s skinning matrix: its joints' matrices blended by their
/// weights (normalized); None without any weight.
fn blend(g: &Geometry, joints: &[DMat4], i: usize) -> Option<DMat4> {
	let mut sum = DMat4::ZERO;
	let mut total = 0.0;
	for (indices, weights) in &g.skin {
		let j = indices.get(i, [0.0; 4]);
		let w = weights.get(i, [0.0; 4]);
		for k in 0..4 {
			let weight = f64::from(w[k]);
			if weight == 0.0 || !weight.is_finite() {
				continue;
			}
			if let Some(joint) = joints.get(j[k] as usize) {
				sum += *joint * weight;
				total += weight;
			}
		}
	}
	(total > 0.0).then(|| sum * total.recip())
}

/// Adds `w` times element `i` of `delta` (when there is one) to `v`.
#[inline]
fn add<const N: usize>(v: &mut [f32; N], delta: Option<&Values>, i: usize, w: f32) {
	if let Some(delta) = delta {
		let d = delta.get(i, [0.0; N]);
		for k in 0..N {
			v[k] += w * d[k];
		}
	}
}

/// The vertex attribute vector `attribute`, materialized (with `fill` for
/// the vertices before) and padded to `len` with `fill`, for a push.
fn slot<T: Clone>(attribute: &mut Option<Vec<T>>, len: usize, fill: T) -> &mut Vec<T> {
	let values = attribute.get_or_insert_default();
	if values.len() < len {
		values.resize(len, fill);
	}
	values
}

/// Pads a materialized attribute to `len` vertices with `fill`.
fn pad<T: Clone>(attribute: &mut Option<Vec<T>>, len: usize, fill: T) {
	if let Some(values) = attribute {
		values.resize(len, fill);
	}
}

/// Assembles `raw` indices of glTF `mode` into triangles, segments or
/// points over `count` vertices: strips and fans unrolled, loops closed,
/// degenerate triangles dropped. Returns the primitive, the indices and how
/// many primitives named a vertex out of range (dropped); None for an
/// unknown mode.
fn assemble(mode: u32, raw: &[u32], count: usize) -> Option<(Primitive, Vec<u32>, usize)> {
	let ok = |i: u32| (i as usize) < count;
	let mut out = Vec::new();
	let mut bad = 0;
	let mut triangle = |out: &mut Vec<u32>, [a, b, c]: [u32; 3]| {
		if !(ok(a) && ok(b) && ok(c)) {
			bad += 1;
		} else if a != b && b != c && a != c {
			out.extend([a, b, c]);
		}
	};
	let primitive = match mode {
		0 => {
			out.extend(raw.iter().copied().filter(|&i| ok(i)));
			bad = raw.len() - out.len();
			Primitive::Points
		},
		1..=3 => {
			let mut segment = |a: u32, b: u32| {
				if ok(a) && ok(b) {
					out.extend([a, b]);
				} else {
					bad += 1;
				}
			};
			if mode == 1 {
				for &[a, b] in raw.as_chunks::<2>().0 {
					segment(a, b);
				}
			} else {
				for &[a, b] in raw.array_windows() {
					segment(a, b);
				}
				if mode == 2 && raw.len() > 2 {
					segment(raw[raw.len() - 1], raw[0]);
				}
			}
			Primitive::Lines
		},
		4 => {
			out.reserve(raw.len());
			for &tri in raw.as_chunks::<3>().0 {
				triangle(&mut out, tri);
			}
			Primitive::Triangles
		},
		5 => {
			for (i, &[a, b, c]) in raw.array_windows().enumerate() {
				// Every other triangle swaps its last two corners to keep
				// the winding.
				triangle(
					&mut out,
					if i.is_multiple_of(2) {
						[a, b, c]
					} else {
						[a, c, b]
					},
				);
			}
			Primitive::Triangles
		},
		6 => {
			if let Some((&first, rest)) = raw.split_first() {
				for &[a, b] in rest.array_windows() {
					triangle(&mut out, [a, b, first]);
				}
			}
			Primitive::Triangles
		},
		_ => return None,
	};
	Some((primitive, out, bad))
}

/// Each node's world transform: its local transform under its parent's
/// (the first node naming it as a child); a cycle restarts at identity.
fn world_matrices(nodes: &[json::Node]) -> Vec<DMat4> {
	let mut parent = vec![None; nodes.len()];
	for (n, node) in nodes.iter().enumerate() {
		for &c in &node.children {
			if let Some(slot) = parent.get_mut(c)
				&& slot.is_none()
				&& c != n
			{
				*slot = Some(n);
			}
		}
	}
	let mut world: Vec<Option<DMat4>> = vec![None; nodes.len()];
	let mut chain = Vec::new();
	for start in 0..nodes.len() {
		chain.clear();
		let mut at = Some(start);
		while let Some(n) = at {
			if world[n].is_some() || chain.len() > nodes.len() {
				break;
			}
			chain.push(n);
			at = parent[n];
		}
		let mut acc = at.and_then(|n| world[n]).unwrap_or(DMat4::IDENTITY);
		for &n in chain.iter().rev() {
			if world[n].is_none() {
				acc *= local(&nodes[n]);
				world[n] = Some(acc);
			}
		}
	}
	world
		.into_iter()
		.map(|m| m.unwrap_or(DMat4::IDENTITY))
		.collect()
}

/// A node's local transform: `matrix`, else translation × rotation ×
/// scale; identity when not finite.
fn local(node: &json::Node) -> DMat4 {
	let m = match node.matrix {
		Some(m) => m.as_dmat4(),
		None => trs(
			node.translation.unwrap_or(Vec3::ZERO),
			node.rotation.unwrap_or(Quat::IDENTITY),
			node.scale.unwrap_or(Vec3::ONE),
		),
	};
	if m.is_finite() { m } else { DMat4::IDENTITY }
}

/// Translation × rotation (quaternion x, y, z, w; normalized) × scale.
fn trs(t: Vec3, r: Quat, s: Vec3) -> DMat4 {
	let q = if r.length_squared() > 0.0 {
		r.as_dquat().normalize()
	} else {
		DQuat::IDENTITY
	};
	DMat4::from_scale_rotation_translation(s.as_dvec3(), q, t.as_dvec3())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn modes_unroll_into_lists() {
		let raw = [0, 1, 2, 3];
		let run = |mode| assemble(mode, &raw, 4);
		assert_eq!(run(0), Some((Primitive::Points, vec![0, 1, 2, 3], 0)));
		assert_eq!(run(1), Some((Primitive::Lines, vec![0, 1, 2, 3], 0)));
		assert_eq!(run(2), Some((Primitive::Lines, vec![0, 1, 1, 2, 2, 3, 3, 0], 0)));
		assert_eq!(run(3), Some((Primitive::Lines, vec![0, 1, 1, 2, 2, 3], 0)));
		assert_eq!(run(4), Some((Primitive::Triangles, vec![0, 1, 2], 0)));
		assert_eq!(run(5), Some((Primitive::Triangles, vec![0, 1, 2, 1, 3, 2], 0)));
		assert_eq!(run(6), Some((Primitive::Triangles, vec![1, 2, 0, 2, 3, 0], 0)));
		assert_eq!(run(7), None);
	}

	#[test]
	fn out_of_range_and_degenerate_primitives_drop() {
		let (_, indices, bad) = assemble(4, &[0, 1, 9, 0, 1, 2, 1, 1, 2], 3).unwrap();
		assert_eq!(indices, [0, 1, 2]);
		assert_eq!(bad, 1);
		let (_, indices, bad) = assemble(0, &[0, 7, 1], 2).unwrap();
		assert_eq!(indices, [0, 1]);
		assert_eq!(bad, 1);
	}

	#[test]
	fn world_matrices_compose_and_survive_cycles() {
		let node = |children: Vec<usize>, x: f32| json::Node {
			children,
			translation: Some(Vec3::new(x, 0.0, 0.0)),
			..json::Node::default()
		};
		let nodes = vec![node(vec![1], 1.0), node(vec![2], 2.0), node(vec![1], 4.0)];
		let world = world_matrices(&nodes);
		assert_eq!(world[0].w_axis.x, 1.0);
		assert_eq!(world[1].w_axis.x, 3.0);
		assert_eq!(world[2].w_axis.x, 7.0);
		// A cycle without a root still gets matrices.
		let cycle = vec![node(vec![1], 1.0), node(vec![0], 1.0)];
		assert!(world_matrices(&cycle).iter().all(|m| m.is_finite()));
	}
}
