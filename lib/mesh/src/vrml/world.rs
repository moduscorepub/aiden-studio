//! The live scene: an owned arena of nodes converted from the parse tree
//! (`DEF`/`USE` share one [`NodeId`]), with every declaration's value, the
//! routes and `IS` links between them, the bindable nodes' stacks, and the
//! [`Mesh`] and per-frame [`Pose`] evaluated from them (`eval`).
//!
//! Field values change through [`World::set`] (what events do, `events`);
//! each change is classified by what it affects (a frame of the rig, a
//! dynamic material, a shape's vertices, the environment, or the structure)
//! and the next [`World::tick`] brings the pose (or, for structure, the
//! whole mesh) up to date.

use std::{borrow::Cow, rc::Rc};

use aiden_color::Rgba8;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{Mat3, Mat4, Quat, Vec2, Vec3};

use super::{
	Version,
	eval::{self, Eval, Rigs},
	events::Events,
	header,
	interface::{self, Access, Decl, Declares, Direction, FieldType, Initial},
	remote,
	syntax::{self, Fields},
};
use crate::{
	Environment, Error, Files, Input, Material, Mesh, Navigation, Resource, Unsupported, Viewpoint,
};

/// A node of a [`World`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
	/// Its position in the world's arena.
	pub const fn index(self) -> usize {
		self.0 as usize
	}

	/// The node at arena position `index`.
	pub(super) const fn new(index: usize) -> Self {
		Self(index as u32)
	}
}

/// A field's value (§5): numbers for every numeric type (one per component),
/// strings, a boolean, or nodes.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
	/// Numbers, and whether the list was complete (a partial input may cut
	/// it).
	Nums(Vec<f64>, bool),
	/// Strings.
	Strs(Vec<String>),
	/// `SFBool`.
	Bool(bool),
	/// `SFNode` (None: `NULL`).
	Node(Option<NodeId>),
	/// `MFNode`.
	Nodes(Vec<NodeId>),
}

impl Value {
	/// The default value of a field of type `ty` (§4.9.2 for undeclared
	/// defaults): FALSE, zeros, the `0 0 1 0` rotation, `0 0 0` image, empty
	/// strings and lists, `NULL`.
	pub fn of_type(ty: FieldType) -> Self {
		match ty {
			FieldType::SfBool => Self::Bool(false),
			FieldType::SfNode => Self::Node(None),
			FieldType::MfNode => Self::Nodes(Vec::new()),
			FieldType::SfString => Self::Strs(vec![String::new()]),
			FieldType::MfString => Self::Strs(Vec::new()),
			FieldType::SfRotation => Self::Nums(vec![0.0, 0.0, 1.0, 0.0], true),
			FieldType::SfImage => Self::Nums(vec![0.0; 3], true),
			FieldType::SfColor | FieldType::SfVec3f => Self::Nums(vec![0.0; 3], true),
			FieldType::SfVec2f => Self::Nums(vec![0.0; 2], true),
			FieldType::SfFloat | FieldType::SfInt32 | FieldType::SfTime => Self::Nums(vec![0.0], true),
			FieldType::MfColor
			| FieldType::MfFloat
			| FieldType::MfInt32
			| FieldType::MfRotation
			| FieldType::MfTime
			| FieldType::MfVec2f
			| FieldType::MfVec3f => Self::Nums(Vec::new(), true),
		}
	}

	/// A standard declaration's default (`ty` its type); None for events.
	fn initial(initial: Initial, ty: FieldType) -> Option<Self> {
		Some(match initial {
			Initial::None => return None,
			Initial::Bool(b) => Self::Bool(b),
			Initial::Nums(v) => Self::Nums(v.to_vec(), true),
			Initial::Strs(v) => Self::Strs(v.iter().map(|&s| s.to_owned()).collect()),
			Initial::Nodes => Self::of_type(ty),
		})
	}

	/// The nodes it holds.
	pub fn nodes(&self) -> &[NodeId] {
		match self {
			Self::Node(Some(id)) => std::slice::from_ref(id),
			Self::Nodes(ids) => ids,
			_ => &[],
		}
	}
}

/// A declaration of a `PROTO`, `EXTERNPROTO` or `Script` interface.
#[derive(Clone, Debug, PartialEq)]
pub struct Declared {
	/// How it takes part in events.
	pub access:  Access,
	/// Its type.
	pub ty:      FieldType,
	/// Its name.
	pub name:    Box<[u8]>,
	/// Its default (fields and exposedFields; an `EXTERNPROTO` not loaded
	/// has none: the type's default applies).
	pub initial: Option<Value>,
}

