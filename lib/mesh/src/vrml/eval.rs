//! Evaluating a [`World`] into a [`Mesh`] and its per-frame pose.
//!
//! The scene graph is walked from the roots: `Transform` (full VRML97
//! composition), `Group`, `Anchor`, `Collision` (children; the proxy is not
//! drawn), `Billboard`, `Switch` and `LOD`, prototype instances as the node
//! they draw as, and attached `Inline` scenes. A shape instance is emitted in
//! the frame of its nearest dynamic ancestor: a rig node ([`Mesh::rig`]) for
//! a `Transform` whose transform fields routes reach, every `Billboard`,
//! each choice of a `Switch` whose `whichChoice` routes reach, and each level
//! of an `LOD` with ranges; transforms below it are baked in. Static scenes
//! have no rig. Choices and levels that cannot draw (a static `Switch`'s
//! other choices, an `LOD` without ranges past its first level) are still
//! walked for bindable nodes, which are bound in read order.
//!
//! The walk also records what events and the viewer need: each grouping
//! node instance it enters ([`Trail`], the parent chain pointing-device
//! sensors and `Collision`s are found along), each shape instance's
//! triangles ([`Instance`], a run of the mesh's indices in its rig frame,
//! with its bounds when they cannot change), the triangles of `Collision`
//! proxies ([`Proxy`], never drawn), and every `ProximitySensor` and
//! `VisibilitySensor` instance in a part that draws.
//!
//! Lights are kept in their own frames ([`Light::frame`]); a
//! `DirectionalLight` lights only its parent group's descendants (a scope,
//! [`Mesh::scopes`]), except at the top level of the file, where it lights
//! everything. Lights under choices and levels not drawn are off.
//!
//! Per frame ([`Eval::rig_matrices`], [`Eval::environment`],
//! [`Eval::bound`]) rig matrices follow the current field values and the
//! viewer (`LOD` level by distance, §6.26; `Billboard` rotation, §6.6),
//! dynamic materials are re-read, and shapes whose geometry routes reach are
//! re-tessellated: patched in place when their vertex count and indices are
//! unchanged.

use std::{
	f32::consts::{FRAC_PI_2, FRAC_PI_4, PI},
	hash::{Hash, Hasher},
	ops::Range,
	sync::Arc,
};

use aiden_color::Rgba8;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{Affine2, Mat3, Mat4, Quat, Vec2, Vec3};

use super::{
	geometry::{self, Dots, Geometry, Polys, Strokes, WHITE, rotation},
	remote,
	syntax::{self, Fields},
	world::{NodeId, NodeRef, Patch, Stacks, Value, Viewer, World},
};
use crate::{
	AlphaMode, Background, Blend, Environment, Fog, Inline, Light, LightKind, Lighting, Map,
	MapSource, Material, Mesh, Navigation, Pixels, Primitive, RigNode, Stats, Viewpoint, WorldInfo,
	Wrap, mesh::Groups, polygon::Triangulator, resolve,
};

/// Most vertices a scene emits (`USE` can multiply geometry).
const MAX_VERTICES: usize = 1 << 24;
/// Most indices a scene emits.
const MAX_INDICES: usize = 1 << 26;
/// Most shapes a scene instantiates (`USE` of `USE` doubles them per level).
pub(super) const MAX_SHAPES: usize = 1 << 18;
/// Most nodes the scene walk visits (`USE` of `USE` of empty groups doubles
/// the work without emitting anything).
const MAX_VISITS: usize = 1 << 20;
/// Most lights a scene places (`USE` can multiply them).
const MAX_LIGHTS: usize = 1 << 10;
/// Most pixels a `PixelTexture` holds.
const MAX_PIXELS: u64 = 1 << 24;

/// A change moves a rig node (a dynamic `Transform`, `Billboard` or
/// `Switch`).
pub(super) const RIG: u8 = 1;
/// A change alters a material's values.
pub(super) const MATERIAL: u8 = 2;
/// A change alters a shape's vertices.
pub(super) const GEOMETRY: u8 = 4;
/// A change alters lights, fog, background, viewpoints or navigation.
pub(super) const ENVIRONMENT: u8 = 8;
/// A change alters what is drawn (children, appearances, textures …): the
/// mesh is derived again.
pub(super) const STRUCTURE: u8 = 16;

/// What a change of declaration `field` of a node of type `kind` affects
/// (bits of [`RIG`] …); 0: nothing drawn (sensors, interpolators, scripts,
/// fields that are hints).
pub(super) fn effect(kind: &[u8], field: &[u8]) -> u8 {
	let grouping = matches!(field, b"children" | b"addChildren" | b"removeChildren");
	match kind {
		b"Transform" => match field {
			b"translation" | b"rotation" | b"scale" | b"scaleOrientation" | b"center" => RIG,
			_ if grouping => STRUCTURE,
			_ => 0,
		},
		b"Billboard" => match field {
			b"axisOfRotation" => RIG,
			_ if grouping => STRUCTURE,
			_ => 0,
		},
		b"Switch" => match field {
			b"whichChoice" => RIG,
			b"choice" => STRUCTURE,
			_ => 0,
		},
		b"LOD" => match field {
			b"level" => STRUCTURE,
			_ => 0,
		},
		b"Group" | b"Anchor" | b"Collision" if grouping => STRUCTURE,
		b"Shape" | b"Appearance" | b"Inline" | b"ImageTexture" | b"PixelTexture" => STRUCTURE,
		b"MovieTexture" if field == b"url" => STRUCTURE,
		b"Material" => MATERIAL,
		b"TextureTransform" | b"Box" | b"Cone" | b"Cylinder" | b"Sphere" | b"IndexedFaceSet"
		| b"IndexedLineSet" | b"PointSet" | b"ElevationGrid" | b"Extrusion" | b"Text"
		| b"FontStyle" | b"Coordinate" | b"Normal" | b"Color" | b"TextureCoordinate" => GEOMETRY,
		b"DirectionalLight" | b"PointLight" | b"SpotLight" | b"Fog" | b"Background"
		| b"NavigationInfo" | b"Viewpoint" => ENVIRONMENT,
		_ => 0,
	}
}

/// What the fields set since the last tick affect.
#[derive(Debug, Default)]
pub(super) struct Changes {
	/// The mesh must be derived again.
	pub(super) structure:   bool,
	/// Rig matrices or visibility.
	pub(super) rig:         bool,
	/// Dynamic materials.
	pub(super) materials:   bool,
	/// Lights, fog, background, viewpoints, navigation.
	pub(super) environment: bool,
	/// Shape instances to re-tessellate ([`Eval`]'s records).
	pub(super) geometry:    Vec<u32>,
}

/// A rig node's kind.
#[derive(Clone, Copy, Debug)]
enum RigKind {
	/// The model frame.
	Root,
	/// A `Transform` whose transform fields change.
	Transform(NodeId),
	/// A `Billboard`.
	Billboard(NodeId),
	/// Choice `.1` of a `Switch` whose `whichChoice` changes.
	Choice(NodeId, usize),
	/// Level `.1` of an `LOD` with ranges, of `.2` levels, in the LOD
	/// instance of trail entry `.3` (each instance picks its own level).
	Level(NodeId, usize, usize, u32),
}

/// A rig node: its parent's frame ← its own, before its own change.
#[derive(Clone, Copy, Debug)]
struct Rig {
	/// Its parent rig node.
	parent: u32,
	/// The parent rig node's frame ← this node's parent frame (transforms
	/// baked in between).
	baked:  Mat4,
	/// What moves or hides it.
	kind:   RigKind,
}

/// Where a node sits: in a rig node's frame.
#[derive(Clone, Copy, Debug)]
struct Placement {
	/// The rig node.
	rig:      u32,
	/// The rig node's frame ← the node's (its parent's) frame.
	matrix:   Mat4,
	/// Its ancestors' rotations within the rig node (§6.5 Background).
	rotation: Quat,
	/// Under a choice or level that never draws.
	hidden:   bool,
	/// The folder its urls are relative to (index into `Eval::bases`).
	base:     u32,
}

/// A shape instance whose vertices can change.
#[derive(Clone, Debug)]
struct ShapeRecord {
	/// The `Shape`.
	shape:    NodeId,
	/// The rig node its vertices are in.
	rig:      u32,
	/// The rig node's frame ← the shape's.
	matrix:   Mat4,
	/// Its light scope.
	scope:    u32,
	/// Its material.
	material: usize,
	/// It has texture coordinates.
	textured: bool,
	/// Its first vertex.
	first:    u32,
	/// Its vertices.
	count:    u32,
	/// Its part's group.
	key:      Key,
	/// Its run of the mesh's indices.
	indices:  Range<u32>,
}

/// A light instance.
#[derive(Clone, Copy, Debug)]
struct LightRecord {
	/// The light node.
	node:   NodeId,
	/// The rig node it is in.
	rig:    u32,
	/// The rig node's frame ← the light's.
	matrix: Mat4,
	/// A scoped `DirectionalLight`.
	scoped: bool,
}

/// A material whose values change.
#[derive(Clone, Debug)]
struct MaterialRecord {
	/// Index into the mesh's materials.
	index:   usize,
	/// The `Material`.
	node:    NodeId,
	/// What it draws and how ([`look`]).
	surface: bool,
	/// Its shape's geometry has colors.
	colored: bool,
	/// Drawn translucent whatever its transparency.
	blend:   bool,
}

/// An `Inline` the walk found.
#[derive(Clone, Debug)]
pub(super) struct FoundInline {
	/// The node.
	pub(super) node:   NodeId,
	/// The rig node it is in (its transform is in that frame until the
	/// walk finishes).
	rig:               u32,
	/// Its urls (relative to the model's folder) and transform.
	pub(super) inline: Inline,
}

