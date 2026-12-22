//! Test harness: an inspected app without a window ([`Fake`]) and a
//! devtools pair over it ([`Pair`]), for domain tests that drive requests
//! through the real agent and front-end.

use serde_json::{Value as Json, json};
use aiden_math::Vec2;
use aiden_thread::Wake;
use aiden_ui::{
	Document, EventKind, InputEvent, Modifiers, NodeId, Pointer, PointerButton, gfx::Size,
};
use aiden_window::{Driver, Emulation, GpuMemory, Lent, Opening, Synced, Timeline};

use crate::{Front, Inspector, Request};

/// An inspected app: a bare document with handlers of its own.
pub struct App {
	/// Its document.
	pub ui: Document,
}

impl aiden_window::Doc for App {
	fn ui(&mut self) -> &mut Document {
		&mut self.ui
	}
}

/// A [`Driver`] over an [`App`], recording what the agent asked of it.
pub struct Fake {
	/// The inspected app.
	pub app:      App,
	/// The viewport: size (CSS px), scale.
	pub viewport: (Size, f32),
	/// The media last emulated.
	pub media:    Emulation,
	/// The timeline last set.
	pub clock:    Option<Timeline>,
	/// Commands [`Driver::run`] received.
	pub ran:      Vec<String>,
	/// The clipboard.
	pub copied:   Option<String>,
	/// What [`Driver::state`] answers.
	pub state:    Json,
	/// The driver's clock ([`Driver::now`]), advanced by [`Pair::settle`].
	pub now:      f64,
	/// What [`Driver::gpu_memory`] answers (its list is not cut to size).
	pub gpu:      Option<GpuMemory>,
	/// The documents [`Driver::open`] opened, by name.
	pub opened:   Vec<&'static str>,
	/// The window title ([`Driver::title`]).
	pub title:    String,
	/// Runs inside [`Driver::set_viewport`], as the platform delivers other
	/// windows' events from inside a resize (Windows' `SetWindowPos`).
	pub resizing: Option<Box<dyn FnMut()>>,
}

impl Default for Fake {
	fn default() -> Self {
		let mut ui = Document::new();
		ui.set_viewport(1024.0, 768.0, 1.0);
		Self {
			app:      App { ui },
			viewport: (Size::new(1024.0, 768.0), 1.0),
			media:    Emulation::default(),
			clock:    None,
			ran:      Vec::new(),
			copied:   None,
			state:    json!({ "open": true }),
			now:      0.0,
			gpu:      None,
			opened:   Vec::new(),
			title:    String::from("Fake"),
			resizing: None,
		}
	}
}

impl Fake {
	/// The document, laid out at time `now_ms`.
	pub fn update(&mut self, now_ms: f64) -> &mut Document {
		self.app.ui.update(now_ms);
		&mut self.app.ui
	}
}

impl Driver for Fake {
	fn document(&mut self) -> &mut Document {
		&mut self.app.ui
	}

	fn title(&self) -> String {
		self.title.clone()
	}

	fn now(&self) -> f64 {
		self.now
	}

	fn listeners(&mut self, node: NodeId) -> Vec<(EventKind, bool)> {
		self.app.ui.listeners(node)
	}

	fn remove_listeners(&mut self, node: NodeId, kind: EventKind) {
		self.app.ui.off(node, kind);
	}

	fn input(&mut self, event: InputEvent) -> bool {
		self.app.ui.handle_input(event)
	}

	fn click(&mut self, node: NodeId) -> bool {
		self.app.ui.click(node)
	}

	fn state(&mut self) -> Json {
		self.state.clone()
	}

	fn menus(&mut self) -> Json {
		Json::Null
	}

