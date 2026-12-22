//! [`Rover`]: the first-person camera of VRML's WALK and FLY navigation
//! (ISO/IEC 14772-1 6.29, 6.8 and 4.13.4).
//!
//! The eye turns about the scene's up (the bound viewpoint's +Y, the
//! opposite of [`World::down`]) and travels at the scene's speed. Travel
//! collides with the scene: the avatar keeps `avatarSize[0]` from collidable
//! geometry. Walking travels level, keeps the eye `avatarSize[1]` above the
//! terrain, climbs what is at most `avatarSize[2]` high and falls when the
//! ground drops away; flying goes where it looks, without gravity. Times are
//! milliseconds on the document clock; VRML times (for `collideTime`) are
//! seconds since the epoch.

use aiden_math::{
	Mat3, Mat4, Quat, Vec2, Vec3,
	camera::rh::{proj::directx::perspective, view::look_at_mat4},
};
use aiden_mesh::{
	Navigation, Viewpoint,
	orbit::{Depth, Matrices, PITCH_LIMIT, RADIANS_PER_PX, flight, flight_ms, vertical_fov},
	vrml::{Viewer, World},
};

/// Standard gravity, m/s², for an avatar of [`AVATAR_HEIGHT`].
const GRAVITY: f32 = 9.81;
/// The spec's default avatar height (1.6 m): gravity scales with the
/// avatar, so a scene modeled in other units falls as fast to the eye.
const AVATAR_HEIGHT: f32 = 1.6;
/// Turning speed of a held key, radians per second.
const TURN_RATE: f32 = 1.5;
/// Longest time step a tick integrates, seconds: a stalled frame does not
/// fling the avatar.
const MAX_STEP: f32 = 0.1;
/// Most spheres a walker's body is swept with.
const MAX_SPHERES: usize = 8;

/// How a [`Rover`] travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gait {
	/// On foot (WALK): level travel, terrain following, steps, gravity.
	Walk,
	/// Flying (FLY): travel along the view, up and down at will.
	Fly,
}

/// Where held keys move the rover, each −1, 0 or 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
	/// Forward (+) or back (−).
	pub(super) ahead: f32,
	/// Right (+) or left (−).
	pub(super) side:  f32,
	/// Up (+) or down (−): flying rises and sinks, walking looks up and
	/// down.
	pub(super) rise:  f32,
	/// Turning left (+) or right (−).
	pub(super) turn:  f32,
}

impl Held {
	/// Whether no key is held.
	fn idle(self) -> bool {
		self == Self::default()
	}
}

/// A flight home in progress.
#[derive(Clone, Copy, Debug)]
struct Flight {
	/// The eye and rotation it left from.
	from:     (Vec3, Quat),
	/// Clock at departure, ms.
	start:    f64,
	/// How long it takes, ms ([`flight_ms`]).
	duration: f64,
}

/// A first-person camera: an eye, its rotation (−Z ahead, +Y up) and the
/// bound viewpoint it calls home.
#[derive(Clone, Debug)]
pub struct Rover {
	/// The eye, model space.
	eye:      Vec3,
	/// −Z ahead, +Y up.
	rotation: Quat,
	/// The bound viewpoint's eye and rotation.
	home:     (Vec3, Quat),
	/// The bound viewpoint's field of view, across the narrower axis.
	fov:      f32,
	/// Speed falling, model units per second.
	fall:     f32,
	/// How far below the eye ground is looked for.
	reach:    f32,
	/// A flight home in progress.
	flight:   Option<Flight>,
	/// Moved by the user since home.
	touched:  bool,
	/// Clock of the last tick that moved, ms; None while at rest.
	last:     Option<f64>,
}

impl Rover {
	/// A rover at VRML's default viewpoint.
	pub(super) fn new() -> Self {
		let mut rover = Self {
			eye:      Vec3::ZERO,
			rotation: Quat::IDENTITY,
			home:     (Vec3::ZERO, Quat::IDENTITY),
			fov:      std::f32::consts::FRAC_PI_4,
			fall:     0.0,
			reach:    1.0,
			flight:   None,
			touched:  false,
			last:     None,
		};
		rover.jump(&Viewpoint::default());
		rover
	}

	/// Sets how far below the eye ground counts (the scene's extent).
	pub(super) fn set_reach(&mut self, reach: f32) {
		if reach > 0.0 && reach.is_finite() {
			self.reach = reach;
		}
	}

