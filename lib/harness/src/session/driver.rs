//! The session lent to the main document's extensions as their [`Driver`].

use super::*;

/// The main document and the session around it as one of its extensions'
/// hooks reaches them.
pub(super) struct SessionDriver<'a, A: Harness> {
	/// The session (the extension taken out while this lives).
	pub(super) session: &'a mut Session<A>,
}

impl<A: Harness> Driver for SessionDriver<'_, A> {
	fn document(&mut self) -> &mut Document {
		Pane::doc(&mut self.session.app)
	}

	fn title(&self) -> String {
		self.session.docs[0].slot.title.clone()
	}

	fn now(&self) -> f64 {
		self.session.clock.now
	}

	fn listeners(&mut self, node: NodeId) -> Vec<(EventKind, bool)> {
		self.document().listeners(node)
	}

	fn remove_listeners(&mut self, node: NodeId, kind: EventKind) {
		self.document().off(node, kind);
	}

	fn input(&mut self, event: InputEvent) -> bool {
		self.session.pacing.wants = true;
		Pane::input(&mut self.session.app, event)
	}

	fn click(&mut self, node: NodeId) -> bool {
		self.session.pacing.wants = true;
		self.document().click(node)
	}

	fn state(&mut self) -> Value {
		self.session.app.state()
	}

	fn menus(&mut self) -> Value {
		Pane::menus(&mut self.session.app).map_or_else(no_menus_json, |m| m.json())
	}

	fn synced(&mut self) -> Synced<'_> {
		let target = self.session.target;
		self.session.synced(target)
	}

	fn synced_all(&mut self, each: &mut dyn FnMut(Synced<'_>)) {
		for i in 0..self.session.docs.len() {
			if self.session.docs[i].parked {
				continue;
			}
			each(self.session.synced(i));
		}
	}

	fn changed(&mut self) {
		self.session.docs[0].slot.frame_state.invalidate();
		self.session.pacing.wants = true;
		self.session.ext.changed = true;
	}

	fn emulate(&mut self, emulation: &Emulation) {
		let session = &mut *self.session;
		let was = std::mem::replace(&mut session.media.emulated, *emulation);
		session
			.media
			.system
			.emulated(*emulation)
			.apply(&mut session.app, &mut session.media.applied);
		if was.focused != emulation.focused {
			let focused = emulation.focused.unwrap_or(session.media.system.focused);
			Pane::window_focus(&mut session.app, focused);
			Pane::input(&mut session.app, InputEvent::WindowFocus(focused));
		}
		session.pacing.wants = true;
	}

	fn viewport(&self) -> (gfx::Size, f32) {
		let Viewport { width, height, scale } = self.session.docs[0].slot.viewport;
		(gfx::Size::new(width, height), scale)
	}

	fn set_viewport(&mut self, width: f32, height: f32, scale: Option<f32>) {
		let scale = scale.unwrap_or(self.session.docs[0].slot.viewport.scale);
		self
			.session
			.set_viewport(0, Viewport { width, height, scale });
		self.session.pacing.wants = true;
	}

	fn timeline(&mut self, timeline: Timeline) {
		let session = &mut *self.session;
		let now = session.clock.doc_now;
		match timeline {
			Timeline::Run { rate } => {
				session.thaw();
				session.clock.main.thaw(now);
				session.clock.main.set_rate(now, rate);
			},
			Timeline::Freeze => session.clock.main.freeze(now),
			Timeline::MotionAt(ms) => {
				session.clock.main.freeze(now);
				Pane::doc(&mut session.app).seek_animations(ms);
			},
		}
		session.pacing.wants = true;
	}

	fn run(&mut self, command: &str) -> Result<Value, String> {
		// The lent extension's own words find it out of place (`no
		// extension runs …`); other extensions' run.
		let head = command.split_whitespace().next().unwrap_or("");
		if head == "target" {
			return Err(aiden_i18n::tr!("control.not_extension", head = head));
		}
		let target = std::mem::replace(&mut self.session.target, 0);
		let (result, _) = self.session.control(command);
		self.session.target = target.min(self.session.docs.len() - 1);
		result.map(Option::unwrap_or_default)
	}

	fn copy(&mut self, text: &str) {
		self.session.host.clipboard =
			ClipboardData { text: Some(text.to_owned()), ..ClipboardData::default() };
	}

	fn gpu_memory(&mut self, largest: usize) -> Option<GpuMemory> {
		Some(GpuMemory {
			renderer: self.session.docs[0].slot.renderer.memory(largest),
			device:   self.session.gpu.allocated(),
		})
	}

	fn waker(&self) -> Wake {
		Wake::Channel(self.session.wake.tx.clone())
	}

	/// Headless frames follow the commands' virtual time: nothing to ask.
	fn request_frame_after(&mut self, _ms: f64) {}

	fn open(&mut self, opening: Opening) -> Result<(), String> {
		self.session.open_companion(opening);
		Ok(())
	}

	fn raise(&mut self, name: &'static str) -> bool {
		self
			.session
			.docs
			.iter()
			.any(|hosted| hosted.opened && hosted.slot.name == name)
	}

	fn close(&mut self, name: &'static str) {
		self.session.close_companion(name);
	}
}
