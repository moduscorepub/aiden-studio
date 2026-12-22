//! Allocation-free second-order state; a retained-node adapter drives it on
//! document time and reuses the existing pointer velocity estimator.

use aiden_math::DVec2;
pub use aiden_ui::css::physics::FollowParams;
use aiden_ui::{
	Document, NodeId,
	css::{Property, Transform, physics::FollowState},
};

use super::fling::VelocityTracker;

/// Acceleration-driven deformation: `s = gain * (ay - ax)`, clamped to
/// ±.15, then `scale(1+s, 1-s)`. It cannot invert or collapse either axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SquashStretch {
	gain: f64,
}

impl SquashStretch {
	/// Gain in seconds²/px; 0 disables squash, `.00002` is a useful start.
	pub fn new(gain: f64) -> Self {
		assert!(gain.is_finite() && gain >= 0.0);
		Self { gain }
	}

	/// Scale factors from acceleration in px/s².
	pub fn scale(self, acceleration: DVec2) -> DVec2 {
		let s = ((acceleration.y - acceleration.x) * self.gain).clamp(-0.15, 0.15);
		DVec2::new(1.0 + s, 1.0 - s)
	}
}

/// State returned from a follow update; useful when composing a highlight,
/// material, or custom painter rather than using the built-in transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowSample {
	/// Position in CSS px.
	pub position:     DVec2,
	/// Velocity in CSS px/s.
	pub velocity:     DVec2,
	/// Acceleration in CSS px/s².
	pub acceleration: DVec2,
	/// Bounded squash/stretch factors (identity without squash).
	pub scale:        DVec2,
}

/// Two-axis follow retaining position and velocity through every retarget.
///
/// `advance` solves a linearly moving input analytically, using the same
/// [`aiden_ui::css::physics::SpringParams`] as gesture release and CSS.
/// `apply` connects it to a real node; call it from the app's document tick.
#[derive(Clone, Debug)]
pub struct Follow {
	state:   FollowState,
	last:    Option<f64>,
	tracker: VelocityTracker,
	applied: Option<(NodeId, FollowSample)>,
}

impl Follow {
	/// Starts at rest at a position. Updating the target never resets it.
	pub fn new(params: FollowParams, position: DVec2) -> Self {
		Self {
			state:   FollowState::new(params, position),
			last:    None,
			tracker: VelocityTracker::default(),
			applied: None,
		}
	}

	/// Reads position, velocity and acceleration without advancing time.
	pub fn sample(&self, squash: SquashStretch) -> FollowSample {
		FollowSample {
			position:     self.state.position,
			velocity:     self.state.velocity,
			acceleration: self.state.acceleration,
			scale:        self.state.scale(squash.gain, 0.15),
		}
	}

	/// Advances `dt` seconds with an input moving at `velocity`, ending at
	/// `target`. A stationary input is velocity zero. Exact for linear input
	/// in all damping regimes; splitting an interval gives the same result.
	/// Zero/negative/nonfinite dt leaves state untouched. Invalid input is
	/// ignored, preventing a corrupt pointer sample from poisoning the state.
	pub fn advance(&mut self, target: DVec2, velocity: DVec2, dt: f64) {
		self.state.advance(target, velocity, dt);
	}

	/// Drives a node's transform from document time (ms), requesting another
	/// document wake while moving. Call again from the app's tick with its
	/// current target. Owns only `transform`, never layout or other styles.
	/// Removed nodes neither update styles nor request wakeups.
	pub fn apply(
		&mut self,
		doc: &mut Document,
		node: NodeId,
		target: DVec2,
		squash: SquashStretch,
	) -> FollowSample {
		if !doc.contains(node) || !target.is_finite() {
			return self.sample(squash);
		}
		let now = doc.now;
		let dt = self
			.last
			.map_or_default(|last| ((now - last) / 1000.0).max(0.0));
		self.last = Some(now);
		self.tracker.add(now, target.x, target.y);
		let velocity = self.tracker.velocity(now);
		self.advance(target, velocity, dt);
		let moving = !self.state.is_settled(target);
		if moving {
			doc.wake_at(now + 1000.0 / 120.0);
		} else {
			self.state.snap(target);
		}
		let sample = self.sample(squash);
		if self.applied == Some((node, sample)) {
			return sample;
		}
		self.applied = Some((node, sample));
		doc.style(node).set(Property::Transform, [
			Transform::translate(sample.position.x as f32, sample.position.y as f32),
			Transform::scale3d(sample.scale.x as f32, sample.scale.y as f32, 1.0),
		]);
		sample
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn linear_input_is_independent_of_integration_dt() {
		for damping in [0.4, 1.0, 1.5] {
			let params = FollowParams::new(3.0, damping, -0.2);
			let mut whole = Follow::new(params, DVec2::ZERO);
			whole.advance(DVec2::new(120.0, -60.0), DVec2::new(120.0, -60.0), 1.0);
			let mut split = Follow::new(params, DVec2::ZERO);
			for i in 1..=120 {
				split.advance(
					DVec2::new(f64::from(i), -f64::from(i) / 2.0),
					DVec2::new(120.0, -60.0),
					1.0 / 120.0,
				);
			}
			assert!(
				(whole.state.position - split.state.position)
					.abs()
					.max_element()
					< 1e-9
			);
			assert!(
				(whole.state.velocity - split.state.velocity)
					.abs()
					.max_element()
					< 1e-9
			);
		}
	}

	#[test]
	fn retarget_keeps_velocity_and_long_frames_stay_finite() {
		let mut follow = Follow::new(FollowParams::default(), DVec2::ZERO);
		follow.advance(DVec2::new(100.0, 0.0), DVec2::ZERO, 0.03);
		let before = follow.sample(SquashStretch::default());
		follow.advance(DVec2::new(-100.0, 0.0), DVec2::ZERO, 0.0);
		assert_eq!(before, follow.sample(SquashStretch::default()));
		follow.advance(DVec2::new(-100.0, 0.0), DVec2::ZERO, 1e-9);
		assert!((follow.state.velocity.x - before.velocity.x).abs() < 0.001);
		follow.advance(DVec2::new(-100.0, 0.0), DVec2::ZERO, 100.0);
		assert_eq!(follow.state.position.x, -100.0);
		assert_eq!(follow.state.velocity.x, 0.0);
	}

	#[test]
	fn squash_is_bounded_signed_and_restores_identity() {
		let squash = SquashStretch::new(0.001);
		assert_eq!(squash.scale(DVec2::ZERO), DVec2::ONE);
		assert_eq!(squash.scale(DVec2::new(0.0, 10000.0)), DVec2::new(1.15, 0.85));
		assert_eq!(squash.scale(DVec2::new(10000.0, 0.0)), DVec2::new(0.85, 1.15));
	}
}
