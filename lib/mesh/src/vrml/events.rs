//! Event processing (§4.10): what arrives at an eventIn, what an eventOut
//! sends, and the cascades between them.
//!
//! An event entering the world (a sensor's output, a binding from the
//! viewer, a time step) starts a cascade: every eventOut sends along its
//! routes (fan-out) and out through the `IS` links that make it a
//! prototype instance's eventOut (§4.8.3); an event reaching a prototype
//! instance goes to every body node linked to that interface. All events
//! of a cascade carry its timestamp, and each eventOut sends at most once
//! per timestamp (§4.10.3), which breaks loops (§4.10.4). Fan-in is
//! processed in arrival order (§4.10.5).
//!
//! Arriving events: an exposedField takes the value and sends it on
//! (`_changed`); an eventIn `set_x` of a field `x` (geometry's
//! `set_coordIndex`, `set_height`, `set_spine` …) sets that field; an
//! interpolator evaluates (`interpolate`); a bindable node binds or
//! unbinds (§4.6.10); a grouping node adds or removes children (§4.6.5);
//! time-dependent nodes ignore what §4.6.9 says they ignore while active
//! (`time`); a `Script` receives and never sends (scripts are not run).
//! Fields set this way reach the pose through [`World::set`].

use std::collections::VecDeque;

use aiden_hash::{HashMap, HashSet};
use aiden_math::{Mat3, Mat4, Vec3};

use super::{
	eval::BINDABLE,
	geometry::rotation,
	interface::{Access, Direction},
	interpolate::{self, Kind},
	sensors::Sensors,
	syntax::Fields,
	time::{self, Stop, Timed},
	world::{Action, NodeId, Value, World},
};
use crate::Viewpoint;

#[cfg(test)]
mod tests;

/// A time-dependent node's run.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Clock {
	/// It is active.
	pub(super) active: bool,
	/// When its current cycle began.
	pub(super) cycle:  f64,
	/// The time of its last step.
	pub(super) at:     Option<f64>,
	/// When it last became inactive: it starts again at a later timestamp
	/// (its `isActive` already sent at that one, §4.10.3).
	pub(super) ended:  Option<f64>,
}

/// The event state of a [`World`].
#[derive(Clone, Debug, Default)]
pub(super) struct Events {
	/// The timestamp of the events being processed.
	stamp:              Option<f64>,
	/// The eventOuts that sent at `stamp` (§4.10.3).
	sent:               HashSet<(NodeId, usize)>,
	/// Events on their way to eventIns.
	queue:              VecDeque<(NodeId, usize, Value)>,
	/// Routes by the eventOut they leave: the eventIns they reach.
	routes:             HashMap<(NodeId, usize), Vec<(NodeId, usize)>>,
	/// `IS` links by interface (instance, declaration): the body nodes'
	/// declarations events to it go to.
	inward:             HashMap<(NodeId, usize), Vec<(NodeId, usize)>>,
	/// `IS` links by body node declaration: the interfaces its events leave
	/// through.
	outward:            HashMap<(NodeId, usize), Vec<(NodeId, usize)>>,
	/// Time-dependent nodes.
	pub(super) timers:  Vec<(NodeId, Timed)>,
	/// Their runs.
	pub(super) clocks:  HashMap<NodeId, Clock>,
	/// Clips whose `duration_changed` is still to be sent (loaded or
	/// attached since).
	durations:          Vec<NodeId>,
	/// The bindings at load sent their `isBound`.
	started:            bool,
	/// Per `Viewpoint`: the user's view relative to it when another was
	/// bound over it (§6.53), for un-jumping back.
	relative:           HashMap<NodeId, Mat4>,
	/// The `Viewpoint` the next jump returns to with its stored view.
	pub(super) unjump:  Option<NodeId>,
	/// Requests for the viewer, until drained.
	pub(super) actions: Vec<Action>,
	/// Sensors' state.
	pub(super) sensors: Sensors,
	/// Every event sent, in order (what the tests observe).
	#[cfg(test)]
	pub(super) log:     Vec<(NodeId, usize, Value)>,
}