	/// Makes `viewpoint` home and shows it exactly (a viewpoint jump).
	pub(super) fn jump(&mut self, viewpoint: &Viewpoint) {
		self.rehome(viewpoint);
		(self.eye, self.rotation) = self.home;
		self.flight = None;
		self.fall = 0.0;
		self.touched = false;
	}

	/// Makes `viewpoint` home, keeping the view (a binding without a jump).
	pub(super) fn rehome(&mut self, viewpoint: &Viewpoint) {
		let at = Viewer::at(viewpoint);
		if at.position.is_finite() {
			self.home = (at.position, at.orientation);
		}
		let fov = viewpoint.fov;
		self.fov = if fov > 0.0 && fov < std::f32::consts::PI {
			fov
		} else {
			std::f32::consts::FRAC_PI_4
		};
		self.touched = (self.eye, self.rotation) != self.home;
	}

	/// The bound viewpoint moved by `delta` to `viewpoint`: home follows; an
	/// untouched view shows it, a touched one moves along with it.
	pub(super) fn follow(&mut self, viewpoint: &Viewpoint, delta: Mat4) {
		let touched = self.touched || self.flight.is_some();
		if touched {
			self.carry(delta);
			self.rehome(viewpoint);
		} else {
			self.jump(viewpoint);
		}
	}

	/// Moves the view rigidly by `delta` (scale ignored), a flight's start
	/// too.
	fn carry(&mut self, delta: Mat4) {
		let (_, rotation, translation) = delta.to_scale_rotation_translation();
		if !(rotation.is_finite() && translation.is_finite()) {
			return;
		}
		let rotation = rotation.normalize();
		let move_by = |(eye, turn): (Vec3, Quat)| (rotation * eye + translation, rotation * turn);
		(self.eye, self.rotation) = move_by((self.eye, self.rotation));
		if let Some(flight) = &mut self.flight {
			flight.from = move_by(flight.from);
		}
	}

	/// Shows the view from `eye` turned by `rotation` (switching from
	/// another camera); touched unless that is home.
	pub(super) fn place(&mut self, eye: Vec3, rotation: Quat) {
		if !(eye.is_finite() && rotation.is_finite()) {
			return;
		}
		self.eye = eye;
		self.rotation = rotation.normalize();
		self.flight = None;
		self.fall = 0.0;
		self.touched = (self.eye, self.rotation) != self.home;
	}

	/// The eye and its rotation (−Z ahead, +Y up).
	pub(super) const fn view(&self) -> (Vec3, Quat) {
		(self.eye, self.rotation)
	}

	/// Whether the user moved the view since it was last home.
	pub(super) const fn touched(&self) -> bool {
		self.touched
	}

	/// Turns by a drag of `delta` CSS px, the scene following the pointer:
	/// right turns the view left about `up`, down tilts it up (short of
	/// straight up or down).
	pub(super) fn look(&mut self, delta: Vec2, up: Vec3) {
		let Vec2 { x: dx, y: dy } = delta;
		if self.turn(dx * RADIANS_PER_PX, dy * RADIANS_PER_PX, up) {
			self.touched = true;
			self.flight = None;
		}
	}

