use std::f64::consts::{FRAC_PI_2, PI};

use aiden_math::{DQuat, DVec3, Mat4, Quat, Vec3, Vec4};

use super::super::{
	interpolate::{Kind, evaluate},
	syntax::Fields,
	world::{Action, NodeId, Pointer, Value, Viewer, World},
};
use crate::{Files, Input, Resource};

/// `text` as a world.
fn world(text: &str) -> World {
	World::parse(text.as_bytes(), Input::Complete, &Files::default()).unwrap()
}

/// The node `def` names.
fn named(world: &World, def: &str) -> NodeId {
	world
		.ids()
		.find(|&id| world.node(id).def() == Some(def.as_bytes()))
		.unwrap_or_else(|| panic!("no {def}"))
}

/// A viewer at `position` looking along −Z.
fn viewer(position: Vec3) -> Viewer {
	Viewer { position, orientation: Quat::IDENTITY, clip: Mat4::IDENTITY, aspect: 1.0 }
}

/// The events sent since the last call, as ("DEF.declaration", value).
fn sent(world: &mut World) -> Vec<(String, Value)> {
	let log = std::mem::take(&mut world.events.log);
	log.into_iter()
		.map(|(id, out, value)| {
			let node = world.node(id);
			let def = node.def().unwrap_or_else(|| node.kind());
			let (name, ..) = world.declaration(id, out).unwrap();
			let key = format!("{}.{}", String::from_utf8_lossy(def), String::from_utf8_lossy(name));
			(key, value)
		})
		.collect()
}

/// The values `key` sent in `log`.
fn of<'a>(log: &'a [(String, Value)], key: &str) -> Vec<&'a Value> {
	log.iter()
		.filter(|(k, _)| k == key)
		.map(|(_, v)| v)
		.collect()
}

/// `value` arrives at `def`'s eventIn `field` at time `now`.
fn send(world: &mut World, now: f64, def: &str, field: &str, value: Value) {
	let id = named(world, def);
	world.advance(now);
	world.deliver(id, field.as_bytes(), value);
	world.cascade();
}

/// An `SFTime`/`SFFloat` value.
fn t(x: f64) -> Value {
	Value::Nums(vec![x], true)
}

/// The numbers of a value.
fn nums(v: &Value) -> &[f64] {
	match v {
		Value::Nums(v, _) => v,
		other => panic!("not numbers: {other:?}"),
	}
}

/// Whether `a` and `b` match within `eps`.
#[track_caller]
fn near(a: &[f64], b: &[f64], eps: f64) {
	assert!(
		a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < eps),
		"{a:?} vs {b:?}"
	);
}

/// Whether rotations `a` and `b` (axis, angle) are the same orientation.
#[track_caller]
fn same_rotation(a: &[f64], b: &[f64]) {
	let q = |r: &[f64]| DQuat::from_axis_angle(DVec3::new(r[0], r[1], r[2]).normalize(), r[3]);
	assert!(q(a).dot(q(b)).abs() > 1.0 - 1e-6, "{a:?} vs {b:?}");
}

/// The pointer over model point (x, y) from z = 10, looking along −Z.
fn at(x: f32, y: f32, down: bool) -> Pointer {
	Pointer { origin: Vec3::new(x, y, 10.0), direction: Vec3::NEG_Z, down, over_stage: true }
}

#[test]
fn time_sensor_cycles_per_its_fields() {
	let mut w = world(
		"DEF Once TimeSensor { cycleInterval 2 startTime 10 }
		 DEF Looping TimeSensor { cycleInterval 2 loop TRUE startTime 10 stopTime 15 }
		 DEF Past TimeSensor { startTime 1 }
		 DEF Disabled TimeSensor { loop TRUE startTime 10 enabled FALSE }",
	);
	let v = viewer(Vec3::ZERO);
	w.tick(5.0, &v);
	let log = sent(&mut w);
	assert!(of(&log, "Past.isActive").is_empty(), "finished before the read: no events");
	assert!(of(&log, "Once.isActive").is_empty(), "not started yet");
	w.tick(10.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "Once.isActive"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "Once.cycleTime"), [&t(10.0)]);
	assert_eq!(of(&log, "Once.fraction_changed"), [&t(0.0)], "0 at startTime");
	assert_eq!(of(&log, "Once.time"), [&t(10.0)]);
	assert!(of(&log, "Disabled.isActive").is_empty());
	w.tick(11.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "Once.fraction_changed"), [&t(0.5)]);
	assert!(of(&log, "Once.isActive").is_empty(), "isActive only on changes");
	assert!(of(&log, "Once.cycleTime").is_empty());
	w.tick(12.5, &v);
	let log = sent(&mut w);
	// loop FALSE: final events at the end of the cycle, fraction 1.
	assert_eq!(of(&log, "Once.fraction_changed"), [&t(1.0)]);
	assert_eq!(of(&log, "Once.time"), [&t(12.0)]);
	assert_eq!(of(&log, "Once.isActive"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "Looping.cycleTime"), [&t(12.0)], "a new cycle began");
	assert_eq!(of(&log, "Looping.fraction_changed"), [&t(0.25)]);
	w.tick(16.0, &v);
	let log = sent(&mut w);
	assert!(of(&log, "Once.time").is_empty());
	// Stopped at stopTime: the final events are evaluated there.
	assert_eq!(of(&log, "Looping.time"), [&t(15.0)]);
	assert_eq!(of(&log, "Looping.fraction_changed"), [&t(0.5)]);
	assert_eq!(of(&log, "Looping.isActive"), [&Value::Bool(false)]);
	assert!(!w.animating(), "nothing left to run");
}