/// What an event arriving at a declaration does.
#[derive(Clone, Copy, Debug)]
enum Inlet {
	/// Goes to the prototype instance's linked body declarations.
	Instance,
	/// An interpolator's `set_fraction`.
	Fraction(Kind),
	/// `set_bind`.
	Bind,
	/// `addChildren` (true) or `removeChildren`.
	Children(bool),
	/// Sets field `.0` (an eventIn `set_x` of a field `x`).
	Field(usize),
	/// An exposedField: set and sent on.
	Exposed,
	/// An exposedField of a time-dependent node.
	Clock(ClockField),
	/// A sensor's `enabled`.
	Enabled,
	/// Nothing (a `Script`'s, a field's).
	Ignore,
}

/// An exposedField of a time-dependent node (§4.6.9).
#[derive(Clone, Copy, Debug)]
struct ClockField {
	/// Which kind of node.
	timed:   Timed,
	/// Ignored while the node is active.
	frozen:  bool,
	/// `stopTime`.
	stop:    bool,
	/// `enabled`.
	enabled: bool,
}

/// The sensors with an `enabled` field besides time sensors.
const SENSORS: [&[u8]; 6] = [
	b"TouchSensor",
	b"PlaneSensor",
	b"CylinderSensor",
	b"SphereSensor",
	b"ProximitySensor",
	b"VisibilitySensor",
];

impl World {
	/// Indexes routes and links for the cascade, and lists the
	/// time-dependent nodes from node index `from` on (all at load, an
	/// attached scene's after an attach).
	pub(super) fn index_events(&mut self, from: usize) {
		let events = &mut self.events;
		events.routes.clear();
		for r in &self.routes {
			events
				.routes
				.entry((r.from, r.out))
				.or_default()
				.push((r.to, r.into));
		}
		events.inward.clear();
		events.outward.clear();
		for l in &self.links {
			events
				.inward
				.entry((l.instance, l.interface))
				.or_default()
				.push((l.node, l.field));
			events
				.outward
				.entry((l.node, l.field))
				.or_default()
				.push((l.instance, l.interface));
		}
		for (k, node) in self.nodes.iter().enumerate().skip(from) {
			if node.body.is_some() {
				continue;
			}
			if let Some(timed) = Timed::of(&node.kind) {
				let id = NodeId::new(k);
				events.timers.push((id, timed));
				if timed != Timed::Sensor {
					events.durations.push(id);
				}
			}
		}
	}

	/// Starts processing events at `now`: a new timestamp (§4.10.3), the
	/// initial events still to send (bindings at load, clips' durations),
	/// then every time-dependent node stepped to `now` (continuous changes
	/// come before the discrete events of the same time, §4.11.3).
	pub(super) fn advance(&mut self, now: f64) {
		if self.events.stamp != Some(now) {
			self.events.stamp = Some(now);
			self.events.sent.clear();
		}
		self.now = now;
		if !self.events.started {
			self.events.started = true;
			for k in 0..BINDABLE.len() {
				if let Some(&top) = self.stacks.get(k).last() {
					self.is_bound(top, true);
				}
			}
		}
		for clip in std::mem::take(&mut self.events.durations) {
			// §6.4, §6.28: the clip never loads: its duration is unknown.
			self.out(clip, b"duration_changed", time::time(-1.0));
		}
		self.step_clocks(now);
		self.cascade();
	}

	/// Delivers the queued events until the cascade ends.
	pub(super) fn cascade(&mut self) {
		while let Some((to, into, value)) = self.events.queue.pop_front() {
			self.receive(to, into, value);
		}
	}

	/// Node `id`'s eventOut `name` sends `value` at the earlier timestamp
	/// `at` (a discrete event that happened between steps, §4.11.3): its
	/// cascade runs on its own, at that time, then the current timestamp
	/// resumes with the events it had queued.
	pub(super) fn out_at(&mut self, at: f64, id: NodeId, name: &[u8], value: Value) {
		let stamp = self.events.stamp.replace(at);
		let now = std::mem::replace(&mut self.now, at);
		let sent = std::mem::take(&mut self.events.sent);
		let queue = std::mem::take(&mut self.events.queue);
		self.out(id, name, value);
		self.cascade();
		self.events.queue = queue;
		self.events.sent = sent;
		self.events.stamp = stamp;
		self.now = now;
	}

	/// Whether initial events are still to be sent (at load, or for an
	/// attached scene's clips).
	pub(super) const fn events_due(&self) -> bool {
		!self.events.started || !self.events.durations.is_empty()
	}

	/// Whether events are queued or fields set and not yet applied.
	pub(super) const fn unsettled(&self) -> bool {
		!self.events.queue.is_empty() || !self.dirty.is_empty() || self.rebind
	}