	/// Turns `yaw` radians left about `up` and tilts `pitch` radians up,
	/// leveling the view (no roll); false when nothing turned.
	fn turn(&mut self, yaw: f32, pitch: f32, up: Vec3) -> bool {
		let up = up.normalize_or(Vec3::Y);
		if !(yaw.is_finite() && pitch.is_finite()) || (yaw == 0.0 && pitch == 0.0) {
			return false;
		}
		let forward = Quat::from_axis_angle(up, yaw) * (self.rotation * Vec3::NEG_Z);
		let level = (forward - up * forward.dot(up))
			.try_normalize()
			.unwrap_or_else(|| {
				(self.rotation * Vec3::Y)
					.reject_from(up)
					.normalize_or(Vec3::NEG_Z)
			});
		let tilt = (forward.dot(up).clamp(-1.0, 1.0).asin() + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
		let forward = level * tilt.cos() + up * tilt.sin();
		let right = forward.cross(up).normalize_or(Vec3::X);
		let rotation = Quat::from_mat3(&Mat3::from_cols(right, right.cross(forward), -forward));
		self.rotation = rotation.normalize();
		true
	}

	/// Travels by `motion` (right, up, ahead; model units) as `gait` does,
	/// colliding with `world`'s collidable geometry at VRML time `time`:
	/// walking travels level and then follows the terrain up a step, flying
	/// goes along the view and rises at will.
	pub(super) fn travel(
		&mut self,
		world: &mut World,
		time: f64,
		motion: Vec3,
		navigation: &Navigation,
		gait: Gait,
	) {
		let up = -world.down();
		let forward = self.rotation * Vec3::NEG_Z;
		let (ahead, right, rise) = match gait {
			Gait::Walk => {
				let ahead = forward.reject_from(up).try_normalize().unwrap_or_else(|| {
					(self.rotation * Vec3::Y)
						.reject_from(up)
						.normalize_or_zero()
				});
				(ahead, ahead.cross(up).normalize_or_zero(), Vec3::ZERO)
			},
			Gait::Fly => (forward, self.rotation * Vec3::X, up),
		};
		let delta = right * motion.x + rise * motion.y + ahead * motion.z;
		if !delta.is_finite() || delta == Vec3::ZERO {
			return;
		}
		self.eye = self.sweep(world, time, delta, navigation, gait, up);
		self.touched = true;
		self.flight = None;
		if gait == Gait::Walk {
			self.settle(world, navigation, up, 0.0);
		}
	}

	/// Where the avatar moving by `delta` stops: a sphere of the collision
	/// radius at the eye, and walking, a column of them down to the highest
	/// step it climbs, the travel ending where the first touches geometry.
	fn sweep(
		&self,
		world: &mut World,
		time: f64,
		delta: Vec3,
		navigation: &Navigation,
		gait: Gait,
		up: Vec3,
	) -> Vec3 {
		let Vec3 { x: radius, y: height, z: step } = navigation.avatar.max(Vec3::ZERO);
		let length = delta.length_squared();
		// Below the eye: the lowest sphere's center clears the highest step.
		let low = match gait {
			Gait::Walk => height - step - radius,
			Gait::Fly => 0.0,
		};
		let count = if low > 0.0 {
			let spacing = if radius > 0.0 { radius } else { low };
			((low / spacing).ceil() as usize).clamp(1, MAX_SPHERES - 1)
		} else {
			0
		};
		let mut travel = 1.0f32;
		for k in 0..=count {
			let drop = if count == 0 {
				0.0
			} else {
				low * k as f32 / count as f32
			};
			let from = self.eye - up * drop;
			if let Some(stop) = world.collide(time, from, from + delta, radius) {
				travel = travel.min(((stop - from).dot(delta) / length).clamp(0.0, 1.0));
			}
		}
		self.eye + delta * travel
	}

	/// Walking: keeps the eye `avatarSize[1]` above the ground below it,
	/// stepping up at once and falling under gravity for `dt` seconds; true
	/// while still falling.
	fn settle(&mut self, world: &World, navigation: &Navigation, up: Vec3, dt: f32) -> bool {
		let height = navigation.avatar[1].max(0.0);
		let Some(distance) = world.ground(self.eye, self.reach + height) else {
			self.fall = 0.0;
			return false;
		};
		if distance <= height {
			self.eye += up * (height - distance);
			self.fall = 0.0;
			return false;
		}
		let gap = distance - height;
		if gap <= 1e-4 * height.max(1e-3) {
			self.fall = 0.0;
			return false;
		}
		self.fall += GRAVITY * height.max(1e-3) / AVATAR_HEIGHT * dt;
		let drop = (self.fall * dt).min(gap);
		self.eye -= up * drop;
		if drop >= gap {
			self.fall = 0.0;
			return false;
		}
		true
	}

	/// Advances to `now` ms (VRML time `time`): a flight home, the held
	/// keys' turning and travel at the scene's speed, and walking, gravity;
	/// true while it still moves.
	pub(super) fn tick(
		&mut self,
		world: &mut World,
		now: f64,
		time: f64,
		held: Held,
		navigation: &Navigation,
		gait: Gait,
	) -> bool {
		let dt = self
			.last
			.map_or_default(|last| ((now - last) / 1000.0).clamp(0.0, f64::from(MAX_STEP)))
			as f32;
		if let Some(trip) = self.flight {
			self.last = Some(now);
			let Some(remaining) = flight(now - trip.start, trip.duration) else {
				(self.eye, self.rotation) = self.home;
				self.flight = None;
				self.touched = false;
				self.last = None;
				return false;
			};
			let s = 1.0 - remaining;
			self.eye = trip.from.0.lerp(self.home.0, s);
			self.rotation = trip.from.1.slerp(self.home.1, s);
			return true;
		}
		let up = -world.down();
		if held.turn != 0.0 || (gait == Gait::Walk && held.rise != 0.0) {
			let tilt = if gait == Gait::Walk { held.rise } else { 0.0 };
			if self.turn(held.turn * TURN_RATE * dt, tilt * TURN_RATE * dt, up) {
				self.touched = true;
			}
		}
		let rise = if gait == Gait::Fly { held.rise } else { 0.0 };
		let motion = Vec3::new(held.side, rise, held.ahead) * navigation.speed.max(0.0) * dt;
		if motion != Vec3::ZERO {
			self.travel(world, time, motion, navigation, gait);
		}
		let falling = gait == Gait::Walk && self.settle(world, navigation, up, dt);
		let moving = falling || !held.idle();
		self.last = moving.then_some(now);
		moving
	}

	/// Returns home: a flight starting at `now` ms, as long as the way is far
	/// (the angle turned plus the log of the distance against the scene's
	/// reach, [`flight_ms`]), or a jump when `instant`.
	/// Untouched once there.
	pub(super) fn home(&mut self, now: f64, instant: bool) {
		self.fall = 0.0;
		if instant || (self.eye, self.rotation) == self.home {
			(self.eye, self.rotation) = self.home;
			self.flight = None;
			self.touched = false;
		} else {
			let (eye, rotation) = self.home;
			let travel =
				self.rotation.angle_between(rotation) + (self.eye.distance(eye) / self.reach).ln_1p();
			let duration = flight_ms(travel);
			self.flight = Some(Flight { from: (self.eye, self.rotation), start: now, duration });
		}
	}

	/// Ends a flight home where it is.
	pub(super) const fn stop(&mut self) {
		self.flight = None;
	}

	/// View and clip matrices for a viewport of `aspect`: the bound
	/// viewpoint's field of view across the narrower axis, clip planes per
	/// `depth`, else fitted to bounds around `center` of `radius`.
	pub(super) fn matrices(&self, aspect: f32, depth: Depth, center: Vec3, radius: f32) -> Matrices {
		let aspect = if aspect.is_finite() && aspect > 0.0 {
			aspect
		} else {
			1.0
		};
		let forward = self.rotation * Vec3::NEG_Z;
		let view = look_at_mat4(self.eye, self.eye + forward, self.rotation * Vec3::Y);
		let radius = if radius > 0.0 && radius.is_finite() {
			radius
		} else {
			1.0
		};
		let (near, far) = depth.planes((center - self.eye).dot(forward), radius);
		let clip = perspective(vertical_fov(self.fov, aspect), aspect, near, far) * view;
		Matrices { view, clip }
	}
}

#[cfg(test)]
mod tests {
	use aiden_mesh::{Files, Input};