/// Where a node's declarations come from.
#[derive(Clone, Copy, Debug)]
enum Iface {
	/// A standard node type's.
	Standard(&'static [Decl]),
	/// `World::declared[i]` (prototype instances, scripts).
	Declared(u32),
	/// An unknown node type: none.
	Unknown,
}

/// The declarations of a node, either kind.
enum Decls<'a> {
	/// A standard node type's.
	Standard(&'a [Decl]),
	/// A prototype's or script's.
	Declared(&'a [Declared]),
}

impl Declares for Decls<'_> {
	fn count(&self) -> usize {
		match self {
			Self::Standard(d) => d.len(),
			Self::Declared(d) => d.len(),
		}
	}

	fn name(&self, i: usize) -> &[u8] {
		match self {
			Self::Standard(d) => d[i].name,
			Self::Declared(d) => &d[i].name,
		}
	}

	fn access(&self, i: usize) -> Access {
		match self {
			Self::Standard(d) => d[i].access,
			Self::Declared(d) => d[i].access,
		}
	}
}

/// A node.
#[derive(Clone, Debug)]
pub(super) struct Node {
	/// Its type (or prototype) name.
	pub(super) kind:   Box<[u8]>,
	/// Its `DEF` name.
	pub(super) def:    Option<Box<[u8]>>,
	/// Its declarations.
	iface:             Iface,
	/// Per declaration: the value, None while it was never given or set.
	pub(super) values: Vec<Option<Value>>,
	/// Its `}` arrived.
	pub(super) closed: bool,
	/// When it was read (read order).
	pub(super) order:  u32,
	/// A prototype instance's body (the first node is what it draws as).
	pub(super) body:   Option<Vec<NodeId>>,
	/// An `Inline`'s attached scene.
	pub(super) inline: Option<Attached>,
}

/// A scene attached under an `Inline` ([`World::attach`]).
#[derive(Clone, Debug)]
pub(super) struct Attached {
	/// Its root nodes.
	pub(super) roots: Vec<NodeId>,
	/// Its file's folder relative to the model's: its urls are relative to
	/// it.
	pub(super) base:  String,
}

/// A `ROUTE`: events from `from`'s declaration `out` reach `to`'s
/// declaration `into` (exposedFields by their own index).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Route {
	/// The sending node.
	pub from: NodeId,
	/// Its eventOut (or exposedField).
	pub out:  usize,
	/// The receiving node.
	pub to:   NodeId,
	/// Its eventIn (or exposedField).
	pub into: usize,
}

/// An `IS` link (§4.8.3): a body node's declaration stands for its prototype
/// instance's interface declaration.
///
/// Events to the interface go to the node, events from the node leave
/// through the interface, and a field value given to the instance is the
/// node's initial value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
	/// The prototype instance.
	pub instance:  NodeId,
	/// Its interface declaration.
	pub interface: usize,
	/// The body node.
	pub node:      NodeId,
	/// Its declaration.
	pub field:     usize,
}

/// The bindable nodes' stacks (§4.6.10), the bound node last. At load each
/// holds the first of its type in read order (inlined scenes excluded).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stacks {
	/// `Viewpoint`s.
	pub viewpoint:  Vec<NodeId>,
	/// `NavigationInfo`s.
	pub navigation: Vec<NodeId>,
	/// `Background`s.
	pub background: Vec<NodeId>,
	/// `Fog`s.
	pub fog:        Vec<NodeId>,
	/// The view moves to the bound viewpoint on the next tick (a `jump`
	/// binding); the tick reports it in [`Pose::viewpoint`] and clears it.
	pub jump:       bool,
}

impl Stacks {
	/// Stack `k`: viewpoints, navigation, backgrounds, fogs.
	pub(super) const fn get(&self, k: usize) -> &Vec<NodeId> {
		match k {
			0 => &self.viewpoint,
			1 => &self.navigation,
			2 => &self.background,
			_ => &self.fog,
		}
	}

	/// Stack `k`, to change.
	pub(super) const fn get_mut(&mut self, k: usize) -> &mut Vec<NodeId> {
		match k {
			0 => &mut self.viewpoint,
			1 => &mut self.navigation,
			2 => &mut self.background,
			_ => &mut self.fog,
		}
	}
}

/// Where the user looks from, in model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewer {
	/// The eye.
	pub position:    Vec3,
	/// The view's rotation: −Z is where it looks, +Y is up.
	pub orientation: Quat,
	/// Model space to clip space (visibility tests).
	pub clip:        Mat4,
	/// Viewport width over height.
	pub aspect:      f32,
}

impl Viewer {
	/// The viewer at `viewpoint`, square.
	pub fn at(viewpoint: &Viewpoint) -> Self {
		let back = -viewpoint.direction.normalize_or(Vec3::NEG_Z);
		let right = viewpoint.up.cross(back).try_normalize();
		let orientation = right.map_or(Quat::IDENTITY, |right| {
			Quat::from_mat3(&Mat3::from_cols(right, back.cross(right), back)).normalize()
		});
		Self { position: viewpoint.position, orientation, clip: Mat4::IDENTITY, aspect: 1.0 }
	}
}

/// Re-tessellated vertices of [`World::mesh`] whose count and indices did
/// not change: they replace `count` vertices from `first` (the mesh holds
/// them already).
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
	/// The first vertex replaced.
	pub first:     u32,
	/// New positions, in the vertices' rig frames.
	pub positions: Vec<Vec3>,
	/// New normals.
	pub normals:   Vec<Vec3>,
	/// New colors, when the mesh has colors.
	pub colors:    Option<Vec<Rgba8>>,
	/// New texture coordinates, when the mesh has them.
	pub uvs:       Option<Vec<Vec2>>,
}

/// What the scene looks like now: everything about it that changes without
/// re-deriving [`World::mesh`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
	/// Bumped whenever anything below changed.
	pub version:     u64,
	/// Per rig node ([`Mesh::rig`]): model space ← the node's frame now;
	/// None: hidden.
	pub nodes:       Vec<Option<Mat4>>,
	/// Dynamic materials now: (index into the mesh's materials, values).
	pub materials:   Vec<(usize, Material)>,
	/// Vertices re-tessellated by the last tick.
	pub patches:     Vec<Patch>,
	/// Lights (indexed like the mesh's), fog and background now.
	pub environment: Environment,
	/// The bound viewpoint now, and where the view jumps this tick.
	pub viewpoint:   Option<BoundView>,
	/// The bound navigation now (scaled by the bound viewpoint's frame).
	pub navigation:  Option<Navigation>,
	/// The last tick re-derived the mesh: rebuild what was built from it.
	pub rebuilt:     bool,
}

/// The bound viewpoint of a [`Pose`] (§6.53).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoundView {
	/// The bound `Viewpoint` as authored, placed by its frame now: when it
	/// changes without a jump, the view moves along with it.
	pub viewpoint: Viewpoint,
	/// The view this tick jumps to: the bound viewpoint itself on a jump,
	/// the user's view restored relative to it on an un-jump (§6.53); None:
	/// no jump this tick.
	pub jump:      Option<Viewpoint>,
}

