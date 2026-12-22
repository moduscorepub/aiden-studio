//! The FBX object graph: `Objects` (FBX 7 objects keyed by 64-bit ids, FBX 6
//! objects keyed by their `Class::Name`), `Connections` (`OO` object to
//! object, `OP` object to a property of another), `Properties70`/
//! `Properties60` values with the `Definitions` templates supplying the
//! ones an object leaves out, and the `GlobalSettings` axis system.
//!
//! Files before FBX 6 (5.x, 3.x) have none of that: their `Model` nodes sit
//! at the top level holding their geometry and `Material`s, name their
//! `Children`, keep properties as plain child nodes and their transform in
//! the default values of animation channels (the model's own `Channel:
//! "Transform"` or the current take's).

use aiden_hash::HashMap;
use aiden_math::{DMat3, DMat4, DVec3};

use super::tree::{Node, Tree, Value, float, int};

/// An object's key in connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key<'a> {
	/// FBX 7: a 64-bit id.
	Id(i64),
	/// FBX 6: the `Class::Name` string.
	Name(&'a [u8]),
}

/// One object of `Objects`.
#[derive(Clone, Copy, Debug)]
pub struct Object<'t, 'a> {
	/// Its node.
	pub node:  Node<'t, 'a>,
	/// The node name: `Model`, `Geometry`, `Material`, `Texture` …
	pub kind:  &'a [u8],
	/// Its subclass: `Mesh`, `Camera`, `LimbNode`, `Clip` … (may be empty).
	pub class: &'a [u8],
	/// Its name without the class.
	pub name:  &'a [u8],
	/// Its `Properties70`/`Properties60` node.
	props:     Option<Node<'t, 'a>>,
}

/// A connection from or to an object.
#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
	/// The object at the other end.
	pub object: u32,
	/// The property it connects to (`OP`), None for `OO`.
	pub prop:   Option<&'a [u8]>,
}

/// Links grouped per object, in file order.
#[derive(Debug, Default)]
struct Adjacency<'a> {
	/// Where each object's links start in `links` (one more entry than
	/// objects).
	start: Vec<usize>,
	/// The links.
	links: Vec<Link<'a>>,
}

impl<'a> Adjacency<'a> {
	/// Groups `(object, link)` pairs by object, keeping their order.
	fn new(objects: usize, pairs: &[(u32, Link<'a>)]) -> Self {
		let mut start = vec![0usize; objects + 1];
		for &(o, _) in pairs {
			start[o as usize + 1] += 1;
		}
		for i in 0..objects {
			start[i + 1] += start[i];
		}
		let mut fill = start.clone();
		let mut links = vec![Link { object: 0, prop: None }; pairs.len()];
		for &(o, link) in pairs {
			links[fill[o as usize]] = link;
			fill[o as usize] += 1;
		}
		Self { start, links }
	}

	/// The links of `object`.
	fn of(&self, object: u32) -> &[Link<'a>] {
		let o = object as usize;
		match (self.start.get(o), self.start.get(o + 1)) {
			(Some(&a), Some(&b)) => &self.links[a..b],
			_ => &[],
		}
	}
}

/// A property of an object: its `P`/`Property` node and where its values
/// start.
#[derive(Clone, Copy, Debug)]
pub struct Prop<'t, 'a> {
	/// The node.
	node:  Node<'t, 'a>,
	/// Index of its first value (after the name, type and flags).
	first: usize,
}

impl<'t, 'a> Prop<'t, 'a> {
	/// The property's name.
	pub fn name(self) -> &'a [u8] {
		self.node.string(0).unwrap_or_default()
	}

	/// Its values.
	pub fn values(self) -> &'t [Value<'a>] {
		self.node.values().get(self.first..).unwrap_or_default()
	}

	/// Its first value as a number.
	pub fn number(self) -> Option<f64> {
		self.values().first().and_then(float)
	}

	/// Its first value as an integer.
	pub fn int(self) -> Option<i64> {
		self.values().first().and_then(int)
	}

	/// Its first value as a string.
	pub fn string(self) -> Option<&'a [u8]> {
		match self.values().first() {
			Some(&Value::Str(s)) => Some(s),
			_ => None,
		}
	}

	/// Its first three values as a vector (two are padded with 0).
	pub fn vec3(self) -> Option<DVec3> {
		let mut numbers = self.values().iter().filter_map(float);
		let x = numbers.next()?;
		let y = numbers.next()?;
		Some(DVec3::new(x, y, numbers.next().unwrap_or(0.0)))
	}
}