	use super::*;

	/// A world of a 100 × 100 floor whose top is at y = 0, plus `extra`
	/// VRML nodes.
	fn scene(extra: &str) -> World {
		let source = format!(
			"#VRML V2.0 utf8\nTransform {{ translation 0 -0.1 0 children Shape {{ geometry Box {{ \
			 size 100 0.2 100 }} }} }}\n{extra}\n"
		);
		World::parse(source.as_bytes(), Input::Complete, &Files::default()).expect("parses")
	}

	/// A box `size` with its bottom centered at `at`.
	fn block(at: Vec3, size: Vec3) -> String {
		let Vec3 { x, y, z } = at;
		let Vec3 { x: w, y: h, z: d } = size;
		format!(
			"Transform {{ translation {x} {} {z} children Shape {{ geometry Box {{ size {w} {h} {d} \
			 }} }} }}",
			y + h / 2.0
		)
	}

	/// A rover standing at `position` looking along −Z.
	fn at(position: Vec3) -> Rover {
		let mut rover = Rover::new();
		rover.set_reach(1000.0);
		rover.jump(&Viewpoint { position, ..Viewpoint::default() });
		rover
	}

	/// Runs `seconds` of 60 Hz ticks holding `held`; the clock after.
	fn run(rover: &mut Rover, world: &mut World, gait: Gait, held: Held, seconds: f64) {
		let nav = Navigation::default();
		let frames = (seconds * 60.0).round() as u32;
		for frame in 0..=frames {
			let now = f64::from(frame) * 1000.0 / 60.0;
			rover.tick(world, now, now / 1000.0, held, &nav, gait);
		}
	}