/// Something the viewer has to do for the scene (an `Anchor` was
/// activated).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
	/// Open the file `url` (relative to the model's folder), seen from its
	/// viewpoint named `viewpoint` when given (`file.wrl#name`).
	Open {
		/// The file.
		url:       String,
		/// The viewpoint to bind there.
		viewpoint: Option<String>,
		/// The `Anchor`'s `parameter` hints (`target=…`).
		parameter: Vec<String>,
	},
}

/// The pointing device (§4.6.7), as a ray in model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
	/// Where the ray starts (the eye).
	pub origin:     Vec3,
	/// Where it goes (unit length).
	pub direction:  Vec3,
	/// The button is down.
	pub down:       bool,
	/// The pointer is over the model's view.
	pub over_stage: bool,
}

/// What a model-space ray meets first ([`World::pick`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
	/// The shape instance: the grouping nodes from a root down to its
	/// `Shape`, then the `Shape`.
	pub path:        Vec<NodeId>,
	/// The point, model space.
	pub point:       Vec3,
	/// The surface normal there, model space, unit length.
	pub normal:      Vec3,
	/// The texture coordinate the shape's texture is drawn with there (its
	/// `TextureTransform` applied); 0 0 when the shape is untextured.
	pub texcoord:    Vec2,
	/// How far along the ray.
	pub distance:    f32,
	/// A pointing-device sensor or `Anchor` takes the pointer here
	/// (§4.6.7.3): the viewer shows a pointer cursor.
	pub sensors:     bool,
	/// The `description` of the `Anchor` that takes the pointer here, when
	/// not empty: the viewer's hover title.
	pub description: Option<String>,
}

/// A VRML scene, live.
///
/// Its nodes, routes and bindings, the mesh evaluated from them, the events
/// running through them and the pose they give now. `Send`: parsed on a
/// worker, then moved to the thread that draws it.
#[derive(Clone, Debug)]
pub struct World {
	/// The arena.
	pub(super) nodes:  Vec<Node>,
	/// The file's root nodes.
	roots:             Vec<NodeId>,
	/// Declared interfaces (`Iface::Declared`).
	declared:          Vec<Vec<Declared>>,
	/// Routes.
	pub(super) routes: Vec<Route>,
	/// `IS` links.
	pub(super) links:  Vec<Link>,
	/// What the fields routes and links reach affect, by node.
	written:           HashMap<NodeId, u8>,
	/// The declarations routes (and the links behind them) reach.
	reached:           HashSet<(NodeId, usize)>,
	/// Bindable stacks.
	pub(super) stacks: Stacks,
	/// The input was a prefix.
	partial:           bool,
	/// Constructs the parse (and attached scenes' parses) skipped.
	skipped:           usize,
	/// Files the parses needed and did not find, relative to the model's
	/// folder.
	requires:          Vec<String>,
	/// `EXTERNPROTO` url lists with no local url (their first url).
	remote_protos:     Vec<String>,
	/// Fonts (and external files) the mesh is derived with.
	files:             Files,
	/// `Inline` nodes in [`Mesh::inlines`] order.
	inlines:           Vec<NodeId>,
	/// The evaluated mesh and what the pose is computed from.
	pub(super) eval:   Eval,
	/// The pose.
	pub(super) pose:   Pose,
	/// A query applied changes between ticks: the next tick keeps reporting
	/// them ([`Pose::patches`], [`Pose::rebuilt`], a jump).
	carried:           bool,
	/// Model space ← each rig node's frame now, drawn or not (bindable
	/// nodes in choices and levels not drawn are placed by it).
	frames:            Vec<Mat4>,
	/// Declarations set since the last tick.
	pub(super) dirty:  Vec<(NodeId, usize)>,
	/// The stacks changed since the last tick.
	pub(super) rebind: bool,
	/// The mesh was re-derived outside a tick (an attach).
	rederived:         bool,
	/// How many times the mesh was derived.
	generation:        u64,
	/// The viewer of the last tick.
	pub(super) viewer: Option<Viewer>,
	/// The VRML time of the events last processed.
	pub(super) now:    f64,
	/// Events: cascades, time-dependent nodes, sensors, bindings.
	pub(super) events: Events,
}

/// A node's fields as [`Fields`] reads them: given (or set) values only,
/// defaults left to the reader. `child` follows prototype instances to
/// the node they draw as.
#[derive(Clone, Copy, Debug)]
pub struct NodeRef<'w> {
	/// Its world.
	world: &'w World,
	/// The node.
	id:    NodeId,
}

impl<'w> NodeRef<'w> {
	/// The node.
	pub const fn id(self) -> NodeId {
		self.id
	}

	/// The value of the declaration named `name`, given or set.
	fn get(self, name: &[u8]) -> Option<&'w Value> {
		let i = self.world.find(self.id, name)?;
		self.world.nodes[self.id.index()].values[i].as_ref()
	}

	/// The nodes of field `name`, instances followed to what they draw as.
	pub fn children(self, name: &[u8]) -> impl Iterator<Item = Self> + 'w {
		let world = self.world;
		self
			.get(name)
			.map_or_default(Value::nodes)
			.iter()
			.filter_map(move |&id| world.resolve(id))
			.map(move |id| Self { world, id })
	}

	/// The `DEF` name.
	pub fn def(self) -> Option<&'w [u8]> {
		self.world.nodes[self.id.index()].def.as_deref()
	}
}

