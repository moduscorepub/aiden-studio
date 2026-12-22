//! Autodesk FBX, binary (3.0 through 7.7+: 32-bit records before version
//! 7500, 64-bit from it; zlib-compressed arrays; little or big endian) and
//! ASCII (5.x, 6.x and 7.x).
//!
//! Both encodings read into one node tree; the object graph (`Objects` and
//! `Connections`, FBX 7 ids or FBX 6 names, `Definitions` templates; before
//! FBX 6, top-level models naming their `Children`) then places every
//! visible `Model` with the SDK's transform formula (pivots, offsets,
//! pre/post rotation, rotation order, inherit type, geometric transform) in
//! right-handed Y-up (the `GlobalSettings` axis system converted; units
//! kept). A file whose every model is hidden shows them anyway. Read are:
//! - `Mesh` geometry (FBX 7 `Geometry` objects or FBX 5/6 models holding it
//!   inline) with every layer element mapping, smoothing groups, holes, a
//!   second UV set, tangents, per-polygon materials and (FBX 6) textures;
//! - blend shapes at their `DeformPercent` (in-between targets interpolated)
//!   and skins at the pose the bones' stored transforms give (linear, dual
//!   quaternion or blended per `SkinningType`);
//! - `NurbsCurve` and `Line` geometry as lines, `NurbsSurface` (FBX 6 `Nurb`),
//!   untrimmed `TrimNurbsSurface` and `Patch` geometry tessellated, meshes
//!   without polygons as points;
//! - Lambert/Phong and PBR (3ds Max Physical, Stingray PBS, Arnold and Maya
//!   Standard Surface) materials with their textures, embedded `Video` content
//!   as encoded images;
//! - the first authored camera as the viewpoint.
//!
//! Instanced geometry (one `Geometry` under several models) is decoded once.
//! Animation is not evaluated: properties show their stored (rest) values.
//! A binary file that ends inside a record shows what was read before; with
//! nothing read it is [`Error::Truncated`]. A streamed ASCII prefix drops
//! its unfinished last line.

mod ascii;
mod binary;
mod geometry;
mod material;
mod nurbs;
mod scene;
mod skin;
mod transform;
mod tree;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use aiden_color::Rgba8;
use aiden_hash::HashMap;
use aiden_math::{DMat3, DMat4, DQuat, DVec3, Vec2, Vec3, Vec4};

use self::{
	geometry::{Piece, Shape},
	material::Videos,
	scene::Scene,
	transform::Placement,
	tree::Tree,
};
use crate::{
	Error, Files, Input, Map, Material, Mesh, Primitive, Viewpoint,
	mesh::{Groups, unit},
	polygon::Triangulator,
};

/// Parses FBX `bytes`. Texture images are listed as map files for the
/// viewer to load; FBX names no other external file, so `files` is unused.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	let _ = files;
	let binary = bytes.starts_with(binary::MAGIC);
	if !binary && bytes.starts_with(b"Kaydara FBX Binary") {
		// A text transfer turned the header's NUL bytes into something else.
		return Err(Error::Malformed(
			aiden_i18n::tr!("error.the_binary_fbx_header_is_damaged").into_owned(),
		));
	}
	let (tree, truncated, skipped) = if binary {
		let read = binary::read(bytes)?;
		(read.tree, read.truncated, read.skipped)
	} else {
		let text = match input {
			Input::Complete => bytes,
			Input::Partial => &bytes[..bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)],
		};
		let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
		let (tree, skipped) = ascii::read(text);
		(tree, false, skipped)
	};
	if !binary && input == Input::Complete && !looks_like_fbx(&tree) {
		return Err(Error::Malformed(aiden_i18n::tr!("error.not_an_fbx_file").into_owned()));
	}
	let scene = Scene::new(&tree);
	let mut mesh = Builder::new(&scene).run();
	mesh.stats.skipped += skipped;
	if truncated && mesh.is_empty() && input == Input::Complete {
		return Err(Error::Truncated);
	}
	Ok(mesh)
}

/// Whether an ASCII tree has any of the top-level sections FBX files
/// start with.
fn looks_like_fbx(tree: &Tree) -> bool {
	tree.root().children().any(|n| {
		matches!(n.name(), b"FBXHeaderExtension" | b"Objects" | b"Connections" | b"Definitions")
	})
}

