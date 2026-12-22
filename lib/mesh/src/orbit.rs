//! The orbit camera of the 3D viewer.
//!
//! A Y-up turntable around a target that frames a model's [`Bounds`]. Input
//! (a drag, a pinch, a wheel step, a key) moves where the camera is headed
//! and the view eases there, so even coarse steps glide; a drag flings on
//! after release, and a flight home takes longer the farther it goes. A file's
//! [`Viewpoint`] that is rolled or looks straight up or down turns the
//! turntable's axis to its own up instead, so its home pose is exact and
//! orbiting keeps its up on screen.
//!
//! Right-handed, Y up, glam matrices, clip space with z in 0..=1. Zoom is
//! relative to the home distance: fitted to the bounds through the narrower
//! field of view, so a resize keeps the model framed, or the file's own
//! [`Viewpoint`] (its field of view spans the narrower axis, like a VRML
//! browser). Times are milliseconds on the caller's clock (the document
//! time).

use std::f32::consts::{PI, TAU};

use aiden_math::{
	Mat4, Quat, Vec2, Vec3,
	camera::rh::{proj::directx::perspective, view::look_at_mat4},
};

use crate::{Bounds, Viewpoint};

/// Vertical field of view.
const FOVY: f32 = 35.0 * PI / 180.0;
/// Yaw of the home pose: from the front-right.
const HOME_YAW: f32 = 35.0 * PI / 180.0;
/// Pitch of the home pose: from above.
const HOME_PITCH: f32 = 25.0 * PI / 180.0;
/// Pitch stops short of the poles, where yaw would degenerate (first-person
/// cameras stop looking up and down there too).
pub const PITCH_LIMIT: f32 = 89.0 * PI / 180.0;
/// Where an elastic orbit's pitch rests ([`Orbit::set_elastic`]): a drag
/// may stretch past it toward the pole, at most [`POLE_BAND`], and the view
/// springs back on release.
const ELASTIC_LIMIT: f32 = 80.0 * PI / 180.0;
/// How far past [`ELASTIC_LIMIT`] a drag may stretch the pitch, at most
/// (it stays short of the pole, where the up vector would flip).
const POLE_BAND: f32 = 8.0 * PI / 180.0;
/// Zoom range, relative to the fitted distance.
const ZOOM_RANGE: (f32, f32) = (0.1, 50.0);
/// Rotation per CSS px dragged (a 400 px drag turns ≈ 180°), whichever
/// camera turns.
pub const RADIANS_PER_PX: f32 = 0.008;
/// Room around the bounding sphere when fitting.
const FIT_MARGIN: f32 = 1.08;
/// Time constant of a fling's exponential decay, seconds.
const FLING_TAU: f32 = 0.4;
/// Release speed (px/s) below which a drag does not fling.
const FLING_START: f32 = 50.0;
/// Speed (px/s) at which a fling stops.
const FLING_STOP: f32 = 15.0;
/// Time constant of the easing that carries the view to where input put
/// the camera, seconds: it covers 95 % of the way in three.
const EASE_TAU: f32 = 0.12;
/// Step the first tick after a rest eases by, seconds (one 60 Hz frame).
const EASE_FIRST_STEP: f32 = 1.0 / 60.0;
/// Longest step one tick eases by, seconds: a stalled frame does not jump.
const EASE_MAX_STEP: f32 = 0.1;
/// Gap at which the eased view lands: radians turned, log zoom, and target
/// offset as a share of the eye distance (a tenth of a pixel on a large
/// stage).
const EASE_DONE: f32 = 1e-4;
/// Duration of the shortest flight home, ms.
const FLIGHT_MIN_MS: f64 = 300.0;
/// Flight time per unit of travel ([`flight_ms`]), ms.
const FLIGHT_MS_PER_TRAVEL: f64 = 350.0;
/// Duration of the longest flight home, ms.
const FLIGHT_MAX_MS: f64 = 1500.0;
/// A viewpoint's target sits at the bounds center's depth along its view
/// unless that is closer than this fraction of the radius.
const MIN_TARGET_DEPTH: f32 = 0.05;
/// How far a viewpoint's up may be from the level up of its view before it
/// counts as rolled.
const ROLL_TOLERANCE: f32 = 1e-3;

/// How the field of view and the zoom-1 distance follow the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lens {
	/// A fixed vertical field of view; the distance fits the bounds in the
	/// narrower one.
	Fit,
	/// A file's viewpoint: `fov` spans the narrower axis, and zoom 1 is
	/// `distance` from the target.
	Author {
		/// Field of view across the narrower axis, radians.
		fov:      f32,
		/// Eye distance at zoom 1.
		distance: f32,
	},
}

/// Where the camera is: angles around the target (in the turntable's frame,
/// whose Y is the orbit's axis), the target, the zoom and the turntable.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
	/// World from turntable space: identity (the axis is world Y), or the
	/// rotation taking Y to a rolled or vertical view's up.
	axis:   Quat,
	/// Rotation around the turntable axis (Y), radians; 0 looks from +Z.
	yaw:    f32,
	/// Elevation, radians; positive looks from above.
	pitch:  f32,
	/// The point looked at.
	target: Vec3,
	/// Distance divisor relative to the fitted distance (1 = fitted).
	zoom:   f32,
}

impl Pose {
	/// The home pose around `target`.
	const fn home(target: Vec3) -> Self {
		Self { axis: Quat::IDENTITY, yaw: HOME_YAW, pitch: HOME_PITCH, target, zoom: 1.0 }
	}

	/// Unit vector from the target toward the eye.
	fn direction(&self) -> Vec3 {
		let (sy, cy) = self.yaw.sin_cos();
		let (sp, cp) = self.pitch.sin_cos();
		Vec3::new(cp * sy, sp, cp * cy)
	}

	/// The eye's unit up vector: level (no roll), defined at the poles too.
	fn up(&self) -> Vec3 {
		let (sy, cy) = self.yaw.sin_cos();
		let (sp, cp) = self.pitch.sin_cos();
		Vec3::new(-sp * sy, cp, -sp * cy)
	}

	/// The pose `s` of the way from `self` to `to` (yaw the short way round,
	/// zoom in log space, the turntable along the shorter arc).
	fn lerp(&self, to: &Self, s: f32) -> Self {
		Self {
			axis:   self.axis.slerp(to.axis, s),
			yaw:    wrap(self.yaw + wrap(to.yaw - self.yaw) * s),
			pitch:  self.pitch + (to.pitch - self.pitch) * s,
			target: self.target.lerp(to.target, s),
			zoom:   (self.zoom.ln() + (to.zoom.ln() - self.zoom.ln()) * s).exp(),
		}
	}