/// A grouping node instance the walk entered (or the top level of the
/// file): where its children sit. Shape instances and sensors find their
/// ancestors through these.
#[derive(Clone, Copy, Debug)]
pub(super) struct Trail {
	/// The node; None for the file's top level (entry 0).
	pub(super) node:   Option<NodeId>,
	/// The entry it is a child of (entry 0 is its own).
	pub(super) parent: u32,
	/// The rig node its children are in.
	pub(super) rig:    u32,
	/// The rig node's frame ← its children's frame.
	pub(super) matrix: Mat4,
}

/// A shape instance's triangles, for picking and collision.
#[derive(Clone, Debug)]
pub(super) struct Instance {
	/// The `Shape`.
	pub(super) shape:      NodeId,
	/// The entry of the group it is a child of.
	pub(super) trail:      u32,
	/// The rig node its vertices are in.
	pub(super) rig:        u32,
	/// Its run of the mesh's indices (of [`Eval::proxy`]'s for a proxy).
	pub(super) indices:    Range<u32>,
	/// Its part's group (until `finish` places the run).
	key:                   Key,
	/// Under a `Collision` `proxy`: collides, never drawn nor picked.
	pub(super) proxy:      bool,
	/// Collision applies (§6.8: not `Text`, not the children of a
	/// `Collision` with a proxy).
	pub(super) collidable: bool,
	/// Its vertices' bounds in its rig frame; None when they change.
	pub(super) bounds:     Option<(Vec3, Vec3)>,
}

/// Collision-only triangles (`Collision` proxies), in their rig frames.
#[derive(Clone, Debug, Default)]
pub(super) struct Proxy {
	/// Positions.
	pub(super) positions: Vec<Vec3>,
	/// Triangle corners.
	pub(super) indices:   Vec<u32>,
}

/// An environmental sensor (`ProximitySensor`, `VisibilitySensor`) and its
/// instances in parts of the scene that draw.
#[derive(Clone, Debug)]
pub(super) struct SensorRecord {
	/// The sensor.
	pub(super) node:      NodeId,
	/// Its instances: the rig node each frame is in, and the rig node's
	/// frame ← the sensor's.
	pub(super) instances: Vec<(u32, Mat4)>,
}

/// Rig matrices computed for a pose ([`Eval::rig_matrices`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RigPose {
	/// Model space ← each rig node's frame; None where it does not draw.
	pub(super) nodes:  Vec<Option<Mat4>>,
	/// Model space ← each rig node's frame, drawn or not.
	pub(super) frames: Vec<Mat4>,
}

impl RigPose {
	/// A view of both.
	pub(super) fn view(&self) -> Rigs<'_> {
		Rigs { nodes: &self.nodes, frames: &self.frames }
	}
}

/// Borrowed rig matrices ([`RigPose`]); both empty: every node at
/// identity.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rigs<'a> {
	/// Model space ← each rig node's frame; None where it does not draw.
	pub(super) nodes:  &'a [Option<Mat4>],
	/// Model space ← each rig node's frame, drawn or not.
	pub(super) frames: &'a [Mat4],
}

/// The bindable node types, in [`Eval::first`] (and binding stack) order.
pub(super) const BINDABLE: [&[u8]; 4] = [b"Viewpoint", b"NavigationInfo", b"Background", b"Fog"];

/// The evaluated mesh and what its pose is computed from.
#[derive(Clone, Debug, Default)]
pub(super) struct Eval {
	/// The mesh.
	pub(super) mesh: Mesh,
	/// The rig (node 0: the model frame).
	rig: Vec<Rig>,
	/// Shape instances whose vertices can change.
	shapes: Vec<ShapeRecord>,
	/// Shape records by the nodes their vertices depend on.
	deps: HashMap<NodeId, Vec<u32>>,
	/// The nodes `Collision` proxies' triangles depend on (a change
	/// re-derives them).
	proxy_deps: HashSet<NodeId>,
	/// Light instances, indexed like the mesh's lights.
	lights: Vec<LightRecord>,
	/// Dynamic materials.
	materials: Vec<MaterialRecord>,
	/// Where nodes sit (first instance).
	placements: HashMap<NodeId, Placement>,
	/// Nodes in parts of the scene that draw, shapes' parts included: what
	/// a change can affect.
	visited: HashSet<NodeId>,
	/// Rig nodes by the node that moves them.
	moving: HashSet<NodeId>,
	/// Folders urls are relative to (0: the model's).
	bases: Vec<String>,
	/// The first `Viewpoint`, `NavigationInfo`, `Background` and `Fog` in
	/// read order (inlined scenes excluded).
	first: [Option<(u32, NodeId)>; 4],
	/// The `Viewpoint`s of [`Mesh::viewpoints`], in its order (read order,
	/// inlined scenes excluded).
	pub(super) viewpoints: Vec<NodeId>,
	/// Whether rig nodes depend on the viewer.
	pub(super) view_dependent: bool,
	/// `Inline`s in walk order.
	pub(super) found_inlines: Vec<FoundInline>,
	/// Grouping node instances entered (0: the top level).
	pub(super) trail: Vec<Trail>,
	/// Shape instances with triangles.
	pub(super) instances: Vec<Instance>,
	/// Collision proxies' triangles.
	pub(super) proxy: Proxy,
	/// `ProximitySensor`s and `VisibilitySensor`s, each once with its
	/// instances, in walk order.
	pub(super) environmental: Vec<SensorRecord>,
	/// Indices into [`Eval::environmental`] by sensor.
	pub(super) sensor_index: HashMap<NodeId, usize>,
	/// A pointing-device sensor or `Anchor` is in a part that draws.
	pub(super) pointing: bool,
}

/// The stacks at load: the first of each bindable type in read order.
pub(super) fn initial_stacks(eval: &Eval) -> Stacks {
	let stack = |k: usize| eval.first[k].map(|(_, id)| id).into_iter().collect();
	Stacks {
		viewpoint:  stack(0),
		navigation: stack(1),
		background: stack(2),
		fog:        stack(3),
		jump:       false,
	}
}

impl Eval {
	/// Evaluates `world`'s mesh from its current values.
	pub(super) fn derive(world: &World) -> Self {
		let mut walk = Walk {
			world,
			scene: Scene { partial: world.partial(), ..Scene::default() },
			eval: Self {
				rig: vec![Rig { parent: 0, baked: Mat4::IDENTITY, kind: RigKind::Root }],
				bases: vec![String::new()],
				trail: vec![Trail { node: None, parent: 0, rig: 0, matrix: Mat4::IDENTITY }],
				..Self::default()
			},
			proxies: Scene { partial: world.partial(), ..Scene::default() },
			backgrounds: Vec::new(),
			visits: 0,
			placed_lights: 0,
			scopes: vec![Vec::new()],
			scope_ids: HashMap::default(),
			info: None,
		};
		let root = Frame {
			rig:      0,
			matrix:   Mat4::IDENTITY,
			rotation: Quat::IDENTITY,
			hidden:   false,
			inline:   false,
			scope:    0,
			base:     0,
			depth:    0,
			trail:    0,
			draw:     true,
			collide:  true,
		};
		walk.group(world.roots(), root, true);
		walk.finish()
	}

	/// Model space ← the frame `id` is in (its ancestors' transforms
	/// whether its branch draws or not), and whether it draws, given the
	/// rig matrices `rigs` (empty: every node at identity).
	pub(super) fn placement(&self, id: NodeId, rigs: Rigs<'_>) -> Option<(Mat4, bool)> {
		let p = self.placements.get(&id)?;
		let rig = p.rig as usize;
		let frame = rigs.frames.get(rig).copied().unwrap_or(Mat4::IDENTITY);
		let shown = rigs.nodes.is_empty() || rigs.nodes.get(rig).is_some_and(Option::is_some);
		Some((frame * p.matrix, !p.hidden && shown))
	}

	/// The folder node `id`'s urls are relative to (where it is first met;
	/// the model's when it is outside the scene graph).
	pub(super) fn base(&self, id: NodeId) -> &str {
		self
			.placements
			.get(&id)
			.map_or("", |p| &self.bases[p.base as usize])
	}

	/// Model space ← the frame of trail entry `entry`'s children now, given
	/// the rig matrices `nodes`; None when hidden.
	pub(super) fn trail_frame(&self, entry: u32, nodes: &[Option<Mat4>]) -> Option<Mat4> {
		let t = self.trail.get(entry as usize)?;
		rig_frame(nodes, t.rig).map(|m| m * t.matrix)
	}

	/// What the fields `dirty` set affect (anything outside the drawn scene
	/// affects nothing; a change the rig, materials and records cannot
	/// follow is structural).
	pub(super) fn classify(&self, world: &World, dirty: &[(NodeId, usize)]) -> Changes {
		let mut changes = Changes::default();
		for &(id, field) in dirty {
			let Some((name, ..)) = world.declaration(id, field) else {
				continue;
			};
			let kind = world.arena()[id.index()].kind.as_ref();
			let effect = effect(kind, name);
			let drawn = self.visited.contains(&id);
			if effect & ENVIRONMENT != 0 {
				changes.environment = true;
			}
			if effect & RIG != 0 {
				if self.moving.contains(&id) {
					changes.rig = true;
				} else {
					changes.structure |= drawn;
				}
			}
			if effect & MATERIAL != 0 {
				if self.materials.iter().any(|m| m.node == id) {
					changes.materials = true;
				} else {
					changes.structure |= drawn;
				}
			}
			if effect & GEOMETRY != 0 {
				changes.structure |= self.proxy_deps.contains(&id);
				match self.deps.get(&id) {
					Some(shapes) => {
						for &s in shapes {
							if !changes.geometry.contains(&s) {
								changes.geometry.push(s);
							}
						}
					},
					None => changes.structure |= drawn,
				}
			}
			if effect & STRUCTURE != 0 {
				changes.structure |= drawn;
			}
		}
		changes
	}

