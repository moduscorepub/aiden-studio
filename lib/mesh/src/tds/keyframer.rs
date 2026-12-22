//! The keyframer (`KFDATA`): object, camera and target nodes with their
//! hierarchy and their frame-0 transforms, evaluated as lib3ds does — except
//! that cameras and spotlights face their targets (with their roll) as in
//! 3ds Max, which objects linked to them inherit.

use aiden_hash::HashMap;
use aiden_math::{Mat3, Mat4, Quat, Vec3};

use super::{Chunks, Reader, text};

/// An object (mesh instance or `$$$DUMMY`) node.
const OBJECT_NODE_TAG: u16 = 0xb002;
/// A camera node.
const CAMERA_NODE_TAG: u16 = 0xb003;
/// A camera target node.
const TARGET_NODE_TAG: u16 = 0xb004;
/// A spotlight node.
const SPOTLIGHT_NODE_TAG: u16 = 0xb007;
/// A spotlight target node.
const L_TARGET_NODE_TAG: u16 = 0xb006;
/// Ambient and omni light nodes: parents only.
const OTHER_NODE_TAGS: [u16; 2] = [0xb001, 0xb005];
/// The id children name as their parent.
const NODE_ID: u16 = 0xb030;
/// Name, flags and parent id.
const NODE_HDR: u16 = 0xb010;
/// The pivot point in the mesh's local coordinates.
const PIVOT: u16 = 0xb013;
/// Position keys.
const POS_TRACK_TAG: u16 = 0xb020;
/// Rotation keys (angle, axis), each relative to the previous.
const ROT_TRACK_TAG: u16 = 0xb021;
/// Scale keys.
const SCL_TRACK_TAG: u16 = 0xb022;
/// Camera field of view keys (degrees).
const FOV_TRACK_TAG: u16 = 0xb023;
/// Camera roll keys (degrees).
const ROLL_TRACK_TAG: u16 = 0xb024;
/// Visibility toggles.
const HIDE_TRACK_TAG: u16 = 0xb029;

/// `NODE_HDR` flag: the node is hidden.
const NODE_HIDDEN: u16 = 0x0800;
/// `NODE_HDR` parent id of a root node.
const NO_PARENT: u16 = 0xffff;

/// What a [`Node`] places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
	/// A mesh named like the node, or a dummy.
	Object,
	/// The camera named like the node.
	Camera,
	/// The target of the camera named like the node.
	Target,
	/// A spotlight: only a parent, facing its target.
	Spot,
	/// The target of the spotlight named like the node.
	SpotTarget,
	/// An omni light or the ambient color: only a parent.
	Other,
}

/// A keyframer node at frame 0.
pub(super) struct Node {
	/// What it places.
	pub kind:   Kind,
	/// The id its children name.
	id:         u16,
	/// Its parent's id ([`NO_PARENT`]: a root).
	parent:     u16,
	/// The object it places (`$$$DUMMY` for dummies).
	pub name:   String,
	/// Hidden by its flags or hide track.
	pub hidden: bool,
	/// The mesh's pivot point, in the mesh's local coordinates.
	pub pivot:  Vec3,
	/// Position relative to the parent.
	position:   Vec3,
	/// Rotation relative to the parent.
	rotation:   Quat,
	/// Scale relative to the parent.
	scale:      Vec3,
	/// Camera field of view, degrees across the width.
	pub fov:    Option<f32>,
	/// Camera roll, degrees.
	pub roll:   Option<f32>,
}

/// Reads `KFDATA`'s nodes in file order; a node's id is its position
/// unless `NODE_ID` gives one.
pub(super) fn read(body: &[u8]) -> Vec<Node> {
	let mut nodes = Vec::new();
	for chunk in Chunks::new(body) {
		let kind = match chunk.id {
			OBJECT_NODE_TAG => Kind::Object,
			CAMERA_NODE_TAG => Kind::Camera,
			TARGET_NODE_TAG => Kind::Target,
			SPOTLIGHT_NODE_TAG => Kind::Spot,
			L_TARGET_NODE_TAG => Kind::SpotTarget,
			id if OTHER_NODE_TAGS.contains(&id) => Kind::Other,
			_ => continue,
		};
		let id = u16::try_from(nodes.len()).unwrap_or(NO_PARENT);
		nodes.push(read_node(kind, id, chunk.body));
	}
	nodes
}

