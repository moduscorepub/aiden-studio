//! Which input goes where before any tool sees it: palm rejection, the
//! pen's eraser end, two-finger pinches, two- and three-finger taps (undo,
//! redo), and whether fingers draw (until a pen is seen, or as the user
//! chose; [`super::Tools`] gives them the select gesture otherwise).
//!
//! Palm rejection follows the old hosts (`pen-augment.ts`,
//! `wgpu-editor.ts`): every touch landing while a pen is on the surface is
//! a palm, and so is a lone non-primary touch landing within
//! [`PEN_PALM_WINDOW_MS`] after the pen was last seen. The old hosts also
//! rejected touches wider than 25 px; the platform does not report contact
//! sizes, so that blob test is not done here.

use smallvec::SmallVec;
use aiden_math::DVec2;
use aiden_ui::PointerType;

use crate::editor::{Button, Pointer};

/// After the pen was last seen (ms), a lone non-primary touch is a palm.
pub const PEN_PALM_WINDOW_MS: f64 = 800.0;
/// A finger lifted within this long (ms) after it landed may tap.
pub const TAP_MS: f64 = 250.0;
/// A tapping finger (and the taps' center) drifts at most this far, view
/// px.
pub const TAP_DRIFT_PX: f64 = 12.0;

/// Where a pointer event goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
	/// To the active (or transient) tool.
	Tool,
	/// To a transient eraser (the pen's eraser end).
	Erase,
	/// Two fingers zoom and pan about their center.
	Pinch {
		/// The fingers' center, view px.
		center: DVec2,
		/// The zoom factor since the last pinch event.
		scale:  f64,
		/// The fingers lifted.
		end:    bool,
	},
	/// A finished multi-finger tap: 2 fingers undo, 3 redo.
	Tap(u8),
	/// Dropped (a palm, a finger while the pen is down).
	Ignore,
}

/// A tracked finger.
#[derive(Clone, Copy, Debug)]
struct Touch {
	id:    u32,
	/// Latest position, view px.
	pos:   DVec2,
	/// Where and when it landed.
	start: DVec2,
	since: f64,
	/// Still a tap candidate (has not drifted).
	tap:   bool,
}

/// A lifted finger of the current tap group.
#[derive(Clone, Copy, Debug)]
struct Lift {
	start: DVec2,
	end:   DVec2,
	since: f64,
	at:    f64,
	tap:   bool,
}

/// What the tracked fingers are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fingers {
	/// One finger, routed to the tool (or none down).
	#[default]
	Tool,
	/// Two or more fingers; `pinching` while the first two still zoom.
	Multi { pinching: bool },
}

/// Routes pointer contacts.
#[derive(Debug, Default)]
pub struct Router {
	/// Pens on the surface.
	pens:     SmallVec<[u32; 2]>,
	/// Pens drawing with their eraser end.
	erasers:  SmallVec<[u32; 2]>,
	/// The pen was last seen (down, moving, lifting) at this time, ms.
	pen_seen: Option<f64>,
	/// The last pen lift, ms.
	pen_up:   Option<f64>,
	/// Tracked fingers, in landing order.
	touches:  SmallVec<[Touch; 4]>,
	/// Fingers rejected as palms until they lift.
	rejected: SmallVec<[u32; 4]>,
	fingers:  Fingers,
	/// Lifted fingers of the tap group in progress.
	lifts:    SmallVec<[Lift; 3]>,
	/// The user's choice of pencil-only drawing.
	explicit: Option<bool>,
	/// A pen was used this session.
	auto:     bool,
}

impl Router {
	/// A press: where it goes. A second finger turns a one-finger gesture
	/// into a pinch (the caller cancels the tool's gesture).
	pub fn down(&mut self, p: &Pointer) -> Route {
		match p.device {
			PointerType::Mouse => Route::Tool,
			PointerType::Pen => {
				self.see_pen(p.time);
				self.auto = true;
				if !self.pens.contains(&p.id) {
					self.pens.push(p.id);
				}
				// A pen landing ends any finger tap group, and a lone finger
				// still down is a palm from here on (a pinch carries on).
				self.lifts.clear();
				if !matches!(self.fingers, Fingers::Multi { .. }) {
					let palms: SmallVec<[u32; 4]> = self.touches.drain(..).map(|t| t.id).collect();
					self.rejected.extend(palms);
					self.fingers = Fingers::Tool;
				}
				if p.button == Button::Eraser {
					if !self.erasers.contains(&p.id) {
						self.erasers.push(p.id);
					}
					Route::Erase
				} else {
					Route::Tool
				}
			},
			PointerType::Touch => self.touch_down(p),
		}
	}