	/// Every rig node's matrix now seen by `viewer`: drawn (model space ←
	/// its frame; None: hidden) and placed (model space ← its frame whether
	/// it draws or not: bindable nodes in choices and levels not drawn stay
	/// effective, §4.6.10); both empty without a rig.
	pub(super) fn rig_matrices(&self, world: &World, viewer: &Viewer) -> RigPose {
		if self.mesh.rig.is_empty() {
			return RigPose::default();
		}
		let mut nodes: Vec<Option<Mat4>> = Vec::with_capacity(self.rig.len());
		let mut frames: Vec<Mat4> = Vec::with_capacity(self.rig.len());
		let mut levels: HashMap<u32, usize> = HashMap::default();
		for rig in &self.rig {
			if matches!(rig.kind, RigKind::Root) {
				nodes.push(Some(Mat4::IDENTITY));
				frames.push(Mat4::IDENTITY);
				continue;
			}
			let parent = rig.parent as usize;
			let base = frames[parent] * rig.baked;
			let (frame, shown) = match rig.kind {
				RigKind::Root => (Mat4::IDENTITY, true),
				RigKind::Transform(id) => (base * transform(world.node(id)), true),
				RigKind::Billboard(id) => (base * billboard(world.node(id), base, viewer), true),
				RigKind::Choice(id, k) => {
					let which = world.node(id).int(b"whichChoice", -1);
					(base, usize::try_from(which).ok() == Some(k))
				},
				RigKind::Level(id, k, count, instance) => {
					let level = *levels
						.entry(instance)
						.or_insert_with(|| lod_level(world.node(id), base, viewer, count));
					(base, level == k)
				},
			};
			nodes.push((shown && nodes[parent].is_some()).then_some(frame));
			frames.push(frame);
		}
		RigPose { nodes, frames }
	}

	/// The dynamic materials' values now.
	pub(super) fn materials(&self, world: &World) -> Vec<(usize, Material)> {
		self
			.materials
			.iter()
			.map(|record| {
				let mut m = self.mesh.materials[record.index].clone();
				look(&mut m, Some(world.node(record.node)), record.surface, record.colored);
				if record.blend {
					m.alpha_mode = AlphaMode::Blend;
				}
				(record.index, m)
			})
			.collect()
	}

	/// Re-tessellates shape records `shapes` into the mesh: the patches, or
	/// None when a vertex count or the indices changed (the mesh must be
	/// derived again).
	pub(super) fn patch(&mut self, world: &World, shapes: &[u32]) -> Option<Vec<Patch>> {
		let mut patches = Vec::with_capacity(shapes.len());
		for &s in shapes {
			let record = self.shapes.get(s as usize)?.clone();
			let mut scene = Scene { partial: world.partial(), ..Scene::default() };
			scene.rig = record.rig;
			scene.scope = record.scope;
			scene.dedup = false;
			let shape = world.node(record.shape);
			scene.emit(world, shape, record.matrix, record.material, record.textured)?;
			let n = record.count as usize;
			let first = record.first as usize;
			let (indices, _) = scene.groups.finish();
			let old = &self.mesh.indices[record.indices.start as usize..record.indices.end as usize];
			let same = scene.positions.len() == n
				&& indices.len() == old.len()
				&& indices
					.iter()
					.zip(old)
					.all(|(&new, &was)| new + record.first == was);
			let colors_fit = !scene.any_color || self.mesh.colors.is_some();
			let uvs_fit = !scene.any_uv || self.mesh.uvs.is_some();
			if !same || !colors_fit || !uvs_fit {
				return None;
			}
			let range = first..first + n;
			self.mesh.positions[range.clone()].copy_from_slice(&scene.positions);
			self.mesh.normals[range.clone()].copy_from_slice(&scene.normals);
			let colors = self.mesh.colors.as_mut().map(|c| {
				c[range.clone()].copy_from_slice(&scene.colors);
				scene.colors
			});
			let uvs = self.mesh.uvs.as_mut().map(|u| {
				u[range.clone()].copy_from_slice(&scene.uvs);
				scene.uvs
			});
			patches.push(Patch {
				first: record.first,
				positions: scene.positions,
				normals: scene.normals,
				colors,
				uvs,
			});
		}
		Some(patches)
	}

	/// The lights, fog and background now, given the rig matrices `nodes`
	/// and the bound nodes of `stacks`.
	pub(super) fn environment(&self, world: &World, stacks: &Stacks, rigs: Rigs<'_>) -> Environment {
		let lights = self
			.lights
			.iter()
			.map(|record| {
				let frame = match rigs.nodes.get(record.rig as usize) {
					Some(Some(m)) => Some(*m * record.matrix),
					Some(None) => None,
					None => Some(record.matrix),
				};
				light(world.node(record.node), frame, record.scoped)
			})
			.collect();
		let headlight = self.navigation(world, stacks, rigs).headlight;
		Environment {
			lighting:   Some(Lighting { lights, headlight }),
			fog:        stacks
				.fog
				.last()
				.and_then(|&id| self.fog(world.node(id), rigs)),
			background: stacks
				.background
				.last()
				.map(|&id| self.background(world.node(id), rigs)),
		}
	}

	/// The bound viewpoint (the spec's default when none is) and navigation
	/// now.
	pub(super) fn bound(
		&self,
		world: &World,
		stacks: &Stacks,
		rigs: Rigs<'_>,
	) -> (Option<Viewpoint>, Option<Navigation>) {
		let viewpoint = stacks
			.viewpoint
			.last()
			.and_then(|&id| {
				let (m, _) = self.placement(id, rigs)?;
				viewpoint(world.node(id), m)
			})
			.unwrap_or_default();
		(Some(viewpoint), Some(self.navigation(world, stacks, rigs)))
	}

	/// The bound navigation (the default when none is), scaled by the bound
	/// viewpoint's frame (§6.29).
	fn navigation(&self, world: &World, stacks: &Stacks, rigs: Rigs<'_>) -> Navigation {
		let scale = stacks
			.viewpoint
			.last()
			.and_then(|&id| self.placement(id, rigs))
			.map_or(1.0, |(m, _)| mean_scale(m));
		let mut nav = stacks
			.navigation
			.last()
			.map_or_default(|&id| navigation(world.node(id)));
		nav.speed *= scale;
		nav.avatar = nav.avatar.map(|v| v * scale);
		nav.visibility_limit *= scale;
		nav
	}

	/// Fog `node` placed by `rigs`; None without a visibility range.
	fn fog(&self, node: NodeRef<'_>, rigs: Rigs<'_>) -> Option<Fog> {
		let range = node.float(b"visibilityRange", 0.0);
		let (frame, _) = self.placement(node.id(), rigs)?;
		(range > 0.0 && frame.is_finite()).then(|| Fog {
			color: unit3(node.floats(b"color", [1.0; 3])),
			exponential: node
				.strs(b"fogType")
				.first()
				.is_some_and(|t| t == "EXPONENTIAL"),
			range,
			frame,
		})
	}

	/// Background `node` turned by its ancestors' rotations now.
	fn background(&self, node: NodeRef<'_>, rigs: Rigs<'_>) -> Background {
		let colors = |name: &[u8], default: &[[f32; 3]]| -> Vec<[f32; 3]> {
			if node.has(name) {
				node
					.nums(name)
					.0
					.as_chunks::<3>()
					.0
					.iter()
					.map(|c| unit3(c.map(|v| v as f32)))
					.collect()
			} else {
				default.to_vec()
			}
		};
		let angles = |name: &[u8]| node.nums(name).0.iter().map(|&v| v as f32).collect();
		let placement = self.placements.get(&node.id());
		let base = placement.map_or_default(|p| self.bases[p.base as usize].as_str());
		let face = |name: &[u8]| {
			let urls: Vec<String> = node
				.strs(name)
				.iter()
				.filter(|url| !remote(url))
				.map(|url| resolve(base, url))
				.collect();
			(!urls.is_empty())
				.then(|| Map { wrap: [Wrap::Clamp; 2], ..Map::new(MapSource::Files(urls)) })
		};
		let rotation = placement.map_or(Mat3::IDENTITY, |p| {
			let rig = rigs
				.frames
				.get(p.rig as usize)
				.map_or(Mat3::IDENTITY, |m| orthonormal(Mat3::from_mat4(*m)));
			rig * Mat3::from_quat(p.rotation)
		});
		Background {
			sky_colors: colors(b"skyColor", &[[0.0; 3]]),
			sky_angles: angles(b"skyAngle"),
			ground_colors: colors(b"groundColor", &[]),
			ground_angles: angles(b"groundAngle"),
			faces: [
				face(b"frontUrl"),
				face(b"backUrl"),
				face(b"leftUrl"),
				face(b"rightUrl"),
				face(b"topUrl"),
				face(b"bottomUrl"),
			],
			rotation,
		}
	}
}

/// A frame of the walk: where children sit and what reaches them.
#[derive(Clone, Copy, Debug)]
struct Frame {
	/// The nearest rig node.
	rig:      u32,
	/// The rig node's frame ← this frame.
	matrix:   Mat4,
	/// Ancestors' rotations since the rig node.
	rotation: Quat,
	/// Under a choice or level that never draws: only bindables count.
	hidden:   bool,
	/// Inside an inlined scene.
	inline:   bool,
	/// The scoped lights reaching it (index into `Walk::scopes`).
	scope:    u32,
	/// The folder urls are relative to (index into `Eval::bases`).
	base:     u32,
	/// Nesting.
	depth:    usize,
	/// The entry of the group whose children sit here.
	trail:    u32,
	/// Drawn (false under a `Collision` proxy).
	draw:     bool,
	/// Collision applies (false below the children of a `Collision` with a
	/// proxy).
	collide:  bool,
}

/// The scene walk.
struct Walk<'w> {
	/// The world.
	world:         &'w World,
	/// The mesh being emitted.
	scene:         Scene,
	/// Collision proxies' geometry being emitted.
	proxies:       Scene,
	/// Every `Background` (read order, node).
	backgrounds:   Vec<(u32, NodeId)>,
	/// What is being recorded.
	eval:          Eval,
	/// Nodes visited.
	visits:        usize,
	/// Lights placed.
	placed_lights: usize,
	/// Scoped light sets (sorted light indices); 0 is empty.
	scopes:        Vec<Vec<u32>>,
	/// Scope ids by set.
	scope_ids:     HashMap<Vec<u32>, u32>,
	/// The first `WorldInfo` (read order, node).
	info:          Option<(u32, NodeId)>,
}