#[test]
fn active_time_sensors_ignore_and_obey_their_events() {
	let mut w = world("DEF T TimeSensor { cycleInterval 4 loop TRUE }");
	let v = viewer(Vec3::ZERO);
	w.tick(100.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.isActive"), [&Value::Bool(true)], "active at read: loop TRUE");
	assert_eq!(of(&log, "T.cycleTime"), [&t(100.0)]);
	assert!(w.animating());
	// An active node ignores set_startTime and set_stopTime ≤ startTime.
	send(&mut w, 101.0, "T", "set_startTime", t(50.0));
	send(&mut w, 101.0, "T", "set_stopTime", t(-1.0));
	let log = sent(&mut w);
	assert!(of(&log, "T.startTime").is_empty() && of(&log, "T.stopTime").is_empty());
	assert_eq!(w.number(named(&w, "T"), b"startTime"), None, "unchanged");
	// set_enabled FALSE: outputs evaluated now, then isActive FALSE.
	send(&mut w, 102.0, "T", "set_enabled", Value::Bool(false));
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.fraction_changed"), [&t(0.5)]);
	assert_eq!(of(&log, "T.isActive"), [&Value::Bool(false)]);
	w.tick(103.0, &v);
	assert!(of(&sent(&mut w), "T.time").is_empty(), "disabled");
	send(&mut w, 104.0, "T", "set_enabled", Value::Bool(true));
	assert_eq!(of(&sent(&mut w), "T.isActive"), [&Value::Bool(true)]);
	// A stopTime between startTime and now stops it now (§4.6.9).
	send(&mut w, 105.0, "T", "set_stopTime", t(104.5));
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.stopTime"), [&t(104.5)]);
	assert_eq!(of(&log, "T.time"), [&t(105.0)]);
	assert_eq!(of(&log, "T.fraction_changed"), [&t(0.25)]);
	assert_eq!(of(&log, "T.isActive"), [&Value::Bool(false)]);
	// A restart (§4.6.9): set_stopTime now, then set_startTime now. Its
	// isActive already sent this timestamp, it runs again from the next.
	send(&mut w, 106.0, "T", "set_startTime", t(105.5));
	assert_eq!(
		of(&sent(&mut w), "T.isActive"),
		[&Value::Bool(true)],
		"a stopTime before startTime is ignored"
	);
	send(&mut w, 108.0, "T", "set_stopTime", t(108.0));
	send(&mut w, 108.0, "T", "set_startTime", t(108.0));
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.isActive"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "T.startTime"), [&t(108.0)]);
	assert!(w.animating(), "the restart is due");
	w.tick(109.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.isActive"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "T.cycleTime"), [&t(108.0)]);
	assert_eq!(of(&log, "T.fraction_changed"), [&t(0.25)]);
}

#[test]
fn clips_never_load_and_run_only_while_looping() {
	let mut w = world(
		"DEF A AudioClip { loop TRUE startTime 5 stopTime 8 }
		 DEF M MovieTexture { startTime 5 }",
	);
	let v = viewer(Vec3::ZERO);
	w.tick(1.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "A.duration_changed"), [&t(-1.0)]);
	assert_eq!(of(&log, "M.duration_changed"), [&t(-1.0)]);
	w.tick(5.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "A.isActive"), [&Value::Bool(true)]);
	assert!(of(&log, "M.isActive").is_empty(), "a cycle of no length without loop");
	w.tick(9.0, &v);
	assert_eq!(of(&sent(&mut w), "A.isActive"), [&Value::Bool(false)]);
}

#[test]
fn interpolators_follow_their_spec_rules() {
	let scalar = |t| evaluate(Kind::Scalar, &[0.0, 0.5, 0.5, 1.0], &[0.0, 10.0, 20.0, 30.0], t);
	assert_eq!(scalar(-1.0), Some(vec![0.0]), "v0 up to the first key");
	assert_eq!(scalar(0.25), Some(vec![5.0]));
	assert_eq!(scalar(0.5), Some(vec![20.0]), "a repeated key: the limit from the right");
	assert_eq!(scalar(0.75), Some(vec![25.0]));
	assert_eq!(scalar(2.0), Some(vec![30.0]), "the last value from the last key on");
	assert_eq!(evaluate(Kind::Scalar, &[], &[1.0], 0.5), None);
	// (0 1 0 0) to (0 1 0 5) the short way: back through 2π − 5.
	let r = evaluate(Kind::Orientation, &[0.0, 1.0], &[0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0], 0.5)
		.unwrap();
	same_rotation(&r, &[0.0, 1.0, 0.0, (5.0 - 2.0 * PI) / 2.0]);
	// Normals along the arc of the unit sphere: equal fractions, equal arcs.
	let normal = |s| {
		evaluate(
			Kind::Normal,
			&[0.0, 1.0],
			&[1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0],
			s,
		)
		.unwrap()
	};
	let third = normal(1.0 / 3.0);
	near(&third[..3], &[(PI / 6.0).cos(), (PI / 6.0).sin(), 0.0], 1e-9);
	near(&third[3..], &[0.0, 0.0, 1.0], 1e-9);
	// Colours in HSV: red to blue by the short way round the hue circle,
	// through magenta (not RGB's dark purple).
	let c = evaluate(Kind::Color, &[0.0, 1.0], &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0], 0.5).unwrap();
	near(&c, &[1.0, 0.0, 1.0], 1e-9);
	// Coordinates: keyValue / key points per key, each linear.
	let coords = evaluate(
		Kind::Coordinate,
		&[0.0, 1.0],
		&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 4.0, 0.0, 0.0, 1.0, 5.0, 1.0],
		0.25,
	)
	.unwrap();
	near(&coords, &[1.0, 0.0, 0.0, 1.0, 2.0, 1.0], 1e-9);
}