	/// A move.
	pub fn moved(&mut self, p: &Pointer) -> Route {
		match p.device {
			PointerType::Mouse => Route::Tool,
			PointerType::Pen => {
				self.see_pen(p.time);
				if self.erasers.contains(&p.id) {
					Route::Erase
				} else {
					Route::Tool
				}
			},
			PointerType::Touch => self.touch_moved(p),
		}
	}

	/// A release.
	pub fn up(&mut self, p: &Pointer) -> Route {
		match p.device {
			PointerType::Mouse => Route::Tool,
			PointerType::Pen => {
				self.see_pen(p.time);
				self.pen_up = Some(self.pen_up.map_or(p.time, |t| t.max(p.time)));
				self.pens.retain(|&mut id| id != p.id);
				let erasing = self.erasers.contains(&p.id);
				self.erasers.retain(|&mut id| id != p.id);
				if erasing { Route::Erase } else { Route::Tool }
			},
			PointerType::Touch => self.touch_up(p, true),
		}
	}

	/// The host took contact `id` away.
	///
	/// Returns whether this broke a pinch (the caller cancels its motion).
	pub fn cancel(&mut self, id: u32) -> bool {
		self.pens.retain(|&mut pen| pen != id);
		self.erasers.retain(|&mut pen| pen != id);
		self.rejected.retain(|&mut touch| touch != id);
		let mut broke = false;
		if let Some(i) = self.touches.iter().position(|t| t.id == id) {
			if i < 2 && self.fingers == (Fingers::Multi { pinching: true }) {
				self.fingers = Fingers::Multi { pinching: false };
				broke = true;
			}
			let touch = self.touches.remove(i);
			self.lifts.push(Lift {
				start: touch.start,
				end:   touch.pos,
				since: touch.since,
				at:    touch.since,
				tap:   false,
			});
			self.settle();
		}
		broke
	}

	/// Whether only pens draw and fingers select and pan instead (a pen has
	/// been used, or the user chose it).
	#[must_use]
	pub fn pencil_only(&self) -> bool {
		self.explicit.unwrap_or(self.auto)
	}

	/// Chooses pencil-only drawing explicitly (`None`: automatic).
	pub const fn set_pencil_only(&mut self, on: Option<bool>) {
		self.explicit = on;
	}

	fn see_pen(&mut self, time: f64) {
		self.pen_seen = Some(self.pen_seen.map_or(time, |t| t.max(time)));
	}

	/// Whether a finger landing now is a palm: any touch while a pen is
	/// down; within the palm window after the pen, a lone non-primary one
	/// (a finger joining a tracked one is a pinch or a tap, and fingers
	/// landing beside a resting palm are never primary).
	fn palm(&self, p: &Pointer) -> bool {
		if !self.pens.is_empty() {
			return true;
		}
		let recent = self
			.pen_seen
			.is_some_and(|seen| p.time <= seen + PEN_PALM_WINDOW_MS);
		recent && self.touches.is_empty() && self.rejected.is_empty() && !p.primary
	}

	fn touch_down(&mut self, p: &Pointer) -> Route {
		if self.palm(p) {
			if !self.rejected.contains(&p.id) {
				self.rejected.push(p.id);
			}
			return Route::Ignore;
		}
		self.touches.retain(|t| t.id != p.id);
		self.touches.push(Touch {
			id:    p.id,
			pos:   p.pos,
			start: p.pos,
			since: p.time,
			tap:   true,
		});
		match (self.touches.len(), self.fingers) {
			(1, _) => {
				self.fingers = Fingers::Tool;
				Route::Tool
			},
			(2, Fingers::Tool) => {
				self.fingers = Fingers::Multi { pinching: true };
				Route::Pinch { center: self.center(), scale: 1.0, end: false }
			},
			_ => Route::Ignore,
		}
	}