/// The object graph of a file.
pub struct Scene<'t, 'a> {
	/// Every object in file order.
	pub objects:  Vec<Object<'t, 'a>>,
	/// Links into each object (its sources).
	sources:      Adjacency<'a>,
	/// Links out of each object (its targets).
	targets:      Adjacency<'a>,
	/// `Definitions` property templates by object kind.
	templates:    HashMap<&'a [u8], Node<'t, 'a>>,
	/// File axes to right-handed Y-up (rows: right, up, front).
	pub axes:     DMat3,
	/// The `GlobalSettings` properties, if any.
	pub settings: Option<Node<'t, 'a>>,
	/// A file before FBX 6.
	legacy:       bool,
	/// Legacy files: each object's `Channel: "Transform"` node.
	channels:     Vec<Option<Node<'t, 'a>>>,
	/// Bind pose matrices (`Pose: "BindPose"`) by object.
	poses:        HashMap<u32, DMat4>,
	/// The application that wrote the file (`Original|ApplicationName`).
	application:  Option<&'a [u8]>,
}

/// Legacy (FBX 5) properties kept as child nodes: property name, child
/// name, index of the first value.
const LEGACY_PROPS: [(&[u8], &[u8], usize); 12] = [
	(b"DiffuseColor".as_slice(), b"Diffuse".as_slice(), 0),
	(b"SpecularColor".as_slice(), b"Specular".as_slice(), 0),
	(b"EmissiveColor".as_slice(), b"Emissive".as_slice(), 0),
	(b"Shininess".as_slice(), b"Shininess".as_slice(), 0),
	(b"Opacity".as_slice(), b"Alpha".as_slice(), 0),
	(b"FocalLength".as_slice(), b"FocalLength".as_slice(), 0),
	(b"FilmWidth".as_slice(), b"CameraAperture".as_slice(), 0),
	(b"FilmHeight".as_slice(), b"CameraAperture".as_slice(), 1),
	(b"AspectWidth".as_slice(), b"AspectW".as_slice(), 0),
	(b"AspectHeight".as_slice(), b"AspectH".as_slice(), 0),
	(b"FieldOfView".as_slice(), b"Aperture".as_slice(), 0),
	(b"ApertureMode".as_slice(), b"ApertureMode".as_slice(), 0),
];