	fn synced(&mut self) -> Synced<'_> {
		Synced {
			host:      None,
			doc:       Lent::new(&mut self.app),
			title:     &mut self.title,
			clipboard: None,
		}
	}

	fn synced_all(&mut self, each: &mut dyn FnMut(Synced<'_>)) {
		each(self.synced());
	}

	fn changed(&mut self) {}

	fn emulate(&mut self, emulation: &Emulation) {
		self.media = *emulation;
	}

	fn viewport(&self) -> (Size, f32) {
		self.viewport
	}

	fn set_viewport(&mut self, width: f32, height: f32, scale: Option<f32>) {
		self.viewport = (Size::new(width, height), scale.unwrap_or(self.viewport.1));
		self.app.ui.set_viewport(width, height, self.viewport.1);
		if let Some(resizing) = &mut self.resizing {
			resizing();
		}
	}

	fn timeline(&mut self, timeline: Timeline) {
		self.clock = Some(timeline);
	}

	fn run(&mut self, command: &str) -> Result<Json, String> {
		self.ran.push(command.to_owned());
		Ok(Json::Null)
	}

	fn copy(&mut self, text: &str) {
		self.copied = Some(text.to_owned());
	}

	fn gpu_memory(&mut self, _largest: usize) -> Option<GpuMemory> {
		self.gpu.clone()
	}

	fn waker(&self) -> Wake {
		Wake::Noop
	}

	fn request_frame_after(&mut self, _ms: f64) {}

	fn open(&mut self, opening: Opening) -> Result<(), String> {
		self.opened.push(opening.name());
		Ok(())
	}

	fn raise(&mut self, name: &'static str) -> bool {
		self.opened.contains(&name)
	}

	fn close(&mut self, name: &'static str) {
		self.opened.retain(|n| *n != name);
	}
}

/// An inspected [`Fake`] with its devtools open.
pub struct Pair {
	/// The inspected side.
	pub target:    Fake,
	/// The agent.
	pub inspector: Inspector,
	/// The devtools document.
	pub front:     Front,
	/// Document time of the next update (ms).
	now:           f64,
}

impl Default for Pair {
	fn default() -> Self {
		let (inspector, front) = Inspector::open("Fake");
		Self { target: Fake::default(), inspector, front, now: 0.0 }
	}
}

impl Pair {
	/// Sends `request` as the front-end would.
	pub fn send(&mut self, request: Request) {
		self.front.send(request);
	}

	/// Lets `ms` pass on the driver's clock, then [`Pair::settle`]s: what a
	/// change the app made on its own needs before a throttled panel
	/// republishes it.
	pub fn wait(&mut self, ms: f64) {
		self.now += ms;
		self.settle();
	}

	/// A mouse press and release of `button` at (`x`, `y`) in the devtools
	/// window, then [`Pair::settle`].
	pub fn press(&mut self, x: f32, y: f32, button: PointerButton) {
		let (pointer, mods) = (Pointer::MOUSE, Modifiers::default());
		for event in [
			InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods },
			InputEvent::PointerUp { x, y, button, pointer, mods },
		] {
			self.front.ui.handle_input(event);
		}
		self.settle();
	}

	/// The menus open in the devtools window, by their top-left corner; not
	/// one still drawn for its exit ([`aiden_kit::motion::leave`]).
	pub fn menus(&mut self) -> Vec<Vec2> {
		let ui = &mut self.front.ui;
		let mut menus = ui.query_all("body > .pop").unwrap_or_default();
		menus.retain(|&m| !ui.is_exiting(m));
		menus
			.into_iter()
			.map(|m| ui.rect(m).raw().origin())
			.collect()
	}

	/// One round trip: the inspected document updates a frame later, the
	/// agent serves, the front-end refreshes and lays out.
	pub fn settle(&mut self) {
		self.now += 1000.0 / 60.0;
		self.target.now = self.now;
		self.target.update(self.now);
		self.inspector.serve(&mut self.target);
		self.target.update(self.now);
		self.front.refresh();
		// The window's frame mounts the panels' virtual rows (`run_callbacks`).
		self.front.ui.settle_items();
		self.front.ui.update(self.now);
	}
}