/// Reads one node tag.
fn read_node(kind: Kind, id: u16, body: &[u8]) -> Node {
	let mut node = Node {
		kind,
		id,
		parent: NO_PARENT,
		name: String::new(),
		hidden: false,
		pivot: Vec3::ZERO,
		position: Vec3::ZERO,
		rotation: Quat::IDENTITY,
		scale: Vec3::ONE,
		fov: None,
		roll: None,
	};
	for chunk in Chunks::new(body) {
		let mut r = Reader::new(chunk.body);
		match chunk.id {
			NODE_ID => node.id = r.u16().unwrap_or(node.id),
			NODE_HDR => {
				node.name = r.cstr().map_or_default(text);
				let flags = r.u16().unwrap_or(0);
				let _flags2 = r.u16();
				node.parent = r.u16().unwrap_or(NO_PARENT);
				node.hidden |= flags & NODE_HIDDEN != 0;
			},
			PIVOT => node.pivot = r.vec3().unwrap_or(Vec3::ZERO),
			POS_TRACK_TAG => node.position = vector(chunk.body).unwrap_or(Vec3::ZERO),
			ROT_TRACK_TAG => node.rotation = rotation(chunk.body),
			SCL_TRACK_TAG => node.scale = vector(chunk.body).unwrap_or(Vec3::ONE),
			FOV_TRACK_TAG => node.fov = scalar(chunk.body),
			ROLL_TRACK_TAG => node.roll = scalar(chunk.body),
			HIDE_TRACK_TAG => {
				// Each key toggles visibility.
				let mut toggles = 0usize;
				frame_zero_keys(chunk.body, 0, |_| toggles += 1);
				node.hidden ^= toggles % 2 == 1;
			},
			_ => {},
		}
	}
	node
}

/// Calls `each` with the value of every key making up frame 0's state:
/// the first key (constant before it), then the following keys at frames
/// up to 0. Keys are a frame, flags, the optional spline parameters the
/// flags announce, and a value of `width` bytes.
fn frame_zero_keys<'a>(body: &'a [u8], width: usize, mut each: impl FnMut(Reader<'a>)) {
	let mut r = Reader::new(body);
	// Track flags and two reserved words.
	if r.take(10).is_none() {
		return;
	}
	let Some(count) = r.u32() else {
		return;
	};
	for k in 0..count {
		let (Some(frame), Some(flags)) = (r.i32(), r.u16()) else {
			return;
		};
		// Tension, continuity, bias, ease to, ease from.
		let spline = (flags & 0x1f).count_ones() as usize * 4;
		if r.take(spline).is_none() {
			return;
		}
		let Some(value) = r.take(width) else {
			return;
		};
		if k > 0 && frame > 0 {
			return;
		}
		each(Reader::new(value));
	}
}

/// A vector track's value at frame 0.
fn vector(body: &[u8]) -> Option<Vec3> {
	let mut value = None;
	frame_zero_keys(body, 12, |mut r| value = r.vec3().filter(|v| v.is_finite()).or(value));
	value
}

/// A float track's value at frame 0.
fn scalar(body: &[u8]) -> Option<f32> {
	let mut value = None;
	frame_zero_keys(body, 4, |mut r| value = r.f32().filter(|v| v.is_finite()).or(value));
	value
}

/// A rotation track's value at frame 0: each key turns `angle` radians
/// about its axis after the previous keys (lib3ds: q = key · q, the angle
/// negated).
fn rotation(body: &[u8]) -> Quat {
	let mut q = Quat::IDENTITY;
	frame_zero_keys(body, 16, |mut r| {
		let (Some(angle), Some(axis)) = (r.f32(), r.vec3()) else {
			return;
		};
		let length = axis.length();
		if length > 1e-6 && length.is_finite() && angle.is_finite() {
			q = Quat::from_axis_angle(axis / length, -angle) * q;
		}
	});
	q.normalize()
}