impl<'t, 'a> Scene<'t, 'a> {
	/// Reads the objects and connections of `tree`.
	pub fn new(tree: &'t Tree<'a>) -> Self {
		let root = tree.root();
		let objects_node = root.child(b"Objects");
		if objects_node.is_none() && root.child(b"Model").is_some() {
			return Self::legacy(tree);
		}
		let mut objects = Vec::new();
		let mut keys: HashMap<Key<'a>, u32> = HashMap::default();
		for node in objects_node.iter().flat_map(|o| o.children()) {
			let key = match node.values().first() {
				Some(&Value::Int(id)) => Key::Id(id),
				Some(&Value::Str(name)) if !name.is_empty() => Key::Name(name),
				_ => continue,
			};
			let (full, class) = match key {
				Key::Id(_) => (node.string(1).unwrap_or_default(), node.string(2)),
				Key::Name(name) => (name, node.string(1)),
			};
			let index = u32::try_from(objects.len()).unwrap_or(u32::MAX);
			keys.entry(key).or_insert(index);
			objects.push(Object {
				node,
				kind: node.name(),
				class: class.unwrap_or_default(),
				name: display_name(full),
				props: node.child_any(&[b"Properties70", b"Properties60"]),
			});
		}
		let mut pairs_in = Vec::new();
		let mut pairs_out = Vec::new();
		let connections = root.child(b"Connections");
		for c in connections.iter().flat_map(|c| c.children()) {
			let kind = c.string(0).unwrap_or_default();
			let key = |i: usize| match c.values().get(i) {
				Some(&Value::Int(id)) => Some(Key::Id(id)),
				Some(&Value::Str(name)) => Some(Key::Name(name)),
				_ => None,
			};
			let (Some(src), Some(dst)) = (key(1), key(2)) else {
				continue;
			};
			let (Some(&src), Some(&dst)) = (keys.get(&src), keys.get(&dst)) else {
				continue;
			};
			let prop = if kind.eq_ignore_ascii_case(b"OP") {
				c.string(3)
			} else {
				None
			};
			pairs_in.push((dst, Link { object: src, prop }));
			pairs_out.push((src, Link { object: dst, prop }));
		}
		let mut templates = HashMap::default();
		let definitions = root.child(b"Definitions");
		for ty in definitions
			.iter()
			.flat_map(|d| d.children())
			.filter(|n| n.name() == b"ObjectType")
		{
			let Some(kind) = ty.string(0) else {
				continue;
			};
			let props = ty
				.children()
				.filter(|n| n.name() == b"PropertyTemplate")
				.find_map(|t| t.child_any(&[b"Properties70", b"Properties60"]));
			if let Some(props) = props {
				templates.entry(kind).or_insert(props);
			}
		}
		let settings = root
			.child(b"GlobalSettings")
			.or_else(|| objects_node.and_then(|o| o.child(b"GlobalSettings")))
			.and_then(|g| g.child_any(&[b"Properties70", b"Properties60"]));
		let mut poses = HashMap::default();
		for pose in objects
			.iter()
			.filter(|o| o.kind == b"Pose" && o.class == b"BindPose")
		{
			for entry in pose.node.children().filter(|n| n.name() == b"PoseNode") {
				let key = match entry.child(b"Node").and_then(|n| n.values().first()) {
					Some(&Value::Int(id)) => Key::Id(id),
					Some(&Value::Str(name)) => Key::Name(name),
					_ => continue,
				};
				let matrix = entry.child_floats(b"Matrix").filter(|m| m.len() >= 16);
				if let (Some(&object), Some(m)) = (keys.get(&key), matrix) {
					poses
						.entry(object)
						.or_insert_with(|| DMat4::from_cols_array(&std::array::from_fn(|k| m[k])));
				}
			}
		}
		let application = root
			.child(b"FBXHeaderExtension")
			.and_then(|h| h.child(b"SceneInfo"))
			.or_else(|| objects_node.and_then(|o| o.child(b"SceneInfo")))
			.and_then(|s| s.child_any(&[b"Properties70", b"Properties60"]))
			.and_then(|p| {
				find_prop(p, b"Original|ApplicationName")
					.or_else(|| find_prop(p, b"LastSaved|ApplicationName"))
			})
			.and_then(Prop::string);
		let count = objects.len();
		let mut scene = Self {
			objects,
			sources: Adjacency::new(count, &pairs_in),
			targets: Adjacency::new(count, &pairs_out),
			templates,
			axes: DMat3::IDENTITY,
			settings,
			legacy: false,
			channels: Vec::new(),
			poses,
			application,
		};
		scene.axes = scene.axis_system();
		scene
	}