	/// Node `id`'s eventOut (or exposedField) `out` sends `value`: along its
	/// routes and out through the interfaces it is linked to, once per
	/// timestamp.
	pub(super) fn emit(&mut self, id: NodeId, out: usize, value: Value) {
		if !self.events.sent.insert((id, out)) {
			return;
		}
		#[cfg(test)]
		self.events.log.push((id, out, value.clone()));
		if let Some(targets) = self.events.routes.get(&(id, out)) {
			for &(to, into) in targets {
				self.events.queue.push_back((to, into, value.clone()));
			}
		}
		let Some(interfaces) = self.events.outward.get(&(id, out)).cloned() else {
			return;
		};
		for (instance, interface) in interfaces {
			let Some((_, access, _)) = self.declaration(instance, interface) else {
				continue;
			};
			if !access.sends() {
				continue;
			}
			if access.valued() {
				self.set(instance, interface, value.clone());
			}
			self.emit(instance, interface, value.clone());
		}
	}

	/// Node `id`'s eventOut `name` sends `value` (nothing when it has no
	/// such eventOut).
	pub(super) fn out(&mut self, id: NodeId, name: &[u8], value: Value) {
		if let Some(out) = self.event(id, name, Direction::Out) {
			self.emit(id, out, value);
		}
	}

	/// `value` arrives at node `id`'s eventIn (or exposedField) `name`.
	pub(super) fn deliver(&mut self, id: NodeId, name: &[u8], value: Value) {
		if let Some(into) = self.event(id, name, Direction::In) {
			self.receive(id, into, value);
		}
	}

	/// What an event to declaration `field` of node `id` does.
	fn inlet(&self, id: NodeId, field: usize) -> Inlet {
		let node = &self.nodes[id.index()];
		if node.body.is_some() {
			return Inlet::Instance;
		}
		let Some((name, access, _)) = self.declaration(id, field) else {
			return Inlet::Ignore;
		};
		let kind: &[u8] = &node.kind;
		if kind == b"Script" {
			return Inlet::Ignore;
		}
		match name {
			b"set_fraction" => return Kind::of(kind).map_or(Inlet::Ignore, Inlet::Fraction),
			b"set_bind" => return Inlet::Bind,
			b"addChildren" => return Inlet::Children(true),
			b"removeChildren" => return Inlet::Children(false),
			_ => {},
		}
		match access {
			Access::ExposedField => {
				if let Some(timed) = Timed::of(kind) {
					Inlet::Clock(ClockField {
						timed,
						frozen: timed.frozen(name),
						stop: name == b"stopTime",
						enabled: name == b"enabled",
					})
				} else if name == b"enabled" && SENSORS.contains(&kind) {
					Inlet::Enabled
				} else {
					Inlet::Exposed
				}
			},
			Access::EventIn => name
				.strip_prefix(b"set_")
				.and_then(|field| self.find(id, field))
				.filter(|&f| {
					self
						.declaration(id, f)
						.is_some_and(|d| d.1 == Access::Field)
				})
				.map_or(Inlet::Ignore, Inlet::Field),
			Access::Field | Access::EventOut => Inlet::Ignore,
		}
	}

	/// `value` arrives at declaration `field` of node `id`.
	fn receive(&mut self, id: NodeId, field: usize, value: Value) {
		match self.inlet(id, field) {
			Inlet::Instance => {
				let access = self.declaration(id, field).map(|d| d.1);
				if access.is_some_and(Access::valued) {
					self.set(id, field, value.clone());
				}
				let inner = self.events.inward.get(&(id, field)).cloned();
				match inner {
					Some(inner) => {
						for (node, f) in inner {
							self.receive(node, f, value.clone());
						}
					},
					None if access == Some(Access::ExposedField) => self.emit(id, field, value),
					None => {},
				}
			},
			Inlet::Fraction(kind) => {
				let Value::Nums(t, _) = &value else { return };
				let Some(&t) = t.first() else { return };
				let node = self.node(id);
				let result =
					interpolate::evaluate(kind, node.nums(b"key").0, node.nums(b"keyValue").0, t);
				if let Some(v) = result {
					self.out(id, b"value_changed", Value::Nums(v, true));
				}
			},
			Inlet::Bind => {
				if let Value::Bool(on) = value {
					self.bind(id, on, false);
				}
			},
			Inlet::Children(add) => self.regroup(id, &value, add),
			Inlet::Field(target) => self.set(id, target, value),
			Inlet::Exposed => {
				self.set(id, field, value.clone());
				self.emit(id, field, value);
			},
			Inlet::Clock(clock) => self.clock_field(id, field, value, clock),
			Inlet::Enabled => {
				let off = value == Value::Bool(false);
				self.set(id, field, value.clone());
				self.emit(id, field, value);
				if off {
					self.disable_sensor(id);
				}
			},
			Inlet::Ignore => {},
		}
	}