/// A material of the output: (FBX material, FBX 6 texture override, back
/// faces culled).
type MaterialKey = (Option<u32>, Option<u32>, bool);

/// Assembles the scene's models into one mesh.
struct Builder<'s, 't, 'a> {
	/// The object graph.
	scene:     &'s Scene<'t, 'a>,
	/// Model transforms and visibility.
	placement: Placement,
	/// File axes to Y-up.
	axes:      DMat4,
	/// The output.
	mesh:      Mesh,
	/// Output index runs.
	groups:    Groups,
	/// Output materials by key.
	materials: HashMap<MaterialKey, Option<usize>>,
	/// Embedded images decoded so far.
	videos:    Videos,
	/// Decoded geometry several models share.
	cache:     HashMap<u32, Rc<Piece>>,
	/// Polygon triangulation scratch.
	tri:       Triangulator,
	/// Maya wrote the file.
	maya:      bool,
}

impl<'s, 't, 'a> Builder<'s, 't, 'a> {
	/// A builder for `scene`.
	fn new(scene: &'s Scene<'t, 'a>) -> Self {
		Self {
			scene,
			placement: transform::place(scene),
			axes: DMat4::from_mat3(scene.axes),
			mesh: Mesh::default(),
			groups: Groups::default(),
			materials: HashMap::default(),
			videos: Videos::default(),
			cache: HashMap::default(),
			tri: Triangulator::default(),
			maya: scene
				.application()
				.is_some_and(|a| a.eq_ignore_ascii_case(b"Maya")),
		}
	}

	/// Places every visible model and finds the camera.
	fn run(mut self) -> Mesh {
		let models: Vec<u32> = (0..self.scene.objects.len() as u32)
			.filter(|&i| self.scene.objects[i as usize].kind == b"Model")
			.collect();
		for &i in &models {
			if !self.placement.hidden[i as usize] {
				self.model(i);
			}
		}
		// A file whose every model is hidden shows them all rather than
		// nothing (as Blender and most importers load hidden objects).
		if self.mesh.positions.is_empty() {
			for &i in &models {
				if self.placement.hidden[i as usize] {
					self.model(i);
				}
			}
		}
		self.mesh.viewpoint = self.camera();
		let (indices, parts) = std::mem::take(&mut self.groups).finish();
		self.mesh.indices = indices;
		self.mesh.parts = parts;
		self.mesh.stats.vertices = self.mesh.positions.len();
		self.mesh
	}

	/// Objects of `kind` connected into object `i` (not to a property).
	fn sources_of(&self, i: u32, kind: &[u8]) -> Vec<u32> {
		self
			.scene
			.sources(i)
			.iter()
			.filter(|l| {
				l.prop.is_none() && self.scene.object(l.object).is_some_and(|o| o.kind == kind)
			})
			.map(|l| l.object)
			.collect()
	}

	/// Draws model `i`'s geometry.
	fn model(&mut self, i: u32) {
		let scene = self.scene;
		let object = scene.objects[i as usize];
		let geometries = self.sources_of(i, b"Geometry");
		let inline = geometries.is_empty()
			&& object
				.node
				.child_any(&[b"Vertices", b"Points", b"PolygonVertexIndex", b"KnotVectorU"])
				.is_some();
		if geometries.is_empty() && !inline {
			return;
		}
		let materials = self.sources_of(i, b"Material");
		let textures = self.sources_of(i, b"Texture");
		let culling = object
			.node
			.child(b"Culling")
			.and_then(|n| n.string(0))
			.unwrap_or_default();
		let one_sided = culling.starts_with(b"CullingOn");
		let geometric = transform::geometric(scene, i);
		let matrix = self.axes * self.placement.global[i as usize] * geometric;
		let model = Model { materials: &materials, textures: &textures, one_sided, matrix };
		if inline {
			let names = geometry::uv_names(object.node);
			let piece = self.decode(i, &names, &materials);
			let skin = self.skin(i, i, &piece, geometric, matrix);
			self.append(&piece, &model, &names, skin.as_deref());
		}
		for g in geometries {
			let node = scene.objects[g as usize].node;
			let names = geometry::uv_names(node);
			let shared = scene
				.targets(g)
				.iter()
				.filter(|l| scene.object(l.object).is_some_and(|o| o.kind == b"Model"))
				.count()
				> 1;
			let piece = if let Some(piece) = self.cache.get(&g) {
				Rc::clone(piece)
			} else {
				let piece = Rc::new(self.decode(g, &names, &materials));
				if shared {
					self.cache.insert(g, Rc::clone(&piece));
				}
				piece
			};
			let skin = self.skin(g, i, &piece, geometric, matrix);
			self.append(&piece, &model, &names, skin.as_deref());
		}
	}