impl<'w> Fields<'w> for NodeRef<'w> {
	fn kind(self) -> &'w [u8] {
		&self.world.nodes[self.id.index()].kind
	}

	fn closed(self) -> bool {
		self.world.nodes[self.id.index()].closed
	}

	fn has(self, name: &[u8]) -> bool {
		self.get(name).is_some()
	}

	fn nums(self, name: &[u8]) -> (&'w [f64], bool) {
		match self.get(name) {
			Some(Value::Nums(v, closed)) => (v, *closed),
			_ => (&[], true),
		}
	}

	fn flag(self, name: &[u8], default: bool) -> bool {
		match self.get(name) {
			Some(Value::Bool(b)) => *b,
			_ => default,
		}
	}

	fn strs(self, name: &[u8]) -> &'w [String] {
		match self.get(name) {
			Some(Value::Strs(v)) => v,
			_ => &[],
		}
	}

	fn child(self, name: &[u8]) -> Option<Self> {
		self.children(name).next()
	}
}

impl World {
	/// Parses VRML97 or X3D ClassicVRML `bytes` (a header is optional);
	/// `files` answers `EXTERNPROTO` urls (those it does not know are
	/// listed in [`Mesh::requires`]) and carries the fonts `Text` draws
	/// with.
	pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Self, Error> {
		if header(bytes) == Some(Version::One) {
			return Err(Error::Unsupported("VRML 1.0".to_owned()));
		}
		let parsed = syntax::parse(bytes, input, files);
		let mut world = Self {
			nodes:         Vec::new(),
			roots:         Vec::new(),
			declared:      Vec::new(),
			routes:        Vec::new(),
			links:         Vec::new(),
			written:       HashMap::default(),
			reached:       HashSet::default(),
			stacks:        Stacks::default(),
			partial:       input == Input::Partial,
			skipped:       parsed.skipped,
			requires:      parsed.requires.clone(),
			remote_protos: parsed.remote.clone(),
			files:         files.clone(),
			inlines:       Vec::new(),
			eval:          Eval::default(),
			pose:          Pose::default(),
			carried:       false,
			frames:        Vec::new(),
			dirty:         Vec::new(),
			rebind:        false,
			rederived:     false,
			generation:    0,
			viewer:        None,
			now:           0.0,
			events:        Events::default(),
		};
		let mut convert = Convert {
			world:      &mut world,
			ids:        HashMap::default(),
			protos:     HashMap::default(),
			serials:    HashMap::default(),
			links:      Vec::new(),
			route_keys: HashSet::default(),
			skipped:    0,
		};
		let roots = parsed.roots.iter().map(|root| convert.node(root)).collect();
		convert.routes(&parsed.routes);
		convert.finish();
		world.roots = roots;
		world.analyze();
		world.index_events(0);
		world.derive();
		world.stacks = eval::initial_stacks(&world.eval);
		world.repose(None, true);
		Ok(world)
	}

	/// The evaluated mesh (re-derived when the structure changed).
	pub const fn mesh(&self) -> &Mesh {
		&self.eval.mesh
	}

	/// Which derivation of the mesh [`World::mesh`] is: bumped whenever it
	/// is derived again (an attach at once, a structural change at the tick
	/// that reports [`Pose::rebuilt`]).
	pub const fn generation(&self) -> u64 {
		self.generation
	}

	/// The evaluated mesh, the world dropped.
	pub fn into_mesh(self) -> Mesh {
		self.eval.mesh
	}

	/// The pose of the last tick (at load: the scene as read, seen from its
	/// bound viewpoint).
	pub const fn pose(&self) -> &Pose {
		&self.pose
	}

	/// The VRML time (seconds since the epoch, §4.11) of the last tick or
	/// input.
	pub const fn now(&self) -> f64 {
		self.now
	}

	/// Puts the parsed `world` of inline `index` ([`Mesh::inlines`]) under
	/// that `Inline` node. It keeps its own name scope (no `DEF` or route
	/// crosses), `base` is its file's folder relative to the model's (its
	/// urls are rebased onto it), and its own inlines are appended to
	/// [`Mesh::inlines`]. The mesh is re-derived; the next tick reports it
	/// in [`Pose::rebuilt`].
	pub fn attach(&mut self, index: usize, world: Self, base: &str) {
		let Some(&inline) = self.inlines.get(index) else {
			return;
		};
		let offset = self.nodes.len() as u32;
		let declared = self.declared.len() as u32;
		let shift = |id: NodeId| NodeId(id.0 + offset);
		let shift_value = |value: Value| match value {
			Value::Node(id) => Value::Node(id.map(shift)),
			Value::Nodes(ids) => Value::Nodes(ids.into_iter().map(shift).collect()),
			other => other,
		};
		self
			.declared
			.extend(world.declared.into_iter().map(|decls| {
				decls
					.into_iter()
					.map(|d| Declared { initial: d.initial.map(shift_value), ..d })
					.collect()
			}));
		self.nodes.extend(world.nodes.into_iter().map(|node| {
			Node {
				iface: match node.iface {
					Iface::Declared(i) => Iface::Declared(i + declared),
					other => other,
				},
				values: node
					.values
					.into_iter()
					.map(|v| v.map(shift_value))
					.collect(),
				body: node.body.map(|body| body.into_iter().map(shift).collect()),
				inline: node.inline.map(|attached| Attached {
					roots: attached.roots.into_iter().map(shift).collect(),
					base:  attached.base,
				}),
				..node
			}
		}));
		self.routes.extend(world.routes.into_iter().map(|r| Route {
			from: shift(r.from),
			to: shift(r.to),
			..r
		}));
		self.links.extend(world.links.into_iter().map(|l| Link {
			instance: shift(l.instance),
			node: shift(l.node),
			..l
		}));
		self
			.written
			.extend(world.written.into_iter().map(|(id, w)| (shift(id), w)));
		self
			.reached
			.extend(world.reached.into_iter().map(|(id, f)| (shift(id), f)));
		for path in world.requires {
			let path = crate::resolve(base, &path);
			if !self.requires.contains(&path) {
				self.requires.push(path);
			}
		}
		self.skipped += world.skipped;
		for url in world.remote_protos {
			if !self.remote_protos.contains(&url) {
				self.remote_protos.push(url);
			}
		}
		self.inlines.extend(world.inlines.into_iter().map(shift));
		self.nodes[inline.index()].inline = Some(Attached {
			roots: world.roots.into_iter().map(shift).collect(),
			base:  base.to_owned(),
		});
		self.index_events(offset as usize);
		self.derive();
		self.rederived = true;
	}

