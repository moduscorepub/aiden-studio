//! A window's control channel: what drives a [`DocWindow`] by control lines
//! (`aiden-harness`'s live control hub) plugs into each window as it
//! opens ([`set_channels`]). The window keeps the channel's state
//! ([`Channel`]), calls its hooks after its events, wakes and frames
//! ([`ChannelHooks`]) and lends itself to them as a [`ChannelWindow`]: its
//! document, clocks, renderer and extensions. Without a channel a window
//! takes no control lines, and [`Driver::run`](crate::Driver::run) fails.

use std::{any::Any, cell::Cell};

use serde_json::{Map, Value as Json};
use aiden_platform::{Event, Host};
use aiden_ui::gfx::{Gpu, Renderer};

use crate::{Doc, DocClock, DocWindow, Pane, grammar::Token, perf::Perf};

/// A window's control channel: its state, which its hooks reach through
/// [`ChannelWindow::channel`], and the hooks the window calls.
pub struct Channel {
	/// The channel's state for this window.
	pub state: Box<dyn Any>,
	/// What the window calls.
	pub hooks: &'static ChannelHooks,
}

/// What a window calls on its [`Channel`].
#[derive(Clone, Copy, Debug)]
pub struct ChannelHooks {
	/// The window attached: lines for its name reach it from now on.
	pub attach: fn(&mut dyn ChannelWindow, &mut Host),
	/// Its document attached: the window takes the control sources the
	/// document added meanwhile.
	pub adopt:  fn(&mut dyn ChannelWindow),
	/// The window woke: it queues the lines its control sources brought.
	pub woke:   fn(&mut dyn ChannelWindow),
	/// Runs the window's queued lines (after it attached, and after every
	/// wake and frame) until one has to wait.
	pub pump:   fn(&mut dyn ChannelWindow, &mut Host),
	/// Runs one line for an extension ([`Driver::run`](crate::Driver::run)),
	/// replying at once.
	pub run:    fn(&mut dyn ChannelWindow, &mut Host, &str) -> Result<Json, String>,
}

/// A window as its control channel's hooks reach it (every [`DocWindow`]).
pub trait ChannelWindow {
	/// Its name for the control protocol's `target` (`main` for the first).
	fn name(&self) -> &'static str;
	/// Its title.
	fn title(&self) -> &str;
	/// Its channel's state ([`Channel::state`]).
	fn channel(&mut self) -> Option<&mut dyn Any>;
	/// Its document.
	fn pane(&mut self) -> &mut dyn Pane;
	/// The app's state as the `state` command reports it (`null` for a
	/// window other than the app's main one).
	fn state(&mut self) -> Json;
	/// App time (ms) of its last frame.
	fn now(&self) -> f64;
	/// Its document timeline (`freeze-anims`, `motion-at`).
	fn clock(&mut self) -> &mut DocClock;
	/// Brings the document up to date at the current document time.
	fn update(&mut self);
	/// Applies the active locale and refreshes localized UI and menus.
	fn sync_locale(&mut self);
	/// Delivers `event` as the host would, as injected input (its pointer's
	/// cursor shape is not pushed to the OS): whether it was handled.
	fn inject(&mut self, host: &mut Host, event: Event) -> bool;
	/// Closes the document's open context menu.
	fn close_popup(&mut self, host: &mut Host);
	/// Has its frames take the machine as saving power (`true`: endless
	/// animations sample at half the ambient rates) or not, over
	/// what the system reports, until it closes (`battery on|off`), from
	/// its next frame (asked for here) on.
	fn set_battery(&mut self, host: &mut Host, on: bool);
	/// Its frame timing.
	fn perf(&mut self) -> &mut Perf;
	/// Its GPU device, its renderer and its document, to render offscreen.
	fn gpu(&mut self) -> (&Gpu, &mut Renderer, &mut dyn Pane);
	/// Whether it shows the desktop through transparent pixels.
	fn transparent(&self) -> bool;
	/// Its surface may no longer show the document's last frame (it rendered
	/// offscreen): the next frame paints and renders.
	fn redraw(&mut self);
	/// Runs `line` (its `words`), a command of its extension whose set is
	/// named `set` ([`Extension::command`](crate::Extension::command)).
	///
	/// # Errors
	/// No extension of its runs `set`, or the command fails.
	fn command(
		&mut self,
		host: &mut Host,
		set: &str,
		line: &str,
		words: &[Token],
	) -> Result<Option<Json>, String>;
	/// Whether the last command of extension `set` replies later
	/// ([`Extension::awaits`](crate::Extension::awaits)).
	fn awaits(&self, set: &str) -> bool;
	/// The reply extension `set`'s command left for later, once ready
	/// ([`Extension::reply`](crate::Extension::reply)).
	fn reply(&mut self, host: &mut Host, set: &str) -> Option<Result<Option<Json>, String>>;
	/// Adds its extensions' entries to a `stats` reply
	/// ([`Extension::stats`](crate::Extension::stats)).
	fn stats(&mut self, stats: &mut Map<String, Json>);
}