	#[test]
	fn walking_falls_to_the_avatar_height_and_keeps_it_while_moving() {
		let mut world = scene("");
		let mut rover = at(Vec3::new(0.0, 6.0, 0.0));
		run(&mut rover, &mut world, Gait::Walk, Held::default(), 3.0);
		let height = Navigation::default().avatar[1];
		assert!((rover.view().0.y - height).abs() < 1e-3, "{}", rover.view().0);
		// Walking on keeps the height and goes level.
		let forward = Held { ahead: 1.0, ..Held::default() };
		run(&mut rover, &mut world, Gait::Walk, forward, 2.0);
		let eye = rover.view().0;
		assert!((eye.y - height).abs() < 1e-3, "{eye}");
		assert!(eye.z < -1.5, "walked forward at 1 unit/s: {eye}");
		// Below the height (a viewpoint in the floor's face), it stands up.
		let mut low = at(Vec3::new(0.0, 0.3, 0.0));
		run(&mut low, &mut world, Gait::Walk, Held::default(), 0.1);
		assert!((low.view().0.y - height).abs() < 1e-3);
	}

	#[test]
	fn walking_stops_at_a_wall_and_climbs_only_low_steps() {
		let wall = block(Vec3::new(0.0, 0.0, -3.0), Vec3::new(20.0, 5.0, 0.2));
		let mut world = scene(&wall);
		let mut rover = at(Vec3::new(0.0, 1.6, 0.0));
		let forward = Held { ahead: 1.0, ..Held::default() };
		run(&mut rover, &mut world, Gait::Walk, forward, 6.0);
		let z = rover.view().0.z;
		let radius = Navigation::default().avatar[0];
		assert!(z >= -2.9 + radius - 1e-3, "stopped short of the wall: {z}");
		assert!(z < -2.9 + radius + 0.05, "walked up to it: {z}");

		// A 0.5 step (under avatarSize[2] = 0.75) is climbed, a 1.0 one is
		// not.
		let steps = format!(
			"{}\n{}",
			block(Vec3::new(0.0, 0.0, -3.0), Vec3::new(2.0, 0.5, 2.0)),
			block(Vec3::new(10.0, 0.0, -3.0), Vec3::new(2.0, 1.0, 2.0))
		);
		let mut world = scene(&steps);
		let mut low = at(Vec3::new(0.0, 1.6, 0.0));
		run(&mut low, &mut world, Gait::Walk, forward, 3.0);
		let eye = low.view().0;
		assert!(eye.z < -2.5 && (eye.y - 2.1).abs() < 1e-3, "on the step: {eye}");
		let mut high = at(Vec3::new(10.0, 1.6, 0.0));
		run(&mut high, &mut world, Gait::Walk, forward, 3.0);
		let eye = high.view().0;
		assert!(eye.z > -2.0 + radius - 1e-3 && (eye.y - 1.6).abs() < 1e-3, "blocked: {eye}");
	}

	#[test]
	fn flying_ignores_gravity_and_collides() {
		let mut world = scene(&block(Vec3::new(0.0, 0.0, -3.0), Vec3::new(20.0, 20.0, 0.2)));
		let mut rover = at(Vec3::new(0.0, 6.0, 0.0));
		run(&mut rover, &mut world, Gait::Fly, Held::default(), 2.0);
		assert_eq!(rover.view().0, Vec3::new(0.0, 6.0, 0.0), "no fall");
		let up = Held { rise: 1.0, ..Held::default() };
		run(&mut rover, &mut world, Gait::Fly, up, 1.0);
		assert!((rover.view().0.y - 7.0).abs() < 0.05, "rose at the speed: {}", rover.view().0);
		let forward = Held { ahead: 1.0, ..Held::default() };
		run(&mut rover, &mut world, Gait::Fly, forward, 6.0);
		assert!(rover.view().0.z >= -2.9 + 0.25 - 1e-3, "{}", rover.view().0);
	}

	#[test]
	fn looking_stays_level_and_short_of_the_poles() {
		let mut rover = at(Vec3::new(0.0, 1.6, 0.0));
		rover.look(Vec2::new(200.0, 0.0), Vec3::Y);
		let forward = rover.view().1 * Vec3::NEG_Z;
		assert!(forward.x < -0.9, "dragging right turns the view left: {forward}");
		assert!(rover.touched());
		rover.look(Vec2::new(0.0, 1e6), Vec3::Y);
		let (_, rotation) = rover.view();
		let forward = rotation * Vec3::NEG_Z;
		assert!((forward.y.asin() - PITCH_LIMIT).abs() < 1e-3, "{forward}");
		assert!((rotation * Vec3::X).y.abs() < 1e-5, "no roll");
		rover.home(0.0, true);
		assert!(!rover.touched());
		assert_eq!(rover.view().1 * Vec3::NEG_Z, Vec3::NEG_Z);
	}
}