	/// Advances to VRML time `now` (seconds since the epoch, §4.11) seen
	/// by `viewer`: the initial events still due (bindings at load, clips'
	/// durations), time-dependent nodes, the fields events set (and nodes
	/// removed from the scene graph unbound), proximity and visibility
	/// sensors for `viewer` (and, the first time, `Collision`s the avatar
	/// starts in), the view-dependent nodes (`LOD` levels, `Billboard`s);
	/// returns the pose to draw. [`Pose::patches`], [`Pose::rebuilt`] and a
	/// viewpoint jump describe this tick only.
	pub fn tick(&mut self, now: f64, viewer: &Viewer) -> &Pose {
		if !std::mem::replace(&mut self.carried, false) {
			self.pose.patches.clear();
			self.pose.rebuilt = false;
			if let Some(bound) = &mut self.pose.viewpoint {
				bound.jump = None;
			}
		}
		let placed = self.placed_bindables();
		self.advance(now);
		self.repose(Some(*viewer), false);
		self.unbind_removed(&placed);
		self.sense(now, viewer);
		// The sensors' cascade settles within the timestamp (§4.10.3): what
		// it set may enable, move or activate other environmental sensors.
		// Each eventOut sends once per timestamp, so every pass that leaves
		// work has a sensor send something new; one pass per sensor bounds
		// it.
		let mut passes = self.eval.environmental.len();
		while self.unsettled() {
			self.repose(Some(*viewer), false);
			if passes == 0 {
				break;
			}
			passes -= 1;
			self.sense(now, viewer);
		}
		&self.pose
	}

	/// Applies what the events set since the last pose (the time-driven
	/// changes of an [`advance`](Self::advance) included) before a pointer
	/// or collision query reads the scene's geometry (§4.11.3). What it
	/// changes stays reported by the next tick.
	pub(super) fn settle(&mut self) {
		if self.unsettled() {
			let viewer = self.viewer;
			self.repose(viewer, false);
			self.carried = true;
		}
	}

	/// Whether the pose can change without input, so the viewer must keep
	/// ticking: view-dependent nodes (`LOD`, `Billboard`), time-dependent
	/// nodes active or due to start, initial events not yet sent, or fields
	/// set and not yet applied. Proximity and visibility sensors only change
	/// when the viewer moves or the scene does, which ticks anyway.
	pub fn animating(&self) -> bool {
		self.eval.view_dependent || self.unsettled() || self.clocks_pending() || self.events_due()
	}