#[test]
fn a_route_loop_sends_once_per_timestamp() {
	let mut w = world(
		"DEF A Transform { } DEF B Transform { }
		 ROUTE A.translation_changed TO B.set_translation
		 ROUTE B.translation_changed TO A.set_translation",
	);
	sent(&mut w);
	send(&mut w, 1.0, "A", "set_translation", Value::Nums(vec![1.0, 2.0, 3.0], true));
	let log = sent(&mut w);
	assert_eq!(of(&log, "A.translation").len(), 1);
	assert_eq!(of(&log, "B.translation").len(), 1);
	let (a, b) = (named(&w, "A"), named(&w, "B"));
	let translation = w.find(b, b"translation").unwrap();
	assert_eq!(w.value(b, translation).unwrap().as_ref(), &Value::Nums(vec![1.0, 2.0, 3.0], true));
	// The same timestamp: the field takes it, its eventOut already sent.
	send(&mut w, 1.0, "A", "set_translation", Value::Nums(vec![4.0, 5.0, 6.0], true));
	assert!(sent(&mut w).is_empty());
	assert_eq!(w.value(a, translation).unwrap().as_ref(), &Value::Nums(vec![4.0, 5.0, 6.0], true));
	send(&mut w, 2.0, "A", "set_translation", Value::Nums(vec![7.0, 8.0, 9.0], true));
	assert_eq!(of(&sent(&mut w), "B.translation").len(), 1, "a new timestamp sends again");
}

#[test]
fn events_pass_through_prototype_interfaces() {
	let mut w = world(
		"PROTO Lamp [ eventIn SFFloat set_level exposedField SFColor tint 1 1 1
		              eventOut SFVec3f where_changed ] {
			Group { children [
				DEF Pos PositionInterpolator { key [0 1] keyValue [0 0 0, 2 4 6]
					set_fraction IS set_level value_changed IS where_changed }
				Shape { appearance Appearance { material DEF Mat Material { diffuseColor IS tint } }
					geometry Box { } }
			] }
		 }
		 DEF L Lamp { }
		 DEF Out Transform { }
		 DEF Level ScalarInterpolator { key [0 1] keyValue [0 1] }
		 DEF Tint ColorInterpolator { key [0 1] keyValue [1 1 1, 1 0 0] }
		 ROUTE Level.value_changed TO L.set_level
		 ROUTE Tint.value_changed TO L.set_tint
		 ROUTE L.where_changed TO Out.set_translation",
	);
	let v = viewer(Vec3::new(0.0, 0.0, 10.0));
	w.tick(1.0, &v);
	send(&mut w, 2.0, "Level", "set_fraction", t(0.5));
	let log = sent(&mut w);
	// In through set_level to the body's interpolator, out through
	// where_changed to the route.
	assert_eq!(of(&log, "Pos.value_changed"), [&Value::Nums(vec![1.0, 2.0, 3.0], true)]);
	assert_eq!(of(&log, "L.where_changed"), [&Value::Nums(vec![1.0, 2.0, 3.0], true)]);
	let out = named(&w, "Out");
	let translation = w.find(out, b"translation").unwrap();
	assert_eq!(w.value(out, translation).unwrap().as_ref(), &Value::Nums(vec![1.0, 2.0, 3.0], true));
	// An exposedField interface: the body's field takes it and the
	// instance reports it.
	send(&mut w, 3.0, "Tint", "set_fraction", t(1.0));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Mat.diffuseColor"), [&Value::Nums(vec![1.0, 0.0, 0.0], true)]);
	assert_eq!(of(&log, "L.tint"), [&Value::Nums(vec![1.0, 0.0, 0.0], true)]);
	let pose = w.tick(3.0, &v);
	assert_eq!(pose.materials[0].1.diffuse, Some([1.0, 0.0, 0.0]));
}

/// A box of size 2 under a `TouchSensor`, and one at x = 5 without.
const TOUCH: &str = "Group { children [ DEF Touch TouchSensor { } Shape { geometry Box { } } ] }
	Transform { translation 5 0 0 children Shape { geometry Box { } } }";

#[test]
fn touch_sensors_track_over_active_and_touch_time() {
	let mut w = world(TOUCH);
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	sent(&mut w);
	assert!(w.pointer(1.0, &at(0.5, 0.0, false)), "over sensor geometry");
	let log = sent(&mut w);
	assert_eq!(of(&log, "Touch.isOver"), [&Value::Bool(true)]);
	near(nums(of(&log, "Touch.hitPoint_changed")[0]), &[0.5, 0.0, 1.0], 1e-5);
	near(nums(of(&log, "Touch.hitNormal_changed")[0]), &[0.0, 0.0, 1.0], 1e-5);
	assert!(w.pointer(2.0, &at(0.5, 0.0, true)));
	assert_eq!(of(&sent(&mut w), "Touch.isActive"), [&Value::Bool(true)]);
	assert!(w.pointer(3.0, &at(0.6, 0.0, false)));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Touch.touchTime"), [&t(3.0)]);
	assert_eq!(of(&log, "Touch.isActive"), [&Value::Bool(false)]);
	assert!(!w.pointer(4.0, &at(5.0, 0.0, false)), "geometry outside the sensor's group");
	assert_eq!(of(&sent(&mut w), "Touch.isOver"), [&Value::Bool(false)]);
	// Pressed on it, released off it: no touchTime.
	w.pointer(5.0, &at(0.0, 0.0, false));
	w.pointer(6.0, &at(0.0, 0.0, true));
	assert!(w.pointer(7.0, &at(20.0, 0.0, true)), "the press holds the pointer");
	assert!(w.pointer(8.0, &at(20.0, 0.0, false)));
	let log = sent(&mut w);
	assert!(of(&log, "Touch.touchTime").is_empty());
	assert_eq!(of(&log, "Touch.isOver"), [&Value::Bool(true), &Value::Bool(false)]);
	assert_eq!(of(&log, "Touch.isActive"), [&Value::Bool(true), &Value::Bool(false)]);
	assert!(!w.pointer(9.0, &at(20.0, 0.0, true)), "a press on nothing is the viewer's");
	let hit = w.pick(Vec3::new(0.0, 0.5, 10.0), Vec3::NEG_Z).unwrap();
	assert!(hit.sensors && hit.description.is_none());
	assert!((hit.distance - 9.0).abs() < 1e-5);
}

