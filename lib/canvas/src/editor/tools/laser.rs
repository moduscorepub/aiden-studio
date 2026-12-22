//! The laser pointer: a glowing trail that follows the pointer, never part
//! of the document (no change, no undo, no selection).
//!
//! Like tldraw's, the trails group into one session: nothing fades while
//! you keep pointing, across lifts, so "circle this, then arrow to that"
//! stays up; [`IDLE_MS`] after the last move or lift the whole annotation
//! fades over [`FADE_MS`], eaten from its oldest point. Escape clears it at
//! once. The [`Trail`] lives on the core, so it finishes on whatever tool.

use aiden_math::DVec2;
use aiden_ui::{Cursor, PointerType};

use super::{Gesture, Input};
use crate::{
	editor::Core,
	overlay::{self, LaserPoint},
};

/// How long the session waits after the last move or lift before it
/// fades, ms.
pub const IDLE_MS: f64 = 1200.0;
/// How long the fade takes, ms.
pub const FADE_MS: f64 = 500.0;
/// Points closer than this to the last one are skipped, view px.
const STEP_PX: f64 = 1.5;

/// The laser's trails: pure and time-driven (times in ms).
#[derive(Clone, Debug, Default)]
pub struct Trail {
	/// Each contact's page points, oldest trail first.
	runs:    Vec<Vec<DVec2>>,
	/// A contact is down.
	pressed: bool,
	/// The last press, move or lift.
	last:    f64,
}

impl Trail {
	/// A contact touched down at page point `at`: a new trail starts there.
	pub fn press(&mut self, at: DVec2, now: f64) {
		if self.fading(now) > 0.0 {
			// Too late to join the fading annotation: start afresh.
			self.runs.clear();
		}
		self.runs.push(vec![at]);
		self.pressed = true;
		self.last = now;
	}

	/// The pressed contact moved to `at`; points closer than `step` (page)
	/// to the last one are skipped.
	pub fn drag(&mut self, at: DVec2, now: f64, step: f64) {
		if !self.pressed {
			return;
		}
		self.last = now;
		if let Some(run) = self.runs.last_mut()
			&& run.last().is_none_or(|p| p.distance(at) >= step)
		{
			run.push(at);
		}
	}

	/// The contact lifted: the session's idle clock starts.
	pub const fn lift(&mut self, now: f64) {
		if self.pressed {
			self.pressed = false;
			self.last = now;
		}
	}

	/// Forgets every trail at once (Escape).
	pub fn clear(&mut self) {
		self.runs.clear();
	}

	/// How far the fade is at `now`, `0..=1` (0 while the session lasts).
	fn fading(&self, now: f64) -> f64 {
		if self.pressed || self.runs.is_empty() {
			return 0.0;
		}
		((now - self.last - IDLE_MS) / FADE_MS).clamp(0.0, 1.0)
	}

	/// Drops the session once it has faded by `now`; whether it is fading
	/// (and so wants every frame).
	pub fn advance(&mut self, now: f64) -> bool {
		let fading = self.fading(now);
		if fading >= 1.0 {
			self.runs.clear();
		}
		fading > 0.0 && fading < 1.0
	}

	/// When the session starts to fade, if it is idle and has not yet.
	#[must_use]
	pub fn wake(&self, now: f64) -> Option<f64> {
		(!self.pressed && !self.runs.is_empty() && self.fading(now) == 0.0)
			.then_some(self.last + IDLE_MS)
	}

	/// Whether any of the trail shows.
	#[must_use]
	pub fn visible(&self) -> bool {
		self.runs.iter().any(|r| r.len() > 1)
	}

	/// Writes the trail as it looks at `now` into `out` (reusing its
	/// buffers; the dot is left alone): fading, it dims and is eaten from
	/// its oldest point, faster and faster (ease-in).
	pub fn paint(&self, now: f64, out: &mut overlay::Laser) {
		out.points.clear();
		out.runs.clear();
		let fading = self.fading(now);
		let fade = (1.0 - fading) as f32;
		let total: usize = self.runs.iter().map(Vec::len).sum();
		let mut eaten = fading * fading * total as f64;
		for run in &self.runs {
			let skip = (eaten.floor() as usize).min(run.len());
			eaten -= skip as f64;
			let rest = &run[skip..];
			if rest.len() < 2 {
				eaten = (eaten - rest.len() as f64).max(0.0);
				continue;
			}
			// The oldest point left slides toward the next one.
			let first = rest[0].lerp(rest[1], eaten.fract());
			eaten = 0.0;
			out.points.push(LaserPoint { at: first, fade });
			out.points
				.extend(rest[1..].iter().map(|&at| LaserPoint { at, fade }));
			out.runs.push(out.points.len());
		}
	}
}