	/// The eye's right, up and forward unit vectors in world space.
	fn basis(&self) -> (Vec3, Vec3, Vec3) {
		let forward = -(self.axis * self.direction());
		let up = self.axis * self.up();
		let right = forward.cross(up).normalize_or(Vec3::X);
		(right, up, forward)
	}

	/// The eye's rotation (−Z ahead, +Y up).
	fn rotation(&self) -> Quat {
		let (right, up, forward) = self.basis();
		Quat::from_mat3(&aiden_math::Mat3::from_cols(right, up, -forward)).normalize()
	}

	/// How far a flight from here to `to` goes ([`flight_ms`]): the angle
	/// between the views, plus the log of the zoom ratio and of the target's
	/// move against `radius`.
	fn travel(&self, to: &Self, radius: f32) -> f32 {
		let turn = self.rotation().angle_between(to.rotation());
		let zoom = (to.zoom / self.zoom).ln().abs();
		let shift = (self.target.distance(to.target) / radius).ln_1p();
		turn + zoom + shift
	}

	/// Whether the view from here is within [`EASE_DONE`] of the one from
	/// `to`, whose eye is `distance` from its target.
	fn near(&self, to: &Self, distance: f32) -> bool {
		self.rotation().angle_between(to.rotation()) < EASE_DONE
			&& (to.zoom / self.zoom).ln().abs() < EASE_DONE
			&& self.target.distance(to.target) < EASE_DONE * distance
	}
}

/// The share of the way still to go `elapsed` ms into a flight home of
/// `duration` ms ([`flight_ms`]); None once it has landed.
///
/// Eased in and out (smootherstep), it leaves and lands without a jolt.
/// Cameras flying home share it so every flight feels the same.
pub fn flight(elapsed: f64, duration: f64) -> Option<f32> {
	let t = elapsed.max(0.0) / duration.max(1.0);
	#[expect(clippy::cast_possible_truncation, reason = "a share in 0..1")]
	let t = t as f32;
	(t < 1.0).then_some(1.0 - t * t * t * (t * (t * 6.0 - 15.0) + 10.0))
}

/// How long a flight home covering `travel` lasts, ms.
///
/// `travel` is the radians the view turns plus the log of how far it moves
/// relative to where it is (the zoom ratio, or the distance against the
/// scene's size), so a hop takes 0.3 s and a flight back from far away up
/// to 1.5 s.
pub fn flight_ms(travel: f32) -> f64 {
	(FLIGHT_MIN_MS + FLIGHT_MS_PER_TRAVEL * f64::from(travel.max(0.0))).min(FLIGHT_MAX_MS)
}

/// `aspect` when it is a usable width over height, else 1.
fn sane(aspect: f32) -> f32 {
	if aspect.is_finite() && aspect > 0.0 {
		aspect
	} else {
		1.0
	}
}

/// The vertical field of view of a viewport of `aspect` whose narrower axis
/// spans `fov` (VRML `fieldOfView`, §6.53).
pub fn vertical_fov(fov: f32, aspect: f32) -> f32 {
	if aspect >= 1.0 {
		fov
	} else {
		2.0 * ((fov * 0.5).tan() / aspect).atan()
	}
}

/// The pose looking from `eye` along `forward` with `up` (missing or along
/// the view: level), orbiting a target `depth` ahead, on the turntable it
/// needs: world Y for a level view within the pitch limit, else the view's
/// own up, about which it is level. None when degenerate.
fn orient(eye: Vec3, forward: Vec3, up: Vec3, depth: f32) -> Option<Pose> {
	let direction = forward.normalize_or_zero();
	if !eye.is_finite() || direction == Vec3::ZERO || !(depth > 0.0 && depth.is_finite()) {
		return None;
	}
	let back = -direction;
	let up = if up.is_finite() {
		(up - direction * up.dot(direction)).normalize_or_zero()
	} else {
		Vec3::ZERO
	};
	let target = eye + direction * depth;
	let level = Pose {
		axis: Quat::IDENTITY,
		yaw: back.x.atan2(back.z),
		pitch: back.y.clamp(-1.0, 1.0).asin(),
		target,
		zoom: 1.0,
	};
	let rolled = up != Vec3::ZERO
		&& (level.pitch.abs() > PITCH_LIMIT || level.up().distance(up) > ROLL_TOLERANCE);
	let pose = if rolled {
		// In the frame whose Y is the view's up the view is level.
		let axis = Quat::from_rotation_arc(Vec3::Y, up);
		let back = axis.inverse() * back;
		let (yaw, pitch) = (back.x.atan2(back.z), back.y.clamp(-1.0, 1.0).asin());
		Pose { axis, yaw, pitch, ..level }
	} else {
		Pose { pitch: level.pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT), ..level }
	};
	target.is_finite().then_some(pose)
}

/// An elastic orbit's pitch for the drag's unbanded pitch `raw`: itself
/// within the resting range, past it a rubber band that resists more the
/// farther it is pulled and never reaches [`POLE_BAND`] beyond.
fn pole_band(raw: f32) -> f32 {
	let over = raw.abs() - ELASTIC_LIMIT;
	if over <= 0.0 || !over.is_finite() {
		return raw.clamp(-ELASTIC_LIMIT, ELASTIC_LIMIT);
	}
	// Half the finger's travel at first, flattening toward the band.
	let band = POLE_BAND * over / (over + 2.0 * POLE_BAND);
	raw.signum() * (ELASTIC_LIMIT + band)
}

/// `angle` in −π..=π.
fn wrap(angle: f32) -> f32 {
	let a = (angle + PI).rem_euclid(TAU) - PI;
	if a.is_finite() { a } else { 0.0 }
}

/// A fling in progress.
#[derive(Clone, Copy, Debug)]
struct Spin {
	/// Current drag-equivalent velocity, px/s.
	velocity: Vec2,
	/// Clock of the last step, ms.
	last:     f64,
}

/// A flight home in progress.
#[derive(Clone, Copy, Debug)]
struct Flight {
	/// The pose it left from.
	from:     Pose,
	/// Clock at departure, ms.
	start:    f64,
	/// How long it takes, ms ([`flight_ms`]).
	duration: f64,
}

/// A turntable camera around a target, framing a model's bounds.
///
/// Input moves where it is headed and the view eases there, a drag flings
/// on, flights home take as long as the way is far. The kit's model stage
/// owns one per viewer, feeds it pointer input and ticks it every frame.
#[derive(Clone, Debug)]
pub struct Orbit {
	/// Where input put the camera: the view eases toward it.
	pose:    Pose,
	/// The view drawn now.
	shown:   Pose,
	/// Clock of the last tick that eased, ms; None at rest.
	last:    Option<f64>,
	/// The pose [`Orbit::frame`] set.
	home:    Pose,
	/// Center of the framed bounds (for the depth range).
	center:  Vec3,
	/// Radius of the framed bounds (positive).
	radius:  f32,
	/// Field of view and home distance.
	lens:    Lens,
	/// Moved by the user since home.
	touched: bool,
	/// A fling in progress.
	spin:    Option<Spin>,
	/// A flight home in progress.
	flight:  Option<Flight>,
	/// Near and far planes the scene asks for (VRML `NavigationInfo`), in
	/// place of the bounds' depth range.
	depth:   Depth,
	/// Drags rubber-band at the poles ([`Orbit::set_elastic`]).
	elastic: bool,
	/// A drag's pitch before the rubber band (elastic orbits, while a drag
	/// stretches it).
	raw:     Option<f32>,
}