impl Walk<'_> {
	/// Walks `kids` as the children of one group in `frame`: its
	/// `DirectionalLight`s first, which light the group's descendants
	/// (everything at the top level of the file, `top`).
	fn group(&mut self, kids: &[NodeId], frame: Frame, top: bool) {
		let mut frame = frame;
		if !frame.hidden && frame.draw {
			let mut added = Vec::new();
			for &kid in kids {
				let Some(id) = self.world.resolve(kid) else {
					continue;
				};
				let node = self.world.node(id);
				if node.is(b"DirectionalLight")
					&& let Some(index) = self.light(node, frame, !top)
					&& !top
				{
					added.push(index);
				}
			}
			if !added.is_empty() {
				let mut set = self.scopes[frame.scope as usize].clone();
				set.extend(added);
				set.sort_unstable();
				frame.scope = self.intern(set);
			}
		}
		for &kid in kids {
			self.walk(kid, frame);
		}
	}

	/// The id of scope `set`.
	fn intern(&mut self, set: Vec<u32>) -> u32 {
		if let Some(&id) = self.scope_ids.get(&set) {
			return id;
		}
		let id = self.scopes.len() as u32;
		self.scopes.push(set.clone());
		self.scope_ids.insert(set, id);
		id
	}

	/// A new rig node under `frame` moved by `kind`; the frame of its
	/// children.
	fn rig(&mut self, kind: RigKind, frame: Frame) -> Frame {
		let id = self.eval.rig.len() as u32;
		self
			.eval
			.rig
			.push(Rig { parent: frame.rig, baked: frame.matrix, kind });
		Frame { rig: id, matrix: Mat4::IDENTITY, rotation: Quat::IDENTITY, ..frame }
	}

	/// Enters grouping node `id` whose children sit in `frame`: their frame,
	/// with its entry.
	fn enter(&mut self, id: NodeId, frame: Frame) -> Frame {
		let entry = self.eval.trail.len() as u32;
		self.eval.trail.push(Trail {
			node:   Some(id),
			parent: frame.trail,
			rig:    frame.rig,
			matrix: frame.matrix,
		});
		Frame { trail: entry, ..frame }
	}

	/// Whether routes reach a field of `id` with effect `bit`.
	fn written(&self, id: NodeId, bit: u8) -> bool {
		self.world.written().get(&id).is_some_and(|&w| w & bit != 0)
	}

	/// Emits node `raw` (an instance: the node it draws as) and its
	/// descendants in `frame`.
	fn walk(&mut self, raw: NodeId, frame: Frame) {
		if self.scene.full {
			return;
		}
		self.visits += 1;
		if self.visits > MAX_VISITS || frame.depth > 2 * syntax::MAX_DEPTH {
			self.scene.full |= self.visits > MAX_VISITS;
			self.scene.skipped += 1;
			return;
		}
		let Some(id) = self.world.resolve(raw) else {
			return;
		};
		let placement = Placement {
			rig:      frame.rig,
			matrix:   frame.matrix,
			rotation: frame.rotation,
			hidden:   frame.hidden,
			base:     frame.base,
		};
		self.eval.placements.entry(raw).or_insert(placement);
		self.eval.placements.entry(id).or_insert(placement);
		if !frame.hidden {
			// Changes in parts that never draw change nothing drawn.
			self.eval.visited.insert(id);
		}
		let node = self.world.node(id);
		let inner = Frame { depth: frame.depth + 1, ..frame };
		let kids =
			|name: &[u8]| -> &[NodeId] { self.world.value_ref(id, name).map_or_default(Value::nodes) };
		let shown = !frame.hidden && frame.draw;
		match node.kind() {
			b"Transform" => {
				let children = kids(b"children");
				let inner = if !frame.hidden && self.written(id, RIG) {
					self.eval.moving.insert(id);
					self.rig(RigKind::Transform(id), inner)
				} else {
					Frame {
						matrix: frame.matrix * transform(node),
						rotation: frame.rotation
							* rotation(node.floats(b"rotation", [0.0, 0.0, 1.0, 0.0])),
						..inner
					}
				};
				let inner = self.enter(id, inner);
				self.group(children, inner, false);
			},
			b"Billboard" => {
				let children = kids(b"children");
				let inner = if frame.hidden {
					inner
				} else {
					self.eval.moving.insert(id);
					self.eval.view_dependent = true;
					self.rig(RigKind::Billboard(id), inner)
				};
				let inner = self.enter(id, inner);
				self.group(children, inner, false);
			},
			b"Group" | b"Anchor" => {
				self.eval.pointing |= shown && node.is(b"Anchor");
				let inner = self.enter(id, inner);
				self.group(kids(b"children"), inner, false);
			},
			b"Collision" => {
				let inner = self.enter(id, inner);
				let proxy = node.child(b"proxy").map(NodeRef::id);
				let children = Frame { collide: inner.collide && proxy.is_none(), ..inner };
				self.group(kids(b"children"), children, false);
				if let Some(proxy) = proxy {
					let proxied = Frame { draw: false, ..inner };
					self.group(std::slice::from_ref(&proxy), proxied, false);
				}
			},
			b"Switch" => {
				let choices = kids(b"choice");
				let which = usize::try_from(node.int(b"whichChoice", -1)).ok();
				let dynamic = !frame.hidden && self.written(id, RIG);
				if dynamic {
					self.eval.moving.insert(id);
				}
				let inner = self.enter(id, inner);
				for (k, &choice) in choices.iter().enumerate() {
					let frame = if dynamic {
						self.rig(RigKind::Choice(id, k), inner)
					} else {
						Frame { hidden: inner.hidden || which != Some(k), ..inner }
					};
					self.group(std::slice::from_ref(&choice), frame, false);
				}
			},
			b"LOD" => {
				let levels = kids(b"level");
				let ranged = !node.nums(b"range").0.is_empty() && levels.len() > 1;
				let dynamic = !frame.hidden && ranged;
				if dynamic {
					self.eval.view_dependent = true;
				}
				let inner = self.enter(id, inner);
				for (k, &level) in levels.iter().enumerate() {
					let frame = if dynamic {
						self.rig(RigKind::Level(id, k, levels.len(), inner.trail), inner)
					} else {
						Frame { hidden: inner.hidden || k > 0, ..inner }
					};
					self.group(std::slice::from_ref(&level), frame, false);
				}
			},
			b"Shape" if !frame.hidden && (frame.draw || frame.collide) => self.shape(node, frame),
			b"PointLight" | b"SpotLight" if shown => {
				self.light(node, frame, false);
			},
			b"Viewpoint" | b"NavigationInfo" | b"Background" | b"Fog" if frame.draw => {
				self.bindable(node, frame);
			},
			b"WorldInfo" if !frame.inline && frame.draw && self.ready(node) => {
				let order = self.world.arena()[id.index()].order;
				if self.info.is_none_or(|(o, _)| order < o) {
					self.info = Some((order, id));
				}
			},
			b"ProximitySensor" | b"VisibilitySensor" if shown => {
				let records = &mut self.eval.environmental;
				let k = *self.eval.sensor_index.entry(id).or_insert_with(|| {
					records.push(SensorRecord { node: id, instances: Vec::new() });
					records.len() - 1
				});
				records[k].instances.push((frame.rig, frame.matrix));
			},
			b"TouchSensor" | b"PlaneSensor" | b"CylinderSensor" | b"SphereSensor" if shown => {
				self.eval.pointing = true;
			},
			b"Inline" if shown => self.inline(node, inner),
			_ => {},
		}
	}

	/// Whether `node` counts yet (a partial input: once its `}` arrived).
	fn ready(&self, node: NodeRef<'_>) -> bool {
		!self.scene.partial || node.closed()
	}

	/// A bindable node: the first of its type in read order binds at load;
	/// `Viewpoint`s are listed (inlined scenes' are not candidates).
	fn bindable(&mut self, node: NodeRef<'_>, frame: Frame) {
		if !self.ready(node) {
			return;
		}
		let id = node.id();
		let order = self.world.arena()[id.index()].order;
		if node.is(b"Background") && !self.backgrounds.iter().any(|&(_, b)| b == id) {
			self.backgrounds.push((order, id));
		}
		if frame.inline {
			return;
		}
		let Some(k) = BINDABLE.iter().position(|&kind| node.is(kind)) else {
			return;
		};
		if self.eval.first[k].is_none_or(|(o, _)| order < o) {
			self.eval.first[k] = Some((order, id));
		}
		if k == 0 && !self.eval.viewpoints.contains(&id) {
			self.eval.viewpoints.push(id);
		}
	}

	/// Places light `node` in `frame` (once its `}` arrived) unless it is
	/// off for good; returns its index.
	fn light(&mut self, node: NodeRef<'_>, frame: Frame, scoped: bool) -> Option<u32> {
		if !self.ready(node) || (!node.flag(b"on", true) && !self.written(node.id(), ENVIRONMENT)) {
			return None;
		}
		self.placed_lights += 1;
		if self.placed_lights > MAX_LIGHTS {
			self.scene.skipped += 1;
			return None;
		}
		let index = self.eval.lights.len() as u32;
		self.eval.lights.push(LightRecord {
			node: node.id(),
			rig: frame.rig,
			matrix: frame.matrix,
			scoped,
		});
		Some(index)
	}

	/// Lists `Inline` `node`'s local urls (once its `}` arrived) and walks
	/// its attached scene.
	fn inline(&mut self, node: NodeRef<'_>, frame: Frame) {
		let id = node.id();
		if !self.ready(node) {
			return;
		}
		let base = self.eval.bases[frame.base as usize].clone();
		let urls: Vec<String> = node
			.strs(b"url")
			.iter()
			.filter(|url| !remote(url))
			.map(|url| resolve(&base, url))
			.collect();
		if !urls.is_empty()
			&& frame.matrix.is_finite()
			&& !self.eval.found_inlines.iter().any(|f| f.node == id)
		{
			let inline = Inline { urls, transform: frame.matrix };
			self
				.eval
				.found_inlines
				.push(FoundInline { node: id, rig: frame.rig, inline });
		}
		let Some(attached) = &self.world.arena()[id.index()].inline else {
			return;
		};
		let base = self.eval.bases.len() as u32;
		self.eval.bases.push(attached.base.clone());
		let inner = self.enter(id, Frame { inline: true, base, ..frame });
		self.group(&attached.roots, inner, false);
	}

	/// Emits a `Shape` (under a `Collision` proxy: its triangles, for
	/// collision only).
	fn shape(&mut self, node: NodeRef<'_>, frame: Frame) {
		let world = self.world;
		let Some(geometry) = node.child(b"geometry") else {
			return;
		};
		if !frame.draw {
			self.proxy_shape(node, geometry, frame);
			return;
		}
		self.scene.shapes += 1;
		if self.scene.shapes > MAX_SHAPES {
			self.scene.full = true;
			self.scene.skipped += 1;
			return;
		}
		let (vertices, indices) = geometry::estimate(geometry);
		if !self.scene.fits(vertices, indices) {
			return;
		}
		let appearance = node.child(b"appearance").filter(|a| a.is(b"Appearance"));
		let moved = appearance
			.and_then(|a| a.child(b"textureTransform"))
			.filter(|t| t.is(b"TextureTransform"));
		let material = appearance
			.and_then(|a| a.child(b"material"))
			.filter(|m| m.is(b"Material"));
		let texture = appearance.and_then(|a| a.child(b"texture"));
		let mut deps: Vec<NodeId> = [Some(geometry), moved]
			.into_iter()
			.flatten()
			.map(NodeRef::id)
			.collect();
		for name in [&b"coord"[..], b"color", b"normal", b"texCoord", b"fontStyle"] {
			deps.extend(geometry.child(name).map(NodeRef::id));
		}
		let visited = &mut self.eval.visited;
		visited.extend(deps.iter().copied());
		visited.extend(
			[appearance, material, texture]
				.into_iter()
				.flatten()
				.map(NodeRef::id),
		);
		let dynamic = deps.iter().any(|&d| self.written(d, GEOMETRY));
		let base = self.eval.bases[frame.base as usize].clone();
		let map = texture.and_then(|t| self.scene.texture(t, &base));
		let textured = map.is_some();
		let built = geometry::build(geometry, textured, self.scene.partial, world.files());
		self.scene.skipped += built.skipped;
		self.scene.fonts_missing |= built.fonts_missing;
		let Some(built) = built.geometry else { return };
		let id = match material {
			Some(m) if self.written(m.id(), MATERIAL) => {
				let index = self.scene.dynamic_material(m, &built, map, world);
				self.eval.materials.push(MaterialRecord {
					index,
					node: m.id(),
					surface: matches!(built, Geometry::Polys(_)),
					colored: built.colored(),
					blend: self.scene.materials[index].alpha_mode == AlphaMode::Blend,
				});
				index
			},
			_ => self.scene.material(material, &built, map),
		};
		self.scene.rig = frame.rig;
		self.scene.scope = frame.scope;
		self.scene.dedup = !dynamic;
		let first = self.scene.positions.len() as u32;
		let triangles = matches!(built, Geometry::Polys(_));
		let (run, key) = self.scene.place(built, moved, frame.matrix, id);
		if triangles {
			self.eval.instances.push(Instance {
				shape: node.id(),
				trail: frame.trail,
				rig: frame.rig,
				indices: run.clone(),
				key,
				proxy: false,
				collidable: frame.collide && !geometry.is(b"Text"),
				bounds: (!dynamic).then(|| span(&self.scene.positions[first as usize..])),
			});
		}
		if dynamic {
			let s = self.eval.shapes.len() as u32;
			for &d in &deps {
				self.eval.deps.entry(d).or_default().push(s);
			}
			self.eval.shapes.push(ShapeRecord {
				shape: node.id(),
				rig: frame.rig,
				matrix: frame.matrix,
				scope: frame.scope,
				material: id,
				textured,
				first,
				count: self.scene.positions.len() as u32 - first,
				key,
				// Group-local until `finish` places it.
				indices: run,
			});
		}
	}

	/// Emits the triangles of `Shape` `node` (its `geometry`) under a
	/// `Collision` proxy into the proxies' geometry.
	fn proxy_shape(&mut self, node: NodeRef<'_>, geometry: NodeRef<'_>, frame: Frame) {
		let deps = &mut self.eval.proxy_deps;
		deps.insert(geometry.id());
		deps.extend(geometry.child(b"coord").map(NodeRef::id));
		self.proxies.shapes += 1;
		if self.proxies.shapes > MAX_SHAPES || geometry.is(b"Text") {
			self.proxies.skipped += usize::from(self.proxies.shapes > MAX_SHAPES);
			return;
		}
		let (vertices, indices) = geometry::estimate(geometry);
		if !self.proxies.fits(vertices, indices) {
			return;
		}
		let built = geometry::build(geometry, false, self.proxies.partial, self.world.files());
		self.proxies.skipped += built.skipped;
		let Some(built @ Geometry::Polys(_)) = built.geometry else {
			return;
		};
		self.proxies.rig = frame.rig;
		let first = self.proxies.positions.len();
		let (run, key) = self.proxies.place(built, None, frame.matrix, 0);
		self.eval.instances.push(Instance {
			shape: node.id(),
			trail: frame.trail,
			rig: frame.rig,
			indices: run,
			key,
			proxy: true,
			collidable: true,
			bounds: Some(span(&self.proxies.positions[first..])),
		});
	}

	/// The mesh and its records.
	fn finish(self) -> Eval {
		let scene = self.scene;
		let (indices, parts) = scene.groups.finish();
		// Shape records' runs, group-local so far, into the mesh's indices.
		let mut eval = self.eval;
		for record in &mut eval.shapes {
			let (primitive, material, scope) = record.key;
			let start = parts
				.iter()
				.find(|p| (p.primitive, p.material, p.scope) == (primitive, Some(material), scope))
				.map_or_default(|p| p.range.start);
			record.indices = start + record.indices.start..start + record.indices.end;
		}
		let (proxy_indices, proxy_parts) = self.proxies.groups.finish();
		for instance in &mut eval.instances {
			let (primitive, material, scope) = instance.key;
			let parts = if instance.proxy { &proxy_parts } else { &parts };
			let start = parts
				.iter()
				.find(|p| (p.primitive, p.material, p.scope) == (primitive, Some(material), scope))
				.map_or_default(|p| p.range.start);
			instance.indices = start + instance.indices.start..start + instance.indices.end;
		}
		eval.proxy = Proxy { positions: self.proxies.positions, indices: proxy_indices };
		let rigged = eval.rig.len() > 1;
		let scoped = self.scopes.len() > 1;
		let world = self.world;
		eval
			.viewpoints
			.sort_by_key(|id| world.arena()[id.index()].order);
		let info = self.info.map(|(_, id)| {
			let node = world.node(id);
			WorldInfo {
				title: node.strs(b"title").first().cloned().unwrap_or_default(),
				info:  node.strs(b"info").to_vec(),
			}
		});
		let stats = Stats {
			vertices:  scene.positions.len(),
			faces:     scene.faces,
			triangles: scene.triangles,
			lines:     scene.lines,
			points:    scene.points,
			skipped:   scene.skipped,
		};
		eval.mesh = Mesh {
			positions: scene.positions,
			normals: scene.normals,
			colors: scene.any_color.then_some(scene.colors),
			uvs: scene.any_uv.then_some(scene.uvs),
			indices,
			parts,
			materials: scene.materials,
			info,
			nodes: rigged.then_some(scene.nodes),
			rig: if rigged {
				vec![RigNode { matrix: Some(Mat4::IDENTITY) }; eval.rig.len()]
			} else {
				Vec::new()
			},
			scopes: if scoped { self.scopes } else { Vec::new() },
			fonts_missing: scene.fonts_missing,
			stats,
			..Mesh::default()
		};
		// The scene as loaded: seen from the bound viewpoint (placed with
		// the rig as read, a viewer at the spec's default viewpoint).
		let stacks = initial_stacks(&eval);
		let rigs = eval.rig_matrices(world, &Viewer::at(&Viewpoint::default()));
		let (bound, _) = eval.bound(world, &stacks, rigs.view());
		let rigs = eval.rig_matrices(world, &Viewer::at(&bound.unwrap_or_default()));
		let (bound, navigation) = eval.bound(world, &stacks, rigs.view());
		eval.mesh.environment = eval.environment(world, &stacks, rigs.view());
		let (ids, viewpoints) = eval
			.viewpoints
			.iter()
			.filter_map(|&id| {
				let (m, _) = eval.placement(id, rigs.view())?;
				Some((id, viewpoint(world.node(id), m)?))
			})
			.unzip();
		eval.viewpoints = ids;
		eval.mesh.viewpoints = viewpoints;
		let mut backgrounds = self.backgrounds;
		backgrounds.sort_by_key(|&(order, _)| order);
		eval.mesh.backgrounds = backgrounds
			.iter()
			.map(|&(_, id)| eval.background(world.node(id), rigs.view()).faces)
			.collect();
		eval.mesh.viewpoint = bound;
		eval.mesh.navigation = navigation;
		for found in &mut eval.found_inlines {
			if let Some(Some(rig)) = rigs.nodes.get(found.rig as usize) {
				found.inline.transform = *rig * found.inline.transform;
			}
		}
		for (rig, matrix) in eval.mesh.rig.iter_mut().zip(rigs.nodes) {
			rig.matrix = matrix;
		}
		eval
	}
}