/// The axes of a camera or spotlight at the origin looking along
/// `direction` (Z-up), rolled `roll` degrees: columns right, up and back
/// (it looks down its −Z). Up starts from world Z (−X when looking straight
/// up or down) as lib3ds does. None when `direction` is zero.
pub(super) fn look_at(direction: Vec3, roll: f32) -> Option<Mat3> {
	let forward = direction.normalize_or_zero();
	if forward == Vec3::ZERO {
		return None;
	}
	let world_up = if forward.x != 0.0 || forward.y != 0.0 {
		Vec3::Z
	} else {
		Vec3::NEG_X
	};
	let right = forward.cross(world_up).normalize_or_zero();
	let level = right.cross(forward);
	let (sin, cos) = roll.to_radians().sin_cos();
	let up = level * cos + right * sin;
	Some(Mat3::from_cols(up.cross(-forward), up, -forward))
}

/// Every node's world matrix under its parent's (pivots are not
/// inherited): translation · rotation · scale, cameras and spotlights
/// translated and turned toward their target nodes with their roll. A
/// parent id no node has, or a cycle, makes the node a root.
pub(super) fn worlds(nodes: &[Node]) -> Vec<Mat4> {
	let parents = parents(nodes);
	let mut locals: Vec<Mat4> = nodes
		.iter()
		.map(|n| Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.position))
		.collect();
	let first = compose(&parents, &locals);
	let mut targets: HashMap<(Kind, &str), usize> = HashMap::default();
	for (i, node) in nodes.iter().enumerate() {
		if matches!(node.kind, Kind::Target | Kind::SpotTarget) {
			targets.entry((node.kind, node.name.as_str())).or_insert(i);
		}
	}
	let mut aims = false;
	for (i, node) in nodes.iter().enumerate() {
		let target_kind = match node.kind {
			Kind::Camera => Kind::Target,
			Kind::Spot => Kind::SpotTarget,
			_ => continue,
		};
		let Some(&target) = targets.get(&(target_kind, node.name.as_str())) else {
			continue;
		};
		let direction = first[target].w_axis.truncate() - first[i].w_axis.truncate();
		// The direction in the parent's space.
		let parent = parents[i].map_or(Mat4::IDENTITY, |p| first[p]);
		let direction = if parent.determinant() == 0.0 {
			direction
		} else {
			parent.inverse().transform_vector3(direction)
		};
		if let Some(axes) = look_at(direction, node.roll.unwrap_or(0.0))
			&& axes.is_finite()
		{
			locals[i] = Mat4::from_translation(node.position) * Mat4::from_mat3(axes);
			aims = true;
		}
	}
	if aims {
		compose(&parents, &locals)
	} else {
		first
	}
}

/// Every node's parent: the node its parent id names, None for roots, for
/// ids no node has, and to break cycles.
fn parents(nodes: &[Node]) -> Vec<Option<usize>> {
	let mut by_id: HashMap<u16, usize> = HashMap::default();
	for (i, node) in nodes.iter().enumerate() {
		by_id.entry(node.id).or_insert(i);
	}
	let mut parents: Vec<Option<usize>> = nodes
		.iter()
		.map(|n| match n.parent {
			NO_PARENT => None,
			id => by_id.get(&id).copied(),
		})
		.collect();
	// 0: not reached yet; s + 1: reached by the walk from node s.
	let mut walk = vec![0usize; nodes.len()];
	for start in 0..nodes.len() {
		let mut at = start;
		while walk[at] == 0 {
			walk[at] = start + 1;
			match parents[at] {
				Some(up) if walk[up] == start + 1 => {
					parents[at] = None;
					break;
				},
				Some(up) => at = up,
				None => break,
			}
		}
	}
	parents
}

/// Every node's world matrix: its local matrix under its parent's
/// (`parents` has no cycles).
fn compose(parents: &[Option<usize>], locals: &[Mat4]) -> Vec<Mat4> {
	let mut worlds: Vec<Option<Mat4>> = vec![None; locals.len()];
	let mut chain = Vec::new();
	for start in 0..locals.len() {
		let mut at = Some(start);
		let mut parent = Mat4::IDENTITY;
		while let Some(k) = at {
			if let Some(world) = worlds[k] {
				parent = world;
				break;
			}
			chain.push(k);
			at = parents[k];
		}
		while let Some(k) = chain.pop() {
			parent *= locals[k];
			worlds[k] = Some(parent);
		}
	}
	worlds
		.into_iter()
		.map(|w| w.unwrap_or(Mat4::IDENTITY))
		.collect()
}