/// Clip planes a scene sets in place of the ones fitted to the bounds
/// ([`Orbit::set_depth`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Depth {
	/// The near plane's distance from the eye.
	pub near: Option<f32>,
	/// The far plane's distance from the eye.
	pub far:  Option<f32>,
}

impl Depth {
	/// The near and far planes for an eye `depth` along the view from the
	/// center of bounds of `radius`: these planes where set, else the
	/// bounds' range (2 radii either side, the near plane in front of the
	/// eye), the far plane always past the near one.
	pub fn planes(self, depth: f32, radius: f32) -> (f32, f32) {
		let fitted = (depth - 2.0 * radius).max(radius * 1e-3);
		let near = self
			.near
			.filter(|n| *n > 0.0 && n.is_finite())
			.unwrap_or(fitted);
		let far = self
			.far
			.filter(|f| *f > 0.0 && f.is_finite())
			.unwrap_or_else(|| (depth + 2.0 * radius).max(fitted + radius));
		(near, far.max(near * (1.0 + 1e-3)))
	}
}

/// The transforms one frame draws with, from [`Orbit::matrices`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrices {
	/// Object → eye space (rigid): lighting is computed there.
	pub view: Mat4,
	/// Object → clip space (z in 0..=1).
	pub clip: Mat4,
}

impl Default for Orbit {
	fn default() -> Self {
		Self::new()
	}
}

impl Orbit {
	/// A camera at home around the unit sphere at the origin, before any
	/// model is framed.
	pub const fn new() -> Self {
		let home = Pose::home(Vec3::ZERO);
		Self {
			pose: home,
			shown: home,
			last: None,
			home,
			center: Vec3::ZERO,
			radius: 1.0,
			lens: Lens::Fit,
			touched: false,
			spin: None,
			flight: None,
			depth: Depth { near: None, far: None },
			elastic: false,
			raw: None,
		}
	}

	/// Makes drags rubber-band at the poles (a touch screen's orbit): the
	/// pitch rests within 80° and a drag stretches it toward the pole with
	/// growing resistance, springing back on release ([`Orbit::release`]).
	/// Off at first: the pitch stops at [`PITCH_LIMIT`].
	pub const fn set_elastic(&mut self, on: bool) {
		self.elastic = on;
	}

	/// Sets the clip planes the scene asks for (None: fitted to the bounds).
	pub const fn set_depth(&mut self, depth: Depth) {
		self.depth = depth;
	}

	/// The eye and its rotation (−Z ahead, +Y up) drawn now, for a viewport
	/// of `aspect`.
	pub fn eye(&self, aspect: f32) -> (Vec3, Quat) {
		let (_, _, forward) = self.shown.basis();
		let eye = self.shown.target - forward * self.distance(&self.shown, sane(aspect));
		(eye, self.shown.rotation())
	}

	/// Shows the view from `eye` turned by `rotation` (−Z ahead, +Y up) in a
	/// viewport of `aspect`, orbiting a target as far ahead as the current
	/// one; a view rolled off the turntable's up turns the turntable about
	/// it. Shows it at once, ending any easing, fling or flight; touched
	/// unless that is home.
	pub fn place(&mut self, eye: Vec3, rotation: Quat, aspect: f32) {
		let aspect = sane(aspect);
		let depth = self.distance(&self.pose, aspect);
		let (forward, up) = (rotation * Vec3::NEG_Z, rotation * Vec3::Y);
		let Some(pose) = orient(eye, forward, up, depth) else {
			return;
		};
		self.pose = Pose { zoom: self.pose.zoom, ..pose };
		self.shown = self.pose;
		self.spin = None;
		self.flight = None;
		self.touched = self.pose != self.home;
	}

	/// Moves the camera rigidly by `delta` (its rotation and translation;
	/// scale is ignored), the view drawn and a flight's start too: the frame
	/// it was placed in moved (an animated VRML viewpoint carries the view
	/// along).
	pub fn carry(&mut self, delta: Mat4) {
		let (_, rotation, translation) = delta.to_scale_rotation_translation();
		if !(rotation.is_finite() && translation.is_finite()) {
			return;
		}
		let rotation = rotation.normalize();
		let flight = self.flight.as_mut().map(|f| &mut f.from);
		for pose in [&mut self.pose, &mut self.shown].into_iter().chain(flight) {
			pose.target = rotation * pose.target + translation;
			pose.axis = (rotation * pose.axis).normalize();
		}
	}

	/// Frames `bounds` as the home pose: the file's `viewpoint` when it has
	/// one (eye at its position, looking along its direction with its up,
	/// its field of view across the narrower viewport axis, orbiting a target
	/// on its view ray at the bounds center's depth; a rolled or vertical one
	/// turns the turntable about its up), else a ¾ view (yaw 35°, pitch 25°,
	/// from above-front-right, about world Y) fitting the bounds. Untouched:
	/// jumps there (a streamed model stays framed as it grows). Touched: only
	/// home changes. Degenerate bounds (a single point) frame a unit sphere
	/// around it.
	pub fn frame(&mut self, bounds: Bounds, viewpoint: Option<&Viewpoint>) {
		let center = bounds.center();
		let center = if center.is_finite() {
			center
		} else {
			Vec3::ZERO
		};
		let radius = bounds.radius();
		self.center = center;
		self.radius = if radius.is_finite() && radius > 0.0 {
			radius
		} else {
			1.0
		};
		(self.home, self.lens) = match viewpoint.and_then(|v| self.author(v)) {
			Some(author) => author,
			None => (Pose::home(center), Lens::Fit),
		};
		if !self.touched && self.flight.is_none() {
			self.pose = self.home;
			self.shown = self.home;
		}
	}