#[test]
fn plane_sensors_translate_in_their_plane() {
	let mut w = world(
		"Group { children [
			DEF P PlaneSensor { minPosition -1 0 maxPosition 1 0 }
			Shape { geometry Box { size 4 4 0.5 } }
		 ] }",
	);
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	w.pointer(1.0, &at(0.0, 0.0, true));
	let log = sent(&mut w);
	assert_eq!(of(&log, "P.isActive"), [&Value::Bool(true)]);
	w.pointer(2.0, &at(0.5, 0.7, true));
	let log = sent(&mut w);
	// The tracking plane is z = 0.25 (the pressed point); y is pinned
	// (minimum = maximum), x clamped to [−1, 1].
	near(nums(of(&log, "P.trackPoint_changed")[0]), &[0.5, 0.7, 0.25], 1e-5);
	near(nums(of(&log, "P.translation_changed")[0]), &[0.5, 0.0, 0.0], 1e-5);
	w.pointer(3.0, &at(3.0, 0.0, true));
	near(nums(of(&sent(&mut w), "P.translation_changed")[0]), &[1.0, 0.0, 0.0], 1e-5);
	w.pointer(4.0, &at(3.0, 0.0, false));
	let log = sent(&mut w);
	assert_eq!(of(&log, "P.isActive"), [&Value::Bool(false)]);
	near(nums(of(&log, "P.offset")[0]), &[1.0, 0.0, 0.0], 1e-5);
	// The next drag adds to the offset.
	w.pointer(5.0, &at(0.0, 0.0, true));
	w.pointer(6.0, &at(-0.5, 0.0, true));
	near(nums(of(&sent(&mut w), "P.translation_changed")[0]), &[0.5, 0.0, 0.0], 1e-5);
	// Without autoOffset the offset stays.
	send(&mut w, 7.0, "P", "set_autoOffset", Value::Bool(false));
	w.pointer(8.0, &at(-0.5, 0.0, false));
	let log = sent(&mut w);
	assert_eq!(of(&log, "P.isActive"), [&Value::Bool(false)]);
	assert!(of(&log, "P.offset").is_empty());
}

#[test]
fn cylinder_sensors_turn_about_y() {
	let mut w = world(
		"Group { children [
			DEF C CylinderSensor { minAngle 0 maxAngle 1 }
			Shape { geometry Cylinder { } }
		 ] }
		 Transform { translation 10 0 0 children Group { children [
			DEF Disk CylinderSensor { }
			Shape { geometry Cylinder { } }
		 ] } }",
	);
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	// Seen from the side: the cylinder of radius 1 through the pressed point.
	w.pointer(1.0, &at(0.0, 0.0, true));
	w.pointer(2.0, &at(0.5, 0.0, true));
	let log = sent(&mut w);
	near(nums(of(&log, "C.trackPoint_changed")[0]), &[0.5, 0.0, 0.75f64.sqrt()], 1e-4);
	near(nums(of(&log, "C.rotation_changed")[0]), &[0.0, 1.0, 0.0, PI / 6.0], 1e-4);
	w.pointer(3.0, &at(-0.5, 0.0, true));
	near(nums(of(&sent(&mut w), "C.rotation_changed")[0]), &[0.0, 1.0, 0.0, 0.0], 1e-6);
	w.pointer(4.0, &at(0.5, 0.0, true));
	w.pointer(5.0, &at(0.5, 0.0, false));
	let log = sent(&mut w);
	near(nums(of(&log, "C.offset")[0]), &[PI / 6.0], 1e-4);
	// The offset adds up; maxAngle clamps.
	w.pointer(6.0, &at(0.0, 0.0, true));
	w.pointer(7.0, &at(0.9, 0.0, true));
	near(nums(of(&sent(&mut w), "C.rotation_changed")[0]), &[0.0, 1.0, 0.0, 1.0], 1e-6);
	w.pointer(8.0, &at(0.9, 0.0, false));
	// Seen from above: the disk; a quarter turn from +X to +Z is −π/2.
	let above = |x: f32, z: f32, down| Pointer {
		origin: Vec3::new(10.0 + x, 10.0, z),
		direction: Vec3::NEG_Y,
		down,
		over_stage: true,
	};
	w.pointer(9.0, &above(0.5, 0.0, true));
	w.pointer(10.0, &above(0.0, 0.5, true));
	let log = sent(&mut w);
	near(nums(of(&log, "Disk.trackPoint_changed")[0]), &[0.0, 1.0, 0.5], 1e-5);
	near(nums(of(&log, "Disk.rotation_changed")[0]), &[0.0, 1.0, 0.0, -FRAC_PI_2], 1e-5);
}