	/// Node `id`'s fields.
	pub const fn node(&self, id: NodeId) -> NodeRef<'_> {
		NodeRef { world: self, id }
	}

	/// The node a prototype instance draws as (the first node of its body,
	/// followed through nested instances); `id` itself when it is not an
	/// instance; None for an instance of an external prototype not loaded.
	pub fn resolve(&self, mut id: NodeId) -> Option<NodeId> {
		for _ in 0..=syntax::MAX_DEPTH {
			match &self.nodes.get(id.index())?.body {
				Some(body) => id = *body.first()?,
				None => return Some(id),
			}
		}
		None
	}

	/// The file's root nodes.
	pub fn roots(&self) -> &[NodeId] {
		&self.roots
	}

	/// How many nodes there are (ids run below it).
	pub const fn len(&self) -> usize {
		self.nodes.len()
	}

	/// Every node, in arena order (attached scenes' after the file's).
	pub fn ids(&self) -> impl Iterator<Item = NodeId> + use<> {
		(0..self.nodes.len() as u32).map(NodeId)
	}

	/// Whether it has no node.
	pub const fn is_empty(&self) -> bool {
		self.nodes.is_empty()
	}

	/// A prototype instance's body nodes (the first draws); None when `id`
	/// is not an instance.
	pub fn body(&self, id: NodeId) -> Option<&[NodeId]> {
		self.nodes.get(id.index())?.body.as_deref()
	}

	/// The routes, file order (attached scenes' appended).
	pub fn routes(&self) -> &[Route] {
		&self.routes
	}

	/// The `IS` links.
	pub fn links(&self) -> &[Link] {
		&self.links
	}

	/// The number of declarations node `id` has.
	pub fn declarations(&self, id: NodeId) -> usize {
		self
			.nodes
			.get(id.index())
			.map_or_default(|node| node.values.len())
	}

	/// Declaration `field` of node `id`: name, access and type.
	pub fn declaration(&self, id: NodeId, field: usize) -> Option<(&[u8], Access, FieldType)> {
		let node = self.nodes.get(id.index())?;
		(field < node.values.len()).then(|| match node.iface {
			Iface::Standard(decls) => {
				let d = &decls[field];
				(d.name, d.access, d.ty)
			},
			Iface::Declared(i) => {
				let d = &self.declared[i as usize][field];
				(&*d.name, d.access, d.ty)
			},
			Iface::Unknown => unreachable!("unknown nodes declare nothing"),
		})
	}

	/// The declaration of node `id` named exactly `name`.
	pub fn find(&self, id: NodeId, name: &[u8]) -> Option<usize> {
		let node = self.nodes.get(id.index())?;
		self.with_decls(node.iface, |d| d.find(name))
	}

	/// The declaration of node `id` an event name means used `direction`
	/// (§4.10.2: `set_` and `_changed` optional).
	pub fn event(&self, id: NodeId, name: &[u8], direction: Direction) -> Option<usize> {
		let node = self.nodes.get(id.index())?;
		self.with_decls(node.iface, |d| d.event(name, direction))
	}

	/// The value of declaration `field` of node `id`: as given or set, else
	/// its default; None for events and unknown declarations.
	pub fn value(&self, id: NodeId, field: usize) -> Option<Cow<'_, Value>> {
		let node = self.nodes.get(id.index())?;
		if let Some(value) = node.values.get(field)? {
			return Some(Cow::Borrowed(value));
		}
		match node.iface {
			Iface::Standard(decls) => {
				let d = &decls[field];
				Value::initial(d.initial, d.ty).map(Cow::Owned)
			},
			Iface::Declared(i) => {
				let d = &self.declared[i as usize][field];
				if !d.access.valued() {
					return None;
				}
				Some(match &d.initial {
					Some(value) => Cow::Borrowed(value),
					None => Cow::Owned(Value::of_type(d.ty)),
				})
			},
			Iface::Unknown => None,
		}
	}

	/// Sets field (or exposedField) `field` of node `id` to `value` without
	/// sending events; the next tick applies it. Unchanged values, events
	/// and unknown declarations change nothing.
	pub fn set(&mut self, id: NodeId, field: usize, value: Value) {
		if !self
			.declaration(id, field)
			.is_some_and(|(_, access, _)| access.valued())
		{
			return;
		}
		let Some(slot) = self
			.nodes
			.get_mut(id.index())
			.and_then(|node| node.values.get_mut(field))
		else {
			return;
		};
		if slot.as_ref() == Some(&value) {
			return;
		}
		*slot = Some(value);
		self.dirty.push((id, field));
	}

	/// The bindable stacks (bind through events, [`World::bind_viewpoint`]
	/// or an `Anchor`).
	pub const fn stacks(&self) -> &Stacks {
		&self.stacks
	}

	/// Model space ← the frame node `id` is in (its parent's), now, and
	/// whether it is in a part of the scene that draws (not under an
	/// inactive `Switch` choice or `LOD` level); None for nodes outside the
	/// transformation hierarchy. A node used in several places gives its
	/// first.
	pub fn placement(&self, id: NodeId) -> Option<(Mat4, bool)> {
		self.eval.placement(id, self.rigs())
	}

	/// The rig matrices of the pose.
	fn rigs(&self) -> Rigs<'_> {
		Rigs { nodes: &self.pose.nodes, frames: &self.frames }
	}

	/// Runs `f` on the declarations of `iface`.
	fn with_decls<T>(&self, iface: Iface, f: impl FnOnce(&Decls<'_>) -> T) -> T {
		match iface {
			Iface::Standard(decls) => f(&Decls::Standard(decls)),
			Iface::Declared(i) => f(&Decls::Declared(&self.declared[i as usize])),
			Iface::Unknown => f(&Decls::Standard(&[])),
		}
	}

	/// The nodes of the arena (for the evaluation).
	pub(super) fn arena(&self) -> &[Node] {
		&self.nodes
	}

	/// The value of node `id`'s declaration `name`, given or set.
	pub(super) fn value_ref(&self, id: NodeId, name: &[u8]) -> Option<&Value> {
		let i = self.find(id, name)?;
		self.nodes[id.index()].values[i].as_ref()
	}

	/// Whether routes (or the links behind them) reach declaration `field`
	/// of node `id`.
	pub(super) fn is_reached(&self, id: NodeId, field: usize) -> bool {
		self.reached.contains(&(id, field))
	}

	/// What the fields routes and links reach affect, by node.
	pub(super) const fn written(&self) -> &HashMap<NodeId, u8> {
		&self.written
	}

	/// The fonts and external files.
	pub(super) const fn files(&self) -> &Files {
		&self.files
	}

	/// Whether the input was a prefix.
	pub(super) const fn partial(&self) -> bool {
		self.partial
	}

	/// Finds what routes (and the `IS` links behind them) reach and what
	/// that affects ([`eval::effect`]).
	fn analyze(&mut self) {
		let mut reached: HashSet<(NodeId, usize)> = HashSet::default();
		let mut work: Vec<(NodeId, usize)> = self.routes.iter().map(|r| (r.to, r.into)).collect();
		while let Some((id, field)) = work.pop() {
			if !reached.insert((id, field)) {
				continue;
			}
			for link in &self.links {
				if link.instance == id && link.interface == field {
					work.push((link.node, link.field));
				}
			}
		}
		self.written.clear();
		for &(id, field) in &reached {
			let Some((name, ..)) = self.declaration(id, field) else {
				continue;
			};
			let effect = eval::effect(&self.nodes[id.index()].kind, name);
			*self.written.entry(id).or_default() |= effect;
		}
		self.reached = reached;
	}

	/// Evaluates the mesh from the current values; [`Mesh::inlines`] keeps
	/// the order inlines were first found in.
	fn derive(&mut self) {
		let mut eval = Eval::derive(self);
		for found in &eval.found_inlines {
			if !self.inlines.contains(&found.node) {
				self.inlines.push(found.node);
			}
		}
		// Indices stay put: an inline no longer found keeps its place with
		// no urls.
		eval.mesh.inlines = self
			.inlines
			.iter()
			.map(|id| {
				eval
					.found_inlines
					.iter()
					.find(|f| f.node == *id)
					.map_or_else(
						|| crate::Inline { urls: Vec::new(), transform: Mat4::IDENTITY },
						|f| f.inline.clone(),
					)
			})
			.collect();
		eval.mesh.requires.clone_from(&self.requires);
		eval.mesh.stats.skipped += self.skipped;
		eval.mesh.unsupported = self.unsupported();
		self.eval = eval;
		self.generation += 1;
	}

	/// What the scene asks for that the viewer does not do: every node of
	/// the arena (prototype bodies and attached scenes included), in read
	/// order.
	fn unsupported(&self) -> Unsupported {
		let mut out = Unsupported::default();
		let mut add = |resource: Resource, urls: &[String]| {
			if let Some(first) = urls.first()
				&& urls.iter().all(|url| remote(url))
				&& !out.remote.iter().any(|(r, u)| *r == resource && u == first)
			{
				out.remote.push((resource, first.clone()));
			}
		};
		for url in &self.remote_protos {
			add(Resource::Prototype, std::slice::from_ref(url));
		}
		let mut scripts = 0;
		let mut movies = 0;
		let mut sounds = 0;
		for id in self.ids() {
			let node = self.node(id);
			match node.kind() {
				b"Script" => scripts += 1,
				b"Sound" => sounds += 1,
				b"MovieTexture" => {
					movies += 1;
					add(Resource::Texture, node.strs(b"url"));
				},
				b"ImageTexture" => add(Resource::Texture, node.strs(b"url")),
				b"Inline" => add(Resource::Scene, node.strs(b"url")),
				b"Anchor" => add(Resource::Anchor, node.strs(b"url")),
				b"Background" => {
					for face in
						[&b"frontUrl"[..], b"backUrl", b"leftUrl", b"rightUrl", b"topUrl", b"bottomUrl"]
					{
						add(Resource::Background, node.strs(face));
					}
				},
				_ => {},
			}
		}
		out.scripts = scripts;
		out.movies = movies;
		out.sounds = sounds;
		out
	}

	/// Brings the pose up to date: the fields set (re-deriving the mesh
	/// when the structure changed), the stacks, and the view-dependent
	/// nodes for `viewer` (None: from the bound viewpoint). `fresh`: the
	/// mesh was just derived, compute everything.
	fn repose(&mut self, viewer: Option<Viewer>, fresh: bool) {
		let dirty = std::mem::take(&mut self.dirty);
		let rebind = std::mem::replace(&mut self.rebind, false);
		let mut rebuilt = std::mem::replace(&mut self.rederived, false);
		let changes = self.eval.classify(self, &dirty);
		if changes.structure {
			self.derive();
			rebuilt = true;
		}
		let mut fresh = fresh || rebuilt;
		let viewer = viewer.unwrap_or_else(|| {
			let bound = self.eval.mesh.viewpoint.clone().unwrap_or_default();
			Viewer::at(&bound)
		});
		let moved = self.viewer != Some(viewer);
		self.viewer = Some(viewer);
		let jump = std::mem::replace(&mut self.stacks.jump, false);
		let mut changed = rebuilt;
		if !fresh && !changes.geometry.is_empty() {
			let mut eval = std::mem::take(&mut self.eval);
			let patches = eval.patch(self, &changes.geometry);
			self.eval = eval;
			if let Some(patches) = patches {
				changed |= !patches.is_empty();
				self.pose.patches.extend(patches);
			} else {
				self.derive();
				rebuilt = true;
				fresh = true;
				changed = true;
			}
		}
		if rebuilt {
			// Patches of an earlier mesh would not fit the new one.
			self.pose.patches.clear();
		}
		self.pose.rebuilt |= rebuilt;
		let mut moved_rig = false;
		if fresh || changes.rig || (moved && self.eval.view_dependent) {
			let rigs = self.eval.rig_matrices(self, &viewer);
			if rigs.nodes != self.pose.nodes || rigs.frames != self.frames {
				self.pose.nodes = rigs.nodes;
				self.frames = rigs.frames;
				moved_rig = true;
			}
		}
		if fresh || changes.materials {
			let materials = self.eval.materials(self);
			if materials != self.pose.materials {
				self.pose.materials = materials;
				changed = true;
			}
		}
		if fresh || moved_rig || changes.environment || rebind || jump {
			let environment = self.eval.environment(self, &self.stacks, self.rigs());
			let (viewpoint, navigation) = self.eval.bound(self, &self.stacks, self.rigs());
			let target = match &viewpoint {
				Some(v) if jump => Some(self.unjumped(v)),
				// A jump earlier in this tick stays reported.
				_ => self.pose.viewpoint.as_ref().and_then(|b| b.jump.clone()),
			};
			let viewpoint = viewpoint.map(|viewpoint| BoundView { viewpoint, jump: target });
			changed |= environment != self.pose.environment
				|| viewpoint != self.pose.viewpoint
				|| navigation != self.pose.navigation;
			self.pose.environment = environment;
			self.pose.viewpoint = viewpoint;
			self.pose.navigation = navigation;
		}
		if rebuilt {
			for (rig, matrix) in self.eval.mesh.rig.iter_mut().zip(&self.pose.nodes) {
				rig.matrix = *matrix;
			}
		}
		if changed || moved_rig {
			self.pose.version += 1;
		}
	}
}