/// The mesh being emitted.
#[derive(Default)]
struct Scene {
	/// The input is a growing prefix.
	partial:       bool,
	/// Positions.
	positions:     Vec<Vec3>,
	/// Normals (zero: flat).
	normals:       Vec<Vec3>,
	/// Colors (white where none).
	colors:        Vec<Rgba8>,
	/// Whether any vertex has a color.
	any_color:     bool,
	/// Texture coordinates (zero where none).
	uvs:           Vec<Vec2>,
	/// Whether any vertex has a texture coordinate.
	any_uv:        bool,
	/// Rig node per vertex.
	nodes:         Vec<u32>,
	/// The rig node of the shape being emitted.
	rig:           u32,
	/// The light scope of the shape being emitted.
	scope:         u32,
	/// Share vertices with equal attributes within a shape (not for shapes
	/// whose vertices change: their count must not depend on the values).
	dedup:         bool,
	/// Index runs per (primitive, material, scope).
	groups:        Groups,
	/// Indices emitted.
	indices:       usize,
	/// Materials.
	materials:     Vec<Material>,
	/// Materials by [`look_hash`] (candidates; `same_look` decides).
	looks:         HashMap<u64, Vec<usize>>,
	/// Decoded `PixelTexture` images by node (`USE` shares one).
	pixels:        HashMap<NodeId, Option<Arc<Pixels>>>,
	/// Polygon triangulation scratch.
	triangulate:   Triangulator,
	/// Faces emitted.
	faces:         usize,
	/// Triangles emitted.
	triangles:     usize,
	/// Segments emitted.
	lines:         usize,
	/// Points emitted.
	points:        usize,
	/// Constructs skipped.
	skipped:       usize,
	/// Shapes instantiated.
	shapes:        usize,
	/// A `Text` drew nothing for want of a font.
	fonts_missing: bool,
	/// A budget ran out: the walk stops.
	full:          bool,
}