#[test]
fn sphere_sensors_turn_about_their_origin() {
	let mut w = world("Group { children [ DEF S SphereSensor { } Shape { geometry Sphere { } } ] }");
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	w.pointer(1.0, &at(0.0, 0.0, true));
	w.pointer(2.0, &at(0.5, 0.0, true));
	let log = sent(&mut w);
	let r = nums(of(&log, "S.rotation_changed")[0]).to_vec();
	let track = nums(of(&log, "S.trackPoint_changed")[0]);
	let radius = track.iter().map(|v| v * v).sum::<f64>().sqrt();
	let expected = (0.5 / radius).asin();
	same_rotation(&r, &[0.0, 1.0, 0.0, expected]);
	w.pointer(3.0, &at(0.5, 0.0, false));
	same_rotation(nums(of(&sent(&mut w), "S.offset")[0]), &[0.0, 1.0, 0.0, expected]);
	// The second drag turns on from the offset.
	w.pointer(4.0, &at(0.0, 0.0, true));
	w.pointer(5.0, &at(0.5, 0.0, true));
	same_rotation(nums(of(&sent(&mut w), "S.rotation_changed")[0]), &[
		0.0,
		1.0,
		0.0,
		2.0 * expected,
	]);
}

#[test]
fn proximity_sensors_report_entry_moves_and_exit() {
	let mut w = world(
		"Transform { translation 10 0 0 children DEF Box ProximitySensor { size 4 4 4 } }
		 Transform { rotation 0 1 0 1.5707963 children DEF Room ProximitySensor { size 100 100 100 } }
		 Transform { children DEF Flat ProximitySensor { size 4 0 4 } }",
	);
	w.tick(1.0, &viewer(Vec3::ZERO));
	let log = sent(&mut w);
	assert!(of(&log, "Box.isActive").is_empty());
	assert!(of(&log, "Flat.isActive").is_empty(), "a box of no volume never sends");
	// Inside at the read: entered then, in the sensor's frame.
	assert_eq!(of(&log, "Room.enterTime"), [&t(1.0)]);
	same_rotation(nums(of(&log, "Room.orientation_changed")[0]), &[0.0, 1.0, 0.0, -FRAC_PI_2]);
	w.tick(2.0, &viewer(Vec3::new(10.0, 0.0, 1.0)));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Box.isActive"), [&Value::Bool(true)]);
	// The move crossed x = 8 four fifths of the way.
	near(nums(of(&log, "Box.enterTime")[0]), &[1.8], 1e-6);
	near(nums(of(&log, "Box.position_changed")[0]), &[0.0, 0.0, 1.0], 1e-6);
	w.tick(3.0, &viewer(Vec3::new(11.0, 0.0, 1.0)));
	near(nums(of(&sent(&mut w), "Box.position_changed")[0]), &[1.0, 0.0, 1.0], 1e-6);
	w.tick(4.0, &viewer(Vec3::new(11.0, 0.0, 1.0)));
	assert!(of(&sent(&mut w), "Box.position_changed").is_empty(), "no move, no event");
	w.tick(5.0, &viewer(Vec3::new(20.0, 0.0, 1.0)));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Box.isActive"), [&Value::Bool(false)]);
	near(nums(of(&log, "Box.exitTime")[0]), &[4.0 + 1.0 / 9.0], 1e-6);
	// The pose at the exit, where the move crossed x = 12 (§6.38).
	near(nums(of(&log, "Box.position_changed")[0]), &[2.0, 0.0, 1.0], 1e-6);
}

#[test]
fn environmental_sensors_are_indexed_once_and_do_not_animate() {
	let mut w = world(
		"DEF P ProximitySensor { size 2 2 2 enabled FALSE }
		 Transform { translation 5 0 0 children USE P }
		 DEF Q ProximitySensor { size 2 2 2 enabled FALSE }",
	);
	w.tick(1.0, &viewer(Vec3::ZERO));
	let records = &w.eval.environmental;
	assert_eq!(records.len(), 2);
	assert_eq!(records[0].instances.len(), 2, "a USE is an instance of the same sensor");
	assert!(!w.animating(), "sensors change only when the viewer or the scene does");
}

#[test]
fn environmental_cascades_settle_within_the_timestamp() {
	let mut w = world(
		"DEF A ProximitySensor { size 10 10 10 }
		 DEF B ProximitySensor { size 10 10 10 enabled FALSE }
		 DEF C ProximitySensor { size 10 10 10 enabled FALSE }
		 ROUTE A.isActive TO B.set_enabled
		 ROUTE B.isActive TO C.set_enabled",
	);
	w.tick(1.0, &viewer(Vec3::ZERO));
	let log = sent(&mut w);
	assert_eq!(of(&log, "B.isActive"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "C.isActive"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "C.enterTime"), [&t(1.0)]);
}

#[test]
fn every_crossed_cycle_sends_cycle_time() {
	let mut w = world(
		"DEF T TimeSensor { loop TRUE cycleInterval 0.25 }
		 DEF S TimeSensor { loop TRUE cycleInterval 0.25 startTime 100 stopTime 100.6 }
		 DEF Fast TimeSensor { loop TRUE cycleInterval 0.001 }",
	);
	let v = viewer(Vec3::ZERO);
	w.tick(100.0, &v);
	sent(&mut w);
	w.tick(101.0, &v);
	let log = sent(&mut w);
	assert_eq!(of(&log, "T.cycleTime"), [&t(100.25), &t(100.5), &t(100.75), &t(101.0)]);
	assert_eq!(of(&log, "S.cycleTime"), [&t(100.25), &t(100.5)], "cycles before stopTime");
	assert_eq!(of(&log, "S.isActive"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "Fast.cycleTime").len(), 64, "bounded per step");
}

#[test]
fn queries_see_time_driven_changes() {
	let mut w = world(
		"DEF T TimeSensor { loop TRUE cycleInterval 10 }
		 DEF I PositionInterpolator { key [0 1] keyValue [0 0 0, 100 0 0] }
		 DEF X Transform { children [DEF Touch TouchSensor { } Shape { geometry Box { } }] }
		 ROUTE T.fraction_changed TO I.set_fraction
		 ROUTE I.value_changed TO X.set_translation",
	);
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	assert!(w.pointer(5.0, &at(50.0, 0.0, false)), "the box moved to x = 50 by now");
	assert_eq!(of(&sent(&mut w), "Touch.isOver"), [&Value::Bool(true)]);
}