/// Converts a parse tree into a world's arena.
struct Convert<'w, 'a> {
	/// The world filled.
	world:      &'w mut World,
	/// Parse-tree nodes converted, by address.
	ids:        HashMap<*const syntax::Node<'a>, NodeId>,
	/// Prototypes' interfaces, by address.
	protos:     HashMap<*const syntax::Proto<'a>, u32>,
	/// Instances by serial.
	serials:    HashMap<u32, NodeId>,
	/// `IS` statements to resolve once every instance is known.
	links:      Vec<(NodeId, syntax::Link<'a>)>,
	/// The routes kept, for constant-time duplicate detection.
	route_keys: HashSet<Route>,
	/// Constructs dropped: fields a node does not declare, routes and links
	/// that do not match.
	skipped:    usize,
}

impl<'a> Convert<'_, 'a> {
	/// Node `n` (converted once; `USE` shares it).
	fn node(&mut self, n: &Rc<syntax::Node<'a>>) -> NodeId {
		let key = Rc::as_ptr(n);
		if let Some(&id) = self.ids.get(&key) {
			return id;
		}
		let id = NodeId(self.world.nodes.len() as u32);
		self.ids.insert(key, id);
		self.world.nodes.push(Node {
			kind:   n.kind.into(),
			def:    n.def.map(Into::into),
			iface:  Iface::Unknown,
			values: Vec::new(),
			closed: n.closed,
			order:  n.order,
			body:   None,
			inline: None,
		});
		let iface = if let Some(instance) = &n.instance {
			self.serials.insert(instance.serial, id);
			Iface::Declared(self.proto(&instance.proto))
		} else if n.kind == b"Script" {
			Iface::Declared(self.script(n))
		} else if let Some(decls) = interface::standard(n.kind) {
			Iface::Standard(decls)
		} else {
			Iface::Unknown
		};
		let count = self.world.with_decls(iface, |d| d.count());
		let mut values: Vec<Option<Value>> = vec![None; count];
		for (name, value) in &n.fields {
			let at = self
				.world
				.with_decls(iface, |d| d.find(name).filter(|&i| d.access(i).valued()));
			match at {
				Some(i) => values[i] = Some(self.value(value)),
				None => self.skipped += 1,
			}
		}
		self.links.extend(n.links.iter().map(|&link| (id, link)));
		let body = n.instance.as_ref().map(|instance| {
			let body = instance.body.iter().map(|b| self.node(b)).collect();
			self.routes(&instance.routes);
			body
		});
		let node = &mut self.world.nodes[id.index()];
		node.iface = iface;
		node.values = values;
		node.body = body;
		id
	}

