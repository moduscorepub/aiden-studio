//! The hold gesture: a pen kept still at the end of a stroke.

use aiden_math::DVec2;

/// Stillness that snaps the stroke, ms.
pub const HOLD_MS: f64 = 500.0;
/// Stillness before the progress arc (and the ghost) shows, ms.
pub const ARC_DELAY_MS: f64 = 120.0;
/// Movement (screen px) that still counts as still.
pub const MOVE_EPSILON_PX: f64 = 3.0;
/// Strokes with fewer samples never snap.
pub const MIN_POINTS: usize = 8;

/// Where a hold stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoldState {
	/// Moving, or not still long enough to show anything (or the stroke is
	/// too short to snap).
	Idle,
	/// Holding: the progress arc's fill, `0..1`.
	Arc(f32),
	/// Held long enough: snap now.
	Fire,
}

/// Times how long the pen tip stays put. Feed it the tip on every sample
/// and every frame tick; any move beyond [`MOVE_EPSILON_PX`] restarts the
/// clock there.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
	/// Where and when the tip came to rest.
	rest: Option<(DVec2, f64)>,
}

impl Hold {
	/// The state with the tip at page `pos` at `time_ms`, viewed at `zoom`,
	/// on a stroke of `points` samples. Keeps answering [`HoldState::Fire`]
	/// while the tip stays put.
	pub fn feed(&mut self, pos: DVec2, time_ms: f64, zoom: f64, points: usize) -> HoldState {
		let epsilon = MOVE_EPSILON_PX / zoom.max(1e-6);
		let since = match self.rest {
			Some((at, since)) if at.distance(pos) <= epsilon => since,
			_ => {
				self.rest = Some((pos, time_ms));
				return HoldState::Idle;
			},
		};
		let still = time_ms - since;
		if points < MIN_POINTS || still < ARC_DELAY_MS {
			HoldState::Idle
		} else if still >= HOLD_MS {
			HoldState::Fire
		} else {
			HoldState::Arc(((still - ARC_DELAY_MS) / (HOLD_MS - ARC_DELAY_MS)) as f32)
		}
	}

	/// Forgets the resting place.
	pub const fn reset(&mut self) {
		self.rest = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn arc_starts_at_the_delay_and_fires_at_the_hold() {
		let mut hold = Hold::default();
		let at = DVec2::new(10.0, 10.0);
		assert_eq!(hold.feed(at, 1000.0, 1.0, 20), HoldState::Idle);
		assert_eq!(hold.feed(at, 1119.9, 1.0, 20), HoldState::Idle);
		assert_eq!(hold.feed(at, 1120.0, 1.0, 20), HoldState::Arc(0.0));
		let HoldState::Arc(mid) = hold.feed(at, 1310.0, 1.0, 20) else {
			panic!("holding");
		};
		assert!((mid - 0.5).abs() < 1e-6);
		let HoldState::Arc(end) = hold.feed(at, 1499.9, 1.0, 20) else {
			panic!("holding");
		};
		assert!(end < 1.0 && end > 0.99);
		assert_eq!(hold.feed(at, 1500.0, 1.0, 20), HoldState::Fire);
		assert_eq!(hold.feed(at, 1600.0, 1.0, 20), HoldState::Fire);
	}

	#[test]
	fn movement_restarts_the_clock_in_screen_pixels() {
		let mut hold = Hold::default();
		let at = DVec2::ZERO;
		hold.feed(at, 0.0, 2.0, 20);
		let arc = |state| match state {
			HoldState::Arc(p) => p,
			other => panic!("expected an arc, got {other:?}"),
		};
		// 1.4 page units is 2.8 screen px at zoom 2: still.
		let p = arc(hold.feed(DVec2::new(1.4, 0.0), 300.0, 2.0, 20));
		assert!((p - 180.0 / 380.0).abs() < 1e-6);
		// 1.6 page units is 3.2 screen px: moved, the clock restarts there.
		assert_eq!(hold.feed(DVec2::new(1.6, 0.0), 400.0, 2.0, 20), HoldState::Idle);
		let p = arc(hold.feed(DVec2::new(1.6, 0.0), 899.0, 2.0, 20));
		assert!((p - 379.0 / 380.0).abs() < 1e-6);
		assert_eq!(hold.feed(DVec2::new(1.6, 0.0), 900.0, 2.0, 20), HoldState::Fire);
	}

	#[test]
	fn short_strokes_never_snap() {
		let mut hold = Hold::default();
		hold.feed(DVec2::ZERO, 0.0, 1.0, 7);
		assert_eq!(hold.feed(DVec2::ZERO, 300.0, 1.0, 7), HoldState::Idle);
		assert_eq!(hold.feed(DVec2::ZERO, 900.0, 1.0, 7), HoldState::Idle);
		assert_eq!(hold.feed(DVec2::ZERO, 900.0, 1.0, 8), HoldState::Fire);
	}
}