	/// The home pose and lens reproducing `viewpoint` around
	/// the framed bounds; None when it is degenerate. A level viewpoint (its
	/// up the level up of its view, within the pitch limit) orbits world Y;
	/// a rolled or vertical one orbits its own up, where its view is level.
	/// An up that is missing or along the view counts as level.
	fn author(&self, viewpoint: &Viewpoint) -> Option<(Pose, Lens)> {
		let position = viewpoint.position;
		let direction = viewpoint.direction.normalize_or_zero();
		if !position.is_finite() || direction == Vec3::ZERO {
			return None;
		}
		let fov = viewpoint.fov;
		let fov = if fov > 0.0 && fov < PI {
			fov
		} else {
			std::f32::consts::FRAC_PI_4
		};
		let to_center = self.center - position;
		let depth = to_center.dot(direction);
		let depth = if depth > MIN_TARGET_DEPTH * self.radius {
			depth
		} else {
			to_center.length()
		};
		let depth = if depth.is_finite() && depth > 0.0 {
			depth
		} else {
			self.radius
		};
		let pose = orient(position, direction, viewpoint.up, depth)?;
		Some((pose, Lens::Author { fov, distance: depth }))
	}

	/// Whether the user moved the camera since it was last home; the stage
	/// offers a reset while it is.
	pub const fn touched(&self) -> bool {
		self.touched
	}

	/// Orbits by a drag of `delta` CSS px: right turns the model right
	/// (around the turntable axis), down tilts its top toward the viewer;
	/// pitch stops short of the poles.
	pub fn rotate(&mut self, delta: Vec2) {
		if delta.is_finite() {
			self.grab();
			if self.elastic {
				self.stretch(delta);
			} else {
				self.turn(delta);
			}
			self.touched = true;
		}
	}

	/// An elastic orbit's drag step: yaw follows, pitch follows within the
	/// resting range and with resistance past it.
	fn stretch(&mut self, delta: Vec2) {
		self.pose.yaw = wrap(self.pose.yaw - delta.x * RADIANS_PER_PX);
		let raw = self.raw.unwrap_or(self.pose.pitch) + delta.y * RADIANS_PER_PX;
		self.raw = Some(raw);
		self.pose.pitch = pole_band(raw);
	}

	/// A drag let go (or lost): an elastic orbit's pitch springs back within
	/// its resting range (the view eases there).
	pub fn release(&mut self) {
		if self.raw.take().is_some() {
			self.pose.pitch = self.pose.pitch.clamp(-ELASTIC_LIMIT, ELASTIC_LIMIT);
		}
	}

	/// Turns where the camera is headed by `delta` (finite) px, without
	/// touching the motion state.
	fn turn(&mut self, delta: Vec2) {
		self.pose.yaw = wrap(self.pose.yaw - delta.x * RADIANS_PER_PX);
		let limit = if self.elastic {
			ELASTIC_LIMIT
		} else {
			PITCH_LIMIT
		};
		self.pose.pitch = (self.pose.pitch + delta.y * RADIANS_PER_PX).clamp(-limit, limit);
	}

	/// Ends a flight home where the view is: input takes over from there.
	const fn grab(&mut self) {
		if self.flight.take().is_some() {
			self.pose = self.shown;
		}
	}

	/// Pans by a drag of `delta` px in a `view`-px viewport: the target moves
	/// in the eye's plane so the model follows the pointer at the target's
	/// depth.
	pub fn pan(&mut self, delta: Vec2, view: Vec2) {
		let (w, h) = (view.x, view.y);
		if !(delta.is_finite() && w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
			return;
		}
		self.grab();
		let distance = self.distance(&self.pose, w / h);
		let per_px = 2.0 * distance * (self.fovy(w / h) * 0.5).tan() / h;
		let (right, up, _) = self.pose.basis();
		self.pose.target += (up * delta.y - right * delta.x) * per_px;
		self.touched = true;
	}