	/// Reads a file before FBX 6: top-level models, their inline materials
	/// and `Children`, transforms from channel defaults.
	fn legacy(tree: &'t Tree<'a>) -> Self {
		let root = tree.root();
		let mut objects = Vec::new();
		let mut keys: HashMap<&'a [u8], u32> = HashMap::default();
		let mut pairs = Vec::new();
		for node in root.children().filter(|n| n.name() == b"Model") {
			let Some(full) = node.string(0) else {
				continue;
			};
			let model = u32::try_from(objects.len()).unwrap_or(u32::MAX);
			keys.entry(full).or_insert(model);
			let class = node
				.child(b"Type")
				.and_then(|t| t.string(0))
				.unwrap_or_default();
			objects.push(Object {
				node,
				kind: b"Model",
				class,
				name: display_name(full),
				props: None,
			});
			for material in node.children().filter(|n| n.name() == b"Material") {
				let name = material.string(0).unwrap_or_default();
				let index = u32::try_from(objects.len()).unwrap_or(u32::MAX);
				objects.push(Object {
					node:  material,
					kind:  b"Material",
					class: b"",
					name:  display_name(name),
					props: None,
				});
				pairs.push((index, model));
			}
		}
		let mut links = Vec::new();
		for (index, object) in objects.iter().enumerate() {
			let children = object
				.node
				.child(b"Children")
				.filter(|_| object.kind == b"Model");
			for child in children.iter().flat_map(|c| c.values()) {
				if let Value::Str(name) = child
					&& let Some(&c) = keys.get(name)
				{
					links.push((c, index as u32));
				}
			}
		}
		pairs.extend(links);
		let mut channels: Vec<Option<Node<'t, 'a>>> = objects
			.iter()
			.map(|o| named_channel(o.node, b"Transform"))
			.collect();
		let takes = root.child(b"Takes");
		let current = takes
			.and_then(|t| t.child(b"Current"))
			.and_then(|c| c.string(0));
		let takes: Vec<Node<'t, 'a>> = takes
			.iter()
			.flat_map(|t| t.children())
			.filter(|c| c.name() == b"Take")
			.collect();
		let take = takes
			.iter()
			.find(|t| t.string(0) == current)
			.or_else(|| takes.first());
		for model in take
			.iter()
			.flat_map(|t| t.children())
			.filter(|c| c.name() == b"Model")
		{
			let found = model.string(0).and_then(|name| keys.get(name));
			if let Some(slot) = found.and_then(|&i| channels.get_mut(i as usize))
				&& slot.is_none()
			{
				*slot = named_channel(model, b"Transform");
			}
		}
		let count = objects.len();
		let sources: Vec<(u32, Link)> = pairs
			.iter()
			.map(|&(s, d)| (d, Link { object: s, prop: None }))
			.collect();
		let targets: Vec<(u32, Link)> = pairs
			.iter()
			.map(|&(s, d)| (s, Link { object: d, prop: None }))
			.collect();
		Self {
			objects,
			sources: Adjacency::new(count, &sources),
			targets: Adjacency::new(count, &targets),
			templates: HashMap::default(),
			axes: DMat3::IDENTITY,
			settings: None,
			legacy: true,
			channels,
			poses: HashMap::default(),
			application: None,
		}
	}

	/// The bind pose matrix of object `i` (a global transform), if a
	/// `BindPose` lists it.
	pub fn bind_pose(&self, i: u32) -> Option<DMat4> {
		self.poses.get(&i).copied()
	}