	fn touch_moved(&mut self, p: &Pointer) -> Route {
		if self.rejected.contains(&p.id) {
			return Route::Ignore;
		}
		let Some(i) = self.touches.iter().position(|t| t.id == p.id) else {
			return Route::Ignore;
		};
		let pair = i < 2 && self.touches.len() >= 2;
		let (before, spread) = (self.center(), self.spread());
		let touch = &mut self.touches[i];
		touch.pos = p.pos;
		if touch.start.distance(p.pos) > TAP_DRIFT_PX {
			touch.tap = false;
		}
		match self.fingers {
			Fingers::Tool => Route::Tool,
			Fingers::Multi { .. } if !pair => Route::Ignore,
			Fingers::Multi { pinching } => {
				self.fingers = Fingers::Multi { pinching: true };
				let (center, now) = (self.center(), self.spread());
				let scale = if pinching && spread > 1.0 && now > 1.0 {
					now / spread
				} else {
					1.0
				};
				// A pinch resumed by a new pair starts where it is.
				let center = if pinching { center } else { before };
				Route::Pinch { center, scale, end: false }
			},
		}
	}

	fn touch_up(&mut self, p: &Pointer, ended: bool) -> Route {
		if let Some(i) = self.rejected.iter().position(|&id| id == p.id) {
			self.rejected.remove(i);
			return Route::Ignore;
		}
		let Some(i) = self.touches.iter().position(|t| t.id == p.id) else {
			return Route::Ignore;
		};
		let center = self.center();
		let mut touch = self.touches.remove(i);
		touch.pos = p.pos;
		let tap = ended
			&& touch.tap
			&& p.time - touch.since <= TAP_MS
			&& touch.start.distance(p.pos) <= TAP_DRIFT_PX;
		self
			.lifts
			.push(Lift { start: touch.start, end: p.pos, since: touch.since, at: p.time, tap });
		match self.fingers {
			Fingers::Tool if !self.touches.is_empty() => Route::Ignore,
			Fingers::Tool => {
				self.lifts.clear();
				Route::Tool
			},
			Fingers::Multi { pinching } => {
				let broke = i < 2;
				if pinching && broke {
					self.fingers = Fingers::Multi { pinching: false };
					return Route::Pinch { center, scale: 1.0, end: true };
				}
				self.settle()
			},
		}
	}

	/// After a finger left: once none is down, the group's taps resolve.
	fn settle(&mut self) -> Route {
		if !self.touches.is_empty() {
			return Route::Ignore;
		}
		self.fingers = Fingers::Tool;
		let lifts = std::mem::take(&mut self.lifts);
		self.tap(&lifts).map_or(Route::Ignore, Route::Tap)
	}

	/// The group of lifted fingers as a two- or three-finger tap: every
	/// finger tapped, they lifted together, did not wander as a group, and
	/// began after the pen last lifted.
	fn tap(&self, lifts: &[Lift]) -> Option<u8> {
		let n = u8::try_from(lifts.len())
			.ok()
			.filter(|n| matches!(n, 2 | 3))?;
		if !lifts.iter().all(|l| l.tap) || !self.pens.is_empty() {
			return None;
		}
		let first = lifts.iter().map(|l| l.since).fold(f64::INFINITY, f64::min);
		if self.pen_up.is_some_and(|up| first <= up) {
			return None;
		}
		let (first_up, last_up) = lifts
			.iter()
			.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l.at), hi.max(l.at)));
		if last_up - first_up > TAP_MS {
			return None;
		}
		let drift = lifts.iter().map(|l| l.end - l.start).sum::<DVec2>() / f64::from(n);
		(drift.length() <= TAP_DRIFT_PX).then_some(n)
	}

	/// The first two fingers' center.
	fn center(&self) -> DVec2 {
		match self.touches.as_slice() {
			[a, b, ..] => (a.pos + b.pos) * 0.5,
			[a] => a.pos,
			[] => DVec2::ZERO,
		}
	}

	/// The first two fingers' distance.
	fn spread(&self) -> f64 {
		match self.touches.as_slice() {
			[a, b, ..] => a.pos.distance(b.pos),
			_ => 0.0,
		}
	}
}