	/// Where the skin deformer of geometry `g` (drawn by model `model`) puts
	/// each vertex of `piece`: its output matrix — the mesh's bind placement
	/// with the blended displacement of the clusters' bones from their bind
	/// pose — or `unskinned` for vertices no cluster weighs. None without a
	/// skin. Files Maya wrote also move the result by how far the mesh's own
	/// transform moved from its bind pose, as Maya shows it.
	fn skin(
		&self,
		g: u32,
		model: u32,
		piece: &Piece,
		geometric: DMat4,
		unskinned: DMat4,
	) -> Option<Vec<DMat4>> {
		let scene = self.scene;
		let skin = self
			.sources_of(g, b"Deformer")
			.into_iter()
			.find(|&d| scene.objects[d as usize].class == b"Skin")?;
		let count = piece.points.iter().map(|&p| p as usize + 1).max()?;
		let mut sums = vec![skin::Blend::default(); count];
		let mut any = false;
		let mut bind = None;
		let clusters = scene.sources(skin).iter().map(|l| l.object).filter(|&c| {
			scene
				.object(c)
				.is_some_and(|o| o.kind == b"Deformer" && o.class == b"Cluster")
		});
		for cluster in clusters {
			let node = scene.objects[cluster as usize].node;
			let Some(&bone) = self.sources_of(cluster, b"Model").first() else {
				continue;
			};
			let matrix = |name: &[u8]| {
				let m = node.child_floats(name).filter(|m| m.len() >= 16)?;
				Some(DMat4::from_cols_array(&std::array::from_fn(|k| m[k])))
			};
			let (Some(transform), Some(link)) = (matrix(b"Transform"), matrix(b"TransformLink"))
			else {
				continue;
			};
			let bone = self.placement.global[bone as usize];
			let Some((m, parts)) = skin::displacement(bone, transform, link) else {
				continue;
			};
			bind.get_or_insert(link * transform);
			let indexes = node
				.child(b"Indexes")
				.and_then(tree::Node::ints)
				.unwrap_or_default();
			let weights = node.child_floats(b"Weights").unwrap_or_default();
			for (&i, &w) in indexes.iter().zip(&weights) {
				if let Some(sum) = usize::try_from(i).ok().and_then(|i| sums.get_mut(i))
					&& w.is_finite()
					&& w != 0.0
				{
					sum.add(m, parts, w);
					any = true;
				}
			}
		}
		if !any {
			return None;
		}
		// Weights are normalized (the clusters' default `Normalize` mode).
		let node = scene.objects[skin as usize].node;
		let kind = node
			.child(b"SkinningType")
			.and_then(|n| n.string(0))
			.unwrap_or_default();
		let mut dual = vec![if kind == b"DualQuaternion" { 1.0 } else { 0.0 }; count];
		if kind == b"Blend" {
			let indexes = node
				.child(b"BlendIndexes")
				.and_then(tree::Node::ints)
				.unwrap_or_default();
			let weights = node.child_floats(b"BlendWeights").unwrap_or_default();
			for (&i, &w) in indexes.iter().zip(&weights) {
				if let Some(d) = usize::try_from(i).ok().and_then(|i| dual.get_mut(i)) {
					*d = w.clamp(0.0, 1.0);
				}
			}
		}
		// An instance without a bind pose of its own shares another's.
		let pose = scene.bind_pose(model).or_else(|| {
			scene.targets(g).iter().find_map(|l| {
				scene
					.object(l.object)
					.filter(|o| o.kind == b"Model")
					.and_then(|_| scene.bind_pose(l.object))
			})
		});
		let moved = pose
			.filter(|pose| self.maya && pose.determinant() != 0.0)
			.map_or(DMat4::IDENTITY, |pose| self.placement.global[model as usize] * pose.inverse());
		let placed = self.axes * moved * bind.unwrap_or(DMat4::IDENTITY);
		let points = sums
			.iter()
			.zip(&dual)
			.map(|(sum, &dual)| {
				sum.finish(dual)
					.map_or(unskinned, |m| placed * m * geometric)
			})
			.collect::<Vec<_>>();
		Some(piece.points.iter().map(|&p| points[p as usize]).collect())
	}