	/// The application that wrote the file.
	pub const fn application(&self) -> Option<&'a [u8]> {
		self.application
	}

	/// The objects connected into `object`, in connection order.
	pub fn sources(&self, object: u32) -> &[Link<'a>] {
		self.sources.of(object)
	}

	/// The objects `object` connects to.
	pub fn targets(&self, object: u32) -> &[Link<'a>] {
		self.targets.of(object)
	}

	/// Object `i`.
	pub fn object(&self, i: u32) -> Option<&Object<'t, 'a>> {
		self.objects.get(i as usize)
	}

	/// Property `name` of object `i`: its own, else its kind's template.
	pub fn prop(&self, i: u32, name: &[u8]) -> Option<Prop<'t, 'a>> {
		let object = self.object(i)?;
		self.own_prop(i, name).or_else(|| {
			self
				.templates
				.get(object.kind)
				.and_then(|&t| find_prop(t, name))
		})
	}

	/// Property `name` of object `i` itself (not its template's).
	pub fn own_prop(&self, i: u32, name: &[u8]) -> Option<Prop<'t, 'a>> {
		let object = self.object(i)?;
		if self.legacy {
			let &(_, child, first) = LEGACY_PROPS.iter().find(|(prop, ..)| *prop == name)?;
			return object.node.child(child).map(|node| Prop { node, first });
		}
		object.props.and_then(|p| find_prop(p, name))
	}

	/// Property `name` of object `i` as a number, else `default`.
	pub fn number(&self, i: u32, name: &[u8], default: f64) -> f64 {
		self.prop(i, name).and_then(Prop::number).unwrap_or(default)
	}

	/// Property `name` of object `i` as a vector, else `default`.
	pub fn vec3(&self, i: u32, name: &[u8], default: DVec3) -> DVec3 {
		if self.legacy {
			return self.channel(i, name).unwrap_or(default);
		}
		self.prop(i, name).and_then(Prop::vec3).unwrap_or(default)
	}

	/// A legacy model's `Lcl Translation`/`Rotation`/`Scaling`: the
	/// defaults of its `T`/`R`/`S` channel's `X`, `Y` and `Z`.
	fn channel(&self, i: u32, name: &[u8]) -> Option<DVec3> {
		let letter: &[u8] = match name {
			b"Lcl Translation" => b"T",
			b"Lcl Rotation" => b"R",
			b"Lcl Scaling" => b"S",
			_ => return None,
		};
		let transform = (*self.channels.get(i as usize)?)?;
		let channel = named_channel(transform, letter)?;
		let axis = |axis: &[u8]| {
			let c = named_channel(channel, axis)?;
			c.child(b"Default")
				.and_then(|d| d.values().first())
				.and_then(float)
		};
		Some(DVec3::new(axis(b"X")?, axis(b"Y")?, axis(b"Z")?))
	}

	/// The object's own properties (not its template's).
	pub fn own_props(&self, i: u32) -> impl Iterator<Item = Prop<'t, 'a>> {
		self
			.object(i)
			.and_then(|o| o.props)
			.into_iter()
			.flat_map(|p| p.children())
			.filter_map(prop_of)
	}

	/// `GlobalSettings` property `name` as an integer.
	fn setting(&self, name: &[u8]) -> Option<i64> {
		self
			.settings
			.and_then(|s| find_prop(s, name))
			.and_then(Prop::int)
	}

	/// The rotation (or reflection, for a left-handed file) taking the file's
	/// axes to right-handed Y-up: its right (`CoordAxis`) to +X, up
	/// (`UpAxis`) to +Y and front (`FrontAxis`, toward the viewer) to +Z.
	fn axis_system(&self) -> DMat3 {
		let axis = |name: &[u8], default: i64| {
			self
				.setting(name)
				.filter(|a| (0..3).contains(a))
				.unwrap_or(default) as usize
		};
		let sign = |name: &[u8]| {
			if self.setting(name).unwrap_or(1) < 0 {
				-1.0
			} else {
				1.0
			}
		};
		let (up, front, coord) = (axis(b"UpAxis", 1), axis(b"FrontAxis", 2), axis(b"CoordAxis", 0));
		let (up_s, front_s, coord_s) =
			(sign(b"UpAxisSign"), sign(b"FrontAxisSign"), sign(b"CoordAxisSign"));
		if up == front || up == coord || front == coord {
			tracing::debug!(up, front, coord, "fbx axis system repeats an axis");
			return match up {
				// Z-up as 3ds Max writes it: right +X, front −Y.
				2 => rows([0, 2, 1], DVec3::new(1.0, 1.0, -1.0)),
				0 => rows([1, 0, 2], DVec3::new(-1.0, 1.0, 1.0)),
				_ => DMat3::IDENTITY,
			};
		}
		rows([coord, up, front], DVec3::new(coord_s, up_s, front_s))
	}
}

/// The `Channel` child of `node` named `name`.
fn named_channel<'t, 'a>(node: Node<'t, 'a>, name: &[u8]) -> Option<Node<'t, 'a>> {
	node
		.children()
		.find(|c| c.name() == b"Channel" && c.string(0) == Some(name))
}

/// The matrix whose row `r` picks file axis `axes[r]` times `signs[r]`.
fn rows(axes: [usize; 3], signs: DVec3) -> DMat3 {
	let col = |j: usize| {
		DVec3::new(
			if axes[0] == j { signs.x } else { 0.0 },
			if axes[1] == j { signs.y } else { 0.0 },
			if axes[2] == j { signs.z } else { 0.0 },
		)
	};
	DMat3::from_cols(col(0), col(1), col(2))
}

/// The `P`/`Property` child of `props` named `name`.
fn find_prop<'t, 'a>(props: Node<'t, 'a>, name: &[u8]) -> Option<Prop<'t, 'a>> {
	props
		.children()
		.filter_map(prop_of)
		.find(|p| p.name() == name)
}

/// `node` as a property: `P` (FBX 7: name, type, label, flags, values) or
/// `Property` (FBX 6: name, type, flags, values).
fn prop_of<'t, 'a>(node: Node<'t, 'a>) -> Option<Prop<'t, 'a>> {
	let first = match node.name() {
		b"P" => 4,
		b"Property" => 3,
		_ => return None,
	};
	Some(Prop { node, first })
}

/// An object name without its class: `Cube\0\x01Model` (binary) and
/// `Model::Cube` (ASCII) are both `Cube`.
pub fn display_name(full: &[u8]) -> &[u8] {
	if let Some(i) = full.array_windows().position(|w| w == b"\0\x01") {
		&full[..i]
	} else if let Some(i) = full.array_windows().position(|w| w == b"::") {
		&full[i + 2..]
	} else {
		full
	}
}