/// Advances the core's laser trail to `now` and shows it; whether another
/// frame is wanted now.
pub fn tick(core: &mut Core, now: f64) -> bool {
	if core.laser.runs.is_empty() && core.overlay.laser.points.is_empty() {
		return false;
	}
	let fading = core.laser.advance(now);
	core.laser.paint(now, &mut core.overlay.laser);
	fading
}

/// Escape: clears a showing trail at once; whether there was one.
pub fn clear(core: &mut Core) -> bool {
	let shown = core.laser.visible();
	core.laser.clear();
	core.laser.paint(core.now, &mut core.overlay.laser);
	shown
}

/// The laser pointer tool.
#[derive(Debug, Default)]
pub struct Laser {
	/// A contact is down.
	pressed: bool,
}

impl Laser {
	/// Shows the trail as it is now with the dot at view point `dot`.
	fn show(core: &mut Core, dot: Option<DVec2>) {
		core.overlay.laser.dot = dot;
		core.laser.paint(core.now, &mut core.overlay.laser);
	}
}

impl Gesture for Laser {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		self.pressed = true;
		core.laser.press(input.page, core.now);
		Self::show(core, Some(input.pointer.pos));
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		if self.pressed {
			let step = STEP_PX / core.camera.zoom;
			core.laser.drag(input.page, core.now, step);
		}
		Self::show(core, Some(input.pointer.pos));
	}

	fn up(&mut self, core: &mut Core, input: Input<'_>) {
		self.pressed = false;
		core.laser.lift(core.now);
		// A finger leaves the glass: nothing is left pointing.
		let dot = (input.pointer.device != PointerType::Touch).then_some(input.pointer.pos);
		Self::show(core, dot);
	}

	fn cancel(&mut self, core: &mut Core) {
		self.pressed = false;
		core.laser.lift(core.now);
	}

	fn leave(&mut self, core: &mut Core) {
		// The dot goes with the pointer; the trail fades out on its own.
		self.cancel(core);
		core.overlay.laser.dot = None;
	}

	fn busy(&self) -> bool {
		self.pressed
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		Cursor::None
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Key, Modifiers};

	use super::*;
	use crate::{
		editor::{
			Editor, Tool,
			tools::geo::tests::{core, drag, feed, mouse},
		},
		model::{Change, Form, Geo, Kind, Label, Op, Snapshot, Stroke},
	};

	/// A trail pressed at x = 0 at `start` and dragged 10 page units right
	/// every 100 ms for `ms`, then lifted.
	fn stroke(trail: &mut Trail, y: f64, start: f64, ms: f64) -> f64 {
		trail.press(DVec2::new(0.0, y), start);
		for step in 1..=(ms / 100.0) as usize {
			let t = step as f64 * 100.0;
			trail.drag(DVec2::new(t / 10.0, y), start + t, 1.0);
		}
		trail.lift(start + ms);
		start + ms
	}

	fn shown(trail: &Trail, now: f64) -> overlay::Laser {
		let mut out = overlay::Laser::default();
		trail.paint(now, &mut out);
		out
	}

	#[test]
	fn nothing_fades_while_pointing_even_across_lifts() {
		let mut trail = Trail::default();
		// A circle, a pause, then the arrow: both still whole together.
		let end = stroke(&mut trail, 0.0, 0.0, 3000.0);
		assert!(!trail.advance(end + 1000.0));
		let end = stroke(&mut trail, 50.0, end + 1000.0, 500.0);
		let now = shown(&trail, end);
		assert_eq!(now.runs, vec![31, 37], "both trails");
		assert!(now.points.iter().all(|p| p.fade == 1.0), "none aged");
	}

	#[test]
	fn the_idle_session_fades_as_one_from_its_oldest_point() {
		let mut trail = Trail::default();
		let end = stroke(&mut trail, 0.0, 0.0, 900.0);
		assert_eq!(trail.wake(end), Some(end + IDLE_MS), "a frame when the fade starts");
		assert!(!trail.advance(end + IDLE_MS - 1.0), "no frames while it waits");
		assert_eq!(shown(&trail, end + IDLE_MS - 1.0).points.len(), 10);
		// Halfway: dimmed to half, a quarter eaten (ease-in).
		let half = end + IDLE_MS + FADE_MS / 2.0;
		assert!(trail.advance(half));
		assert_eq!(trail.wake(half), None);
		let out = shown(&trail, half);
		assert!(out.points.iter().all(|p| p.fade == 0.5));
		assert!((out.points[0].at.x - 25.0).abs() < 1e-9, "eaten from the oldest end");
		assert_eq!(out.points.last().map(|p| p.at.x), Some(90.0), "the newest stays");
		assert!(!trail.advance(end + IDLE_MS + FADE_MS));
		assert!(!trail.visible() && shown(&trail, half).points.is_empty(), "gone");
	}

	#[test]
	fn pressing_while_it_fades_starts_afresh() {
		let mut trail = Trail::default();
		let end = stroke(&mut trail, 0.0, 0.0, 500.0);
		stroke(&mut trail, 50.0, end + IDLE_MS + 100.0, 300.0);
		assert_eq!(trail.runs.len(), 1);
	}

	#[test]
	fn moves_shorter_than_a_step_are_skipped() {
		let mut trail = Trail::default();
		trail.press(DVec2::ZERO, 0.0);
		trail.drag(DVec2::new(0.5, 0.0), 10.0, 1.0);
		trail.drag(DVec2::new(2.0, 0.0), 20.0, 1.0);
		assert_eq!(shown(&trail, 20.0).points.len(), 2);
	}

	#[test]
	fn the_laser_never_touches_the_document() {
		let mut core = core();
		let geo = Geo {
			form:       Form::Rect,
			w:          100.0,
			h:          100.0,
			stroke:     Stroke::default(),
			fill:       None,
			label:      Label::default(),
			fill_style: Default::default(),
			grown:      DVec2::ZERO,
		};
		let rect = core.new_shape(Kind::Geo(geo), DVec2::new(0.0, 0.0));
		let id = rect.id;
		core.commit(Change::from(Op::Put(rect)));
		core.mark();
		core.outbox.clear();
		let before = core.doc.snapshot();
		let mut laser = Laser::default();
		feed(&mut laser, &mut core, 'm', &mouse(300.0, 300.0, 0.0));
		assert_eq!(core.overlay.laser.dot, Some(DVec2::new(300.0, 300.0)), "hover shows the dot");
		drag(&mut laser, &mut core, &[
			mouse(50.0, 50.0, 10.0),
			mouse(60.0, 50.0, 20.0),
			mouse(80.0, 60.0, 30.0),
			mouse(120.0, 60.0, 40.0),
		]);
		assert_eq!(core.overlay.laser.points.len(), 4, "the trail shows");
		assert!(!tick(&mut core, 50.0), "no frames while it waits");
		assert!(tick(&mut core, 40.0 + IDLE_MS + 10.0), "every frame while it fades");
		assert_eq!(core.doc.snapshot(), before);
		assert!(core.outbox.is_empty() && core.selection.is_empty());
		assert!(!tick(&mut core, 2000.0));
		assert!(core.overlay.laser.points.is_empty(), "gone after the fade");
		core.undo();
		assert!(core.doc.shape(id).is_none(), "the last undo step is still the box");
	}

	#[test]
	fn escape_clears_the_trail_then_returns_to_select() {
		let mut editor = Editor::new(Snapshot::default(), 7);
		assert!(editor.run(crate::editor::Command::Tool(Tool::Laser)));
		editor.pointer_down(&mouse(100.0, 100.0, 0.0));
		editor.pointer_move(&mouse(200.0, 120.0, 10.0));
		editor.pointer_up(&mouse(200.0, 120.0, 20.0));
		assert!(!editor.overlay().laser.points.is_empty());
		assert!(editor.key_down(&Key::Escape, Modifiers::default()));
		assert!(editor.overlay().laser.points.is_empty(), "cleared at once");
		assert_eq!(editor.tool(), Tool::Laser);
		assert!(editor.key_down(&Key::Escape, Modifiers::default()));
		assert_eq!(editor.tool(), Tool::Select);
	}
}
