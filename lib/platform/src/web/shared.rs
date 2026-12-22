//! State shared by the [`Host`], the DOM listeners and the
//! [`Mount`](super::Mount): the app, re-entrancy queue, frame clock, geometry,
//! text-input, menu, accessibility and drag-and-drop state.

use std::{
	borrow::Cow,
	cell::{Cell, RefCell},
	rc::{Rc, Weak},
};

use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{
	AddEventListenerOptions, ClipboardEvent, Document, EventTarget, FocusOptions, HtmlCanvasElement,
	HtmlElement, HtmlTextAreaElement, MediaQueryList, Performance, ResizeObserver, Window,
};

#[cfg(feature = "notifications")]
use super::notify::{self, Notifications};
use super::{
	a11y::{FocusMove, Mirror},
	clipboard::Clipboard,
	dialog::{self, Dialogs},
	drag::{self, Drag},
	events::Gesture,
	host::Host,
	menu::{PendingPopup, Popup},
	system::{self, System},
	webview::WebViews,
};
use crate::{
	App, Cursor, DRect, DSize, DVec2, Event, FrameTime, Keymap, conventions::Press, menu::Entry,
};

/// Media query for the dark color scheme.
pub const DARK_QUERY: &str = "(prefers-color-scheme: dark)";
/// Media query for the Reduce Motion setting.
pub const REDUCE_MOTION_QUERY: &str = "(prefers-reduced-motion: reduce)";
/// Media query for reduced transparency (false in browsers lacking it).
#[cfg(feature = "reduce-transparency")]
pub const REDUCE_TRANSPARENCY_QUERY: &str = "(prefers-reduced-transparency: reduce)";
/// Media query for the preference for higher contrast.
pub const INCREASE_CONTRAST_QUERY: &str = "(prefers-contrast: more)";
/// Media query for a touch-first device: its primary pointer is a finger.
const TOUCH_FIRST_QUERY: &str = "(pointer: coarse)";

/// Whether the page runs on a touch-first device, such as a phone's or a
/// tablet's browser: `pointer: coarse` (its primary pointer is a finger).
///
/// It needs no [`Host`](super::Host): a web boot asks before there is one.
pub fn touch_first() -> bool {
	web_sys::window()
		.and_then(|window| window.match_media(TOUCH_FIRST_QUERY).ok().flatten())
		.is_some_and(|list| list.matches())
}

/// Smallest font size (CSS px) of the text-input element: iOS Safari zooms
/// the page into a focused field whose text is smaller.
pub const INPUT_FONT_MIN: f64 = 16.0;

/// The app together with the host handle it is called with.
pub struct Client {
	/// The application.
	app:  Box<dyn App>,
	/// The handle passed to every callback.
	host: Host,
}

/// Work that arrived while the app was already being called (re-entrancy).
enum Queued {
	/// An event to deliver.
	Event(Event),
	/// A resize (+ synchronous frame) to run.
	Resize,
	/// A [`Proxy::wake`](crate::Proxy::wake) to deliver.
	Wake,
}

/// A DOM listener registered by the host, removed on unmount (or, for a
/// context menu's, when the menu closes).
pub struct Listener {
	/// Where it listens.
	target:   EventTarget,
	/// Event type.
	kind:     &'static str,
	/// Registered for the capture phase.
	capture:  bool,
	/// The JS function wrapping the handler.
	callback: Callback<web_sys::Event>,
}

impl Listener {
	/// Unregisters the listener.
	pub fn remove(self) {
		let _ = self.target.remove_event_listener_with_callback_and_bool(
			self.kind,
			self.callback.as_ref().unchecked_ref(),
			self.capture,
		);
	}
}

/// A JS callback taking one argument.
type Callback<A> = Closure<dyn FnMut(A)>;

/// A DOM event handler of the host.
pub type Handler = fn(&Shared, &web_sys::Event);