	/// Decodes geometry object `g` (or an FBX 6 model holding it).
	fn decode(&mut self, g: u32, uv_names: &[&'a [u8]], materials: &[u32]) -> Piece {
		let scene = self.scene;
		let object = scene.objects[g as usize];
		let mut piece = Piece::default();
		match object.class {
			b"Mesh" | b"" => {
				let shapes = self.shapes(g);
				let uv1 = self.second_uv_set(materials, uv_names);
				return geometry::mesh(object.node, &shapes, uv1, &mut self.tri);
			},
			b"NurbsCurve" => nurbs::curve(object.node, &mut piece),
			b"NurbsSurface" | b"Nurb" | b"Nurbs" => nurbs::surface(object.node, &mut piece),
			b"TrimNurbsSurface" => {
				// Drawn untrimmed: its surface without the boundary curves.
				let surface = self
					.sources_of(g, b"Geometry")
					.into_iter()
					.find(|&s| scene.object(s).is_some_and(|o| o.class == b"NurbsSurface"));
				match surface {
					Some(s) => nurbs::surface(scene.objects[s as usize].node, &mut piece),
					None => piece.mesh.stats.skipped += 1,
				}
			},
			b"Patch" => nurbs::patch(object.node, &mut piece),
			b"Line" => nurbs::line(object.node, &mut piece),
			_ => {},
		}
		piece
	}

	/// The blend shapes deforming geometry `g` at their default weights:
	/// FBX 7 `BlendShape` → `BlendShapeChannel` (`DeformPercent`,
	/// `FullWeights` of in-between targets) → `Shape` geometry; FBX 6
	/// `Shape` children weighted by the model property of their name.
	fn shapes(&self, g: u32) -> Vec<Shape> {
		let scene = self.scene;
		let read = |node: tree::Node<'_, '_>, weight: f64| Shape {
			indexes: node
				.child(b"Indexes")
				.and_then(tree::Node::ints)
				.unwrap_or_default(),
			vertices: node.child_floats(b"Vertices").unwrap_or_default(),
			weight,
		};
		let mut shapes = Vec::new();
		for blend in self.sources_of(g, b"Deformer") {
			if scene.objects[blend as usize].class != b"BlendShape" {
				continue;
			}
			for channel in self.sources_of(blend, b"Deformer") {
				let object = scene.objects[channel as usize];
				if object.class != b"BlendShapeChannel" {
					continue;
				}
				// Blender writes the weight as a child node, not a property.
				let percent = scene
					.prop(channel, b"DeformPercent")
					.and_then(|p| p.number())
					.or_else(|| {
						object
							.node
							.child(b"DeformPercent")
							.and_then(|n| n.values().first())
							.and_then(tree::float)
					});
				let percent = percent.unwrap_or(0.0);
				let targets: Vec<u32> = self
					.sources_of(channel, b"Geometry")
					.into_iter()
					.filter(|&s| scene.objects[s as usize].class == b"Shape")
					.collect();
				let full = object.node.child_floats(b"FullWeights").unwrap_or_default();
				let n = targets.len();
				let mut weighted: Vec<(f64, u32)> = targets
					.iter()
					.enumerate()
					.map(|(k, &t)| {
						(
							full
								.get(k)
								.copied()
								.unwrap_or(100.0 * (k + 1) as f64 / n as f64),
							t,
						)
					})
					.collect();
				weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
				for (target, weight) in in_between(&weighted, percent) {
					shapes.push(read(scene.objects[target as usize].node, weight));
				}
			}
		}
		let node = scene.objects[g as usize].node;
		if node.name() == b"Model" {
			for shape in node.children().filter(|c| c.name() == b"Shape") {
				let name = shape.string(0).map_or_default(scene::display_name);
				let percent = scene.number(g, name, 0.0);
				shapes.push(read(shape, percent / 100.0));
			}
		}
		shapes
	}

	/// The UV set name the second texture coordinates should carry: one a
	/// texture of the model's materials names that is not the mesh's first.
	fn second_uv_set(&self, materials: &[u32], uv_names: &[&'a [u8]]) -> Option<&'a [u8]> {
		let scene = self.scene;
		materials
			.iter()
			.flat_map(|&m| scene.sources(m))
			.find_map(|link| {
				link.prop?;
				let mut t = link.object;
				if scene.object(t)?.kind == b"LayeredTexture" {
					t = self.sources_of(t, b"Texture").first().copied()?;
				}
				let set = scene.prop(t, b"UVSet")?.string()?;
				uv_names.iter().skip(1).find(|n| **n == set).copied()
			})
	}

	/// The output material of `key`, built on first use.
	fn material(&mut self, key: MaterialKey, uv_names: &[&[u8]]) -> Option<usize> {
		if let Some(&found) = self.materials.get(&key) {
			return found;
		}
		let (object, texture, one_sided) = key;
		let found = if object.is_none() && texture.is_none() && !one_sided {
			None
		} else {
			let scene = self.scene;
			let diffuse: Option<Map> =
				texture.and_then(|t| material::texture_map(scene, t, uv_names, &mut self.videos));
			let mut m = if let Some(i) = object {
				material::material(scene, i, uv_names, diffuse, &mut self.videos)
			} else {
				let mut m = Material::defined(String::new());
				if diffuse.is_some() {
					m.diffuse = Some([1.0; 3]);
				}
				m.diffuse_map = diffuse;
				m
			};
			m.one_sided = one_sided;
			self.mesh.materials.push(m);
			Some(self.mesh.materials.len() - 1)
		};
		self.materials.insert(key, found);
		found
	}

	/// Appends `piece` placed by `model`, or per vertex by `skin`.
	fn append(&mut self, piece: &Piece, model: &Model, uv_names: &[&[u8]], skin: Option<&[DMat4]>) {
		let p = &piece.mesh;
		if p.indices.is_empty() {
			self.mesh.stats.skipped += p.stats.skipped;
			return;
		}
		let matrix = |k: usize| skin.and_then(|s| s.get(k)).copied().unwrap_or(model.matrix);
		let rigid = Frame::new(model.matrix);
		let frame = |k: usize| {
			if skin.is_some() {
				Frame::new(matrix(k))
			} else {
				rigid
			}
		};
		let out = &mut self.mesh;
		let old = out.positions.len();
		let first = old as u32;
		out.positions.extend(
			p.positions
				.iter()
				.enumerate()
				.map(|(k, &v)| matrix(k).transform_point3(v.as_dvec3()).as_vec3()),
		);
		out.normals
			.extend(p.normals.iter().enumerate().map(|(k, &n)| {
				if n == Vec3::splat(0.0) {
					n
				} else {
					unit((frame(k).normal * n.as_dvec3()).as_vec3())
				}
			}));
		let added = p.positions.len();
		attribute(&mut out.uvs, p.uvs.as_deref(), old, added, Vec2::splat(0.0));
		attribute(&mut out.uvs1, p.uvs1.as_deref(), old, added, Vec2::splat(0.0));
		attribute(&mut out.colors, p.colors.as_deref(), old, added, Rgba8([255; 4]));
		let tangents = p.tangents.as_ref().map(|t| {
			t.iter()
				.enumerate()
				.map(|(k, t)| {
					let f = frame(k);
					let along = f.linear * t.truncate().as_dvec3();
					unit(along.as_vec3()).extend(if f.mirrored { -t.w } else { t.w })
				})
				.collect::<Vec<_>>()
		});
		attribute(&mut out.tangents, tangents.as_deref(), old, added, Vec4::new(1.0, 0.0, 0.0, 1.0));
		let s = p.stats;
		out.stats.faces += s.faces;
		out.stats.triangles += s.triangles;
		out.stats.lines += s.lines;
		out.stats.points += s.points;
		out.stats.skipped += s.skipped;
		for part in &p.parts {
			let (object, texture) = part
				.material
				.and_then(|slot| piece.slots.get(slot).copied())
				.unwrap_or((None, None));
			let object = object.and_then(|k| model.materials.get(k as usize).copied());
			let texture = texture.and_then(|k| model.textures.get(k as usize).copied());
			let global = self.material((object, texture, model.one_sided), uv_names);
			let target = if part.mapped {
				self.groups.target(part.primitive, global)
			} else {
				self.groups.target_unmapped(part.primitive, global)
			};
			let run = &p.indices[part.range.start as usize..part.range.end as usize];
			if part.primitive == Primitive::Triangles {
				for t in run.as_chunks::<3>().0 {
					let t = if frame(t[0] as usize).mirrored {
						[t[0], t[2], t[1]]
					} else {
						*t
					};
					target.extend(t.map(|i| first + i));
				}
			} else {
				target.extend(run.iter().map(|&i| first + i));
			}
		}
	}

	/// The first camera model's view (FBX cameras look along their +X,
	/// up +Y; a `LookAtProperty` target overrides the direction).
	fn camera(&self) -> Option<Viewpoint> {
		let scene = self.scene;
		let model = scene.objects.iter().enumerate().find_map(|(i, o)| {
			let camera = o.kind == b"Model"
				&& o.class == b"Camera"
				&& !o.name.starts_with(b"Producer ")
				&& o.name != b"Camera Switcher";
			camera.then_some(i as u32)
		})?;
		let attribute = self
			.sources_of(model, b"NodeAttribute")
			.into_iter()
			.find(|&a| scene.objects[a as usize].class == b"Camera")
			.unwrap_or(model);
		let world = self.axes * self.placement.global[model as usize];
		let position = world.transform_point3(DVec3::ZERO);
		let mut direction = world.transform_vector3(DVec3::X).normalize_or_zero();
		let target = scene.sources(model).iter().find(|l| {
			l.prop == Some(b"LookAtProperty".as_slice())
				&& scene.object(l.object).is_some_and(|o| o.kind == b"Model")
		});
		if let Some(target) = target {
			let at = (self.axes * self.placement.global[target.object as usize])
				.transform_point3(DVec3::ZERO);
			direction = (at - position).normalize_or_zero();
		}
		if direction == DVec3::ZERO {
			return None;
		}
		let up = world.transform_vector3(DVec3::Y);
		let mut up = (up - direction * up.dot(direction)).normalize_or_zero();
		if up == DVec3::ZERO {
			up = direction.any_orthonormal_vector();
		}
		let roll = scene.number(attribute, b"Roll", 0.0);
		if roll != 0.0 {
			up = DQuat::from_axis_angle(direction, roll.to_radians()) * up;
		}
		Some(Viewpoint {
			position: position.as_vec3(),
			direction: direction.as_vec3(),
			up: up.as_vec3(),
			fov: self.field_of_view(attribute) as f32,
			ortho: None,
			..Viewpoint::default()
		})
	}

	/// The camera's field of view across the smaller side of its image, in
	/// radians: from its focal length and film back when it has one, else
	/// from `FieldOfView` per `ApertureMode`.
	fn field_of_view(&self, a: u32) -> f64 {
		let scene = self.scene;
		let own = |name: &[u8]| scene.own_prop(a, name).and_then(|p| p.number());
		let number = |name: &[u8]| {
			scene
				.prop(a, name)
				.and_then(|p| p.number())
				.filter(|v| *v > 0.0)
		};
		let film_w = number(b"FilmWidth").unwrap_or(0.816);
		let film_h = number(b"FilmHeight").unwrap_or(0.612);
		let aspect = match (number(b"AspectWidth"), number(b"AspectHeight")) {
			(Some(w), Some(h)) => w / h,
			_ => film_w / film_h,
		};
		let from_tan = |tan: f64, k: f64| 2.0 * (tan * k).atan();
		let (h, v) = match (own(b"FocalLength").filter(|f| *f > 0.0), own(b"FieldOfView")) {
			(Some(focal), _) => {
				let half = film_w * 25.4 / 2.0 / focal;
				(2.0 * half.atan(), from_tan(half, 1.0 / aspect))
			},
			(None, fov) => {
				let fov = fov
					.or_else(|| number(b"FieldOfView"))
					.unwrap_or(40.0)
					.to_radians();
				match scene
					.prop(a, b"ApertureMode")
					.and_then(|p| p.int())
					.unwrap_or(2)
				{
					0 => (
						number(b"FieldOfViewX").map_or(fov, f64::to_radians),
						number(b"FieldOfViewY").map_or(fov, f64::to_radians),
					),
					1 => (fov, from_tan((fov / 2.0).tan(), 1.0 / aspect)),
					3 => {
						let focal = number(b"FocalLength").unwrap_or(35.0);
						let half = film_w * 25.4 / 2.0 / focal;
						(2.0 * half.atan(), from_tan(half, 1.0 / aspect))
					},
					_ => (from_tan((fov / 2.0).tan(), aspect), fov),
				}
			},
		};
		let fov = if aspect >= 1.0 { v } else { h };
		if fov.is_finite() && fov > 0.0 {
			fov
		} else {
			40f64.to_radians()
		}
	}
}

/// The linear part of a placement and what normals and windings need of it.
#[derive(Clone, Copy)]
struct Frame {
	/// The 3×3 part.
	linear:   DMat3,
	/// Its inverse transpose (zero when singular).
	normal:   DMat3,
	/// It mirrors: triangles rewind, tangent handedness flips.
	mirrored: bool,
}

impl Frame {
	/// The frame of `matrix`.
	fn new(matrix: DMat4) -> Self {
		let linear = DMat3::from_mat4(matrix);
		let det = linear.determinant();
		let normal = if det == 0.0 {
			DMat3::ZERO
		} else {
			linear.inverse().transpose()
		};
		Self { linear, normal, mirrored: det < 0.0 }
	}
}

/// What placing a model's geometry needs.
struct Model<'m> {
	/// Its materials in connection order (`LayerElementMaterial` indexes).
	materials: &'m [u32],
	/// Its textures (FBX 6 `LayerElementTexture` indexes).
	textures:  &'m [u32],
	/// `Culling: "CullingOnCCW"`: back faces are not drawn.
	one_sided: bool,
	/// Geometry space to output space.
	matrix:    DMat4,
}

/// Appends `added` values of a vertex attribute after `old` vertices,
/// filling with `fill` where one side lacks it.
fn attribute<T: Copy>(
	ours: &mut Option<Vec<T>>,
	other: Option<&[T]>,
	old: usize,
	added: usize,
	fill: T,
) {
	match (ours.as_mut(), other) {
		(Some(ours), Some(other)) => ours.extend_from_slice(other),
		(Some(ours), None) => ours.resize(old + added, fill),
		(None, Some(other)) => {
			let mut all = vec![fill; old];
			all.extend_from_slice(other);
			*ours = Some(all);
		},
		(None, None) => {},
	}
}

/// The targets of a blend shape channel at `percent`, sorted by full
/// weight, with how much of each applies: the bracketing pair of in-between
/// targets interpolated (from the base below the first, extrapolated past
/// the last).
fn in_between(targets: &[(f64, u32)], percent: f64) -> Vec<(u32, f64)> {
	let Some(&(w0, t0)) = targets.first() else {
		return Vec::new();
	};
	if percent == 0.0 {
		return Vec::new();
	}
	if percent <= w0 || targets.len() == 1 {
		return if w0 == 0.0 {
			Vec::new()
		} else {
			vec![(t0, percent / w0)]
		};
	}
	let k = targets
		.array_windows()
		.position(|&[_, (upper, _)]| percent <= upper)
		.unwrap_or(targets.len() - 2);
	let ((wa, a), (wb, b)) = (targets[k], targets[k + 1]);
	if wb == wa {
		return vec![(b, 1.0)];
	}
	let t = (percent - wa) / (wb - wa);
	vec![(a, 1.0 - t), (b, t)]
}