/// A group key of the mesh's parts: primitive, material, light scope.
type Key = (Primitive, usize, u32);

impl Scene {
	/// Builds shape `shape`'s geometry (with texture coordinates when
	/// `textured`) and places it under `matrix` with material `material`:
	/// its run of its group's indices, and the group.
	fn emit(
		&mut self,
		world: &World,
		shape: NodeRef<'_>,
		matrix: Mat4,
		material: usize,
		textured: bool,
	) -> Option<(Range<u32>, Key)> {
		let geometry = shape.child(b"geometry")?;
		let built = geometry::build(geometry, textured, self.partial, world.files());
		self.skipped += built.skipped;
		self.fonts_missing |= built.fonts_missing;
		Some(self.place(built.geometry?, texture_transform_of(shape), matrix, material))
	}

	/// Places built geometry under `matrix` with material `material`, its
	/// texture coordinates moved by `moved`.
	fn place(
		&mut self,
		mut built: Geometry,
		moved: Option<NodeRef<'_>>,
		matrix: Mat4,
		material: usize,
	) -> (Range<u32>, Key) {
		if let (Some(t), Geometry::Polys(Polys { uvs: Some(uvs), .. })) = (moved, &mut built) {
			let t = texture_transform(t);
			for uv in uvs {
				*uv = t.transform_point2(*uv);
			}
		}
		let primitive = match built {
			Geometry::Polys(_) => Primitive::Triangles,
			Geometry::Strokes(_) => Primitive::Lines,
			Geometry::Dots(_) => Primitive::Points,
		};
		let key = (primitive, material, self.scope);
		let start = self.target(key).len() as u32;
		match built {
			Geometry::Polys(polys) => self.polys(polys, matrix, key),
			Geometry::Strokes(strokes) => self.strokes(strokes, matrix, key),
			Geometry::Dots(dots) => self.dots(dots, matrix, key),
		}
		let end = self.target(key).len() as u32;
		(start..end, key)
	}

	/// The index list of group `key`.
	fn target(&mut self, (primitive, material, scope): Key) -> &mut Vec<u32> {
		self.groups.target_scoped(primitive, Some(material), scope)
	}

	/// The map of a texture node: an `ImageTexture` with a local url
	/// (resolved from `base`), or a `PixelTexture` with an image. A
	/// `MovieTexture` is not decoded: none.
	fn texture(&mut self, texture: NodeRef<'_>, base: &str) -> Option<Map> {
		let source = match texture.kind() {
			b"ImageTexture" => {
				let urls: Vec<String> = texture
					.strs(b"url")
					.iter()
					.filter(|url| !remote(url))
					.map(|url| resolve(base, url))
					.collect();
				if urls.is_empty() {
					return None;
				}
				MapSource::Files(urls)
			},
			b"PixelTexture" => MapSource::Pixels(self.pixel_texture(texture)?),
			_ => return None,
		};
		let wrap = |repeat: bool| if repeat { Wrap::Repeat } else { Wrap::Clamp };
		Some(Map {
			wrap: [wrap(texture.flag(b"repeatS", true)), wrap(texture.flag(b"repeatT", true))],
			blend: Blend::Vrml,
			..Map::new(source)
		})
	}

	/// The image of `PixelTexture` `node` (decoded once per node; a
	/// malformed one is counted once); None when it has none (yet).
	fn pixel_texture(&mut self, node: NodeRef<'_>) -> Option<Arc<Pixels>> {
		if let Some(cached) = self.pixels.get(&node.id()) {
			return cached.clone();
		}
		let image = if self.partial && !node.closed() {
			None
		} else if let Ok(image) = pixels(node.nums(b"image").0) {
			image.map(Arc::new)
		} else {
			self.skipped += 1;
			None
		};
		self.pixels.insert(node.id(), image.clone());
		image
	}

	/// The material of a shape with `Material` `node` (None: lighting off)
	/// drawing `geometry` with `map`, shared with an equal one.
	fn material(
		&mut self,
		node: Option<NodeRef<'_>>,
		geometry: &Geometry,
		map: Option<Map>,
	) -> usize {
		let mut m = base_material(geometry, map);
		look(&mut m, node, matches!(geometry, Geometry::Polys(_)), geometry.colored());
		let hash = look_hash(&m);
		if let Some(ids) = self.looks.get(&hash)
			&& let Some(&id) = ids.iter().find(|&&id| self.materials[id].same_look(&m))
		{
			return id;
		}
		m.name = match node.and_then(NodeRef::def) {
			Some(def) => String::from_utf8_lossy(def).into_owned(),
			None => format!("vrml{}", self.materials.len()),
		};
		let id = self.materials.len();
		self.materials.push(m);
		self.looks.entry(hash).or_default().push(id);
		id
	}

	/// A material of its own for `Material` `node`, whose values change.
	fn dynamic_material(
		&mut self,
		node: NodeRef<'_>,
		geometry: &Geometry,
		map: Option<Map>,
		world: &World,
	) -> usize {
		let mut m = base_material(geometry, map);
		look(&mut m, Some(node), matches!(geometry, Geometry::Polys(_)), geometry.colored());
		m.dynamic = true;
		let transparency = world.find(node.id(), b"transparency");
		if matches!(geometry, Geometry::Polys(_))
			&& transparency.is_some_and(|t| world.is_reached(node.id(), t))
		{
			m.alpha_mode = AlphaMode::Blend;
		}
		m.name = match node.def() {
			Some(def) => String::from_utf8_lossy(def).into_owned(),
			None => format!("vrml{}", self.materials.len()),
		};
		self.materials.push(m);
		self.materials.len() - 1
	}

	/// Whether `vertices` more vertices and `indices` more indices fit the
	/// budget (counting a skip and stopping the walk when not).
	const fn fits(&mut self, vertices: usize, indices: usize) -> bool {
		let fits = self.positions.len().saturating_add(vertices) <= MAX_VERTICES
			&& self.indices.saturating_add(indices) <= MAX_INDICES;
		if !fits {
			self.full = true;
			self.skipped += 1;
		}
		fits
	}

	/// Adds a vertex.
	fn vertex(&mut self, p: Vec3, n: Vec3, color: Option<Rgba8>, uv: Option<Vec2>) -> u32 {
		let id = self.positions.len() as u32;
		self.positions.push(p);
		self.normals.push(n);
		self.colors.push(color.unwrap_or(WHITE));
		self.any_color |= color.is_some();
		self.uvs.push(uv.unwrap_or_default());
		self.any_uv |= uv.is_some();
		self.nodes.push(self.rig);
		id
	}