	/// A value, its nodes converted.
	fn value(&mut self, value: &syntax::Value<'a>) -> Value {
		match value {
			syntax::Value::Nums(v, closed) => Value::Nums(v.clone(), *closed),
			syntax::Value::Strs(v) => Value::Strs(v.clone()),
			syntax::Value::Bool(b) => Value::Bool(*b),
			syntax::Value::Node(n) => Value::Node(n.as_ref().map(|n| self.node(n))),
			syntax::Value::Nodes(v) => Value::Nodes(v.iter().map(|n| self.node(n)).collect()),
		}
	}

	/// Converted declarations.
	fn declared(&mut self, decls: &[syntax::Decl<'a>]) -> Vec<Declared> {
		decls
			.iter()
			.map(|d| Declared {
				access:  d.access,
				ty:      d.ty,
				name:    d.name.into(),
				initial: d.value.as_ref().map(|v| self.value(v)),
			})
			.collect()
	}

	/// The interface of prototype `proto` (shared by its instances).
	fn proto(&mut self, proto: &Rc<syntax::Proto<'a>>) -> u32 {
		let key = Rc::as_ptr(proto);
		if let Some(&i) = self.protos.get(&key) {
			return i;
		}
		let decls = self.declared(&proto.decls);
		let i = self.world.declared.len() as u32;
		self.world.declared.push(decls);
		self.protos.insert(key, i);
		i
	}

	/// The interface of `Script` `n`: its standard fields, then its own.
	fn script(&mut self, n: &syntax::Node<'a>) -> u32 {
		let standard = interface::standard(b"Script").unwrap_or_default();
		let mut decls: Vec<Declared> = standard
			.iter()
			.map(|d| Declared {
				access:  d.access,
				ty:      d.ty,
				name:    d.name.into(),
				initial: Value::initial(d.initial, d.ty),
			})
			.collect();
		decls.extend(self.declared(&n.decls));
		let i = self.world.declared.len() as u32;
		self.world.declared.push(decls);
		i
	}

	/// Routes between nodes of the scope: kept when both ends exist and
	/// their types match (§4.10.2); repeats ignored.
	fn routes(&mut self, routes: &[syntax::Route<'a>]) {
		for route in routes {
			let (from, to) = (self.node(&route.from), self.node(&route.to));
			let world = &*self.world;
			let out = world.event(from, route.out, Direction::Out);
			let into = world.event(to, route.into, Direction::In);
			let typed = |id, i| world.declaration(id, i).map(|(_, _, ty)| ty);
			match (out, into) {
				(Some(out), Some(into)) if typed(from, out) == typed(to, into) => {
					let route = Route { from, out, to, into };
					if self.route_keys.insert(route) {
						self.world.routes.push(route);
					}
				},
				_ => self.skipped += 1,
			}
		}
	}

	/// Resolves the `IS` statements: kept when the interface declaration
	/// exists and may stand for the node's (§4.8.3, Table 4.4: access and
	/// type).
	fn finish(self) {
		let world = self.world;
		let mut skipped = self.skipped;
		for (node, link) in self.links {
			let Some(&instance) = self.serials.get(&link.instance) else {
				skipped += 1;
				continue;
			};
			let interface = world.find(instance, link.interface);
			let field = world.with_decls(world.nodes[node.index()].iface, |d| d.linkable(link.field));
			let ok = interface.zip(field).filter(|&(i, f)| {
				let (_, outer, outer_ty) = world
					.declaration(instance, i)
					.unwrap_or_else(|| unreachable!());
				let (_, inner, inner_ty) = world.declaration(node, f).unwrap_or_else(|| unreachable!());
				outer.links_to(inner) && outer_ty == inner_ty
			});
			match ok {
				Some((interface, field)) => world.links.push(Link { instance, interface, node, field }),
				None => skipped += 1,
			}
		}
		world.skipped += skipped;
	}
}