	/// An event to an exposedField of time-dependent node `id` (§4.6.9):
	/// ignored where an active node ignores it, else set and sent on, then
	/// the node stepped (a `stopTime` already passed or `enabled` FALSE
	/// end it now).
	fn clock_field(&mut self, id: NodeId, field: usize, value: Value, clock: ClockField) {
		let ClockField { timed, frozen, stop, enabled } = clock;
		let active = self.clock_active(id);
		if active && frozen {
			return;
		}
		let now = self.now;
		let number = match &value {
			Value::Nums(v, _) => v.first().copied(),
			_ => None,
		};
		let start = self.number(id, b"startTime").unwrap_or(0.0);
		if active && stop && number.is_some_and(|t| t <= start) {
			return;
		}
		let off = value == Value::Bool(false);
		self.set(id, field, value.clone());
		self.emit(id, field, value);
		let how = if active && stop && number.is_some_and(|t| t <= now) {
			Stop::Now
		} else if active && enabled && off {
			Stop::Disabled
		} else {
			Stop::Due
		};
		self.step_clock(id, timed, now, how);
	}

	/// Grouping node `id` adds (`add`) or removes the nodes of `value`
	/// (§4.6.5): added ones already there and removed ones not there are
	/// ignored.
	fn regroup(&mut self, id: NodeId, value: &Value, add: bool) {
		let Some(children) = self.find(id, b"children") else {
			return;
		};
		let mut list = self
			.value(id, children)
			.map_or_default(|v| v.nodes().to_vec());
		let incoming = value.nodes();
		if add {
			for &n in incoming {
				if !list.contains(&n) {
					list.push(n);
				}
			}
		} else {
			list.retain(|n| !incoming.contains(n));
		}
		let list = Value::Nodes(list);
		self.set(id, children, list.clone());
		self.emit(id, children, list);
	}

	/// The first number of node `id`'s field `name` as given or set.
	pub(super) fn number(&self, id: NodeId, name: &[u8]) -> Option<f64> {
		self.node(id).nums(name).0.first().copied()
	}

	/// Binds (`on`) or unbinds bindable node `id` (§4.6.10, §6.53); a
	/// `Viewpoint` bound with `jump` TRUE (or `jump_anyway`, an `Anchor`'s
	/// `#name`) moves the view to it, and unbinding a top one whose `jump`
	/// is TRUE returns the view to where it was relative to the one popped
	/// back to.
	pub(super) fn bind(&mut self, id: NodeId, on: bool, jump_anyway: bool) {
		let kind = &self.nodes[id.index()].kind;
		let Some(k) = BINDABLE.iter().position(|&b| b == &kind[..]) else {
			return;
		};
		let viewpoint = k == 0;
		if on {
			let top = self.stacks.get(k).last().copied();
			if top == Some(id) {
				return;
			}
			if let Some(top) = top {
				if viewpoint {
					self.store_relative(top);
				}
				self.is_bound(top, false);
			}
			let stack = self.stacks.get_mut(k);
			stack.retain(|&n| n != id);
			stack.push(id);
			self.is_bound(id, true);
			if viewpoint && (jump_anyway || self.node(id).flag(b"jump", true)) {
				self.stacks.jump = true;
				self.events.unjump = None;
			}
		} else {
			let stack = self.stacks.get_mut(k);
			let Some(at) = stack.iter().position(|&n| n == id) else {
				return;
			};
			let was_top = at + 1 == stack.len();
			stack.remove(at);
			let next = stack.last().copied();
			if !was_top {
				self.rebind = true;
				return;
			}
			self.is_bound(id, false);
			if let Some(next) = next {
				self.is_bound(next, true);
				if viewpoint && self.node(id).flag(b"jump", true) {
					self.stacks.jump = true;
					self.events.unjump = Some(next);
				}
			}
		}
		self.rebind = true;
	}