#[test]
fn collision_proxies_follow_routed_geometry() {
	let mut w = world(
		"Collision { proxy Shape { geometry IndexedFaceSet {
			coord DEF C Coordinate { point [-1 -1 0, 1 -1 0, 1 1 0, -1 1 0] }
			coordIndex [0 1 2 3 -1] } } }",
	);
	w.tick(0.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	assert!(
		w.collide(1.0, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -5.0), 0.25)
			.is_some()
	);
	let moved = [-1.0, -1.0, -10.0, 1.0, -1.0, -10.0, 1.0, 1.0, -10.0, -1.0, 1.0, -10.0];
	send(&mut w, 2.0, "C", "set_point", Value::Nums(moved.to_vec(), false));
	w.tick(2.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	assert_eq!(w.collide(3.0, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -5.0), 0.25), None);
	assert!(
		w.collide(4.0, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -15.0), 0.25)
			.is_some()
	);
}

#[test]
fn bindables_in_hidden_rig_choices_keep_their_ancestors() {
	let mut w = world(
		"Transform { translation 0 0 -50 children DEF S Switch { choice DEF V Viewpoint { } } }
		 DEF Other Switch { }
		 ROUTE Other.whichChoice_changed TO S.set_whichChoice",
	);
	let pose = w.tick(0.0, &viewer(Vec3::ZERO));
	assert_eq!(pose.viewpoint.as_ref().unwrap().viewpoint.position, Vec3::new(0.0, 0.0, -40.0));
}

#[test]
fn lod_levels_are_chosen_per_instance() {
	let mut w = world(
		"DEF L LOD { range [10] level [Shape { geometry Box { } } Shape { geometry Sphere { } }] }
		 Transform { translation 100 0 0 children USE L }",
	);
	let pose = w.tick(0.0, &viewer(Vec3::ZERO));
	let shown: Vec<bool> = pose.nodes.iter().map(Option::is_some).collect();
	assert_eq!(shown, [true, true, false, false, true]);
}

#[test]
fn visibility_sensors_follow_the_view() {
	let mut w = world(
		"Transform { translation 0 0 -10 children DEF Vis VisibilitySensor { size 1 1 1 } }
		 DEF Off VisibilitySensor { size 1 1 1 enabled FALSE }",
	);
	// A right-handed perspective, depth 0..1, 90° square, near 0.1, far 100.
	let (near, far) = (0.1, 100.0);
	let projection = Mat4::from_cols(
		Vec4::new(1.0, 0.0, 0.0, 0.0),
		Vec4::new(0.0, 1.0, 0.0, 0.0),
		Vec4::new(0.0, 0.0, far / (near - far), -1.0),
		Vec4::new(0.0, 0.0, near * far / (near - far), 0.0),
	);
	let looking = |clip| Viewer { clip, ..viewer(Vec3::ZERO) };
	w.tick(1.0, &looking(projection));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Vis.isActive"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "Vis.enterTime"), [&t(1.0)]);
	assert!(of(&log, "Off.isActive").is_empty());
	// Turned around: the box is behind the viewer.
	w.tick(2.0, &looking(projection * Mat4::from_rotation_y(std::f32::consts::PI)));
	let log = sent(&mut w);
	assert_eq!(of(&log, "Vis.isActive"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "Vis.exitTime"), [&t(2.0)]);
}

