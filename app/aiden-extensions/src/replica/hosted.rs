//! A connection-private UI VM run for a window without Luau (a browser): the
//! plugin worker's headless pane replicas and the daemon's built-in bundled
//! views share it. It owns the script, the replay image and the revision; the
//! caller owns routing, so a frame only ever goes back to the connection
//! that opened it.
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use super::{Scene, Script, UiEvent, UiOp};
use crate::clock::Clock;

/// What one step produced for the window.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
	/// The operations replace the window's image (a frame with `base == 0`).
	pub reset: bool,
	/// Keyed operations, or the complete image when `reset`.
	pub ops:   Vec<UiOp>,
	/// What the script addressed to its service or provider with `ui.send`.
	pub sent:  Vec<UiEvent>,
}

/// One private VM, its replay image and its revision. Its timers run on the
/// owner's [`Clock`]: real time in a daemon, a headless session's virtual
/// time in a manually driven worker.
pub struct Hosted {
	script:   Option<Script>,
	scene:    Scene,
	revision: u64,
	clock:    Clock,
	/// The clock's instant the script's time 0 stands for.
	origin:   Instant,
}
impl Default for Hosted {
	fn default() -> Self {
		Self::new(Clock::default())
	}
}
impl Hosted {
	/// A VM slot whose timers follow `clock`.
	pub fn new(clock: Clock) -> Self {
		let origin = clock.now();
		Self { script: None, scene: Scene::default(), revision: 0, clock, origin }
	}

	fn now(&self) -> f64 {
		self
			.clock
			.now()
			.saturating_duration_since(self.origin)
			.as_secs_f64()
			* 1000.0
	}

	/// The revision last committed; zero before the first frame.
	pub const fn revision(&self) -> u64 {
		self.revision
	}

	/// Whether a script runs (not the fault card, not disabled).
	pub const fn running(&self) -> bool {
		self.script.is_some()
	}

	/// Mount a fresh VM from `make`, replacing any previous one and its
	/// timers.
	pub fn open(&mut self, make: impl FnOnce() -> Result<Script, String>, data: &Json) -> Step {
		self.retire();
		self.scene = Scene::default();
		let now = self.now();
		let r = make().and_then(|vm| {
			vm.clock(now);
			let ops = vm.model(true, data);
			self.script = Some(vm);
			ops
		});
		self.settle(r, true)
	}

	/// Render a new model.
	pub fn model(&mut self, data: &Json) -> Step {
		let now = self.now();
		let Some(vm) = &self.script else {
			return Step::default();
		};
		vm.clock(now);
		let r = vm.model(false, data);
		self.settle(r, false)
	}

	/// Deliver a window event. On the fault card, `retry` remounts with
	/// `make` and `disable` clears the pane.
	pub fn input(
		&mut self,
		ev: &UiEvent,
		make: impl FnOnce() -> Result<Script, String>,
		data: &Json,
	) -> Step {
		let now = self.now();
		let Some(vm) = &self.script else {
			return match (ev.key.as_str(), ev.name.as_str()) {
				("retry", "click") => self.open(make, data),
				("disable", "click") => {
					self.scene = Scene::default();
					Step { reset: true, ..Step::default() }
				},
				_ => Step::default(),
			};
		};
		vm.clock(now);
		let r = vm.event(ev);
		self.settle(r, false)
	}

	/// When the earliest timer of the script comes due, on its clock (wait
	/// for it with [`Clock::wait`]).
	pub fn due(&self) -> Option<Instant> {
		let ms = self.script.as_ref()?.next_timer()?;
		Some(self.origin + Duration::from_secs_f64(ms.max(0.0) / 1000.0))
	}

	/// Whether a timer is due now on its clock.
	pub fn is_due(&self) -> bool {
		self.due().is_some_and(|at| at <= self.clock.now())
	}

	/// Run the timers due now.
	pub fn tick(&mut self) -> Step {
		let now = self.now();
		let Some(vm) = &self.script else {
			return Step::default();
		};
		let r = vm.run_timers(now);
		self.settle(r, false)
	}

	/// Settle what the script's capabilities published (answered calls,
	/// subscribed revisions, list windows): the turn after its wake (given to
	/// [`Script::listen`]) fired.
	pub fn refresh(&mut self) -> Step {
		let now = self.now();
		let Some(vm) = &self.script else {
			return Step::default();
		};
		vm.clock(now);
		let r = vm.refresh();
		self.settle(r, false)
	}

	/// The current complete image, for a window that lost its replica.
	pub fn resync(&self) -> Step {
		Step { reset: true, ops: self.scene.checkpoint(), sent: Vec::new() }
	}