/// Everything the host keeps per mounted canvas.
pub struct Shared {
	/// This state, for callbacks registered after mounting.
	this:                    Weak<Self>,
	/// The browser window.
	pub window:              Window,
	/// The page.
	pub document:            Document,
	/// The clock behind [`Host::now`].
	performance:             Performance,
	/// The canvas the app renders into.
	pub canvas:              HtmlCanvasElement,
	/// Hidden element that receives typing and IME composition while text
	/// input is on.
	pub textarea:            HtmlTextAreaElement,
	/// Keyboard conventions of the platform.
	pub keymap:              Keymap,
	/// The app and host; `None` while a callback runs (and after unmount).
	client:                  RefCell<Option<Client>>,
	/// Listeners, timers and the app are live.
	mounted:                 Cell<bool>,
	/// [`Host::quit`] was called: unmount once the callback returns.
	quit:                    Cell<bool>,
	/// Events, resizes and wakes that arrived re-entrantly.
	queued:                  RefCell<Vec<Queued>>,
	/// The app asked for another frame.
	frame_requested:         Cell<bool>,
	/// Pending `requestAnimationFrame` handle.
	animation_frame:         Cell<Option<i32>>,
	/// Timestamp of the previous animation frame, in ms.
	last_frame:              Cell<f64>,
	/// Measured display refresh interval, in seconds.
	refresh_interval:        Cell<f64>,
	/// The user's ceiling and the last frame that actually ran.
	frame_gate:              crate::FrameGate,
	/// A callback requested immediately from its predecessor measures a display
	/// refresh; a callback requested after idling may have missed refreshes.
	raf_chained:             Cell<bool>,
	cap_period:              Cell<Option<f64>>,
	/// Pending `request_frame_after` timeout handle.
	timer:                   Cell<Option<i32>>,
	/// [`Host::now`] at which `timer` fires.
	timer_deadline:          Cell<f64>,
	/// Animation-frame callback.
	on_animation_frame:      RefCell<Option<Callback<f64>>>,
	/// Timeout callback.
	on_timer:                RefCell<Option<Closure<dyn FnMut()>>>,
	/// Watches the canvas's CSS content box.
	resize_observer:         RefCell<Option<(ResizeObserver, Callback<js_sys::Array>)>>,
	/// Media query matching only the current `devicePixelRatio`, and its
	/// change callback.
	scale_query:             RefCell<Option<(MediaQueryList, Callback<web_sys::Event>)>>,
	/// DOM listeners.
	listeners:               RefCell<Vec<Listener>>,
	/// Canvas CSS size in points.
	size:                    Cell<DSize>,
	/// Device px per CSS px.
	scale:                   Cell<f64>,
	/// Size and scale last delivered to [`App::resized`].
	delivered:               Cell<Option<(DSize, f64)>>,
	/// Requested cursor.
	cursor:                  Cell<Cursor>,
	/// Typing hid the pointer ([`Shared::hide_pointer`]) until the mouse moves.
	typing_hidden:           Cell<bool>,
	/// Client position (CSS px) of the last mouse `pointermove`, to tell
	/// motion from the moves browsers repeat in place.
	mouse_at:                Cell<Option<(i32, i32)>>,
	/// Caret rect of the focused text field; `Some` enables text input.
	pub caret:               Cell<Option<DRect>>,
	/// The app reported a finger tap ([`Host::tapped`](crate::Host::tapped))
	/// since the finger touched down: its lift may raise the software
	/// keyboard.
	pub touch_tapped:        Cell<bool>,
	/// A non-empty IME composition was reported.
	pub marked:              Cell<bool>,
	/// Clipboard contents from the last paste or clipboard write.
	pub clipboard:           Clipboard,
	/// The copy or cut event being dispatched, whose clipboard data
	/// [`Host::set_clipboard`] writes.
	pub clipboard_event:     RefCell<Option<ClipboardEvent>>,
	/// Clipboard data was written into `clipboard_event`.
	pub clipboard_wrote:     Cell<bool>,
	/// The canvas or its text-input element has keyboard focus.
	pub focused:             Cell<bool>,
	/// The canvas is the fullscreen element.
	pub fullscreen:          Cell<bool>,
	/// Last reported dark color scheme.
	pub dark:                Cell<bool>,
	/// Last reported Reduce Motion setting.
	pub reduce_motion:       Cell<bool>,
	/// Last reported Reduce Transparency setting.
	#[cfg(feature = "reduce-transparency")]
	pub reduce_transparency: Cell<bool>,
	/// Last reported preference for higher contrast.
	pub increase_contrast:   Cell<bool>,
	/// Previous press, for click counting.
	pub last_press:          Cell<Option<Press>>,
	/// Previous primary pen or touch press, for tap counting.
	pub last_tap:            Cell<Option<Press>>,
	/// Pen and touch contacts down on the canvas (pointer ids), in press
	/// order.
	pub contacts:            RefCell<Vec<i32>>,
	/// The Safari trackpad pinch or rotation in progress.
	pub gesture:             Cell<Option<Gesture>>,
	/// Pointer of the last press on the canvas (which captures it).
	pub pointer_id:          Cell<Option<i32>>,
	/// Pointer whose press dismissed a context menu: its moves and release
	/// are not the app's.
	pub dismissed_press:     Cell<Option<i32>>,
	/// The window menu resolved for the page, whose accelerators unconsumed
	/// key-downs trigger.
	pub menu:                RefCell<Vec<Entry>>,
	/// Context menu requested by the running callback, shown once it returns.
	pub pending_popup:       RefCell<Option<PendingPopup>>,
	/// The open context menu.
	pub popup:               RefCell<Option<Popup>>,
	/// The accessibility tree mirrored into the page.
	pub a11y:                Mirror,
	/// Drags onto and out of the canvas.
	pub drag:                Drag,
	/// Badge, accent color, displays and wake-lock state.
	pub system:              System,
	/// Open file chooser and message boxes.
	pub dialogs:             Dialogs,
	/// Posted notifications.
	#[cfg(feature = "notifications")]
	pub notifications:       Notifications,
	/// The app's web views (frames over the canvas).
	pub webviews:            WebViews,
	/// `timeStamp` of the DOM event being handled (seconds on the
	/// `performance.now()` clock).
	pub event_time:          Cell<Option<f64>>,
}