	/// Zooms by `factor` (> 1 closer), within 0.1..=50 times the fitted
	/// distance.
	pub fn zoom(&mut self, factor: f32) {
		if !(factor > 0.0 && factor.is_finite()) {
			return;
		}
		self.grab();
		self.pose.zoom = (self.pose.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
		self.touched = true;
	}

	/// Keeps orbiting after a drag released at `velocity` px/s at `now` ms,
	/// decaying exponentially; a slow release just stops.
	pub fn fling(&mut self, velocity: Vec2, now: f64) {
		self.grab();
		self.release();
		self.spin = (velocity.is_finite() && velocity.length() >= FLING_START)
			.then_some(Spin { velocity, last: now });
		if self.spin.is_some() {
			self.touched = true;
		}
	}

	/// Returns home: a flight from the view drawn now, starting at `now` ms
	/// and taking longer the farther it goes ([`flight_ms`]), or a jump when
	/// `instant`. Untouched once there.
	pub fn home(&mut self, now: f64, instant: bool) {
		self.spin = None;
		let from = self.shown;
		self.pose = self.home;
		if instant || from == self.home {
			self.shown = self.home;
			self.flight = None;
			self.touched = false;
		} else {
			let duration = flight_ms(from.travel(&self.home, self.radius));
			self.flight = Some(Flight { from, start: now, duration });
		}
	}

	/// Ends a fling or flight where the view is (a new drag grabbed the
	/// model); the view still eases to where earlier input put the camera.
	pub const fn stop(&mut self) {
		self.spin = None;
		self.raw = None;
		self.grab();
	}

	/// Ends the motion at once: the view jumps to where input put the
	/// camera, a flight lands.
	pub const fn settle(&mut self) {
		if self.flight.take().is_some() {
			self.touched = false;
		}
		self.shown = self.pose;
		self.last = None;
	}

	/// Advances to `now` ms: a flight home, a fling, and the view easing to
	/// where input put the camera; true while anything still moves (the
	/// stage keeps requesting frames).
	pub fn tick(&mut self, now: f64) -> bool {
		#[expect(clippy::cast_possible_truncation, reason = "seconds within a frame")]
		let dt = self.last.map_or(EASE_FIRST_STEP, |last| {
			(((now - last) / 1000.0) as f32).clamp(0.0, EASE_MAX_STEP)
		});
		self.last = Some(now);
		if let Some(trip) = self.flight {
			// A reframe mid-flight retargets it.
			self.pose = self.home;
			let Some(remaining) = flight(now - trip.start, trip.duration) else {
				self.shown = self.home;
				self.flight = None;
				self.touched = false;
				self.last = None;
				return false;
			};
			self.shown = trip.from.lerp(&self.home, 1.0 - remaining);
			return true;
		}
		let mut moving = false;
		if let Some(spin) = &mut self.spin {
			#[expect(clippy::cast_possible_truncation, reason = "seconds within a frame")]
			let dt = ((now - spin.last) / 1000.0).max(0.0) as f32;
			spin.last = now;
			let decay = (-dt / FLING_TAU).exp();
			let travel = spin.velocity * FLING_TAU * (1.0 - decay);
			spin.velocity *= decay;
			let stopped = spin.velocity.length() < FLING_STOP;
			self.turn(travel);
			if stopped {
				self.spin = None;
			} else {
				moving = true;
			}
		}
		if self.shown != self.pose {
			let distance = self.distance(&self.pose, 1.0);
			self.shown = self.shown.lerp(&self.pose, 1.0 - (-dt / EASE_TAU).exp());
			if self.shown.near(&self.pose, distance) {
				self.shown = self.pose;
			} else {
				moving = true;
			}
		}
		if !moving {
			self.last = None;
		}
		moving
	}

	/// View (object → eye, rigid) and clip (object → clip) matrices of the
	/// view drawn now, for a viewport of `aspect` (w / h): the fit distance
	/// uses the narrower field of view (a viewpoint's field of view spans the
	/// narrower axis), so the model stays framed through resizes. The depth
	/// range follows the bounds, so zooming inside the model still works.
	pub fn matrices(&self, aspect: f32) -> Matrices {
		let aspect = sane(aspect);
		let distance = self.distance(&self.shown, aspect);
		let (_, up, forward) = self.shown.basis();
		let eye = self.shown.target - forward * distance;
		let view = look_at_mat4(eye, self.shown.target, up);
		let depth = (self.center - eye).dot(forward);
		let (near, far) = self.depth.planes(depth, self.radius);
		let clip = perspective(self.fovy(aspect), aspect, near, far) * view;
		Matrices { view, clip }
	}

	/// Vertical field of view for a viewport of `aspect`.
	fn fovy(&self, aspect: f32) -> f32 {
		match self.lens {
			Lens::Fit => FOVY,
			Lens::Author { fov, .. } => vertical_fov(fov, aspect),
		}
	}

	/// Eye distance from the target of `pose` for a viewport of `aspect`.
	fn distance(&self, pose: &Pose, aspect: f32) -> f32 {
		self.base_distance(aspect) / pose.zoom
	}

	/// Eye distance from the target at zoom 1 for a viewport of `aspect`.
	fn base_distance(&self, aspect: f32) -> f32 {
		match self.lens {
			Lens::Fit => {
				let vertical = FOVY * 0.5;
				let horizontal = ((FOVY * 0.5).tan() * aspect).atan();
				let half = vertical.min(horizontal);
				self.radius * FIT_MARGIN / half.sin()
			},
			Lens::Author { distance, .. } => distance,
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_math::Vec4;

	use super::*;

	fn bounds() -> Bounds {
		Bounds { min: Vec3::new(-1.0, -2.0, -0.5), max: Vec3::new(3.0, 1.0, 4.0) }
	}

	fn corners(b: Bounds) -> impl Iterator<Item = Vec3> {
		(0..8).map(move |i| {
			Vec3::new(
				if i & 1 == 0 { b.min[0] } else { b.max[0] },
				if i & 2 == 0 { b.min[1] } else { b.max[1] },
				if i & 4 == 0 { b.min[2] } else { b.max[2] },
			)
		})
	}

	/// `p` in normalized device coordinates.
	fn ndc(clip: Mat4, p: Vec3) -> Vec3 {
		let c: Vec4 = clip * p.extend(1.0);
		assert!(c.w > 0.0, "{p} behind the eye");
		c.truncate() / c.w
	}

	/// `p` in viewport px (y down).
	fn px(clip: Mat4, p: Vec3, view: Vec2) -> Vec2 {
		let n = ndc(clip, p);
		Vec2::new(f32::midpoint(n.x, 1.0) * view[0], f32::midpoint(1.0, -n.y) * view[1])
	}

	fn inside(clip: Mat4, b: Bounds) {
		for p in corners(b) {
			let n = ndc(clip, p);
			assert!(n.x.abs() <= 1.0 && n.y.abs() <= 1.0, "{p} at {n}");
			assert!((0.0..=1.0).contains(&n.z), "{p} depth {n}");
		}
	}

	#[test]
	fn frame_keeps_bounds_in_clip_volume() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		for aspect in [0.5, 1.0, 2.0] {
			inside(orbit.matrices(aspect).clip, bounds());
		}
		// From any angle.
		orbit.rotate(Vec2::new(300.0, -100.0));
		orbit.settle();
		for aspect in [0.5, 1.0, 2.0] {
			inside(orbit.matrices(aspect).clip, bounds());
		}
	}

	#[test]
	fn frame_follows_until_touched() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		assert_eq!(orbit.pose.target, bounds().center());
		orbit.zoom(2.0);
		assert!(orbit.touched());
		let before = orbit.pose;
		orbit.frame(Bounds { min: Vec3::splat(10.0), max: Vec3::splat(12.0) }, None);
		assert_eq!(orbit.pose, before, "a touched camera stays");
		assert_eq!(orbit.home.target, Vec3::splat(11.0));
	}

	#[test]
	fn rotate_moves_the_eye_not_the_target() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		let target = orbit.pose.target;
		let before = orbit.matrices(1.0);
		orbit.rotate(Vec2::new(40.0, 25.0));
		orbit.settle();
		assert!(orbit.touched());
		assert_eq!(orbit.pose.target, target);
		assert_ne!(orbit.matrices(1.0).view, before.view);
		// The target stays at the center of the view.
		let c = ndc(orbit.matrices(1.0).clip, target);
		assert!(c.x.abs() < 1e-5 && c.y.abs() < 1e-5);
		orbit.rotate(Vec2::new(0.0, 1e6));
		assert_eq!(orbit.pose.pitch, PITCH_LIMIT);
		orbit.rotate(Vec2::new(0.0, -1e6));
		assert_eq!(orbit.pose.pitch, -PITCH_LIMIT);
		assert!(orbit.matrices(1.0).clip.is_finite());
		orbit.rotate(Vec2::new(f32::NAN, 0.0));
		assert!(orbit.pose.yaw.is_finite());
	}