	/// Record that a frame with `revision` carries `reset`'s operations;
	/// returns the frame's `base`.
	pub fn commit(&mut self, reset: bool, revision: u64) -> u64 {
		let base = if reset { 0 } else { self.revision };
		self.revision = revision;
		base
	}

	fn settle(&mut self, r: Result<Vec<UiOp>, String>, reset: bool) -> Step {
		let sent = self
			.script
			.as_ref()
			.map(Script::take_sent)
			.unwrap_or_default();
		match r.and_then(|ops| self.scene.patch(&ops).map(|()| ops)) {
			Ok(ops) => {
				let ops = if reset { self.scene.checkpoint() } else { ops };
				Step { reset, ops, sent }
			},
			Err(error) => {
				self.retire();
				self.scene = Scene::default();
				let card = [
					UiOp::El("error".into(), String::new(), "p".into()),
					UiOp::Text("error".into(), error),
					UiOp::El("retry".into(), String::new(), "button".into()),
					UiOp::Text("retry".into(), "Reload".into()),
					UiOp::Bind("retry".into(), "click".into()),
					UiOp::El("disable".into(), String::new(), "button".into()),
					UiOp::Text("disable".into(), "Disable".into()),
					UiOp::Bind("disable".into(), "click".into()),
				];
				self.scene.patch(&card).expect("fixed error card");
				self.resync()
			},
		}
	}

	fn retire(&mut self) {
		if let Some(vm) = self.script.take()
			&& let Err(error) = vm.finish()
		{
			tracing::debug!(%error, "UI unmount failed");
		}
	}
}
impl Drop for Hosted {
	fn drop(&mut self) {
		self.retire();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const COUNTER: &str = r#"local n = 0
return {
	mount = function(ui, m) ui.el("n", "", "button"); ui.text("n", m.label .. n); ui.bind("n", "click") end,
	update = function(ui, m) ui.text("n", m.label .. n) end,
	event = function(ui, ev)
		if ev.primary then error("boom") end
		n += 1; ui.text("n", tostring(n)); ui.send("n", "count", tostring(n))
	end,
}"#;

	#[test]
	fn timers_follow_a_manual_worker_clock_not_wall_time() {
		let clock = Clock::manual();
		let mut h = Hosted::new(clock.clone());
		let source = r#"return {mount=function(ui)ui.el("t","","p");ui.after(50,function(u)u.text("t","due")end)end}"#;
		h.open(|| Script::new(source), &Json::Null);
		let due = h.due().unwrap();
		assert_eq!(due, clock.now() + Duration::from_millis(50));
		std::thread::sleep(Duration::from_millis(60));
		assert!(!h.is_due(), "wall time does not move a manual clock");
		assert_eq!(clock.wait(due), None);
		clock.set(49.0);
		assert!(!h.is_due());
		assert!(h.tick().ops.is_empty());
		clock.set(50.0);
		assert!(h.is_due());
		assert_eq!(h.tick().ops, [UiOp::Text("t".into(), "due".into())]);
		assert_eq!(h.due(), None);
	}

	#[test]
	fn reconnect_replays_one_deterministic_image_and_faults_stay_private() {
		let data = serde_json::json!({"label": "#"});
		let make = || Script::new(COUNTER);
		let mut a = Hosted::default();
		let first = a.open(make, &data);
		assert!(first.reset);
		assert_eq!(a.commit(first.reset, 1), 0);
		let click = UiEvent::named("n", "click", "");
		let step = a.input(&click, make, &data);
		assert_eq!(step.ops, [UiOp::Text("n".into(), "1".into())]);
		assert_eq!(step.sent, [UiEvent::named("n", "count", "1")]);
		assert_eq!(a.commit(step.reset, 2), 1);
		// A window that reconnects gets the folded image, not the history.
		let again = a.resync();
		assert!(again.reset);
		assert_eq!(again.ops, [
			UiOp::El("n".into(), String::new(), "button".into()),
			UiOp::Text("n".into(), "1".into()),
			UiOp::Bind("n".into(), "click".into()),
		]);
		// Another connection's VM starts from the same model, untouched.
		let mut b = Hosted::default();
		assert_eq!(b.open(make, &data).ops, first.ops);
		// A fault replaces only `a` with its card; retry remounts it.
		let boom = UiEvent {
			mods: crate::replica::Mods { primary: true, ..Default::default() },
			..click.clone()
		};
		let card = a.input(&boom, make, &data);
		assert!(card.reset && !a.running());
		assert!(
			card
				.ops
				.contains(&UiOp::Bind("retry".into(), "click".into()))
		);
		assert!(b.running());
		let back = a.input(&UiEvent::named("retry", "click", ""), make, &data);
		assert!(back.reset && a.running());
		assert_eq!(back.ops, first.ops);
	}
}
