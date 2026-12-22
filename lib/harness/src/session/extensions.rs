//! Context menus, companion documents, the main document's extensions and the
//! system media they see.

use aiden_math::Vec2;

use super::*;

impl<A: Harness> Session<A> {
	/// Opens and closes the documents' requested context menus, then lends
	/// each document to its extensions with the headless clipboard
	/// ([`Extension::synced`](aiden_window::Extension::synced)).
	pub(super) fn settle_menus(&mut self) {
		for i in 0..self.docs.len() {
			if self.docs[i].parked {
				continue;
			}
			let pane = self.pane(i);
			if pane.menus().is_some_and(Menus::settle) {
				popup_closed(pane);
				self.docs[i].slot.frame_state.invalidate();
				self.pacing.wants = true;
			}
			let mut extensions = std::mem::take(&mut self.docs[i].slot.extensions);
			if extensions.synced(&mut self.synced(i)) {
				self.docs[i].slot.frame_state.invalidate();
				self.pacing.wants = true;
			}
			self.docs[i].slot.extensions = extensions;
		}
	}

	/// Document `i` with its title and the headless clipboard, as an
	/// extension's [`Extension::synced`](aiden_window::Extension::synced) gets
	/// them.
	pub(super) fn synced(&mut self, i: usize) -> Synced<'_> {
		let hosted = &mut self.docs[i];
		let doc = match &mut hosted.pane {
			HostedPane::App => Lent::new(&mut self.app),
			HostedPane::Companion(pane) => pane.lent(),
		};
		Synced {
			host: None,
			doc,
			title: &mut hosted.slot.title,
			clipboard: Some(&mut self.host.clipboard),
		}
	}

	/// Opens `opening` (an extension's document) as a companion of the main
	/// document.
	pub(super) fn open_companion(&mut self, opening: Opening) {
		let (name, options, mut doc) = opening.into_pane();
		doc.doc().sync_locale();
		let viewport = Viewport::of(&options, self.docs[0].slot.viewport.scale);
		doc.gpu_opened(&self.gpu.info);
		doc.waker(Wake::Channel(self.wake.tx.clone()));
		doc.preferences(self.media.system.preferences(), None);
		set_pace(doc.doc(), self.pace(), self.interacting());
		let slot = Slot {
			name,
			title: options.title,
			renderer: Renderer::new(&self.gpu),
			viewport,
			frame_state: FrameState::default(),
			transparent: false,
			pointer: Vec2::new(viewport.width / 2.0, viewport.height / 2.0),
			touches: synth::Touches::default(),
			held: Modifiers::default(),
			extensions: A::extensions(),
		};
		let pane = HostedPane::Companion(doc);
		self
			.docs
			.push(Hosted { pane, slot, opened: true, parked: false });
		self.pacing.wants = true;
		// Its first frames show it; while the extensions are served, the
		// frame serving them goes on to update it.
		if !self.ext.serving {
			self.frame();
			self.frame();
		}
	}

	/// Closes the companion `name` an extension opened, parked or not.
	pub(super) fn close_companion(&mut self, name: &'static str) {
		let Some(i) = self
			.docs
			.iter()
			.position(|hosted| hosted.opened && hosted.slot.name == name)
		else {
			return;
		};
		let (pane, slot, _) = self.parts(i);
		release_images(pane.doc(), &mut slot.renderer);
		self.docs.remove(i);
		if self.target >= i {
			self.target = 0;
		}
		self.pacing.wants = true;
		if !self.ext.serving {
			self.frame();
		}
	}

	/// Lends the session to `hook` of each of the main document's
	/// extensions in turn, until one returns `true` (when `first`) or
	/// through all of them: whether any returned `true`.
	pub(super) fn lend(
		&mut self,
		first: bool,
		mut hook: impl FnMut(&mut dyn aiden_window::Extension<A>, &mut dyn Driver) -> bool,
	) -> bool {
		let mut any = false;
		for i in 0..self.docs[0].slot.extensions.len() {
			let mut extension = self.docs[0].slot.extensions.take(i);
			any |= hook(&mut *extension, &mut SessionDriver { session: self });
			self.docs[0].slot.extensions.put(i, extension);
			if any && first {
				break;
			}
		}
		any
	}

	/// Serves the main document's extensions ([`Extension::serve`], after
	/// its update). Returns whether one changed the main document (the
	/// frame then updates it again).
	///
	/// Commands they run advance the session while they hold their state
	/// (the devtools' agent, its link): the companions they opened sit out
	/// meanwhile.
	///
	/// [`Extension::serve`]: aiden_window::Extension::serve
	pub(super) fn serve_extensions(&mut self) -> bool {
		// The frames commands they run take serve none of them again.
		if self.ext.serving || self.docs[0].slot.extensions.is_empty() {
			return false;
		}
		self.ext.serving = true;
		self.set_parked(true);
		let changed = self.lend(false, |extension, driver| extension.serve(driver));
		self.set_parked(false);
		self.ext.serving = false;
		changed
	}

	/// Parks (or brings back) the companions the main document's extensions
	/// opened ([`Hosted::parked`]).
	pub(super) fn set_parked(&mut self, parked: bool) {
		for hosted in &mut self.docs {
			if hosted.opened {
				hosted.parked = parked;
			}
		}
	}

	/// The index of the document `name` not parked.
	pub(super) fn shown(&self, name: &str) -> Option<usize> {
		self
			.docs
			.iter()
			.position(|hosted| !hosted.parked && hosted.slot.name == name)
	}

	/// Shows `event`, about to reach the main document, to its extensions
	/// first ([`Extension::intercept`](aiden_window::Extension::intercept)):
	/// whether one took it.
	pub(super) fn intercept_extensions(&mut self, event: &InputEvent) -> bool {
		self.lend(true, |extension, driver| extension.intercept(driver, event))
	}

	/// Runs `line`, a command of the main document's extension whose set is
	/// `set` ([`Extension::command`](aiden_window::Extension::command)).
	pub(super) fn extension_command(
		&mut self,
		set: &str,
		line: &str,
	) -> Result<Option<Value>, String> {
		let tokens = tokenize(line)?;
		let Some(i) = self.docs[0].slot.extensions.find(set) else {
			return Err(aiden_i18n::tr!("control.extension_missing", set = set));
		};
		let mut extension = self.docs[0].slot.extensions.take(i);
		self.ext.changed = false;
		let result = extension.command(&mut SessionDriver { session: self }, line, &tokens);
		if !matches!(result, Ok(None)) || !extension.awaits() {
			self.docs[0].slot.extensions.put(i, extension);
			// What it handed the documents shows, its own hooks back in place.
			if std::mem::take(&mut self.ext.changed) {
				self.frame();
			}
			return result;
		}
		// Its reply comes later: once the command's frame went by.
		self.frame();
		let reply = extension.reply(&mut SessionDriver { session: self });
		self.docs[0].slot.extensions.put(i, extension);
		let head = tokens.first().map_or("", |t| t.text.as_str());
		reply.unwrap_or_else(|| Err(aiden_i18n::tr!("control.extension_no_reply", head = head)))
	}

	/// Changes the system settings by `change`: the companions follow the
	/// change, the main document too ([`Self::push_media`]).
	pub(super) fn set_media(&mut self, change: impl FnOnce(&mut SystemMedia)) {
		let before = self.media.system.preferences();
		change(&mut self.media.system);
		let system = self.media.system.preferences();
		for i in 1..self.docs.len() {
			if self.docs[i].parked {
				continue;
			}
			self.pane(i).preferences(system, Some(before));
		}
		self.push_media();
	}

	/// Tells the main document the system settings, with the extensions'
	/// overrides, that changed since it last heard, and draws a frame.
	pub(super) fn push_media(&mut self) {
		let media = self.media.system.emulated(self.media.emulated);
		media.apply(&mut self.app, &mut self.media.applied);
		self.pacing.wants = true;
		self.frame();
	}

	/// Document `i`'s timeline time (ms): the main document's runs on the
	/// extensions' timeline.
	pub(super) fn time_of(&self, i: usize) -> f64 {
		if i == 0 {
			self.clock.main.at(self.clock.doc_now)
		} else {
			self.clock.doc_now
		}
	}

	/// Hands the frame `sample` to the main document's extensions
	/// ([`Extension::frame`](aiden_window::Extension::frame)).
	pub(super) fn frame_extensions(&mut self, sample: &perf::Sample, gpu: Option<f64>) {
		let (events, wakes) = self.profile.perf.as_ref().map_or_default(Perf::pending);
		let timing = FrameTiming { sample, gpu, events, wakes, at: self.clock.now };
		self.docs[0].slot.extensions.frame(&timing);
	}

	/// The names of the documents not parked, comma-separated.
	pub(super) fn names(&self) -> String {
		self
			.docs
			.iter()
			.filter(|hosted| !hosted.parked)
			.map(|hosted| hosted.slot.name)
			.collect::<Vec<_>>()
			.join(", ")
	}
}
