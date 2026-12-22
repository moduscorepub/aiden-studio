//! Sensors (§4.6.7): the environmental ones the viewer's position drives
//! each tick (`ProximitySensor` §6.38, `VisibilitySensor` §6.54; a
//! `Collision`'s `collideTime` comes from [`World::collide`]) and the
//! pointing-device ones the pointer drives (`TouchSensor` §6.51, the drag
//! sensors `PlaneSensor` §6.34, `CylinderSensor` §6.15 and `SphereSensor`
//! §6.44, and `Anchor` §6.2).
//!
//! Pointing: the bearing's first hit decides; the sensors that are
//! children of the lowest group above the hit shape with any enabled one
//! (an `Anchor` counts as a sensor of its own children) take it, all of
//! them at once. A press on them grabs the pointer until the release; drag
//! sensors map the bearing onto their virtual geometry in their frame at
//! the press. An `Anchor` acts on release over its geometry.

use std::collections::HashSet;

use aiden_hash::HashMap;
use aiden_math::{DQuat, DVec3, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

use super::{
	eval::{orthonormal, rig_frame},
	interpolate::{quat, rotation_of},
	pick::Probe,
	remote,
	syntax::Fields,
	time,
	world::{Action, NodeId, Pointer, Value, Viewer, World},
};
use crate::resolve;

/// The pointing-device sensors.
const POINTING: [&[u8]; 4] = [b"TouchSensor", b"PlaneSensor", b"CylinderSensor", b"SphereSensor"];

/// The sensors' state.
#[derive(Clone, Debug, Default)]
pub(super) struct Sensors {
	/// `ProximitySensor`s the viewer is in: the position and orientation
	/// they sent last (in their frame).
	inside:  HashMap<NodeId, (Vec3, Quat)>,
	/// `VisibilitySensor`s whose box is in view.
	visible: HashSet<NodeId>,
	/// The viewer's position at the last sensing, and its time.
	last:    Option<(Vec3, f64)>,
	/// `TouchSensor`s the pointer is over.
	over:    Vec<NodeId>,
	/// The press being held.
	press:   Option<Press>,
	/// The button was down at the last pointer event.
	down:    bool,
}

/// The sensors a press grabbed.
#[derive(Clone, Debug)]
struct Press {
	/// Pointing-device sensors.
	grabs:   Vec<Grab>,
	/// `Anchor`s, which act on release.
	anchors: Vec<NodeId>,
}

/// A pointing-device sensor a press activated.
#[derive(Clone, Debug)]
struct Grab {
	/// The sensor.
	node:    NodeId,
	/// How it maps the bearing.
	drag:    Drag,
	/// Its frame ← model space, at the press.
	inverse: Mat4,
	/// The point pressed, in its frame.
	origin:  Vec3,
	/// Its last `<value>_changed` (the offset it leaves with `autoOffset`).
	last:    Option<Value>,
}

/// How a grabbed sensor maps the bearing.
#[derive(Clone, Copy, Debug)]
enum Drag {
	/// A `TouchSensor`: no mapping.
	Touch,
	/// A `PlaneSensor`: the plane through the pressed point parallel to
	/// Z = 0.
	Plane,
	/// A `CylinderSensor` on its disk (the plane through the pressed point
	/// parallel to Y = 0) or its cylinder about Y through the pressed point,
	/// with the angle so far (unwrapped).
	Cylinder {
		/// On the disk.
		disk:  bool,
		/// The last angle, unwrapped.
		angle: f32,
	},
	/// A `SphereSensor` on its sphere about the origin through the pressed
	/// point.
	Sphere,
}

/// The sensors under a hit (§4.6.7.3).
#[derive(Clone, Debug, Default)]
pub(super) struct Lowest {
	/// Enabled pointing-device sensors, with the trail entry whose children
	/// they are (their frame).
	pub(super) sensors: Vec<(NodeId, u32)>,
	/// `Anchor`s at the same level (the entry is the anchor's own).
	pub(super) anchors: Vec<(NodeId, u32)>,
}

impl Lowest {
	/// Whether nothing takes the pointer.
	pub(super) const fn is_empty(&self) -> bool {
		self.sensors.is_empty() && self.anchors.is_empty()
	}

	/// The entry `sensor` was found at.
	fn entry(&self, sensor: NodeId) -> Option<u32> {
		self
			.sensors
			.iter()
			.find(|&&(id, _)| id == sensor)
			.map(|&(_, entry)| entry)
	}
}

impl World {
	/// The lowest enabled pointing-device sensors (and `Anchor`s) above
	/// trail entry `entry`'s children (§4.6.7.3).
	pub(super) fn lowest(&self, mut entry: u32) -> Lowest {
		let mut found = Lowest::default();
		loop {
			let t = self.eval.trail[entry as usize];
			for &kid in self.kids(t.node) {
				let Some(id) = self.resolve(kid) else {
					continue;
				};
				let node = self.node(id);
				if POINTING.iter().any(|&k| node.is(k))
					&& node.flag(b"enabled", true)
					&& !found.sensors.iter().any(|&(s, _)| s == id)
				{
					found.sensors.push((id, entry));
				}
			}
			if let Some(id) = t.node.filter(|&id| self.node(id).is(b"Anchor")) {
				found.anchors.push((id, entry));
			}
			if !found.is_empty() || entry == 0 {
				return found;
			}
			entry = t.parent;
		}
	}

	/// The children of grouping node `node` as the walk took them (None:
	/// the file's top level).
	fn kids(&self, node: Option<NodeId>) -> &[NodeId] {
		let Some(id) = node else {
			return self.roots();
		};
		let n = &self.nodes[id.index()];
		if let Some(attached) = &n.inline {
			return &attached.roots;
		}
		let field: &[u8] = match &n.kind[..] {
			b"Switch" => b"choice",
			b"LOD" => b"level",
			_ => b"children",
		};
		self.value_ref(id, field).map_or_default(Value::nodes)
	}

	/// The viewer at `viewer` now: proximity and visibility sensors
	/// (§6.38, §6.54) send what changed, and on the first sensing the
	/// `Collision` nodes the avatar starts in send `collideTime` (§6.8).
	pub(super) fn sense(&mut self, now: f64, viewer: &Viewer) {
		let previous = self.events.sensors.last.replace((viewer.position, now));
		if previous.is_none() {
			self.collide_at_load(viewer.position);
		}
		let records = std::mem::take(&mut self.eval.environmental);
		let mut frames: Vec<Mat4> = Vec::new();
		for r in &records {
			frames.clear();
			frames.extend(
				r.instances
					.iter()
					.filter_map(|&(rig, matrix)| rig_frame(&self.pose.nodes, rig).map(|m| m * matrix))
					.filter(Mat4::is_finite),
			);
			self.sense_one(r.node, &frames, viewer, previous, now);
		}
		// Sensors active or visible no longer in the scene graph.
		let sensors = &self.events.sensors;
		let mut gone: Vec<NodeId> = sensors
			.inside
			.keys()
			.chain(&sensors.visible)
			.filter(|id| !self.eval.sensor_index.contains_key(id))
			.copied()
			.collect();
		gone.sort_unstable();
		gone.dedup();
		self.eval.environmental = records;
		for id in gone {
			self.sense_one(id, &[], viewer, previous, now);
		}
		self.cascade();
	}

	/// Environmental sensor `id` in `frames` (its instances now).
	fn sense_one(
		&mut self,
		id: NodeId,
		frames: &[Mat4],
		viewer: &Viewer,
		previous: Option<(Vec3, f64)>,
		now: f64,
	) {
		if self.node(id).is(b"ProximitySensor") {
			self.proximity(id, frames, viewer, previous, now);
		} else {
			self.visibility(id, frames, viewer, now);
		}
	}

	/// `ProximitySensor` `id` in `frames` (its instances) with the viewer
	/// at `viewer`, last at `previous`: enter and exit times interpolated
	/// along the viewer's move (§6.38).
	fn proximity(
		&mut self,
		id: NodeId,
		frames: &[Mat4],
		viewer: &Viewer,
		previous: Option<(Vec3, f64)>,
		now: f64,
	) {
		let node = self.node(id);
		let center = Vec3::from(node.floats(b"center", [0.0; 3]));
		let half = Vec3::from(node.floats(b"size", [0.0; 3])) * 0.5;
		// A box of no volume cannot send (§6.38).
		let live = node.flag(b"enabled", true) && half.min_element() > 0.0;
		let (lo, hi) = (center - half, center + half);
		// When the viewer crossed the box's boundary along its move, and
		// where (in the sensor's frame).
		let crossing = |inverse: Mat4, leaving: bool| -> (f64, Vec3) {
			let b = inverse.transform_point3(viewer.position);
			let Some((from, then)) = previous.filter(|&(_, t)| t < now) else {
				return (now, b);
			};
			let a = inverse.transform_point3(from);
			segment_box(a, b, lo, hi).map_or((now, b), |(enter, exit)| {
				let f = if leaving { exit } else { enter };
				(then + f64::from(f) * (now - then), a.lerp(b, f))
			})
		};
		let found = live
			.then(|| {
				frames.iter().find_map(|&frame| {
					let inverse = frame.inverse();
					let local = inverse.transform_point3(viewer.position);
					let inside = local.cmpge(lo).all() && local.cmple(hi).all();
					inside.then(|| {
						let turn = Quat::from_mat3(&orthonormal(Mat3::from_mat4(frame)));
						(local, (turn.inverse() * viewer.orientation).normalize(), inverse)
					})
				})
			})
			.flatten();
		let was = self.events.sensors.inside.get(&id).copied();
		match (was, found) {
			(None, Some((position, orientation, inverse))) => {
				self
					.events
					.sensors
					.inside
					.insert(id, (position, orientation));
				self.out(id, b"isActive", Value::Bool(true));
				self.out(id, b"enterTime", time::time(crossing(inverse, false).0));
				self.out(id, b"position_changed", vec3(position));
				self.out(id, b"orientation_changed", rotation(orientation));
			},
			(Some((p, o)), Some((position, orientation, _))) => {
				self
					.events
					.sensors
					.inside
					.insert(id, (position, orientation));
				if p != position {
					self.out(id, b"position_changed", vec3(position));
				}
				if o != orientation {
					self.out(id, b"orientation_changed", rotation(orientation));
				}
			},
			(Some((p, o)), None) => {
				self.events.sensors.inside.remove(&id);
				// The pose at the exit (§6.38: sent at exit times too); the
				// last one inside when removed from the scene graph or no
				// longer live.
				let (exit, position, orientation) = match frames.first() {
					Some(&frame) if live => {
						let (exit, position) = crossing(frame.inverse(), true);
						let turn = Quat::from_mat3(&orthonormal(Mat3::from_mat4(frame)));
						(exit, position, (turn.inverse() * viewer.orientation).normalize())
					},
					_ => (now, p, o),
				};
				self.out(id, b"isActive", Value::Bool(false));
				self.out(id, b"exitTime", time::time(exit));
				if frames.is_empty() || position != p {
					self.out(id, b"position_changed", vec3(position));
				}
				if frames.is_empty() || orientation != o {
					self.out(id, b"orientation_changed", rotation(orientation));
				}
			},
			(None, None) => {},
		}
	}

	/// `VisibilitySensor` `id` in `frames` seen by `viewer` (§6.54): visible
	/// unless every instance's box lies wholly outside one side of the view
	/// volume (liberal, as the spec allows).
	fn visibility(&mut self, id: NodeId, frames: &[Mat4], viewer: &Viewer, now: f64) {
		let node = self.node(id);
		let center = Vec3::from(node.floats(b"center", [0.0; 3]));
		let half = Vec3::from(node.floats(b"size", [0.0; 3])) * 0.5;
		let seen = node.flag(b"enabled", true)
			&& half.cmpge(Vec3::ZERO).all()
			&& frames
				.iter()
				.any(|&frame| box_in_view(viewer.clip * frame, center, half));
		let was = self.events.sensors.visible.contains(&id);
		if seen == was {
			return;
		}
		if seen {
			self.events.sensors.visible.insert(id);
			self.out(id, b"isActive", Value::Bool(true));
			self.out(id, b"enterTime", time::time(now));
		} else {
			self.events.sensors.visible.remove(&id);
			self.out(id, b"isActive", Value::Bool(false));
			self.out(id, b"exitTime", time::time(now));
		}
	}

	/// Sensor `id` was disabled: an active one stops (`isActive` FALSE,
	/// with `exitTime` for environmental ones); a `TouchSensor` stops being
	/// over.
	pub(super) fn disable_sensor(&mut self, id: NodeId) {
		let now = self.now;
		let sensors = &mut self.events.sensors;
		sensors.over.retain(|&s| s != id);
		let grabbed = sensors.press.as_mut().is_some_and(|press| {
			let before = press.grabs.len();
			press.grabs.retain(|g| g.node != id);
			press.grabs.len() != before
		});
		let left = sensors.inside.remove(&id).is_some() || sensors.visible.remove(&id);
		if grabbed || left {
			self.out(id, b"isActive", Value::Bool(false));
		}
		if left {
			self.out(id, b"exitTime", time::time(now));
		}
	}

	/// Pointer input at VRML time `now` for pointing-device sensors and
	/// `Anchor`s (§4.6.7.3–5): moves update `TouchSensor`s' `isOver` and
	/// hit outputs; a press over sensor geometry activates the lowest
	/// enabled sensors and grabs the pointer until the release (drags send
	/// `trackPoint_changed` and `<value>_changed`; a release over a
	/// `TouchSensor`'s geometry sends `touchTime`; one over an `Anchor`'s
	/// follows its `url`). Returns whether a sensor or `Anchor` took it:
	/// the pointer is over one, pressed on one, or held by one.
	pub fn pointer(&mut self, now: f64, pointer: &Pointer) -> bool {
		self.advance(now);
		self.settle();
		let hit = if pointer.over_stage && self.eval.pointing {
			self.probe(pointer.origin, pointer.direction, f32::INFINITY, |i| !i.proxy)
		} else {
			None
		};
		let lowest =
			hit.map_or_default(|h| self.lowest(self.eval.instances[h.instance as usize].trail));
		let was_down = std::mem::replace(&mut self.events.sensors.down, pointer.down);
		let took = if let Some(press) = self.events.sensors.press.take() {
			self.hold(press, pointer, hit.as_ref(), &lowest);
			true
		} else {
			self.hover(hit.as_ref(), &lowest);
			if pointer.down && !was_down && !lowest.is_empty() {
				self.press(pointer, hit.as_ref(), &lowest);
			}
			!lowest.is_empty()
		};
		self.cascade();
		took
	}

	/// `TouchSensor`s over (or no longer over) the hit send `isOver` and
	/// the hit (§6.51).
	fn hover(&mut self, hit: Option<&Probe>, lowest: &Lowest) {
		let touched: Vec<(NodeId, u32)> = lowest
			.sensors
			.iter()
			.copied()
			.filter(|&(id, _)| self.node(id).is(b"TouchSensor"))
			.collect();
		let before = std::mem::take(&mut self.events.sensors.over);
		for &id in &before {
			if !touched.iter().any(|&(t, _)| t == id) {
				self.out(id, b"isOver", Value::Bool(false));
			}
		}
		for &(id, entry) in &touched {
			if !before.contains(&id) {
				self.out(id, b"isOver", Value::Bool(true));
			}
			if let Some(hit) = hit {
				self.touch_hit(id, entry, hit);
			}
		}
		self.events.sensors.over = touched.into_iter().map(|(id, _)| id).collect();
	}

	/// `TouchSensor` `id` (a child of trail entry `entry`) sends the hit in
	/// its frame.
	fn touch_hit(&mut self, id: NodeId, entry: u32, hit: &Probe) {
		let Some(frame) = self.eval.trail_frame(entry, &self.pose.nodes) else {
			return;
		};
		let point = frame.inverse().transform_point3(hit.point);
		// Normals into the frame by the inverse transpose of its inverse.
		let normal = (Mat3::from_mat4(frame).transpose() * hit.normal).normalize_or_zero();
		self.out(id, b"hitPoint_changed", vec3(point));
		self.out(id, b"hitNormal_changed", vec3(normal));
		let [s, t] = hit.texcoord.to_array().map(f64::from);
		self.out(id, b"hitTexCoord_changed", Value::Nums(vec![s, t], true));
	}

	/// A press on the sensors of `lowest`: each sends `isActive` TRUE and
	/// grabs the pointer.
	fn press(&mut self, pointer: &Pointer, hit: Option<&Probe>, lowest: &Lowest) {
		let Some(hit) = hit else { return };
		let mut grabs = Vec::new();
		for &(id, entry) in &lowest.sensors {
			let Some(frame) = self.eval.trail_frame(entry, &self.pose.nodes) else {
				continue;
			};
			let inverse = frame.inverse();
			if !inverse.is_finite() {
				continue;
			}
			let origin = inverse.transform_point3(hit.point);
			let node = self.node(id);
			let drag = match node.kind() {
				b"PlaneSensor" => Drag::Plane,
				b"CylinderSensor" => {
					let bearing = inverse
						.transform_vector3(pointer.direction)
						.normalize_or_zero();
					// The acute angle between the bearing and local Y.
					let angle = bearing.y.abs().clamp(0.0, 1.0).acos();
					Drag::Cylinder { disk: angle < node.float(b"diskAngle", 0.262), angle: 0.0 }
				},
				b"SphereSensor" => Drag::Sphere,
				_ => Drag::Touch,
			};
			self.out(id, b"isActive", Value::Bool(true));
			grabs.push(Grab { node: id, drag, inverse, origin, last: None });
		}
		let anchors = lowest.anchors.iter().map(|&(id, _)| id).collect();
		self.events.sensors.press = Some(Press { grabs, anchors });
	}

	/// The pointer while `press` holds it: drags map the bearing, grabbed
	/// `TouchSensor`s follow whether it is over them; a release ends the
	/// press (`touchTime`, `autoOffset`, `Anchor` activation).
	fn hold(&mut self, mut press: Press, pointer: &Pointer, hit: Option<&Probe>, lowest: &Lowest) {
		let released = !pointer.down;
		for grab in &mut press.grabs {
			if matches!(grab.drag, Drag::Touch) {
				self.hold_touch(grab.node, hit, lowest, released);
				continue;
			}
			let id = grab.node;
			if pointer.over_stage {
				self.drag(grab, pointer);
			}
			if !released {
				continue;
			}
			self.out(id, b"isActive", Value::Bool(false));
			if self.node(id).flag(b"autoOffset", true)
				&& let Some(last) = grab.last.take()
			{
				// A CylinderSensor's offset is the angle alone.
				let offset = if let (Drag::Cylinder { .. }, Value::Nums(r, _)) = (grab.drag, &last) {
					Value::Nums(vec![r[3]], true)
				} else {
					last
				};
				self.deliver(id, b"offset", offset);
			}
		}
		if released {
			for &anchor in &press.anchors {
				if lowest.anchors.iter().any(|&(a, _)| a == anchor) {
					self.follow(anchor);
				}
			}
		} else {
			self.events.sensors.press = Some(press);
		}
	}

	/// Grabbed `TouchSensor` `id` follows whether the pointer is over its
	/// geometry (`lowest` is under the pointer); on release it sends
	/// `touchTime` when over it, and `isActive` FALSE.
	fn hold_touch(&mut self, id: NodeId, hit: Option<&Probe>, lowest: &Lowest, released: bool) {
		let entry = lowest.entry(id);
		let was = self.events.sensors.over.contains(&id);
		match (entry, hit) {
			(Some(entry), Some(hit)) => {
				if !was {
					self.events.sensors.over.push(id);
					self.out(id, b"isOver", Value::Bool(true));
				}
				self.touch_hit(id, entry, hit);
			},
			_ if was => {
				self.events.sensors.over.retain(|&s| s != id);
				self.out(id, b"isOver", Value::Bool(false));
			},
			_ => {},
		}
		if released {
			if entry.is_some() {
				let now = self.now;
				self.out(id, b"touchTime", time::time(now));
			}
			self.out(id, b"isActive", Value::Bool(false));
		}
	}

	/// A drag sensor maps the bearing onto its virtual geometry and sends
	/// `trackPoint_changed` (unclamped) and its `<value>_changed` (the
	/// change since the press plus `offset`, clamped).
	fn drag(&mut self, grab: &mut Grab, pointer: &Pointer) {
		let o = grab.inverse.transform_point3(pointer.origin);
		let d = grab.inverse.transform_vector3(pointer.direction);
		let p0 = grab.origin;
		let node = self.node(grab.node);
		let (track, value) = match &mut grab.drag {
			Drag::Touch => return,
			Drag::Plane => {
				let Some(track) = plane_hit(o, d, Vec3::Z, p0.z) else {
					return;
				};
				let offset = Vec3::from(node.floats(b"offset", [0.0; 3]));
				let lo = node.floats(b"minPosition", [0.0, 0.0]);
				let hi = node.floats(b"maxPosition", [-1.0, -1.0]);
				let mut t = track - p0 + offset;
				for axis in 0..2 {
					if lo[axis] <= hi[axis] {
						t[axis] = t[axis].clamp(lo[axis], hi[axis]);
					}
				}
				(track, vec3(t))
			},
			Drag::Cylinder { disk, angle } => {
				let track = if *disk {
					let Some(track) = plane_hit(o, d, Vec3::Y, p0.y) else {
						return;
					};
					track
				} else {
					cylinder_hit(o, d, Vec2::new(p0.x, p0.z).length())
				};
				let from = p0.with_y(0.0);
				let to = track.with_y(0.0);
				// The right-handed angle about +Y from the pressed point.
				let raw = from.cross(to).y.atan2(from.dot(to));
				let mut turn = raw - angle.rem_euclid(std::f32::consts::TAU);
				if turn > std::f32::consts::PI {
					turn -= std::f32::consts::TAU;
				} else if turn < -std::f32::consts::PI {
					turn += std::f32::consts::TAU;
				}
				*angle += turn;
				let mut value = *angle + node.float(b"offset", 0.0);
				let (lo, hi) = (node.float(b"minAngle", 0.0), node.float(b"maxAngle", -1.0));
				if lo <= hi {
					value = value.clamp(lo, hi);
				}
				(track, Value::Nums(vec![0.0, 1.0, 0.0, f64::from(value)], true))
			},
			Drag::Sphere => {
				let radius = p0.length();
				if radius <= 0.0 {
					return;
				}
				let track = sphere_hit(o, d, radius);
				let turn = DQuat::from_rotation_arc(
					p0.as_dvec3().normalize(),
					track.as_dvec3().normalize_or(p0.as_dvec3().normalize()),
				);
				let offset = node.nums(b"offset").0;
				let offset = if offset.len() == 4 {
					quat(offset)
				} else {
					DQuat::IDENTITY
				};
				let axis = DVec3::Y;
				(track, Value::Nums(rotation_of(turn * offset, axis).to_vec(), true))
			},
		};
		self.out(grab.node, b"trackPoint_changed", vec3(track));
		let name: &[u8] = match grab.drag {
			Drag::Plane => b"translation_changed",
			_ => b"rotation_changed",
		};
		self.out(grab.node, name, value.clone());
		grab.last = Some(value);
	}

	/// `Anchor` `id` was activated (§6.2): its first url that is not remote
	/// is followed: `#name` binds that `Viewpoint` (jumping), a file
	/// (`file.wrl#name` too) is opened by the viewer.
	fn follow(&mut self, id: NodeId) {
		let node = self.node(id);
		let base = self.eval.base(id).to_owned();
		let parameter = node.strs(b"parameter").to_vec();
		let Some(url) = node.strs(b"url").iter().find(|url| !remote(url)).cloned() else {
			return;
		};
		let (path, name) = match url.split_once('#') {
			Some((path, name)) => (path, Some(name)),
			None => (url.as_str(), None),
		};
		if !path.trim().is_empty() {
			self.events.actions.push(Action::Open {
				url: resolve(&base, path),
				viewpoint: name.map(str::to_owned),
				parameter,
			});
			return;
		}
		let Some(name) = name else { return };
		// The anchor's run-time name scope: its own scene's (an inline's
		// folder) first.
		let named = |world: &Self, same: bool| {
			world
				.ids()
				.filter(|&v| {
					let node = world.node(v);
					node.is(b"Viewpoint")
						&& node.def() == Some(name.as_bytes())
						&& (!same || world.eval.base(v) == base)
				})
				.min_by_key(|v| world.nodes[v.index()].order)
		};
		if let Some(viewpoint) = named(self, true).or_else(|| named(self, false)) {
			self.bind(viewpoint, true, true);
		}
	}
}

/// An `SFVec3f` value.
fn vec3(v: Vec3) -> Value {
	Value::Nums(v.as_dvec3().to_array().to_vec(), true)
}

/// An `SFRotation` value of `q`.
fn rotation(q: Quat) -> Value {
	Value::Nums(rotation_of(q.as_dquat(), DVec3::Z).to_vec(), true)
}

/// Where the ray `o + t·d` (t ≥ 0) meets the plane `normal · p = at`.
fn plane_hit(o: Vec3, d: Vec3, normal: Vec3, at: f32) -> Option<Vec3> {
	let along = normal.dot(d);
	if along.abs() < 1e-9 {
		return None;
	}
	let t = (at - normal.dot(o)) / along;
	(t >= 0.0 && t.is_finite()).then(|| o + d * t)
}

/// Where the ray `o + t·d` meets the cylinder of `radius` about Y (its
/// nearer crossing ahead); past it, the ray's point nearest the axis pushed
/// out onto the cylinder.
fn cylinder_hit(o: Vec3, d: Vec3, radius: f32) -> Vec3 {
	let (a, b) = (d.x * d.x + d.z * d.z, 2.0 * (o.x * d.x + o.z * d.z));
	let c = o.x * o.x + o.z * o.z - radius * radius;
	let disc = b * b - 4.0 * a * c;
	if a > 1e-12 && disc >= 0.0 {
		let root = disc.sqrt();
		let t = [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)]
			.into_iter()
			.find(|&t| t >= 0.0);
		if let Some(t) = t {
			return o + d * t;
		}
	}
	let t = if a > 1e-12 {
		(-b / (2.0 * a)).max(0.0)
	} else {
		0.0
	};
	let q = o + d * t;
	let out = q.with_y(0.0).normalize_or(Vec3::Z) * radius;
	out.with_y(q.y)
}

