//! [`Pane`]: any [`Doc`] behind one object-safe interface, so drivers run
//! an app's documents of different types side by side.

use aiden_thread::Wake;
use aiden_ui::{
	Document, InputEvent, Preferences, a11y::accesskit::ActionRequest, color::Rgba, gfx,
};

use crate::{Clipboard, Doc, FrameState, FrameTick, FrameWork, Lent, Menus, RenderOptions};

/// A document as drivers see it (implemented for every [`Doc`]).
pub trait Pane {
	/// The document.
	fn doc(&mut self) -> &mut Document;
	/// The document for a synchronous host inspection between frames. Fit
	/// outstanding changes without advancing either clock or firing timers.
	fn inspect_document(&mut self) -> &mut Document;
	/// Feeds one input event; returns whether a handler took it.
	fn input(&mut self, event: InputEvent) -> bool;
	/// Performs an assistive-technology action
	/// ([`Document::accessibility_action`]); returns whether it was performed.
	fn accessibility_action(&mut self, request: &ActionRequest) -> bool;
	/// [`GpuPolicy::opened`](crate::GpuPolicy::opened).
	fn gpu_opened(&mut self, info: &gfx::GpuInfo);
	/// [`Doc::waker`].
	fn waker(&mut self, wake: Wake);
	/// [`Doc::tick`], for drivers settling outside display frames.
	fn tick(&mut self, now_ms: f64) -> bool;
	/// Advances the app part of a display frame as in a window.
	fn begin_frame(&mut self, state: &mut FrameState, now: f64, doc_now: f64) -> FrameTick;
	/// Advances the document part of a display frame as in a window.
	fn finish_frame(&mut self, state: &mut FrameState, tick: FrameTick) -> FrameWork;
	/// [`Doc::clock_work`].
	fn clock_work(&mut self) -> bool;
	/// The frame pipeline ([`crate::update`]).
	fn update(&mut self, now_ms: f64) -> bool;
	/// [`Doc::refresh`].
	fn refresh(&mut self);
	/// [`Doc::locale_changed`], after applying the active locale to the
	/// document.
	fn locale_changed(&mut self);
	/// Delivers the events aiden-ui queued ([`Document::dispatch_pending`]);
	/// returns whether a handler ran.
	fn dispatch_pending(&mut self) -> bool;
	/// Has the document follow the system's preferences `system`
	/// ([`Doc::preferences`]) where they changed since `before` (all of
	/// them when `None`).
	fn preferences(&mut self, system: Preferences, before: Option<Preferences>);
	/// [`Doc::background`].
	fn background(&mut self) -> Rgba;
	/// [`GpuPolicy::render_options`](crate::GpuPolicy::render_options).
	fn render_options(&mut self) -> RenderOptions;
	/// Document time (ms) of the earliest pending timer.
	fn next_timer_due(&mut self) -> Option<f64>;
	/// Document time (ms) of the earliest app or input deadline, leaving out
	/// motion samples ([`Document::next_app_timer_due`]).
	fn next_app_timer_due(&mut self) -> Option<f64>;
	/// [`Doc::menus`].
	fn menus(&mut self) -> Option<&mut Menus>;
	/// [`Doc::menu_action`].
	fn menu_action(&mut self, id: &str);
	/// [`Doc::menu_closed`].
	fn menu_closed(&mut self);
	/// [`Doc::paste`].
	fn paste(&mut self, clipboard: &dyn Clipboard) -> bool;
	/// [`Doc::window_focus`].
	fn window_focus(&mut self, focused: bool);
	/// It lent to an extension's hook.
	fn lent(&mut self) -> Lent<'_>;
}

impl<D: Doc> Pane for D {
	fn doc(&mut self) -> &mut Document {
		self.ui()
	}

	fn inspect_document(&mut self) -> &mut Document {
		crate::inspect_document(self)
	}

	fn input(&mut self, event: InputEvent) -> bool {
		self.ui().handle_input(event)
	}

	fn accessibility_action(&mut self, request: &ActionRequest) -> bool {
		self.ui().accessibility_action(request)
	}

	fn gpu_opened(&mut self, info: &gfx::GpuInfo) {
		if let Some(gpu) = Doc::gpu(self) {
			gpu.opened(info);
		}
	}

	fn waker(&mut self, wake: Wake) {
		self.ui().set_work_wake(wake.clone());
		Doc::waker(self, wake);
	}

	fn tick(&mut self, now_ms: f64) -> bool {
		Doc::tick(self, now_ms)
	}

	fn begin_frame(&mut self, state: &mut FrameState, now: f64, doc_now: f64) -> FrameTick {
		state.begin(self, now, doc_now)
	}

	fn finish_frame(&mut self, state: &mut FrameState, tick: FrameTick) -> FrameWork {
		state.finish(self, tick)
	}

	fn clock_work(&mut self) -> bool {
		Doc::clock_work(self)
	}

	fn update(&mut self, now_ms: f64) -> bool {
		crate::update(self, now_ms)
	}

	fn refresh(&mut self) {
		Doc::refresh(self);
	}

	fn locale_changed(&mut self) {
		self.ui().sync_locale();
		Doc::locale_changed(self);
	}

	fn dispatch_pending(&mut self) -> bool {
		let delivered = self.ui().dispatch_pending();
		self.document_frame_done();
		delivered
	}

	fn preferences(&mut self, system: Preferences, before: Option<Preferences>) {
		crate::window::follow_preferences(self, system, before);
	}

	fn background(&mut self) -> Rgba {
		Doc::background(self)
	}

	fn render_options(&mut self) -> RenderOptions {
		crate::render_options(self)
	}

	fn next_timer_due(&mut self) -> Option<f64> {
		self.ui().next_timer_due()
	}

	fn next_app_timer_due(&mut self) -> Option<f64> {
		self.ui().next_app_timer_due()
	}

	fn menus(&mut self) -> Option<&mut Menus> {
		Doc::menus(self)
	}

	fn menu_action(&mut self, id: &str) {
		Doc::menu_action(self, id);
	}

	fn menu_closed(&mut self) {
		Doc::menu_closed(self);
	}

	fn paste(&mut self, clipboard: &dyn Clipboard) -> bool {
		Doc::paste(self, clipboard)
	}

	fn window_focus(&mut self, focused: bool) {
		Doc::window_focus(self, focused);
	}

	fn lent(&mut self) -> Lent<'_> {
		Lent::new(self)
	}
}