impl Shared {
	/// Host state for `canvas`; nothing is registered yet.
	pub fn new(canvas: HtmlCanvasElement) -> Rc<Self> {
		let window = web_sys::window().expect("aiden_platform::run needs a browser window");
		let document = window.document().expect("the window has a document");
		let performance = window
			.performance()
			.expect("the window has performance timing");
		let textarea = document
			.create_element("textarea")
			.expect("textarea is a valid element name")
			.unchecked_into::<HtmlTextAreaElement>();
		let keymap = super::input::detect_keymap(&window.navigator());
		let matches = |query: &str| {
			window
				.match_media(query)
				.ok()
				.flatten()
				.is_some_and(|list| list.matches())
		};
		let dark = matches(DARK_QUERY);
		let reduce_motion = matches(REDUCE_MOTION_QUERY);
		#[cfg(feature = "reduce-transparency")]
		let reduce_transparency = matches(REDUCE_TRANSPARENCY_QUERY);
		let increase_contrast = matches(INCREASE_CONTRAST_QUERY);
		let fullscreen = document
			.fullscreen_element()
			.is_some_and(|element| canvas.is_same_node(Some(element.as_ref())));
		let focused = document
			.active_element()
			.is_some_and(|element| canvas.is_same_node(Some(element.as_ref())));
		let a11y = Mirror::new(&document);
		Rc::new_cyclic(|this| Self {
			this: Weak::clone(this),
			window,
			document,
			performance,
			canvas,
			textarea,
			keymap,
			client: RefCell::new(None),
			mounted: Cell::new(false),
			quit: Cell::new(false),
			queued: RefCell::new(Vec::new()),
			frame_requested: Cell::new(false),
			animation_frame: Cell::new(None),
			last_frame: Cell::new(0.0),
			refresh_interval: Cell::new(1.0 / 60.0),
			frame_gate: crate::FrameGate::default(),
			raf_chained: Cell::new(false),
			cap_period: Cell::new(None),
			timer: Cell::new(None),
			timer_deadline: Cell::new(0.0),
			on_animation_frame: RefCell::new(None),
			on_timer: RefCell::new(None),
			resize_observer: RefCell::new(None),
			scale_query: RefCell::new(None),
			listeners: RefCell::new(Vec::new()),
			size: Cell::new(DSize::default()),
			scale: Cell::new(1.0),
			delivered: Cell::new(None),
			cursor: Cell::new(Cursor::Default),
			typing_hidden: Cell::new(false),
			mouse_at: Cell::new(None),
			caret: Cell::new(None),
			touch_tapped: Cell::new(false),
			marked: Cell::new(false),
			clipboard: Clipboard::default(),
			clipboard_event: RefCell::new(None),
			clipboard_wrote: Cell::new(false),
			focused: Cell::new(focused),
			fullscreen: Cell::new(fullscreen),
			dark: Cell::new(dark),
			reduce_motion: Cell::new(reduce_motion),
			#[cfg(feature = "reduce-transparency")]
			reduce_transparency: Cell::new(reduce_transparency),
			increase_contrast: Cell::new(increase_contrast),
			last_press: Cell::new(None),
			last_tap: Cell::new(None),
			contacts: RefCell::new(Vec::new()),
			gesture: Cell::new(None),
			pointer_id: Cell::new(None),
			dismissed_press: Cell::new(None),
			menu: RefCell::new(Vec::new()),
			pending_popup: RefCell::new(None),
			popup: RefCell::new(None),
			a11y,
			drag: Drag::default(),
			system: System::default(),
			dialogs: Dialogs::default(),
			#[cfg(feature = "notifications")]
			notifications: Notifications::default(),
			webviews: WebViews::default(),
			event_time: Cell::new(None),
		})
	}

