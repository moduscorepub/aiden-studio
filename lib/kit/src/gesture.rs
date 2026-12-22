//! Following a claimed swipe.
//!
//! The engine turns phased scrolls and fingers moving together into
//! [`EventKind::Swipe`](aiden_ui::EventKind::Swipe)s ([`SwipeTuning`]):
//! `Began` once the motion is judged a swipe, `Changed` with its progress,
//! `Ended` when lifting commits it and `Canceled` when it does not; a
//! discrete swipe (a three-finger flick) arrives as a lone `Ended`.
//!
//! A surface that follows the fingers (a stage sliding toward the next tab,
//! a card swiped off, a chapter tinted toward a verdict) keeps a
//! [`SwipeFollow`] holding the swipe it claimed and sorts each event with
//! [`SwipeFollow::step`] into what it does next ([`SwipeStep`]): claim,
//! follow, decide, spring back. What following looks like and how it springs
//! back stay the surface's.

use aiden_ui::{Event, ScrollPhase, SwipeTuning};

/// The swipe a surface claimed (`T`: what it remembers of it), from its
/// `Began` until it ends or is canceled.
#[derive(Clone, Copy, Debug)]
pub struct SwipeFollow<T> {
	/// The claimed swipe.
	held: Option<T>,
}

impl<T> Default for SwipeFollow<T> {
	fn default() -> Self {
		Self { held: None }
	}
}

/// What a swipe event asks of the surface ([`SwipeFollow::step`]).
#[derive(Clone, Copy, Debug)]
pub enum SwipeStep<T> {
	/// A swipe begins: [`SwipeFollow::claim`] it to follow it.
	Begin,
	/// The claimed swipe moved.
	Follow(T, SwipeReach),
	/// The claimed swipe ended past the commit threshold: decide (no longer
	/// held).
	Commit(T),
	/// The claimed swipe was canceled: spring back (no longer held).
	Cancel(T),
	/// An `Ended` with no swipe held: a discrete swipe, or one this surface
	/// did not claim.
	Discrete,
	/// Nothing for the surface (a move or cancel of a swipe it did not
	/// claim).
	Ignore,
}

/// How far a claimed swipe has come ([`SwipeStep::Follow`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeReach {
	/// The engine's progress as it came (may leave `0..=1`).
	pub raw:      f32,
	/// The progress clamped to `0..=1`.
	pub progress: f32,
	/// How ready lifting is to commit: [`Self::progress`] over
	/// [`SwipeTuning::commit`], at most 1.
	pub ready:    f64,
	/// Lifting now commits ([`Self::progress`] reached
	/// [`SwipeTuning::commit`]).
	pub commits:  bool,
	/// The finger travel [`Self::raw`] stands for (px:
	/// [`SwipeTuning::distance`] at progress 1).
	pub travel:   f32,
}

impl SwipeReach {
	/// The reach of `progress` under `tuning`.
	pub fn of(progress: f32, tuning: SwipeTuning) -> Self {
		let clamped = progress.clamp(0.0, 1.0);
		Self {
			raw:      progress,
			progress: clamped,
			ready:    (f64::from(clamped) / f64::from(tuning.commit)).min(1.0),
			commits:  clamped >= tuning.commit,
			travel:   progress * tuning.distance,
		}
	}
}

impl<T: Copy> SwipeFollow<T> {
	/// No swipe held.
	pub const fn new() -> Self {
		Self { held: None }
	}

	/// Whether a swipe is held.
	pub const fn is_held(&self) -> bool {
		self.held.is_some()
	}

	/// The swipe held.
	pub const fn held(&self) -> Option<T> {
		self.held
	}

	/// Holds `swipe` (claiming a `Began`, or updating the one held);
	/// returns the one held before.
	pub const fn claim(&mut self, swipe: T) -> Option<T> {
		self.held.replace(swipe)
	}

	/// Lets go of the swipe held, returning it.
	pub const fn take(&mut self) -> Option<T> {
		self.held.take()
	}

	/// Sorts swipe event `ev` under `tuning`: a held swipe's `Ended` and
	/// `Canceled` let go of it.
	pub fn step(&mut self, ev: &Event, tuning: SwipeTuning) -> SwipeStep<T> {
		match (ev.phase, self.held) {
			(ScrollPhase::Began, _) => SwipeStep::Begin,
			(ScrollPhase::Changed, Some(held)) => {
				SwipeStep::Follow(held, SwipeReach::of(ev.progress, tuning))
			},
			(ScrollPhase::Ended, Some(held)) => {
				self.held = None;
				SwipeStep::Commit(held)
			},
			(ScrollPhase::Ended, None) => SwipeStep::Discrete,
			(ScrollPhase::Canceled, Some(held)) => {
				self.held = None;
				SwipeStep::Cancel(held)
			},
			(ScrollPhase::Changed | ScrollPhase::Canceled | ScrollPhase::None, _) => SwipeStep::Ignore,
		}
	}
}