/// Where the ray `o + t·d` meets the sphere of `radius` about the origin
/// (its nearer crossing ahead); past it, the ray's point nearest the
/// centre pushed out onto the sphere.
fn sphere_hit(o: Vec3, d: Vec3, radius: f32) -> Vec3 {
	let (a, b, c) = (d.dot(d), 2.0 * o.dot(d), o.dot(o) - radius * radius);
	let disc = b * b - 4.0 * a * c;
	if a > 1e-12 && disc >= 0.0 {
		let root = disc.sqrt();
		let t = [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)]
			.into_iter()
			.find(|&t| t >= 0.0);
		if let Some(t) = t {
			return o + d * t;
		}
	}
	let t = if a > 1e-12 {
		(-b / (2.0 * a)).max(0.0)
	} else {
		0.0
	};
	(o + d * t).normalize_or(Vec3::Z) * radius
}

/// Where the segment `a`→`b` is inside the box `lo`..`hi`: the fractions
/// it enters and leaves at.
fn segment_box(a: Vec3, b: Vec3, lo: Vec3, hi: Vec3) -> Option<(f32, f32)> {
	let d = b - a;
	let (mut near, mut far) = (0.0f32, 1.0f32);
	for axis in 0..3 {
		if d[axis] == 0.0 {
			if a[axis] < lo[axis] || a[axis] > hi[axis] {
				return None;
			}
			continue;
		}
		let (s, t) = ((lo[axis] - a[axis]) / d[axis], (hi[axis] - a[axis]) / d[axis]);
		near = near.max(s.min(t));
		far = far.min(s.max(t));
		if near > far {
			return None;
		}
	}
	Some((near, far))
}

/// Whether any of the box `center ± half` under `clip` (its frame → clip
/// space) can reach the view: not wholly beyond one clip plane.
fn box_in_view(clip: Mat4, center: Vec3, half: Vec3) -> bool {
	let corners: Vec<Vec4> = (0..8)
		.map(|k| {
			let sign = Vec3::new(
				if k & 1 == 0 { -1.0 } else { 1.0 },
				if k & 2 == 0 { -1.0 } else { 1.0 },
				if k & 4 == 0 { -1.0 } else { 1.0 },
			);
			clip * (center + half * sign).extend(1.0)
		})
		.collect();
	let outside = |plane: fn(Vec4) -> f32| corners.iter().all(|&c| plane(c) < 0.0);
	let planes: [fn(Vec4) -> f32; 6] =
		[|c| c.w + c.x, |c| c.w - c.x, |c| c.w + c.y, |c| c.w - c.y, |c| c.w + c.z, |c| c.w - c.z];
	!planes.into_iter().any(outside)
}