	#[test]
	fn an_elastic_orbit_stretches_toward_the_pole_and_springs_back() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		orbit.set_elastic(true);
		// Pulled far toward the pole it stretches, short of the band.
		orbit.rotate(Vec2::new(0.0, 1e4));
		let stretched = orbit.pose.pitch;
		assert!(stretched > ELASTIC_LIMIT && stretched < ELASTIC_LIMIT + POLE_BAND);
		// Farther pulls resist more.
		orbit.rotate(Vec2::new(0.0, 1e4));
		assert!(orbit.pose.pitch > stretched && orbit.pose.pitch < ELASTIC_LIMIT + POLE_BAND);
		// Let go, it heads back to the resting range.
		orbit.fling(Vec2::new(0.0, 0.0), 0.0);
		assert_eq!(orbit.pose.pitch, ELASTIC_LIMIT);
		// Within the range a drag follows the finger exactly.
		orbit.rotate(Vec2::new(0.0, -100.0));
		assert!((orbit.pose.pitch - (ELASTIC_LIMIT - 100.0 * RADIANS_PER_PX)).abs() < 1e-5);
		orbit.release();
		// The other pole alike.
		let south = pole_band(-2.0);
		assert!(south < -ELASTIC_LIMIT && south > -(ELASTIC_LIMIT + POLE_BAND));
	}

	#[test]
	fn pan_moves_in_the_view_plane_with_the_pointer() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		orbit.rotate(Vec2::new(30.0, 10.0));
		orbit.settle();
		let view = Vec2::new(800.0, 500.0);
		let before = orbit.matrices(view[0] / view[1]);
		let target = orbit.pose.target;
		let (_, _, forward) = orbit.pose.basis();
		orbit.pan(Vec2::new(50.0, -20.0), view);
		orbit.settle();
		let moved = orbit.pose.target - target;
		assert!(moved.length() > 0.0);
		assert!(moved.dot(forward).abs() < 1e-5 * moved.length());
		// The point at the old target follows the pointer.
		let after = orbit.matrices(view[0] / view[1]);
		let shift = px(after.clip, target, view) - px(before.clip, target, view);
		assert!((shift - Vec2::new(50.0, -20.0)).length() < 0.05, "{shift}");
		orbit.pan(Vec2::new(1.0, 1.0), Vec2::new(0.0, 100.0));
		assert!(orbit.pose.target.is_finite());
	}

	#[test]
	fn zoom_clamps() {
		let mut orbit = Orbit::new();
		orbit.zoom(2.0);
		assert_eq!(orbit.pose.zoom, 2.0);
		orbit.zoom(1e9);
		assert_eq!(orbit.pose.zoom, ZOOM_RANGE.1);
		orbit.zoom(1e-12);
		assert_eq!(orbit.pose.zoom, ZOOM_RANGE.0);
		for bad in [0.0, -2.0, f32::NAN, f32::INFINITY] {
			orbit.zoom(bad);
			assert_eq!(orbit.pose.zoom, ZOOM_RANGE.0);
		}
		// Zoomed all the way in, the near plane stays in front of the eye.
		orbit.frame(bounds(), None);
		orbit.zoom(1e9);
		assert!(orbit.matrices(1.0).clip.is_finite());
	}

	#[test]
	fn fling_decays_to_a_stop() {
		let mut orbit = Orbit::new();
		orbit.fling(Vec2::new(2000.0, 0.0), 0.0);
		let yaw = orbit.pose.yaw;
		let mut now = 0.0;
		let mut frames = 0;
		while orbit.tick(now) {
			now += 16.0;
			frames += 1;
			assert!(frames < 1000, "never stopped");
		}
		assert!(frames > 10);
		assert_ne!(orbit.pose.yaw, yaw);
		assert!(!orbit.tick(now + 16.0));
		// Spin travel ≈ v·τ px.
		let turned = wrap(yaw - orbit.pose.yaw);
		let expected = (2000.0 * FLING_TAU * RADIANS_PER_PX) % TAU;
		assert!((wrap(turned - expected)).abs() < 0.1, "{turned} vs {expected}");
		// A slow release does not spin.
		orbit.fling(Vec2::new(10.0, 0.0), now);
		assert!(!orbit.tick(now + 16.0));
		// Stop ends a fling.
		orbit.fling(Vec2::new(2000.0, 0.0), now);
		orbit.stop();
		assert!(!orbit.tick(now + 16.0));
	}

	/// Ticks `orbit` at 60 Hz from `start` ms until it rests; the clock then.
	fn rest(orbit: &mut Orbit, start: f64) -> f64 {
		let mut now = start;
		while orbit.tick(now) {
			now += 16.0;
			assert!(now - start < 5000.0, "never came to rest");
		}
		now
	}

	#[test]
	fn input_eases_the_view_there() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		let start = orbit.eye(1.0).0;
		orbit.rotate(Vec2::new(150.0, 40.0));
		orbit.pan(Vec2::new(30.0, -10.0), Vec2::new(600.0, 400.0));
		orbit.zoom(1.5);
		let mut goal = orbit.clone();
		goal.settle();
		let end = goal.eye(1.0).0;
		// Nothing moves before a frame; then every frame closes in, without
		// passing the goal.
		assert_eq!(orbit.eye(1.0).0, start);
		let mut gap = start.distance(end);
		let mut now = 0.0;
		while orbit.tick(now) {
			let left = orbit.eye(1.0).0.distance(end);
			assert!(left < gap, "{left} after {gap}");
			gap = left;
			now += 16.0;
			assert!(now < 2000.0, "never landed");
		}
		assert!(now > 100.0, "glided for {now} ms");
		assert_eq!(orbit.matrices(1.0), goal.matrices(1.0));
		// A stalled frame does not jump all the way.
		orbit.rotate(Vec2::new(300.0, 0.0));
		orbit.tick(now);
		orbit.tick(now + 10_000.0);
		assert_ne!(orbit.shown, orbit.pose);
	}

	#[test]
	fn home_flight_lands_after_a_time_that_grows_with_the_way() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		let home = orbit.home;
		// A small turn flies home quickly.
		orbit.rotate(Vec2::new(60.0, 0.0));
		orbit.settle();
		orbit.home(1000.0, false);
		let short = rest(&mut orbit, 1000.0) - 1000.0;
		// Far away: turned, panned and zoomed in, the flight takes longer,
		// up to the cap.
		orbit.rotate(Vec2::new(500.0, 80.0));
		orbit.pan(Vec2::new(100.0, 40.0), Vec2::new(600.0, 400.0));
		orbit.zoom(8.0);
		orbit.settle();
		assert!(orbit.touched());
		orbit.home(1000.0, false);
		assert!(orbit.tick(1000.0));
		assert!(orbit.touched(), "touched until it lands");
		let long = rest(&mut orbit, 1000.0) - 1000.0;
		assert!(short >= FLIGHT_MIN_MS - 16.0 && short < long, "{short} vs {long} ms");
		assert!(long <= FLIGHT_MAX_MS + 16.0, "landed after {long} ms");
		assert_eq!((orbit.pose, orbit.shown), (home, home));
		assert!(!orbit.touched());
		// Mid-flight the view is between, and a reframe retargets the flight.
		orbit.rotate(Vec2::new(200.0, 0.0));
		orbit.settle();
		orbit.home(0.0, false);
		orbit.tick(100.0);
		assert_ne!(orbit.shown, orbit.home);
		orbit.frame(Bounds { min: Vec3::splat(5.0), max: Vec3::splat(7.0) }, None);
		rest(&mut orbit, 116.0);
		assert_eq!(orbit.shown.target, Vec3::splat(6.0));
		// Instant.
		orbit.zoom(3.0);
		orbit.settle();
		orbit.home(0.0, true);
		assert!(!orbit.touched());
		assert_eq!(orbit.shown, orbit.home);
		assert!(!orbit.tick(1.0));
	}

	#[test]
	fn input_during_a_flight_takes_over_where_the_view_is() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		orbit.rotate(Vec2::new(400.0, 60.0));
		orbit.settle();
		orbit.home(0.0, false);
		orbit.tick(0.0);
		orbit.tick(150.0);
		let caught = orbit.eye(1.0).0;
		// Grabbed: the view stays where the flight had it, not home.
		orbit.stop();
		rest(&mut orbit, 166.0);
		assert!(orbit.eye(1.0).0.distance(caught) < 1e-4);
		assert!(orbit.touched());
		// A zoom mid-flight starts from there too.
		orbit.home(1000.0, false);
		orbit.tick(1000.0);
		orbit.tick(1100.0);
		let (_, _, forward) = orbit.shown.basis();
		orbit.zoom(1.0001);
		rest(&mut orbit, 1116.0);
		let (_, _, after) = orbit.shown.basis();
		assert!(after.distance(forward) < 1e-3, "kept the mid-flight direction");
		assert_ne!(orbit.shown, orbit.home);
	}

	#[test]
	fn flights_ease_in_and_out_and_scale_with_travel() {
		assert_eq!(flight(0.0, 800.0), Some(1.0));
		assert_eq!(flight(800.0, 800.0), None);
		assert_eq!(flight(400.0, 800.0), Some(0.5));
		// Slow at both ends, fastest midway.
		let speed = |t: f64| flight(t, 800.0).unwrap() - flight(t + 8.0, 800.0).unwrap();
		assert!(speed(0.0) < 1e-3 && speed(784.0) < 1e-3 && speed(396.0) > 0.01);
		assert_eq!(flight_ms(0.0), FLIGHT_MIN_MS);
		assert!(flight_ms(1.0) > flight_ms(0.5));
		assert_eq!(flight_ms(100.0), FLIGHT_MAX_MS);
		for bad in [f32::NAN, -1.0] {
			assert_eq!(flight_ms(bad), FLIGHT_MIN_MS);
		}
		assert_eq!(flight_ms(f32::INFINITY), FLIGHT_MAX_MS);
	}

	#[test]
	fn degenerate_bounds_give_finite_matrices() {
		let mut orbit = Orbit::new();
		for b in [
			Bounds { min: Vec3::new(1.0, 2.0, 3.0), max: Vec3::new(1.0, 2.0, 3.0) },
			Bounds { min: Vec3::NAN, max: Vec3::NAN },
			Bounds { min: Vec3::ZERO, max: Vec3::new(0.0, 0.0, 1e-30) },
		] {
			orbit.frame(b, None);
			for aspect in [0.0, -1.0, f32::NAN, 0.5, 1.0, 3.0] {
				let m = orbit.matrices(aspect);
				assert!(m.view.is_finite() && m.clip.is_finite(), "{b:?} at {aspect}");
			}
		}
		let m = Orbit::new().matrices(1.0);
		assert!(m.clip.is_finite());
		// Degenerate viewpoints too.
		for v in [
			Viewpoint {
				position: Vec3::ZERO,
				direction: Vec3::ZERO,
				up: Vec3::ZERO,
				fov: 0.0,
				ortho: None,
				..Viewpoint::default()
			},
			Viewpoint {
				position: Vec3::NAN,
				direction: Vec3::new(0.0, 0.0, -1.0),
				up: Vec3::ZERO,
				fov: 1.0,
				ortho: None,
				..Viewpoint::default()
			},
			Viewpoint {
				position: Vec3::new(1.0, 2.0, 3.0),
				direction: Vec3::Y,
				up: Vec3::ZERO,
				fov: 9.0,
				ortho: None,
				..Viewpoint::default()
			},
			Viewpoint {
				position: Vec3::new(1.0, 2.0, 3.0),
				direction: Vec3::new(0.0, 0.0, -1.0),
				up: Vec3::ZERO,
				fov: 1.0,
				ortho: None,
				..Viewpoint::default()
			},
		] {
			for b in
				[bounds(), Bounds { min: Vec3::new(1.0, 2.0, 3.0), max: Vec3::new(1.0, 2.0, 3.0) }]
			{
				orbit.frame(b, Some(&v));
				for aspect in [0.0, f32::NAN, 0.5, 2.0] {
					let m = orbit.matrices(aspect);
					assert!(m.view.is_finite() && m.clip.is_finite(), "{v:?} {b:?} at {aspect}");
				}
			}
		}
	}

	/// A viewpoint looking down at the bounds from the front-left, rolled
	/// out (up has no sideways component).
	fn viewpoint() -> Viewpoint {
		let direction = Vec3::new(0.4, -0.3, -1.0).normalize();
		let right = direction.cross(Vec3::Y).normalize();
		Viewpoint {
			position: Vec3::new(-1.0, 3.0, 9.0),
			direction,
			up: right.cross(direction),
			fov: 0.6,
			ortho: None,
			..Viewpoint::default()
		}
	}

	#[test]
	fn frame_reproduces_a_viewpoint() {
		let v = viewpoint();
		let (position, direction, up) = (v.position, v.direction, v.up);
		let right = direction.cross(up);
		let half = (v.fov * 0.5).tan();
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), Some(&v));
		assert!(!orbit.touched());
		for aspect in [0.5, 2.0] {
			let m = orbit.matrices(aspect);
			// The eye is at the viewpoint: its position is the view origin.
			assert!(m.view.transform_point3(position).length() < 1e-4);
			for d in [1.0, 6.0, 40.0] {
				let center = ndc(m.clip, position + direction * d);
				assert!(center.x.abs() < 1e-4 && center.y.abs() < 1e-4, "{center} at {aspect}");
				// The field of view spans the narrower axis.
				if aspect < 1.0 {
					let edge = ndc(m.clip, position + (direction + right * half) * d);
					assert!((edge.x - 1.0).abs() < 1e-4 && edge.y.abs() < 1e-4, "{edge}");
				} else {
					let edge = ndc(m.clip, position + (direction + up * half) * d);
					assert!((edge.y - 1.0).abs() < 1e-4 && edge.x.abs() < 1e-4, "{edge}");
				}
			}
		}
		// The target is on the view ray at the bounds center's depth.
		let center = bounds().center();
		let depth = (center - position).dot(direction);
		assert!((orbit.pose.target - (position + direction * depth)).length() < 1e-4);
		// Orbiting turns around that target; home comes back to the viewpoint.
		orbit.rotate(Vec2::new(120.0, 40.0));
		orbit.zoom(2.0);
		orbit.settle();
		assert_eq!(orbit.pose.target, orbit.home.target);
		assert!(orbit.matrices(1.0).view.transform_point3(position).length() > 0.1);
		orbit.home(0.0, true);
		assert!(orbit.matrices(1.0).view.transform_point3(position).length() < 1e-4);
		// Without the viewpoint: the fitted ¾ view again.
		orbit.frame(bounds(), None);
		assert_eq!(orbit.pose, Pose::home(center));
	}

	/// Asserts `orbit` shows viewpoint `v` exactly: its eye at the view
	/// origin, its direction ahead, its up up, its field of view across the
	/// narrower axis, in portrait and landscape.
	#[track_caller]
	fn shows(orbit: &Orbit, v: &Viewpoint) {
		let (position, direction, up) = (v.position, v.direction, v.up);
		let right = direction.cross(up);
		let half = (v.fov * 0.5).tan();
		for aspect in [0.5, 2.0] {
			let m = orbit.matrices(aspect);
			assert!(m.view.transform_point3(position).length() < 1e-4);
			assert!((m.view.transform_vector3(up) - Vec3::Y).length() < 1e-4, "up at {aspect}");
			assert!((m.view.transform_vector3(direction) - Vec3::NEG_Z).length() < 1e-4);
			let d = 5.0;
			if aspect < 1.0 {
				let edge = ndc(m.clip, position + (direction + right * half) * d);
				assert!((edge.x - 1.0).abs() < 1e-4 && edge.y.abs() < 1e-4, "{edge}");
			} else {
				let edge = ndc(m.clip, position + (direction + up * half) * d);
				assert!((edge.y - 1.0).abs() < 1e-4 && edge.x.abs() < 1e-4, "{edge}");
			}
		}
	}

	#[test]
	fn rolled_and_vertical_viewpoints_are_exact() {
		// VRML `orientation 0 0 1 1.5708`: rolled 90°, −X up;
		// `orientation 1 0 0 -1.5708`: straight down, −Z up.
		let rolled = Viewpoint {
			position: Vec3::new(0.0, 0.0, 10.0),
			direction: Vec3::new(0.0, 0.0, -1.0),
			up: Vec3::new(-1.0, 0.0, 0.0),
			fov: 0.7,
			ortho: None,
			..Viewpoint::default()
		};
		let down = Viewpoint {
			position: Vec3::new(0.5, 10.0, 0.0),
			direction: Vec3::new(0.0, -1.0, 0.0),
			up: Vec3::new(0.0, 0.0, -1.0),
			fov: 0.9,
			ortho: None,
			..Viewpoint::default()
		};
		for v in [rolled, down] {
			let mut orbit = Orbit::new();
			orbit.frame(bounds(), Some(&v));
			shows(&orbit, &v);
			// Orbiting turns around the viewpoint's up: it stays up on screen.
			let target = orbit.pose.target;
			orbit.rotate(Vec2::new(150.0, 0.0));
			orbit.settle();
			let m = orbit.matrices(1.0);
			assert!((m.view.transform_vector3(v.up) - Vec3::Y).length() < 1e-4);
			let c = ndc(m.clip, target);
			assert!(c.x.abs() < 1e-4 && c.y.abs() < 1e-4);
			orbit.rotate(Vec2::new(0.0, 1e6));
			assert!(orbit.matrices(1.0).clip.is_finite());
			orbit.home(0.0, true);
			shows(&orbit, &v);
		}
	}

	#[test]
	fn place_shows_a_view_exactly_and_carry_moves_it_rigidly() {
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), Some(&viewpoint()));
		let (eye, rotation) = (Vec3::new(4.0, 2.0, 7.0), Quat::from_rotation_y(0.4));
		orbit.place(eye, rotation, 1.5);
		assert!(orbit.touched());
		let (at, turned) = orbit.eye(1.5);
		assert!(at.distance(eye) < 1e-4, "{at}");
		assert!((turned * Vec3::NEG_Z).distance(rotation * Vec3::NEG_Z) < 1e-4);
		// A rolled view turns the turntable; home stays level.
		let rolled = Quat::from_rotation_z(1.0);
		orbit.place(eye, rolled, 1.5);
		assert!((orbit.eye(1.5).1 * Vec3::Y).distance(rolled * Vec3::Y) < 1e-4);
		orbit.home(0.0, true);
		assert!(!orbit.touched());
		// Carried: eye and view move with the frame.
		let delta = Mat4::from_rotation_translation(Quat::from_rotation_y(0.5), Vec3::X * 3.0);
		let (before, view) = orbit.eye(1.0);
		orbit.carry(delta);
		let (after, carried) = orbit.eye(1.0);
		assert!(after.distance(delta.transform_point3(before)) < 1e-4);
		assert!((carried * Vec3::NEG_Z).distance(delta.transform_vector3(view * Vec3::NEG_Z)) < 1e-4);
	}

	#[test]
	fn scene_clip_planes_replace_the_fitted_ones() {
		let fitted = Depth::default().planes(10.0, 1.0);
		assert_eq!(fitted, (8.0, 12.0));
		let scene = Depth { near: Some(0.125), far: Some(50.0) };
		assert_eq!(scene.planes(10.0, 1.0), (0.125, 50.0));
		// The far plane stays past the near one; bad values fall back.
		let (near, far) = Depth { near: Some(5.0), far: Some(1.0) }.planes(10.0, 1.0);
		assert!(far > near && near == 5.0);
		assert_eq!(Depth { near: Some(f32::NAN), far: Some(-1.0) }.planes(10.0, 1.0), fitted);
		let mut orbit = Orbit::new();
		orbit.frame(bounds(), None);
		orbit.set_depth(scene);
		let clip = orbit.matrices(1.0).clip;
		let (eye, rotation) = orbit.eye(1.0);
		let ahead = rotation * Vec3::NEG_Z;
		assert!((ndc(clip, eye + ahead * 0.125).z).abs() < 1e-4, "near plane");
		assert!((ndc(clip, eye + ahead * 50.0).z - 1.0).abs() < 1e-3, "far plane");
	}

	#[test]
	fn viewpoint_beside_the_bounds_targets_their_center_distance() {
		// Looking away from the bounds center: the target is as far as the
		// center, straight ahead.
		let v = Viewpoint {
			position: Vec3::ZERO,
			direction: Vec3::new(0.0, 0.0, 1.0),
			up: Vec3::Y,
			fov: 0.8,
			ortho: None,
			..Viewpoint::default()
		};
		let b = Bounds { min: Vec3::new(-1.0, -1.0, -11.0), max: Vec3::new(1.0, 1.0, -9.0) };
		let mut orbit = Orbit::new();
		orbit.frame(b, Some(&v));
		assert!((orbit.pose.target - Vec3::new(0.0, 0.0, 10.0)).length() < 1e-4);
		assert!(
			orbit
				.matrices(1.0)
				.view
				.transform_point3(Vec3::ZERO)
				.length()
				< 1e-4
		);
	}
}