	/// Bindable node `id` sends `isBound` (and a `Viewpoint` its
	/// `bindTime`).
	fn is_bound(&mut self, id: NodeId, on: bool) {
		self.out(id, b"isBound", Value::Bool(on));
		if self.nodes[id.index()].kind[..] == *b"Viewpoint" {
			let stamp = self.now;
			self.out(id, b"bindTime", time::time(stamp));
		}
	}

	/// Model space ← `Viewpoint` `id`'s own frame (its position and
	/// orientation in its parent's frame) now.
	fn viewpoint_frame(&self, id: NodeId) -> Option<Mat4> {
		let (parent, _) = self.placement(id)?;
		let node = self.node(id);
		let position = Vec3::from(node.floats(b"position", [0.0, 0.0, 10.0]));
		let orientation = rotation(node.floats(b"orientation", [0.0, 0.0, 1.0, 0.0]));
		Some(parent * Mat4::from_rotation_translation(orientation, position))
	}

	/// Stores the user's view relative to `Viewpoint` `id` (§6.53), as it
	/// is pushed down its stack.
	fn store_relative(&mut self, id: NodeId) {
		let (Some(frame), Some(viewer)) = (self.viewpoint_frame(id), self.viewer) else {
			return;
		};
		let view = Mat4::from_rotation_translation(viewer.orientation, viewer.position);
		let relative = frame.inverse() * view;
		if relative.is_finite() {
			self.events.relative.insert(id, relative);
		}
	}

	/// The view a jump to `viewpoint`, the bound one, goes to: the user's
	/// view stored relative to it when the jump is an un-jump (§6.53),
	/// else the viewpoint itself.
	pub(super) fn unjumped(&mut self, viewpoint: &Viewpoint) -> Viewpoint {
		let mut view = viewpoint.clone();
		let Some(id) = self.events.unjump.take() else {
			return view;
		};
		if self.stacks.viewpoint.last() != Some(&id) {
			return view;
		}
		let (Some(&relative), Some(frame)) =
			(self.events.relative.get(&id), self.viewpoint_frame(id))
		else {
			return view;
		};
		let restored = frame * relative;
		let linear = Mat3::from_mat4(restored);
		let position = restored.w_axis.truncate();
		let direction = (linear * Vec3::NEG_Z).try_normalize();
		let up = (linear * Vec3::Y).try_normalize();
		if let (true, Some(direction), Some(up)) = (position.is_finite(), direction, up) {
			view.position = position;
			view.direction = direction;
			view.up = up;
		}
		view
	}

	/// Binding stack members placed in the scene graph now.
	pub(super) fn placed_bindables(&self) -> Vec<NodeId> {
		(0..BINDABLE.len())
			.flat_map(|k| self.stacks.get(k).iter().copied())
			.filter(|&id| self.placement(id).is_some())
			.collect()
	}

	/// Unbinds the nodes of `placed` no longer in the scene graph (removed
	/// from their groups): a deleted bound node behaves as if it received
	/// `set_bind` FALSE (§4.6.10).
	pub(super) fn unbind_removed(&mut self, placed: &[NodeId]) {
		for &id in placed {
			if self.placement(id).is_none() {
				self.bind(id, false, false);
			}
		}
		self.cascade();
	}

	/// Binds `Viewpoint` `index` of [`Mesh::viewpoints`](crate::Mesh) at
	/// VRML time `now`, as a `set_bind` TRUE event does (§6.53): it sends
	/// `isBound` and `bindTime`, and the view jumps to it when its `jump` is
	/// TRUE (the next tick reports it in [`Pose::viewpoint`](super::Pose)).
	pub fn bind_viewpoint(&mut self, now: f64, index: usize) {
		self.advance(now);
		if let Some(&id) = self.eval.viewpoints.get(index) {
			self.bind(id, true, false);
			self.cascade();
		}
	}

	/// The index in [`Mesh::viewpoints`](crate::Mesh) of the bound
	/// `Viewpoint`; None when none is bound (the spec's default view) or the
	/// bound one is not listed (an inlined scene's).
	pub fn bound_viewpoint(&self) -> Option<usize> {
		let top = self.stacks.viewpoint.last()?;
		self.eval.viewpoints.iter().position(|id| id == top)
	}

	/// What the viewer has to do for the scene since the last call (an
	/// `Anchor` to a local file was activated), oldest first.
	pub fn actions(&mut self) -> Vec<Action> {
		std::mem::take(&mut self.events.actions)
	}
}