	/// Emits faces under `m` into group `key`; faces with a non-finite
	/// position, normal or texture coordinate, or (triangulated) without
	/// area, are skipped.
	fn polys(&mut self, mut p: Polys, m: Mat4, key: Key) {
		let bound: usize = p.sizes.iter().map(|&s| s as usize - 2).sum();
		if p.sizes.is_empty() || !self.fits(p.corners.len(), bound * 3) {
			return;
		}
		let linear = Mat3::from_mat4(m);
		let mirrored = linear.determinant() < 0.0;
		if !p.ccw ^ mirrored {
			let mut start = 0;
			for &size in &p.sizes {
				let run = start..start + size as usize;
				p.corners[run.clone()].reverse();
				if let Some(c) = &mut p.colors {
					c[run.clone()].reverse();
				}
				if let Some(c) = &mut p.uvs {
					c[run.clone()].reverse();
				}
				if let Some(c) = &mut p.normals {
					c[run.clone()].reverse();
				}
				start = run.end;
			}
		}
		let placed: Vec<Vec3> = p.points.iter().map(|&q| m.transform_point3(q)).collect();
		let to_frame = normal_matrix(linear);
		let normals: Vec<Vec3> = match &p.normals {
			Some(given) => given
				.iter()
				.map(|&n| {
					if n.is_finite() {
						(to_frame * n).normalize_or_zero()
					} else {
						Vec3::NAN
					}
				})
				.collect(),
			None if p.crease > 0.0 => {
				// Stored windings face the front in the frame; mirrored, they
				// face the back locally.
				let front = if mirrored { -1.0 } else { 1.0 };
				p.crease_normals()
					.into_iter()
					.map(|n| (to_frame * (n * front)).normalize_or_zero())
					.collect()
			},
			None => vec![Vec3::ZERO; p.corners.len()],
		};
		let mut seen: HashMap<[u32; 7], u32> = HashMap::default();
		let mut ids = Vec::new();
		let mut flat: Vec<Vec3> = Vec::new();
		let mut tris: Vec<u32> = Vec::new();
		let (mut faces, mut triangles) = (0, 0);
		let mut start = 0;
		for &size in &p.sizes {
			let run = start..start + size as usize;
			start = run.end;
			let finite = run.clone().all(|k| {
				placed[p.corners[k] as usize].is_finite()
					&& normals[k].is_finite()
					&& p.uvs.as_ref().is_none_or(|uvs| uvs[k].is_finite())
			});
			if !finite {
				self.skipped += 1;
				continue;
			}
			tris.clear();
			flat.clear();
			flat.extend(run.clone().map(|k| placed[p.corners[k] as usize]));
			let count = p.triangulate(&flat, &mut self.triangulate, &mut tris);
			if count == 0 {
				self.skipped += 1;
				continue;
			}
			ids.clear();
			for k in run {
				let point = p.corners[k];
				let color = p.colors.as_ref().map(|c| c[k]);
				let uv = p.uvs.as_ref().map(|c| c[k]);
				let n = normals[k];
				let [u, v] = uv.unwrap_or_default().to_array().map(f32::to_bits);
				let key = [
					point,
					color.map_or_default(|c| u32::from_ne_bytes(c.0)),
					u,
					v,
					n.x.to_bits(),
					n.y.to_bits(),
					n.z.to_bits(),
				];
				let id = match seen.get(&key) {
					Some(&id) if self.dedup => id,
					_ => {
						let id = self.vertex(placed[point as usize], n, color, uv);
						seen.insert(key, id);
						id
					},
				};
				ids.push(id);
			}
			let target = self.target(key);
			target.extend(tris.iter().map(|&c| ids[c as usize]));
			faces += 1;
			triangles += count;
		}
		self.faces += faces;
		self.triangles += triangles;
		self.indices += triangles * 3;
	}

	/// Emits polylines under `m` into group `key`; polylines through a
	/// non-finite position are skipped.
	fn strokes(&mut self, s: Strokes, m: Mat4, key: Key) {
		let segments: usize = s.sizes.iter().map(|&n| n as usize - 1).sum();
		if s.sizes.is_empty() || !self.fits(s.corners.len(), segments * 2) {
			return;
		}
		let placed: Vec<Vec3> = s.points.iter().map(|&q| m.transform_point3(q)).collect();
		let mut seen: HashMap<[u32; 2], u32> = HashMap::default();
		let mut ids = Vec::new();
		let mut emitted = 0;
		let mut start = 0;
		for &size in &s.sizes {
			let run = start..start + size as usize;
			start = run.end;
			if !run
				.clone()
				.all(|k| placed[s.corners[k] as usize].is_finite())
			{
				self.skipped += 1;
				continue;
			}
			ids.clear();
			for k in run {
				let point = s.corners[k];
				let color = s.colors.as_ref().map(|c| c[k]);
				let key = [point, color.map_or_default(|c| u32::from_ne_bytes(c.0))];
				let id = match seen.get(&key) {
					Some(&id) if self.dedup => id,
					_ => {
						let id = self.vertex(placed[point as usize], Vec3::ZERO, color, None);
						seen.insert(key, id);
						id
					},
				};
				ids.push(id);
			}
			let target = self.target(key);
			for pair in ids.array_windows::<2>() {
				target.extend_from_slice(pair);
			}
			emitted += size as usize - 1;
		}
		self.lines += emitted;
		self.indices += emitted * 2;
	}

	/// Emits points under `m` into group `key`; non-finite ones are
	/// skipped.
	fn dots(&mut self, d: Dots, m: Mat4, key: Key) {
		let n = d.points.len();
		if n == 0 || !self.fits(n, n) {
			return;
		}
		let mut ids = Vec::with_capacity(n);
		for (i, &p) in d.points.iter().enumerate() {
			let p = m.transform_point3(p);
			if !p.is_finite() {
				self.skipped += 1;
				continue;
			}
			let color = d.colors.as_ref().map(|c| c[i]);
			ids.push(self.vertex(p, Vec3::ZERO, color, None));
		}
		self.points += ids.len();
		self.indices += ids.len();
		self.target(key).extend_from_slice(&ids);
	}
}

/// Model space ← rig node `rig`'s frame given the rig matrices `nodes`
/// (empty: every node at identity); None when hidden.
pub(super) fn rig_frame(nodes: &[Option<Mat4>], rig: u32) -> Option<Mat4> {
	match nodes.get(rig as usize) {
		Some(m) => *m,
		None if nodes.is_empty() => Some(Mat4::IDENTITY),
		None => None,
	}
}

/// The bounds of `positions` (empty: inverted, containing nothing).
fn span(positions: &[Vec3]) -> (Vec3, Vec3) {
	positions
		.iter()
		.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &p| (lo.min(p), hi.max(p)))
}