	/// Installs the app and the frame and resize callbacks, runs `attached`,
	/// then the first resize + frame, then reports assistive technology as
	/// active (the page cannot tell whether a screen reader runs), so the app
	/// sends a complete accessibility tree.
	pub fn attach(self: &Rc<Self>, app: Box<dyn App>) {
		let shared = Rc::clone(self);
		self
			.on_animation_frame
			.replace(Some(Closure::new(move |timestamp: f64| shared.animation_frame(timestamp))));
		let shared = Rc::clone(self);
		self
			.on_timer
			.replace(Some(Closure::new(move || shared.timer_fired())));
		let shared = Rc::clone(self);
		let on_resize = Closure::new(move |entries: js_sys::Array| {
			let content = entries.iter().last().map(|entry| {
				entry
					.unchecked_into::<web_sys::ResizeObserverEntry>()
					.content_rect()
			});
			if let Some(content) = content {
				shared.resize(DSize { w: content.width(), h: content.height() });
			}
		});
		match ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
			Ok(observer) => {
				observer.observe(&self.canvas);
				self.resize_observer.replace(Some((observer, on_resize)));
			},
			Err(e) => tracing::warn!(error = ?e, "cannot observe the canvas size"),
		}
		self.watch_scale();
		let rect = self.canvas.get_bounding_client_rect();
		self.size.set(DSize { w: rect.width(), h: rect.height() });
		self.scale.set(self.window.device_pixel_ratio());
		self.mounted.set(true);
		let host = Host::new(Rc::clone(self));
		self.client.replace(Some(Client { app, host }));
		self.with_client(|app, host| app.attached(host));
		self.resize(self.size.get());
		self.dispatch(Event::AccessibilityActive(true));
	}

	/// Registers `handler` for `kind` events on `target` until unmount
	/// (non-passive, so handlers may cancel the default action).
	pub fn listen(&self, target: &EventTarget, kind: &'static str, handler: Handler) {
		if let Some(listener) = self.listener(target, kind, handler, false) {
			self.listeners.borrow_mut().push(listener);
		}
	}

	/// Registers `handler` for `kind` events on `target` (non-passive; in the
	/// capture phase when `capture`) until the returned listener is removed.
	pub fn listener(
		&self,
		target: &EventTarget,
		kind: &'static str,
		handler: Handler,
		capture: bool,
	) -> Option<Listener> {
		let shared = Weak::clone(&self.this);
		let callback = Callback::<web_sys::Event>::new(move |event: web_sys::Event| {
			if let Some(shared) = shared.upgrade() {
				let outer = shared.event_time.replace(Some(event.time_stamp() / 1000.0));
				handler(&shared, &event);
				shared.event_time.set(outer);
			}
		});
		let options = AddEventListenerOptions::new();
		options.set_passive(false);
		options.set_capture(capture);
		target
			.add_event_listener_with_callback_and_add_event_listener_options(
				kind,
				callback.as_ref().unchecked_ref(),
				&options,
			)
			.inspect_err(|e| tracing::warn!(kind, error = ?e, "cannot add an event listener"))
			.ok()
			.map(|()| Listener { target: target.clone(), kind, capture, callback })
	}

	/// A weak handle to this state, for callbacks that outlive the current
	/// call.
	pub fn weak(&self) -> Weak<Self> {
		Weak::clone(&self.this)
	}

	/// Tracks `devicePixelRatio` through a media query matching only its
	/// current value, re-armed after every change.
	fn watch_scale(self: &Rc<Self>) {
		let query = format!("(resolution: {}dppx)", self.window.device_pixel_ratio());
		let Some(list) = self.window.match_media(&query).ok().flatten() else {
			return;
		};
		let previous = self.scale_query.borrow_mut().take();
		let callback = if let Some((old, callback)) = previous {
			let _ =
				old.remove_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
			callback
		} else {
			let shared = Rc::clone(self);
			Closure::new(move |_: web_sys::Event| {
				shared.watch_scale();
				shared.resize(shared.size.get());
			})
		};
		let _ = list.add_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
		self.scale_query.replace(Some((list, callback)));
	}

	/// Current time in seconds on the `performance.now()` clock.
	pub fn now(&self) -> f64 {
		self.performance.now() / 1000.0
	}

	/// Canvas CSS size.
	pub const fn size(&self) -> DSize {
		self.size.get()
	}

	/// Device px per CSS px.
	pub const fn scale(&self) -> f64 {
		self.scale.get()
	}

	/// Requests a frame on the next animation frame.
	pub fn request_frame(&self) {
		self.frame_requested.set(true);
		if self.animation_frame.get().is_some() || !self.mounted.get() {
			return;
		}
		let id = self
			.on_animation_frame
			.borrow()
			.as_ref()
			.and_then(|callback| {
				self
					.window
					.request_animation_frame(callback.as_ref().unchecked_ref())
					.inspect_err(|e| tracing::warn!(error = ?e, "cannot request a frame"))
					.ok()
			});
		self.animation_frame.set(id);
	}

	/// Applies the user ceiling to the animation frame clock.
	pub(super) fn set_frame_limit(&self, hz: Option<f64>) {
		self.frame_gate.set_limit(hz);
	}

	/// Requests a frame after `seconds`; an earlier pending deadline wins.
	pub fn request_frame_after(&self, seconds: f64) {
		if seconds <= 0.0 {
			self.request_frame();
			return;
		}
		let due = self.now() + seconds;
		if self.timer.get().is_some() && self.timer_deadline.get() <= due {
			return;
		}
		if let Some(old) = self.timer.take() {
			self.window.clear_timeout_with_handle(old);
		}
		if !self.mounted.get() {
			return;
		}
		let millis = (seconds * 1000.0).ceil().min(f64::from(i32::MAX)) as i32;
		let id = self.on_timer.borrow().as_ref().and_then(|callback| {
			self
				.window
				.set_timeout_with_callback_and_timeout_and_arguments_0(
					callback.as_ref().unchecked_ref(),
					millis,
				)
				.ok()
		});
		self.timer.set(id);
		self.timer_deadline.set(due);
	}

	/// The `request_frame_after` timeout fired.
	fn timer_fired(&self) {
		self.timer.set(None);
		self.timer_deadline.set(0.0);
		self.request_frame();
	}

	/// Animation-frame callback: one `frame` if requested, re-armed while
	/// frames keep being requested.
	fn animation_frame(&self, timestamp: f64) {
		self.animation_frame.set(None);
		let interval = (timestamp - self.last_frame.replace(timestamp)) / 1000.0;
		// Consecutive frames measure the display's refresh interval.
		let chained = self.raf_chained.replace(false);
		if (1.0 / 250.0..=1.0 / 25.0).contains(&interval) {
			self.refresh_interval.set(interval);
		}
		if chained && interval.is_finite() && interval > 0.0 {
			self.cap_period.set(Some(interval));
		}
		if !self.frame_requested.get() || !self.mounted.get() {
			return;
		}
		let tick = timestamp / 1000.0;
		if self.frame_gate.limit().is_some()
			&& !self
				.cap_period
				.get()
				.is_some_and(|period| self.frame_gate.allows(tick, period.recip()))
		{
			self.raf_chained.set(true);
			self.request_frame();
			return;
		}
		self.frame_requested.set(false);
		let _span = tracing::trace_span!("animation_frame").entered();
		let time = FrameTime { now: self.now(), target: tick + self.refresh_interval.get() };
		if self
			.with_client(|app, host| {
				self.frame_gate.ran(tick);
				app.frame(host, time);
			})
			.is_none()
			|| self.frame_requested.get()
		{
			self.raf_chained.set(true);
			self.request_frame();
		}
	}

	/// The canvas's CSS size is `size`: sizes its backing store to device px
	/// and, when size or scale changed, runs `resized` then a synchronous
	/// `frame`.
	pub fn resize(&self, size: DSize) {
		if !self.mounted.get() {
			return;
		}
		let scale = self.window.device_pixel_ratio();
		self.size.set(size);
		self.scale.set(scale);
		let previous = self.delivered.get();
		if previous == Some((size, scale)) {
			return;
		}
		self.canvas.set_width((size.w * scale).round() as u32);
		self.canvas.set_height((size.h * scale).round() as u32);
		self.place_text_input();
		self.a11y.place(self.canvas_origin(), size);
		let requested = self.frame_requested.replace(false);
		let now = self.now();
		let ran = self.with_client(|app, host| {
			app.resized(host, size.as_size(), scale);
			self.frame_gate.ran(now);
			app.frame(host, FrameTime { now, target: now });
		});
		if ran.is_none() {
			self.frame_requested.set(requested);
			self.queued.borrow_mut().push(Queued::Resize);
			return;
		}
		self.delivered.set(Some((size, scale)));
		match previous {
			None => tracing::info!(width = size.w, height = size.h, scale = scale, "window created"),
			Some((_, old)) if old.to_bits() != scale.to_bits() => {
				tracing::debug!(old, scale, "scale changed");
			},
			Some(_) => {},
		}
	}

	/// Runs `f` with the app and host, then performs queued work. Returns
	/// `None` when the app is already running a callback (re-entrancy).
	fn with_client<R>(&self, f: impl FnOnce(&mut dyn App, &mut Host) -> R) -> Option<R> {
		let mut client = self.client.borrow_mut().take()?;
		let result = f(client.app.as_mut(), &mut client.host);
		self.restore_client(client);
		Some(result)
	}

	/// Puts the client back and drains queued work; unmounts instead when
	/// the app quit.
	fn restore_client(&self, client: Client) {
		if !self.mounted.get() {
			return;
		}
		self.client.replace(Some(client));
		loop {
			if self.quit.take() {
				self.unmount();
				return;
			}
			let queued = std::mem::take(&mut *self.queued.borrow_mut());
			if queued.is_empty() {
				// A context menu requested by the callback opens after the
				// events it caused (the replaced menu's `MenuClosed`).
				let Some(popup) = self.pending_popup.take() else {
					break;
				};
				self.show_popup(popup);
				continue;
			}
			for work in queued {
				match work {
					Queued::Event(event) => {
						self.dispatch(event);
					},
					Queued::Resize => self.resize(self.size.get()),
					Queued::Wake => self.wake(),
				}
			}
		}
	}

	/// Delivers an event to the app; returns whether it was consumed. A
	/// [`Event::DragEnter`] or [`Event::DragOver`] delivered now takes the
	/// app's drop answer; a queued one leaves the previous answer standing.
	pub fn dispatch(&self, event: Event) -> bool {
		if !self.mounted.get() {
			return false;
		}
		let taken = self.client.borrow_mut().take();
		let Some(mut client) = taken else {
			self.queued.borrow_mut().push(Queued::Event(event));
			return false;
		};
		self.drag.delivering(&event);
		let consumed = client.app.event(&mut client.host, event);
		self.drag.delivered();
		self.restore_client(client);
		consumed
	}

	/// Delivers `events` in order in one call of the app (queued when a
	/// callback is running), so what they trigger (a new context menu) runs
	/// after all of them.
	pub fn dispatch_all(&self, events: impl IntoIterator<Item = Event>) {
		if !self.mounted.get() {
			return;
		}
		let taken = self.client.borrow_mut().take();
		let Some(mut client) = taken else {
			self
				.queued
				.borrow_mut()
				.extend(events.into_iter().map(Queued::Event));
			return;
		};
		for event in events {
			client.app.event(&mut client.host, event);
		}
		self.restore_client(client);
	}

	/// Delivers a [`Proxy::wake`](crate::Proxy::wake) (queued when a callback
	/// is running).
	pub fn wake(&self) {
		if !self.mounted.get() {
			return;
		}
		if self.with_client(|app, host| app.wake(host)).is_none() {
			self.queued.borrow_mut().push(Queued::Wake);
		}
	}

	/// [`Host::quit`]: unmount once the current callback returns.
	pub fn request_quit(&self) {
		self.quit.set(true);
	}

	/// Sets the canvas's CSS cursor.
	pub fn set_cursor(&self, cursor: Cursor) {
		if self.cursor.replace(cursor) == cursor || self.typing_hidden.get() {
			return;
		}
		let _ = self
			.canvas
			.style()
			.set_property("cursor", &css_cursor(cursor));
	}

	/// Hides the pointer over the canvas (`cursor: none`) until the mouse
	/// moves (typing).
	pub fn hide_pointer(&self) {
		if !self.typing_hidden.replace(true) {
			let _ = self
				.canvas
				.style()
				.set_property("cursor", Cursor::None.name());
		}
	}

	/// A mouse moved to client (`x`, `y`): shows a pointer typing hid.
	pub fn mouse_moved(&self, x: i32, y: i32) {
		let moved = self.mouse_at.replace(Some((x, y))) != Some((x, y));
		if moved && self.typing_hidden.replace(false) {
			let _ = self
				.canvas
				.style()
				.set_property("cursor", &css_cursor(self.cursor.get()));
		}
	}

	/// Enables (`Some`, caret rect in view points) or disables text input.
	/// Enabling exposes the text-input element to assistive technology (as
	/// the focused field, through its `aria-activedescendant`) and focuses it
	/// when the canvas (or the accessibility mirror) has focus; disabling
	/// hides it again, drops any composition and returns focus to the canvas.
	pub fn set_text_input(&self, caret: Option<DRect>) {
		let previous = self.caret.replace(caret);
		if caret.is_some() {
			self.place_text_input();
			if previous.is_none() {
				let _ = self.textarea.remove_attribute("aria-hidden");
				if self.focused.get() {
					focus(&self.textarea);
				}
			}
		} else if previous.is_some() {
			self.marked.set(false);
			self.textarea.set_value("");
			if self.is_active(&self.textarea) {
				focus(&self.canvas);
			}
			let _ = self.textarea.set_attribute("aria-hidden", "true");
		}
	}

	/// Ends the composition in progress without committing it: the app
	/// committed it itself. Focus leaves the text-input element for the
	/// canvas and comes back, with text input off meanwhile, so what the
	/// browser commits on the way goes nowhere.
	pub fn discard_composition(&self) {
		if !self.marked.replace(false) || !self.is_active(&self.textarea) {
			return;
		}
		let caret = self.caret.take();
		focus(&self.canvas);
		focus(&self.textarea);
		self.caret.set(caret);
		self.textarea.set_value("");
	}

	/// Focuses what keyboard input goes to: the text-input element while
	/// text input is on, else the canvas.
	pub fn focus_input(&self) {
		if self.caret.get().is_some() {
			focus(&self.textarea);
		} else {
			focus(&self.canvas);
		}
	}

	/// A finger lifted off the canvas: the user gesture phones' browsers
	/// raise the software keyboard in. Runs the frame the touch asked for now
	/// (it lays out the field the touch focused, which turns text input on),
	/// then, if the app reported the touch as a tap
	/// ([`Host::tapped`](crate::Host::tapped); a pan, a scrollbar drag or a
	/// long press is none), focuses the text-input element, again if it
	/// already had focus, while text input is on.
	pub fn touch_lifted(&self) {
		if self.frame_requested.replace(false) {
			let now = self.now();
			let ran = self.with_client(|app, host| app.frame(host, FrameTime { now, target: now }));
			if ran.is_none() {
				self.frame_requested.set(true);
			}
		}
		if self.touch_tapped.replace(false) && self.caret.get().is_some() && self.focused.get() {
			focus(&self.textarea);
		}
	}

	/// Whether `element` is the page's focused element.
	pub fn is_active(&self, element: &HtmlElement) -> bool {
		self
			.document
			.active_element()
			.is_some_and(|active| element.is_same_node(Some(active.as_ref())))
	}

	/// Whether keyboard focus is on the canvas, its text-input element or in
	/// the accessibility mirror.
	pub fn has_focus(&self) -> bool {
		self.is_active(&self.canvas)
			|| self.is_active(&self.textarea)
			|| self
				.document
				.active_element()
				.is_some_and(|active| self.a11y.contains(&active))
	}

	/// Top-left corner of the canvas's content box in its offset parent (CSS
	/// px): the origin of the elements placed over it.
	pub fn canvas_origin(&self) -> DVec2 {
		DVec2 {
			x: f64::from(self.canvas.offset_left() + self.canvas.client_left()),
			y: f64::from(self.canvas.offset_top() + self.canvas.client_top()),
		}
	}

	/// Applies an accessibility tree update to the mirror, then moves DOM
	/// focus after it if a screen reader had put it in the mirror.
	pub fn update_accessibility(&self, update: accesskit::TreeUpdate) {
		if !self.mounted.get() {
			return;
		}
		match self.a11y.update(self, update) {
			Some(FocusMove::Element(element)) => focus(&element),
			Some(FocusMove::Input) => self.focus_input(),
			None => {},
		}
	}

	/// Moves the text-input element over the caret so IME candidate windows
	/// open next to it.
	fn place_text_input(&self) {
		let Some(caret) = self.caret.get() else {
			return;
		};
		let origin = self.canvas_origin();
		let left = origin.x + caret.x;
		let top = origin.y + caret.y;
		let height = caret.h.max(1.0);
		let font = height.max(INPUT_FONT_MIN);
		let style = self.textarea.style();
		let _ = style.set_property("left", &format!("{left}px"));
		let _ = style.set_property("top", &format!("{top}px"));
		let _ = style.set_property("height", &format!("{height}px"));
		let _ = style.set_property("font-size", &format!("{font}px"));
	}

	/// Detaches everything: listeners, observers, timers, the text-input
	/// element, the accessibility mirror, drags and the app. Idempotent; safe
	/// inside a callback (the app is dropped when it returns).
	pub fn unmount(&self) {
		if !self.mounted.replace(false) {
			return;
		}
		tracing::info!("window closed");
		self.stop_frames();
		self.detach();
		drop(self.client.take());
	}

	/// The app panicked with `message` ([`super::crash`]): stops as
	/// [`unmount`](Self::unmount) does, but leaks the app (its state is what
	/// the panic left: cells still borrowed, updates half done, so its drop
	/// would only panic again) and tells the page with a `aiden-crash`
	/// event on the canvas, `detail` the message. Frames and timers stop
	/// first, which nothing the rest may hit undoes.
	pub fn halt(&self, message: &str) {
		if !self.mounted.replace(false) {
			return;
		}
		tracing::error!(message, "the app panicked: stopped");
		self.stop_frames();
		std::mem::forget(self.client.take());
		let init = web_sys::CustomEventInit::new();
		init.set_detail(&wasm_bindgen::JsValue::from_str(message));
		match web_sys::CustomEvent::new_with_event_init_dict("aiden-crash", &init) {
			Ok(event) => {
				let _ = self.canvas.dispatch_event(&event);
			},
			Err(e) => tracing::warn!(error = ?e, "cannot tell the page the app stopped"),
		}
		self.detach();
	}

	/// Cancels the pending animation frame and timeout.
	fn stop_frames(&self) {
		if let Some(id) = self.animation_frame.take() {
			let _ = self.window.cancel_animation_frame(id);
		}
		if let Some(id) = self.timer.take() {
			self.window.clear_timeout_with_handle(id);
		}
	}

	/// Removes the listeners, observers, callbacks and elements the host
	/// added, stops app sounds and drops queued work.
	fn detach(&self) {
		#[cfg(feature = "sound")]
		crate::sound::stop_all();
		self.pending_popup.take();
		if let Some(popup) = self.popup.take() {
			popup.remove();
		}
		self.menu.take();
		for listener in self.listeners.take() {
			listener.remove();
		}
		if let Some((observer, _)) = self.resize_observer.take() {
			observer.disconnect();
		}
		if let Some((list, callback)) = self.scale_query.take() {
			let _ =
				list.remove_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
		}
		self.on_animation_frame.take();
		self.on_timer.take();
		self.textarea.remove();
		self.a11y.unmount(&self.canvas);
		drag::unmount(self);
		system::release(self);
		dialog::unmount(self);
		#[cfg(feature = "notifications")]
		notify::unmount(self);
		self.webviews.unmount();
		let _ = self.canvas.remove_attribute("title");
		let _ = self.canvas.style().remove_property("cursor");
		self.queued.take();
	}
}

/// The CSS `cursor` value for `cursor`: its keyword, or for
/// [`Cursor::Custom`] its SVG as a data URL with its hotspot (the browser
/// draws it at the display's scale), falling back to its fallback keyword.
fn css_cursor(cursor: Cursor) -> Cow<'static, str> {
	let Cursor::Custom { id, angle } = cursor else {
		return Cow::Borrowed(cursor.name());
	};
	let look = id.image();
	// The URL's own escapes: `%` (in the filter's region) and `#`.
	let svg = crate::custom_cursor::svg(&look, angle)
		.replace('%', "%25")
		.replace('#', "%23");
	let (x, y) = (look.hotspot.x, look.hotspot.y);
	Cow::Owned(format!("url(\"data:image/svg+xml,{svg}\") {x} {y}, {}", cursor.name()))
}

/// Focuses `element` without scrolling the page.
pub fn focus(element: &HtmlElement) {
	let options = FocusOptions::new();
	options.set_prevent_scroll(true);
	let _ = element.focus_with_options(&options);
}