#[test]
fn binding_stacks_push_pop_and_jump() {
	let mut w = world(
		"DEF V1 Viewpoint { position 0 0 10 }
		 DEF V2 Viewpoint { position 0 0 20 jump FALSE }
		 DEF V3 Viewpoint { position 5 0 0 }
		 DEF N1 NavigationInfo { }
		 DEF N2 NavigationInfo { headlight FALSE }",
	);
	w.tick(1.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	let log = sent(&mut w);
	assert_eq!(of(&log, "V1.isBound"), [&Value::Bool(true)], "the first binds at load");
	assert_eq!(of(&log, "V1.bindTime"), [&t(1.0)]);
	assert_eq!(of(&log, "N1.isBound"), [&Value::Bool(true)]);
	w.bind_viewpoint(2.0, 2);
	let log = sent(&mut w);
	assert_eq!(of(&log, "V1.isBound"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "V3.isBound"), [&Value::Bool(true)]);
	assert_eq!(of(&log, "V3.bindTime"), [&t(2.0)]);
	assert_eq!(w.bound_viewpoint(), Some(2));
	let pose = w.tick(2.0, &viewer(Vec3::new(5.0, 1.0, 0.0)));
	let bound = pose.viewpoint.clone().unwrap();
	assert_eq!(bound.jump.as_ref(), Some(&bound.viewpoint));
	assert_eq!(bound.viewpoint.position, Vec3::new(5.0, 0.0, 0.0));
	// Already on top: nothing. Not in the stack: ignored.
	send(&mut w, 3.0, "V3", "set_bind", Value::Bool(true));
	send(&mut w, 3.0, "V2", "set_bind", Value::Bool(false));
	assert!(sent(&mut w).is_empty());
	send(&mut w, 3.0, "V2", "set_bind", Value::Bool(true));
	let log = sent(&mut w);
	assert_eq!(of(&log, "V3.isBound"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "V2.isBound"), [&Value::Bool(true)]);
	let pose = w.tick(3.0, &viewer(Vec3::new(5.0, 1.0, 0.0)));
	assert!(pose.viewpoint.as_ref().unwrap().jump.is_none(), "jump FALSE keeps the view");
	// Popping V2, whose jump is FALSE, keeps the view too (§6.53: the
	// unbound node's jump decides).
	send(&mut w, 3.5, "V2", "set_bind", Value::Bool(false));
	let log = sent(&mut w);
	assert_eq!(of(&log, "V2.isBound"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "V3.isBound"), [&Value::Bool(true)]);
	let pose = w.tick(3.5, &viewer(Vec3::new(5.0, 1.0, 0.0)));
	assert!(pose.viewpoint.as_ref().unwrap().jump.is_none(), "popping a jump FALSE one");
	// Popping V1 (jump TRUE) returns to V3 where the user was relative to
	// it; the bound viewpoint stays as authored.
	send(&mut w, 3.7, "V1", "set_bind", Value::Bool(true));
	w.tick(3.7, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	sent(&mut w);
	send(&mut w, 4.0, "V1", "set_bind", Value::Bool(false));
	let log = sent(&mut w);
	assert_eq!(of(&log, "V1.isBound"), [&Value::Bool(false)]);
	assert_eq!(of(&log, "V3.isBound"), [&Value::Bool(true)]);
	let pose = w.tick(4.0, &viewer(Vec3::new(0.0, 0.0, 30.0)));
	let bound = pose.viewpoint.clone().unwrap();
	assert_eq!(bound.viewpoint.position, Vec3::new(5.0, 0.0, 0.0));
	let p = bound.jump.unwrap().position;
	assert!((p - Vec3::new(5.0, 1.0, 0.0)).length() < 1e-5, "{p:?}");
	// Other bindables: the headlight follows the bound NavigationInfo.
	send(&mut w, 5.0, "N2", "set_bind", Value::Bool(true));
	assert_eq!(of(&sent(&mut w), "N1.isBound"), [&Value::Bool(false)]);
	let lighting = w
		.tick(5.0, &viewer(Vec3::ZERO))
		.environment
		.lighting
		.clone()
		.unwrap();
	assert!(!lighting.headlight);
	send(&mut w, 6.0, "N2", "set_bind", Value::Bool(false));
	assert_eq!(of(&sent(&mut w), "N1.isBound"), [&Value::Bool(true)]);
	assert!(
		w.tick(6.0, &viewer(Vec3::ZERO))
			.environment
			.lighting
			.as_ref()
			.unwrap()
			.headlight
	);
	// The bound viewpoint moving carries the view along, without a jump.
	send(&mut w, 7.0, "V3", "set_position", Value::Nums(vec![6.0, 0.0, 0.0], true));
	let bound = w.tick(7.0, &viewer(Vec3::ZERO)).viewpoint.clone().unwrap();
	assert!(bound.jump.is_none() && bound.viewpoint.position == Vec3::new(6.0, 0.0, 0.0));
}

#[test]
fn anchors_bind_viewpoints_and_open_files() {
	let mut w = world(
		"DEF Near Viewpoint { position 0 0 10 }
		 DEF Far Viewpoint { position 0 0 50 jump FALSE }
		 \
		 DEF Go Anchor { url \"#Far\" description \"Go far\" children Shape { geometry Box { } } }
		 \
		 Transform { translation 5 0 0 children Anchor {
			url [\"http://example.com/x.wrl\", \"rooms/hall.wrl#Door\"] \
		 parameter \"target=_self\"
			children Shape { geometry Box { } } } }
		 Transform { translation \
		 -5 0 0 children Anchor { url \"https://example.com/away.wrl\"
			children Shape { geometry Box { } } } }",
	);
	assert_eq!(
		w.mesh().unsupported.remote,
		[(Resource::Anchor, "https://example.com/away.wrl".to_owned())],
		"a url list with a local url is not listed"
	);
	let v = viewer(Vec3::new(0.0, 0.0, 10.0));
	w.tick(0.0, &v);
	let hit = w.pick(Vec3::new(0.0, 0.0, 10.0), Vec3::NEG_Z).unwrap();
	assert!(hit.sensors);
	assert_eq!(hit.description.as_deref(), Some("Go far"));
	assert_eq!(hit.path.first(), Some(&named(&w, "Go")));
	// A click: the named viewpoint binds, jumping whatever its jump field.
	assert!(w.pointer(1.0, &at(0.0, 0.0, true)));
	assert!(w.pointer(1.1, &at(0.0, 0.0, false)));
	assert_eq!(of(&sent(&mut w), "Far.isBound"), [&Value::Bool(true)]);
	let bound = w.tick(1.1, &v).viewpoint.clone().unwrap();
	assert!(bound.jump.is_some() && bound.viewpoint.position == Vec3::new(0.0, 0.0, 50.0));
	assert!(w.actions().is_empty());
	w.pointer(2.0, &at(5.0, 0.0, true));
	w.pointer(2.1, &at(5.0, 0.0, false));
	assert_eq!(w.actions(), [Action::Open {
		url:       "rooms/hall.wrl".to_owned(),
		viewpoint: Some("Door".to_owned()),
		parameter: vec!["target=_self".to_owned()],
	}]);
	// Released elsewhere: nothing.
	w.pointer(3.0, &at(5.0, 0.0, true));
	w.pointer(3.1, &at(50.0, 0.0, false));
	// Remote only: nothing.
	w.pointer(4.0, &at(-5.0, 0.0, true));
	w.pointer(4.1, &at(-5.0, 0.0, false));
	assert!(w.actions().is_empty());
}

#[test]
fn collision_uses_proxies_and_skips_collide_false() {
	let mut w = world(
		"Collision { collide FALSE children Shape { geometry Box { } } }
		 Transform { translation 0 0 -10 children DEF Wall Collision {
			proxy Shape { geometry Box { size 10 10 1 } }
			children Shape { geometry Sphere { radius 0.1 } } } }
		 Transform { translation 0 -1 0 children Shape { geometry Box { size 100 0.2 100 } } }
		 Transform { translation 0 0 -30 children Shape { geometry IndexedLineSet {
			coord Coordinate { point [-5 0 0, 5 0 0] } coordIndex [0 1] } } }",
	);
	// Starting against the wall: collideTime at the first tick.
	w.tick(1.0, &viewer(Vec3::new(0.0, 0.0, -9.4)));
	assert_eq!(of(&sent(&mut w), "Wall.collideTime"), [&t(1.0)]);
	assert_eq!(
		w.collide(2.0, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -5.0), 0.25),
		None,
		"collide FALSE: through the box"
	);
	let stop = w
		.collide(3.0, Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -15.0), 0.25)
		.unwrap();
	assert!((stop.z + 9.25).abs() < 1e-3 && stop.x == 0.0, "{stop:?}");
	assert_eq!(of(&sent(&mut w), "Wall.collideTime"), [&t(3.0)]);
	// Moving away from a surface it touches is free.
	assert_eq!(w.collide(4.0, stop, Vec3::new(0.0, 0.0, 0.0), 0.25), None);
	// Lines do not collide.
	assert_eq!(w.collide(5.0, Vec3::new(0.0, 0.0, -25.0), Vec3::new(0.0, 0.0, -35.0), 0.25), None);
	// The proxy is not drawn: a ray past the small sphere meets nothing.
	assert!(w.pick(Vec3::new(3.0, 0.0, 0.0), Vec3::NEG_Z).is_none());
	assert!((w.ground(Vec3::new(20.0, 0.0, 20.0), 5.0).unwrap() - 0.9).abs() < 1e-5);
	assert_eq!(w.ground(Vec3::new(20.0, 0.0, 20.0), 0.5), None, "beyond reach");
	assert_eq!(w.down(), Vec3::NEG_Y);
	// collide TRUE again: the box stops the move.
	let lid = w.ids().find(|&id| w.node(id).is(b"Collision")).unwrap();
	w.advance(6.0);
	w.deliver(lid, b"set_collide", Value::Bool(true));
	assert!(
		w.collide(6.0, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -5.0), 0.25)
			.is_some()
	);
}

#[test]
fn add_and_remove_children_rebuild() {
	let mut w = world(
		"DEF G Group { }
		 Switch { choice DEF Extra Shape { geometry Box { } } }",
	);
	let v = viewer(Vec3::new(0.0, 0.0, 10.0));
	w.tick(0.0, &v);
	assert_eq!(w.mesh().stats.triangles, 0);
	let extra = Value::Nodes(vec![named(&w, "Extra")]);
	send(&mut w, 1.0, "G", "addChildren", extra.clone());
	assert_eq!(of(&sent(&mut w), "G.children"), [&extra]);
	assert!(w.tick(1.0, &v).rebuilt);
	assert_eq!(w.mesh().stats.triangles, 12);
	// Already a child: ignored.
	send(&mut w, 2.0, "G", "addChildren", extra.clone());
	assert_eq!(of(&sent(&mut w), "G.children"), [&extra]);
	send(&mut w, 3.0, "G", "removeChildren", extra);
	assert!(w.tick(3.0, &v).rebuilt);
	assert_eq!(w.mesh().stats.triangles, 0);
}

#[test]
fn a_coordinate_interpolator_patches_vertices() {
	let mut w = world(
		"DEF T TimeSensor { cycleInterval 10 loop TRUE }
		 DEF I CoordinateInterpolator { key [0 1]
			keyValue [0 0 0, 1 0 0, 0 1 0, 0 0 0, 2 0 0, 0 2 0] }
		 Shape { geometry IndexedFaceSet { coord DEF C Coordinate { point [0 0 0, 1 0 0, 0 1 0] }
			coordIndex [0 1 2] } }
		 ROUTE T.fraction_changed TO I.set_fraction
		 ROUTE I.value_changed TO C.set_point",
	);
	let pose = w.tick(1005.0, &viewer(Vec3::new(0.0, 0.0, 10.0)));
	assert!(!pose.rebuilt);
	let [patch] = &pose.patches[..] else {
		panic!("{:?}", pose.patches)
	};
	assert!(
		patch.positions.contains(&Vec3::new(1.5, 0.0, 0.0))
			&& patch.positions.contains(&Vec3::new(0.0, 1.5, 0.0))
	);
	assert!(w.animating());
}

#[test]
fn a_steam_twist_turns_its_rig_node() {
	let mut w = world(
		"DEF Clock TimeSensor { cycleInterval 4 loop TRUE }
		 DEF Twist OrientationInterpolator { key [0 0.5 1]
			keyValue [0 1 0 0, 0 1 0 3.14159265, 0 1 0 6.2831853] }
		 DEF Steam Transform { translation 0 1 0 children Shape { geometry Cylinder { radius 0.1 } } }
		 ROUTE Clock.fraction_changed TO Twist.set_fraction
		 ROUTE Twist.value_changed TO Steam.set_rotation",
	);
	let v = viewer(Vec3::new(0.0, 0.0, 10.0));
	let at = |turn: f32| Mat4::from_translation(Vec3::Y) * Mat4::from_rotation_y(turn);
	let close = |a: Mat4, b: Mat4| a.abs_diff_eq(b, 1e-5);
	let quarter = w.tick(1001.0, &v).nodes[1].unwrap();
	assert!(close(quarter, at(std::f32::consts::FRAC_PI_2)), "{quarter:?}");
	let three = w.tick(1003.0, &v).nodes[1].unwrap();
	assert!(close(three, at(3.0 * std::f32::consts::FRAC_PI_2)), "{three:?}");
}