/// A shape's `TextureTransform`, if its appearance has one.
fn texture_transform_of(shape: NodeRef<'_>) -> Option<NodeRef<'_>> {
	shape
		.child(b"appearance")
		.filter(|a| a.is(b"Appearance"))
		.and_then(|a| a.child(b"textureTransform"))
		.filter(|t| t.is(b"TextureTransform"))
}

/// The material every VRML look starts from: defined, one-sided for solid
/// faces, the map on surfaces only.
fn base_material(geometry: &Geometry, map: Option<Map>) -> Material {
	let mut m = Material::named(String::new());
	m.defined = true;
	m.one_sided = matches!(geometry, Geometry::Polys(p) if p.solid);
	if matches!(geometry, Geometry::Polys(_)) {
		m.diffuse_map = map;
	}
	m
}

/// Sets `m`'s colors from `Material` `node` (None: lighting off, §6.3) for
/// a `surface` (else lines or points: unlit in their emissive color, opaque
/// per Table 4.5) whose geometry is `colored`.
fn look(m: &mut Material, node: Option<NodeRef<'_>>, surface: bool, colored: bool) {
	let Some(mat) = node else {
		m.unlit = true;
		m.diffuse = Some([1.0; 3]);
		return;
	};
	let emissive = unit3(mat.floats(b"emissiveColor", [0.0; 3]));
	m.emissive = (emissive != [0.0; 3]).then_some(emissive);
	if surface {
		m.opacity = (1.0 - mat.float(b"transparency", 0.0)).clamp(0.0, 1.0);
		let diffuse = unit3(mat.floats(b"diffuseColor", [0.8; 3]));
		m.unlit = false;
		m.diffuse = Some(if colored { [1.0; 3] } else { diffuse });
		m.specular = Some(unit3(mat.floats(b"specularColor", [0.0; 3])));
		m.shininess = Some(mat.float(b"shininess", 0.2).clamp(0.0, 1.0) * 128.0);
		m.ambient = mat.float(b"ambientIntensity", 0.2).clamp(0.0, 1.0);
	} else {
		m.opacity = 1.0;
		m.unlit = true;
		m.diffuse = Some(if colored { [1.0; 3] } else { emissive });
	}
}

/// Each channel clamped to 0..=1.
fn unit3(c: [f32; 3]) -> [f32; 3] {
	c.map(|v| v.clamp(0.0, 1.0))
}

/// A hash of every property `Material::same_look` compares (an embedded
/// image by its size only; `same_look` tells equal hashes apart).
fn look_hash(m: &Material) -> u64 {
	// −0 and 0 look the same.
	let bits = |v: f32| (v + 0.0).to_bits();
	let mut h = aiden_hash::hasher();
	m.defined.hash(&mut h);
	m.diffuse.map(|c| c.map(bits)).hash(&mut h);
	m.specular.map(|c| c.map(bits)).hash(&mut h);
	m.shininess.map(bits).hash(&mut h);
	bits(m.ambient).hash(&mut h);
	bits(m.opacity).hash(&mut h);
	m.emissive.map(|c| c.map(bits)).hash(&mut h);
	m.unlit.hash(&mut h);
	m.one_sided.hash(&mut h);
	if let Some(map) = &m.diffuse_map {
		match &map.source {
			MapSource::Files(paths) => paths.hash(&mut h),
			MapSource::Pixels(image) => (image.width, image.height, image.components).hash(&mut h),
			MapSource::Encoded { name, .. } => name.hash(&mut h),
		}
		map.scale.to_array().map(bits).hash(&mut h);
		map.offset.to_array().map(bits).hash(&mut h);
		map.wrap.hash(&mut h);
		map.blend.hash(&mut h);
	}
	h.finish()
}

/// Light `node` placed by `frame` (model space ← its frame; None: under a
/// choice or level not drawn, which turns it off): off lights keep their
/// place with no intensity.
fn light(node: NodeRef<'_>, frame: Option<Mat4>, scoped: bool) -> Light {
	let unit = |v: f32| v.clamp(0.0, 1.0);
	let position = Vec3::from(node.floats(b"location", [0.0; 3]));
	let radius = node.float(b"radius", 100.0).max(0.0);
	let attenuation = node
		.floats(b"attenuation", [1.0, 0.0, 0.0])
		.map(|a| a.max(0.0));
	let direction = Vec3::from(node.floats(b"direction", [0.0, 0.0, -1.0]));
	let mut on = node.flag(b"on", true);
	let frame = frame.filter(|m| m.is_finite() && m.determinant().abs() > f32::MIN_POSITIVE);
	on &= frame.is_some();
	let frame = frame.unwrap_or(Mat4::IDENTITY);
	let (kind, frame) = match node.kind() {
		b"DirectionalLight" => {
			let along = Mat3::from_mat4(frame) * direction;
			let along = along.try_normalize();
			on &= along.is_some();
			let direction = along.unwrap_or(Vec3::NEG_Z);
			(LightKind::Directional { direction }, Mat4::IDENTITY)
		},
		b"PointLight" => (LightKind::Point { position, radius, attenuation }, frame),
		_ => (
			LightKind::Spot {
				position,
				radius,
				attenuation,
				direction,
				beam: node.float(b"beamWidth", FRAC_PI_2).clamp(0.0, FRAC_PI_2),
				cutoff: node.float(b"cutOffAngle", FRAC_PI_4).clamp(0.0, FRAC_PI_2),
			},
			frame,
		),
	};
	let finite = [position.to_array(), attenuation, direction.to_array()]
		.into_iter()
		.flatten()
		.all(f32::is_finite);
	let on = on && finite;
	Light {
		color: unit3(node.floats(b"color", [1.0; 3])),
		intensity: if on {
			unit(node.float(b"intensity", 1.0))
		} else {
			0.0
		},
		ambient: if on {
			unit(node.float(b"ambientIntensity", 0.0))
		} else {
			0.0
		},
		kind,
		scoped,
		frame,
	}
}

/// Viewpoint `node` in the frame `m` (model space ← its parent's): its
/// pose, name, description and `jump`; None when its position is not
/// finite.
fn viewpoint(node: NodeRef<'_>, m: Mat4) -> Option<Viewpoint> {
	let position = m.transform_point3(Vec3::from(node.floats(b"position", [0.0, 0.0, 10.0])));
	let orientation = rotation(node.floats(b"orientation", [0.0, 0.0, 1.0, 0.0]));
	let linear = Mat3::from_mat4(m);
	let direction = (linear * (orientation * Vec3::NEG_Z)).normalize_or(Vec3::NEG_Z);
	let up = (linear * (orientation * Vec3::Y)).normalize_or(Vec3::Y);
	let fov = node.float(b"fieldOfView", FRAC_PI_4);
	let fov = if fov > 0.0 && fov < PI {
		fov
	} else {
		FRAC_PI_4
	};
	position.is_finite().then(|| Viewpoint {
		position,
		direction,
		up,
		fov,
		ortho: None,
		name: node.def().map(|d| String::from_utf8_lossy(d).into_owned()),
		description: node
			.strs(b"description")
			.first()
			.cloned()
			.unwrap_or_default(),
		jump: node.flag(b"jump", true),
	})
}

/// `NavigationInfo` `node`'s values, unscaled.
fn navigation(node: NodeRef<'_>) -> Navigation {
	let defaults = Navigation::default();
	let types = if node.has(b"type") {
		node.strs(b"type").to_vec()
	} else {
		defaults.types
	};
	let avatar = node.nums(b"avatarSize").0;
	let mut size = defaults.avatar;
	if node.has(b"avatarSize") {
		for (k, &v) in avatar.iter().take(3).enumerate() {
			size[k] = (v as f32).max(0.0);
		}
	}
	Navigation {
		types,
		speed: node.float(b"speed", 1.0).max(0.0),
		avatar: size,
		visibility_limit: node.float(b"visibilityLimit", 0.0).max(0.0),
		headlight: node.flag(b"headlight", true),
	}
}

/// The mean scale of `m`'s linear part (the cube root of its volume
/// change): how a frame scales lengths along no particular axis.
fn mean_scale(m: Mat4) -> f32 {
	let s = Mat3::from_mat4(m).determinant().abs().cbrt();
	if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// The rotation nearest `m` (columns made orthonormal); identity when
/// degenerate.
pub(super) fn orthonormal(m: Mat3) -> Mat3 {
	let x = m.x_axis.normalize_or_zero();
	let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
	let z = x.cross(y);
	if z == Vec3::ZERO {
		Mat3::IDENTITY
	} else {
		Mat3::from_cols(x, y, z)
	}
}

/// The level `LOD` `node` (of `count` levels, its parent frame `base`,
/// model space ← it) shows to `viewer` (§6.26): the number of ranges the
/// viewer's distance to `center`, measured in the LOD's frame, reaches.
fn lod_level(node: NodeRef<'_>, base: Mat4, viewer: &Viewer, count: usize) -> usize {
	let range = node.nums(b"range").0;
	let eye = base.inverse().transform_point3(viewer.position);
	let center = Vec3::from(node.floats(b"center", [0.0; 3]));
	let d = f64::from(eye.distance(center));
	if !d.is_finite() {
		return 0;
	}
	let k = range.iter().take_while(|&&r| d >= r).count();
	k.min(count.saturating_sub(1))
}

/// The rotation `Billboard` `node` (its parent frame `base`, model space ←
/// it) turns by to face `viewer` (§6.6): about `axisOfRotation`, its local
/// Z into the plane of the axis and the viewer; with a zero axis, Z at the
/// viewer and Y along the viewer's up. Identity where undefined (the viewer
/// on the axis).
fn billboard(node: NodeRef<'_>, base: Mat4, viewer: &Viewer) -> Mat4 {
	let inverse = base.inverse();
	if !inverse.is_finite() {
		return Mat4::IDENTITY;
	}
	let eye = inverse.transform_point3(viewer.position);
	let axis = Vec3::from(node.floats(b"axisOfRotation", [0.0, 1.0, 0.0]));
	if axis == Vec3::ZERO {
		let Some(z) = eye.try_normalize() else {
			return Mat4::IDENTITY;
		};
		let up = inverse.transform_vector3(viewer.orientation * Vec3::Y);
		let Some(x) = up.cross(z).try_normalize() else {
			return Mat4::IDENTITY;
		};
		return Mat4::from_mat3(Mat3::from_cols(x, z.cross(x), z));
	}
	let Some(a) = axis.try_normalize() else {
		return Mat4::IDENTITY;
	};
	let to_eye = eye - a * eye.dot(a);
	let z = Vec3::Z - a * a.z;
	if to_eye.length() < 1e-6 || z.length() < 1e-6 {
		return Mat4::IDENTITY;
	}
	let angle = a.dot(z.cross(to_eye)).atan2(z.dot(to_eye));
	Mat4::from_axis_angle(a, angle)
}

/// A `PixelTexture` image that is not a valid `SFImage`.
struct Malformed;

/// The `SFImage` `nums` (width, height, components, then width × height
/// pixels from the bottom row up, each packing its components high byte
/// first) as straight RGBA rows from the top; None for an empty image.
fn pixels(nums: &[f64]) -> Result<Option<Pixels>, Malformed> {
	if nums.is_empty() {
		return Ok(None);
	}
	let int = |v: f64| {
		(v >= 0.0 && v.fract() == 0.0 && v <= f64::from(u32::MAX))
			.then_some(v as u64)
			.ok_or(Malformed)
	};
	let [w, h, c] = *nums.first_chunk::<3>().ok_or(Malformed)?;
	let (w, h, components) = (int(w)?, int(h)?, int(c)?);
	if w == 0 || h == 0 {
		return Ok(None);
	}
	if !(1..=4).contains(&components) {
		return Err(Malformed);
	}
	let count = w
		.checked_mul(h)
		.filter(|&n| n <= MAX_PIXELS)
		.ok_or(Malformed)?;
	let data = &nums[3..];
	if data.len() as u64 != count {
		return Err(Malformed);
	}
	let limit = 1u64 << (8 * components);
	let (w, h) = (w as usize, h as usize);
	let mut rgba = Vec::with_capacity(w * h);
	for row in data.chunks_exact(w).rev() {
		for &v in row {
			let v = int(v)?;
			if v >= limit {
				return Err(Malformed);
			}
			let byte = |shift: u32| (v >> shift) as u8;
			rgba.push(match components {
				1 => Rgba8::new(byte(0), byte(0), byte(0), 255),
				2 => Rgba8::new(byte(8), byte(8), byte(8), byte(0)),
				3 => Rgba8::new(byte(16), byte(8), byte(0), 255),
				_ => Rgba8::new(byte(24), byte(16), byte(8), byte(0)),
			});
		}
	}
	Ok(Some(Pixels { width: w as u32, height: h as u32, rgba, components: components as u8 }))
}

/// A `TextureTransform`'s 2D matrix (VRML97 §6.49): −C · S · R · C · T.
fn texture_transform(node: NodeRef<'_>) -> Affine2 {
	let c = Vec2::from(node.floats(b"center", [0.0; 2]));
	let s = Vec2::from(node.floats(b"scale", [1.0; 2]));
	let r = node.float(b"rotation", 0.0);
	let t = Vec2::from(node.floats(b"translation", [0.0; 2]));
	Affine2::from_translation(-c)
		* Affine2::from_scale(s)
		* Affine2::from_angle(r)
		* Affine2::from_translation(c + t)
}

/// A `Transform`'s matrix: T · C · R · SR · S · −SR · −C.
fn transform(node: NodeRef<'_>) -> Mat4 {
	let t = Vec3::from(node.floats(b"translation", [0.0; 3]));
	let c = Vec3::from(node.floats(b"center", [0.0; 3]));
	let s = Vec3::from(node.floats(b"scale", [1.0; 3]));
	let r = rotation(node.floats(b"rotation", [0.0, 0.0, 1.0, 0.0]));
	let sr = rotation(node.floats(b"scaleOrientation", [0.0, 0.0, 1.0, 0.0]));
	Mat4::from_translation(t + c)
		* Mat4::from_quat(r * sr)
		* Mat4::from_scale(s)
		* Mat4::from_quat(sr.inverse())
		* Mat4::from_translation(-c)
}

/// The matrix normals transform by: the inverse transpose of `linear` (itself
/// when singular).
fn normal_matrix(linear: Mat3) -> Mat3 {
	let det = linear.determinant();
	if det.is_finite() && det.abs() > f32::MIN_POSITIVE {
		linear.inverse().transpose()
	} else {
		linear
	}
}