type ChannelFactory = fn(bool) -> Channel;

thread_local! {
	/// How each window opened from now on gets its control channel
	/// ([`set_channels`]).
	static CHANNELS: Cell<Option<ChannelFactory>> = const { Cell::new(None) };
}

/// Gives each window this thread opens from now on the control channel
/// `make` builds: `true` for the app's own windows
/// (its main window, [`open_app`](crate::open_app)), `false` for others.
pub fn set_channels(make: fn(bool) -> Channel) {
	CHANNELS.set(Some(make));
}

/// The control channel of a window opening now (an app's own one: `app`).
pub fn channel(app: bool) -> Option<Channel> {
	CHANNELS.get().map(|make| make(app))
}

impl<D: Doc> DocWindow<D> {
	/// Its channel's hooks, when it has a channel.
	fn hooks(&self) -> Option<&'static ChannelHooks> {
		self.channel.as_ref().map(|channel| channel.hooks)
	}

	/// [`ChannelHooks::attach`].
	pub(crate) fn channel_attach(&mut self, host: &mut Host) {
		if let Some(hooks) = self.hooks() {
			(hooks.attach)(self, host);
		}
	}

	/// [`ChannelHooks::adopt`].
	pub(crate) fn channel_adopt(&mut self) {
		if let Some(hooks) = self.hooks() {
			(hooks.adopt)(self);
		}
	}

	/// [`ChannelHooks::woke`].
	pub(crate) fn channel_woke(&mut self) {
		if let Some(hooks) = self.hooks() {
			(hooks.woke)(self);
		}
	}

	/// [`ChannelHooks::pump`].
	pub(crate) fn pump(&mut self, host: &mut Host) {
		if let Some(hooks) = self.hooks() {
			(hooks.pump)(self, host);
		}
	}

	/// Runs `line` for an extension ([`ChannelHooks::run`]).
	///
	/// # Errors
	/// The window has no control channel, or the line fails.
	pub(crate) fn run_for_extension(&mut self, host: &mut Host, line: &str) -> Result<Json, String> {
		match self.hooks() {
			Some(hooks) => (hooks.run)(self, host, line),
			None => Err(aiden_i18n::tr!("control.no_channel", line = line)),
		}
	}
}

impl<D: Doc> ChannelWindow for DocWindow<D> {
	fn name(&self) -> &'static str {
		self.name
	}

	fn title(&self) -> &str {
		&self.title
	}

	fn channel(&mut self) -> Option<&mut dyn Any> {
		self.channel.as_mut().map(|channel| &mut *channel.state)
	}

	fn pane(&mut self) -> &mut dyn Pane {
		&mut *self.doc
	}

	fn state(&mut self) -> Json {
		self.app_state()
	}

	fn now(&self) -> f64 {
		self.now
	}

	fn clock(&mut self) -> &mut DocClock {
		&mut self.timeline
	}

	fn update(&mut self) {
		let now = self.doc_now();
		self.update_doc(now);
	}

	fn sync_locale(&mut self) {
		Self::sync_locale(self);
	}

	fn inject(&mut self, host: &mut Host, event: Event) -> bool {
		Self::inject(self, host, event)
	}

	fn close_popup(&mut self, host: &mut Host) {
		Self::close_popup(self, host);
	}

	fn set_battery(&mut self, host: &mut Host, on: bool) {
		self.battery = Some(on);
		host.request_frame();
	}

	fn perf(&mut self) -> &mut Perf {
		&mut self.perf
	}

	fn gpu(&mut self) -> (&Gpu, &mut Renderer, &mut dyn Pane) {
		(&self.gpu, &mut self.renderer, &mut *self.doc)
	}

	fn transparent(&self) -> bool {
		self.transparent
	}

	fn redraw(&mut self) {
		self.stale = true;
	}

	fn command(
		&mut self,
		host: &mut Host,
		set: &str,
		line: &str,
		words: &[Token],
	) -> Result<Option<Json>, String> {
		self.command_extension(host, set, line, words)
	}

	fn awaits(&self, set: &str) -> bool {
		self.extension_awaits(set)
	}

	fn reply(&mut self, host: &mut Host, set: &str) -> Option<Result<Option<Json>, String>> {
		self.reply_extension(host, set)
	}

	fn stats(&mut self, stats: &mut Map<String, Json>) {
		self.extensions.stats(self.doc.ui(), stats);
	}
}