/// A pointer event for tests: primary button, half pressure.
#[cfg(test)]
pub fn pointer(device: PointerType, id: u32, x: f64, y: f64, time: f64) -> Pointer {
	Pointer {
		id,
		device,
		button: Button::Primary,
		pos: DVec2::new(x, y),
		pressure: 0.5,
		tilt: aiden_math::Vec2::ZERO,
		mods: aiden_ui::Modifiers::default(),
		time,
		clicks: 1,
		primary: true,
		predicted: Vec::new(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn touch(id: u32, x: f64, y: f64, time: f64) -> Pointer {
		Pointer { primary: id == 1, ..pointer(PointerType::Touch, id, x, y, time) }
	}

	fn pen(x: f64, y: f64, time: f64) -> Pointer {
		pointer(PointerType::Pen, 9, x, y, time)
	}

	#[test]
	fn the_mouse_always_goes_to_the_tool() {
		let mut router = Router::default();
		router.set_pencil_only(Some(true));
		let mouse = pointer(PointerType::Mouse, 0, 10.0, 10.0, 0.0);
		assert_eq!(router.down(&mouse), Route::Tool);
		assert_eq!(router.moved(&mouse), Route::Tool);
		assert_eq!(router.up(&mouse), Route::Tool);
	}

	#[test]
	fn the_pen_eraser_end_erases_until_it_lifts() {
		let mut router = Router::default();
		let mut eraser = pen(10.0, 10.0, 0.0);
		eraser.button = Button::Eraser;
		assert_eq!(router.down(&eraser), Route::Erase);
		assert_eq!(router.moved(&pen(20.0, 10.0, 10.0)), Route::Erase, "moves follow the contact");
		assert_eq!(router.up(&pen(20.0, 10.0, 20.0)), Route::Erase, "the lift too (A9)");
		assert_eq!(router.down(&pen(30.0, 10.0, 40.0)), Route::Tool, "the tip draws again");
	}

	#[test]
	fn touches_while_the_pen_is_down_are_palms() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		assert_eq!(router.down(&pen(10.0, 10.0, 0.0)), Route::Tool);
		assert_eq!(router.down(&touch(1, 200.0, 200.0, 10.0)), Route::Ignore);
		assert_eq!(router.moved(&touch(1, 220.0, 200.0, 20.0)), Route::Ignore);
		assert_eq!(router.up(&touch(1, 220.0, 200.0, 30.0)), Route::Ignore);
	}

	#[test]
	fn a_finger_down_when_the_pen_lands_is_ignored_from_then_on() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		assert_eq!(router.down(&touch(1, 200.0, 200.0, 0.0)), Route::Tool);
		assert_eq!(router.down(&pen(10.0, 10.0, 10.0)), Route::Tool);
		assert_eq!(router.moved(&touch(1, 210.0, 200.0, 20.0)), Route::Ignore);
		assert_eq!(router.up(&touch(1, 210.0, 200.0, 30.0)), Route::Ignore);
	}

	#[test]
	fn after_a_pen_lift_lone_secondary_touches_are_palms_until_the_window_ends() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		router.down(&pen(10.0, 10.0, 0.0));
		router.up(&pen(10.0, 10.0, 100.0));
		let palm = |id, time| Pointer { primary: false, ..touch(id, 300.0, 300.0, time) };
		assert_eq!(router.down(&palm(5, 500.0)), Route::Ignore, "inside the window");
		router.up(&palm(5, 510.0));
		assert_eq!(router.down(&touch(1, 300.0, 300.0, 600.0)), Route::Tool, "primary fingers draw");
		router.up(&touch(1, 300.0, 300.0, 620.0));
		assert_eq!(router.down(&palm(6, 901.0)), Route::Tool, "the window closed");
	}

	#[test]
	fn a_second_finger_turns_into_a_pinch_about_both() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		assert_eq!(router.down(&touch(1, 100.0, 100.0, 0.0)), Route::Tool);
		let begin = router.down(&touch(2, 200.0, 100.0, 5.0));
		assert_eq!(begin, Route::Pinch {
			center: DVec2::new(150.0, 100.0),
			scale:  1.0,
			end:    false,
		});
		let spread = router.moved(&touch(2, 300.0, 100.0, 300.0));
		assert_eq!(spread, Route::Pinch {
			center: DVec2::new(200.0, 100.0),
			scale:  2.0,
			end:    false,
		});
		let end = router.up(&touch(1, 100.0, 100.0, 400.0));
		assert_eq!(end, Route::Pinch { center: DVec2::new(200.0, 100.0), scale: 1.0, end: true });
		assert_eq!(router.moved(&touch(2, 310.0, 100.0, 410.0)), Route::Ignore);
		assert_eq!(router.up(&touch(2, 310.0, 100.0, 420.0)), Route::Ignore, "no tap: it moved");
		assert_eq!(router.down(&touch(3, 10.0, 10.0, 500.0)), Route::Tool, "a fresh finger draws");
	}

	#[test]
	fn quick_still_multi_finger_taps_undo_and_redo() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		router.down(&touch(1, 100.0, 100.0, 0.0));
		router.down(&touch(2, 160.0, 100.0, 10.0));
		router.up(&touch(1, 102.0, 101.0, 120.0));
		assert_eq!(router.up(&touch(2, 161.0, 100.0, 130.0)), Route::Tap(2));

		router.down(&touch(1, 100.0, 100.0, 1000.0));
		router.down(&touch(2, 160.0, 100.0, 1005.0));
		assert_eq!(router.down(&touch(3, 130.0, 160.0, 1010.0)), Route::Ignore);
		router.up(&touch(3, 130.0, 160.0, 1100.0));
		router.up(&touch(2, 160.0, 100.0, 1110.0));
		assert_eq!(router.up(&touch(1, 100.0, 100.0, 1120.0)), Route::Tap(3));
	}

	#[test]
	fn slow_or_wandering_taps_do_nothing() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		router.down(&touch(1, 100.0, 100.0, 0.0));
		router.down(&touch(2, 160.0, 100.0, 10.0));
		router.up(&touch(1, 100.0, 100.0, 300.0));
		assert_eq!(router.up(&touch(2, 160.0, 100.0, 310.0)), Route::Ignore, "held too long");

		router.down(&touch(1, 100.0, 100.0, 1000.0));
		router.down(&touch(2, 160.0, 100.0, 1010.0));
		router.moved(&touch(2, 180.0, 100.0, 1050.0));
		router.up(&touch(1, 100.0, 100.0, 1100.0));
		assert_eq!(router.up(&touch(2, 180.0, 100.0, 1110.0)), Route::Ignore, "drifted");

		// Taps that began while the pen was still down never undo.
		router.down(&touch(1, 100.0, 100.0, 2000.0));
		router.down(&touch(2, 160.0, 100.0, 2010.0));
		router.down(&pen(500.0, 500.0, 2020.0));
		router.up(&pen(500.0, 500.0, 2030.0));
		router.up(&touch(1, 100.0, 100.0, 2040.0));
		assert_eq!(router.up(&touch(2, 160.0, 100.0, 2050.0)), Route::Ignore);
	}

	#[test]
	fn pencil_only_switches_on_with_the_first_pen_unless_chosen() {
		let mut router = Router::default();
		assert!(!router.pencil_only(), "fingers draw at first");
		router.down(&pen(10.0, 10.0, 1000.0));
		router.up(&pen(10.0, 10.0, 1100.0));
		assert!(router.pencil_only(), "a pen was seen");
		assert_eq!(router.down(&touch(1, 10.0, 10.0, 5000.0)), Route::Tool, "the tools decide");
		router.up(&touch(1, 10.0, 10.0, 5010.0));
		router.set_pencil_only(Some(false));
		assert!(!router.pencil_only(), "the explicit choice wins");
		router.set_pencil_only(None);
		assert!(router.pencil_only(), "back to automatic");
		let mut chosen = Router::default();
		chosen.set_pencil_only(Some(true));
		assert!(chosen.pencil_only());
	}

	#[test]
	fn a_cancelled_finger_is_forgotten() {
		let mut router = Router::default();
		router.set_pencil_only(Some(false));
		router.down(&touch(1, 100.0, 100.0, 0.0));
		router.down(&touch(2, 160.0, 100.0, 10.0));
		assert!(router.cancel(1), "a pinch finger breaks the pinch");
		assert!(!router.cancel(2));
		assert_eq!(router.down(&touch(3, 50.0, 50.0, 20.0)), Route::Tool, "no stale pinch");
		assert_eq!(router.moved(&touch(1, 0.0, 0.0, 30.0)), Route::Ignore);
	}
}
