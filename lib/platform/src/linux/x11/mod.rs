//! Windows on an X server: top-level X windows ([`Toplevel`]) managed by the
//! window manager through the EWMH and ICCCM conventions, the server's
//! extensions the host uses, and the event loop.
//!
//! The connection goes through the system libxcb, loaded at run time, so the
//! GPU presents to each window directly (Vulkan's or EGL's XCB platform on
//! the same `xcb_connection_t`) and libxkbcommon-x11 reads the keymap
//! through it. Frames are paced on a timer at the refresh rate of the
//! monitor a window is on (`RandR`); window managers that send
//! `_NET_WM_SYNC_REQUEST` hear when a frame at the new size is drawn, so
//! interactive resizes stay in step. Scales come from the `Xft.dpi`
//! resource (followed as `RESOURCE_MANAGER` changes), the same on every
//! monitor. Integrated chrome keeps the window manager's frame;
//! `Chrome::Client` and `Chrome::None` windows ask it for none through
//! `_MOTIF_WM_HINTS`, move through `_NET_WM_MOVERESIZE` from the app's
//! `app-region: drag` areas and resize from a band inside their edges
//! where the window manager's `_NET_WM_ALLOWED_ACTIONS` lets them (or,
//! without allowed actions, where it supports `_NET_WM_MOVERESIZE`).
//! Windows with a material get a 32-bit visual where a compositing manager
//! runs (else they are opaque), and `KWin` blurs behind them
//! (`_KDE_NET_WM_BLUR_BEHIND_REGION`). Input is `XInput` 2: pointers with
//! smooth scrolling (wheels in notches, touchpads in points), touch points,
//! and touchpad pinches and swipes (`XInput` 2.4); keys through XKB and
//! xkbcommon (the server repeats them), text input through the XIM server
//! `XMODIFIERS` names (preedit and commits, keys filtered through it while a
//! field has focus; `ime`). Cursors come from the cursor theme
//! (`Xcursor.theme`), the clipboard and drag and drop are the `CLIPBOARD`
//! selection and XDND ([`data`]), web views child windows of the window
//! (`web::present`). The app icon goes out as `_NET_WM_ICON`, the class as
//! `WM_CLASS` (the app id, matching the desktop entry's `StartupWMClass`).
//! Desktop accessories (bare, above, sticky, non-activating, placed and
//! click-through windows through the EWMH, ICCCM and SHAPE) are the
//! toplevel's; the global input monitor selects raw `XInput` 2 key and
//! button presses on the root window.

mod cursor;
pub mod data;
mod ime;
mod input;
mod toplevel;

use std::{
	cell::{Cell, RefCell},
	collections::{HashMap, VecDeque},
	ffi::c_void,
	os::fd::{AsFd, AsRawFd},
	ptr::NonNull,
	rc::Rc,
	sync::{Arc, LazyLock},
	time::{Duration, Instant},
};

pub use toplevel::Toplevel;
use x11rb::{
	connection::{Connection as _, RequestConnection as _},
	protocol::{
		Event,
		randr::{self, ConnectionExt as _},
		screensaver::{self, ConnectionExt as _},
		sync::{self, ConnectionExt as _},
		xproto::{
			AtomEnum, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent,
			ConnectionExt as _, EventMask, PropMode, Property, Window,
		},
	},
	wrapper::ConnectionExt as _,
	xcb_ffi::XCBConnection,
};

use self::{cursor::Cursors, data::Data, ime::Ime, input::Input};
use super::{
	GpuDisplay, fail,
	shared::{Message, Server, Shared},
	web,
	window::Win,
};
use crate::{App, DRect, DVec2, Display, HostError, WindowOptions};

x11rb::atom_manager! {
	/// The atoms the host speaks, interned once.
	pub Atoms: AtomsCookie {
		WM_PROTOCOLS,
		WM_DELETE_WINDOW,
		WM_CHANGE_STATE,
		WM_STATE,
		WM_CLIENT_MACHINE,
		UTF8_STRING,
		_NET_WM_NAME,
		_NET_WM_ICON,
		_NET_WM_PID,
		_NET_WM_PING,
		_NET_WM_STATE,
		_NET_WM_STATE_MAXIMIZED_VERT,
		_NET_WM_STATE_MAXIMIZED_HORZ,
		_NET_WM_STATE_FULLSCREEN,
		_NET_WM_STATE_HIDDEN,
		_NET_WM_STATE_FOCUSED,
		_NET_WM_STATE_DEMANDS_ATTENTION,
		_NET_WM_STATE_ABOVE,
		_NET_WM_STATE_STICKY,
		_NET_WM_STATE_SKIP_TASKBAR,
		_NET_WM_STATE_SKIP_PAGER,
		_NET_WM_DESKTOP,
		_NET_WM_WINDOW_TYPE,
		_NET_WM_WINDOW_TYPE_NORMAL,
		_NET_SUPPORTED,
		_NET_WM_MOVERESIZE,
		_NET_WM_ALLOWED_ACTIONS,
		_NET_WM_ACTION_RESIZE,
		_NET_WM_SYNC_REQUEST,
		_NET_WM_SYNC_REQUEST_COUNTER,
		_NET_WM_USER_TIME,
		_NET_ACTIVE_WINDOW,
		_NET_WORKAREA,
		_NET_CURRENT_DESKTOP,
		_NET_FRAME_EXTENTS,
		_MOTIF_WM_HINTS,
		_GTK_SHOW_WINDOW_MENU,
		_KDE_NET_WM_BLUR_BEHIND_REGION,
		RESOURCE_MANAGER,
		AIDEN_TIME,
	}
}

/// The connection to `$DISPLAY` and its default screen, or why there is
/// none.
static CONNECTION: LazyLock<Result<(XCBConnection, usize), String>> = LazyLock::new(|| {
	// Connecting loads libxcb on first use and panics when it is missing
	// (Wayland-only systems): load it here to report that instead.
	x11rb::xcb_ffi::load_libxcb().map_err(|err| format!("cannot load libxcb: {err}"))?;
	let (conn, screen) = XCBConnection::connect(None)
		.map_err(|err| format!("cannot connect to the X server: {err}"))?;
	// libxcb takes the screen from `$DISPLAY` (`:0.N`) without checking that
	// the server has it; everything after indexes the setup's roots by it.
	let screens = conn.setup().roots.len();
	if screen >= screens {
		return Err(format!("$DISPLAY names screen {screen}, but the X server has {screens}"));
	}
	Ok((conn, screen))
});

/// The X server connection, opened once, with its default screen.
pub fn connection() -> Result<(&'static XCBConnection, usize), HostError> {
	match &*CONNECTION {
		Ok((conn, screen)) => Ok((conn, *screen)),
		Err(err) => Err(HostError::Failed(err.clone())),
	}
}

/// The connection's `xcb_connection_t` and default screen, for the GPU
/// instance and window surfaces to present to.
///
/// # Errors
/// No X server is reachable (`$DISPLAY` unset or dead, libxcb missing).
pub fn gpu_display() -> Result<GpuDisplay, HostError> {
	let (conn, screen) = connection()?;
	Ok(GpuDisplay::Xcb { connection: raw(conn), screen: screen as i32 })
}

/// A visual windows are made with, and its depth and colormap.
#[derive(Clone, Copy, Debug)]
pub struct Visual {
	/// The visual id.
	pub id:       u32,
	/// Bits per pixel of windows with it.
	pub depth:    u8,
	/// A colormap for it (`0`: the default, `CopyFromParent`).
	pub colormap: u32,
}

/// A monitor as `RandR` reports it, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
	/// Where it is on the screen.
	pub rect:    [i32; 4],
	/// `RandR`'s primary monitor.
	pub primary: bool,
	/// Its refresh rate in Hz (0: unknown).
	pub refresh: f64,
}

/// The X server connection and what the host tracks on it.
pub struct Conn {
	/// The connection.
	pub xcb:         &'static XCBConnection,
	/// The screen windows open on.
	pub screen:      usize,
	/// Its root window.
	pub root:        Window,
	/// Interned atoms.
	pub atoms:       Atoms,
	/// The screen's default visual.
	pub opaque:      Visual,
	/// A 32-bit visual with alpha, where the screen has one.
	pub argb:        Option<Visual>,
	/// The clipboard and drag and drop.
	pub data:        Data,
	/// Theme cursors.
	pub cursors:     Cursors,
	/// `XInput` 2 and the keyboard.
	pub input:       Input,
	/// The input method (XIM).
	pub ime:         Ime,
	/// Device pixels per point (`Xft.dpi` / 96).
	pub scale:       Cell<f64>,
	/// The monitors.
	pub monitors:    RefCell<Vec<Monitor>>,
	/// The window manager's work area (pixels), when it sets one.
	pub workarea:    Cell<Option<[i32; 4]>>,
	/// The server time of the latest user input (focus, selections).
	pub time:        Cell<u32>,
	/// The SYNC extension answers resize requests.
	pub sync:        bool,
	/// The `MIT-SCREEN-SAVER` extension suspends blanking.
	pub screensaver: bool,
	/// The SHAPE extension sets input shapes (click-through windows).
	pub shape:       bool,
	/// Events read while waiting for another one ([`Conn::wait_for`]).
	backlog:         RefCell<VecDeque<Event>>,
	/// Atoms interned by name after start ([`Conn::atom`]).
	interned:        RefCell<HashMap<String, u32>>,
}

impl Conn {
	/// Sets up the connection: atoms, visuals, extensions, the keyboard.
	fn new(xcb: &'static XCBConnection, screen: usize) -> Result<Self, String> {
		let setup = xcb.setup();
		let roots = &setup.roots[screen];
		let root = roots.root;
		let atoms = Atoms::new(xcb)
			.map_err(|err| format!("cannot intern atoms: {err}"))?
			.reply()
			.map_err(|err| format!("cannot intern atoms: {err}"))?;
		let opaque = Visual { id: roots.root_visual, depth: roots.root_depth, colormap: 0 };
		let argb = roots
			.allowed_depths
			.iter()
			.filter(|depth| depth.depth == 32)
			.flat_map(|depth| depth.visuals.iter())
			.find(|visual| {
				visual.class == x11rb::protocol::xproto::VisualClass::TRUE_COLOR
					&& visual.red_mask == 0x00ff_0000
					&& visual.green_mask == 0x0000_ff00
					&& visual.blue_mask == 0x0000_00ff
			})
			.and_then(|visual| {
				let colormap = xcb.generate_id().ok()?;
				xcb.create_colormap(
					x11rb::protocol::xproto::ColormapAlloc::NONE,
					colormap,
					root,
					visual.visual_id,
				)
				.ok()?;
				Some(Visual { id: visual.visual_id, depth: 32, colormap })
			});
		let sync = xcb
			.extension_information(sync::X11_EXTENSION_NAME)
			.ok()
			.flatten()
			.is_some()
			&& xcb
				.sync_initialize(3, 1)
				.ok()
				.and_then(|cookie| cookie.reply().ok())
				.is_some();
		let screensaver = xcb
			.extension_information(screensaver::X11_EXTENSION_NAME)
			.ok()
			.flatten()
			.is_some();
		let shape = xcb
			.extension_information(x11rb::protocol::shape::X11_EXTENSION_NAME)
			.ok()
			.flatten()
			.is_some();
		let input = Input::new(xcb, root)?;
		let x = Self {
			xcb,
			screen,
			root,
			atoms,
			opaque,
			argb,
			data: Data::default(),
			cursors: Cursors::new(xcb, screen),
			input,
			ime: Ime::new(),
			scale: Cell::new(1.0),
			monitors: RefCell::new(Vec::new()),
			workarea: Cell::new(None),
			time: Cell::new(x11rb::CURRENT_TIME),
			sync,
			screensaver,
			shape,
			backlog: RefCell::new(VecDeque::new()),
			interned: RefCell::new(HashMap::new()),
		};
		// The root's properties (resources, work area) and monitors.
		let _ = xcb.change_window_attributes(
			root,
			&ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
		);
		if xcb
			.extension_information(randr::X11_EXTENSION_NAME)
			.ok()
			.flatten()
			.is_some()
		{
			let _ = xcb.randr_select_input(
				root,
				randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE,
			);
		}
		x.scale.set(read_scale(xcb));
		x.read_monitors();
		x.read_workarea();
		tracing::info!(
			scale = x.scale.get(),
			argb = x.argb.is_some(),
			sync,
			screensaver,
			xi = ?x.input.version(),
			"X server set up"
		);
		Ok(x)
	}

	/// The atom named `name`, interned on first use (`0` when the server
	/// refuses).
	pub fn atom(&self, name: &str) -> u32 {
		if let Some(&atom) = self.interned.borrow().get(name) {
			return atom;
		}
		let atom = self
			.xcb
			.intern_atom(false, name.as_bytes())
			.ok()
			.and_then(|cookie| cookie.reply().ok())
			.map_or_default(|reply| reply.atom);
		self.interned.borrow_mut().insert(name.to_owned(), atom);
		atom
	}

	/// The name of `atom`, if it has one.
	pub fn atom_name(&self, atom: u32) -> Option<String> {
		if let Some((name, _)) = self.interned.borrow().iter().find(|(_, a)| **a == atom) {
			return Some(name.clone());
		}
		let reply = self.xcb.get_atom_name(atom).ok()?.reply().ok()?;
		String::from_utf8(reply.name).ok()
	}

	/// The window whose top-level X window is `window`.
	pub fn window_of(shared: &Shared, window: Window) -> Option<Rc<Win>> {
		shared
			.windows
			.borrow()
			.iter()
			.find(|win| win.x11().is_some_and(|toplevel| toplevel.window == window))
			.cloned()
	}

	/// Sends a client message of `kind` about `window` to the root window,
	/// as the EWMH asks of requests to the window manager.
	pub fn send_to_root(&self, window: Window, kind: u32, data: [u32; 5]) {
		let event = ClientMessageEvent {
			response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
			format: 32,
			sequence: 0,
			window,
			type_: kind,
			data: ClientMessageData::from(data),
		};
		let _ = self.xcb.send_event(
			false,
			self.root,
			EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
			event,
		);
	}

	/// The hints the window manager supports (the root's `_NET_SUPPORTED`;
	/// empty without one).
	pub fn wm_supported(&self) -> Vec<u32> {
		self
			.xcb
			.get_property(false, self.root, self.atoms._NET_SUPPORTED, AtomEnum::ATOM, 0, 1024)
			.ok()
			.and_then(|cookie| cookie.reply().ok())
			.and_then(|reply| reply.value32().map(Iterator::collect))
			.unwrap_or_default()
	}

	/// Sends what was queued; exits on a broken connection.
	pub fn flush(&self) {
		if let Err(err) = self.xcb.flush() {
			fail(&format!("the X connection broke: {err}"));
		}
	}

	/// The next event: one read earlier ([`wait_for`](Self::wait_for)),
	/// else one the connection has; exits on a broken connection.
	fn next_event(&self) -> Option<Event> {
		if let Some(event) = self.backlog.borrow_mut().pop_front() {
			return Some(event);
		}
		match self.xcb.poll_for_event() {
			Ok(event) => event,
			Err(err) => fail(&format!("the X connection broke: {err}")),
		}
	}

	/// Waits up to `timeout` for an event `wanted` picks, keeping the others
	/// for the loop (which handles them in order afterwards). For replies a
	/// request answers with an event (`SelectionNotify`, a property change)
	/// that the caller needs before it returns.
	pub fn wait_for(
		&self,
		timeout: Duration,
		mut wanted: impl FnMut(&Event) -> bool,
	) -> Option<Event> {
		self.flush();
		let deadline = Instant::now() + timeout;
		loop {
			let event = match self.xcb.poll_for_event() {
				Ok(event) => event,
				Err(err) => fail(&format!("the X connection broke: {err}")),
			};
			match event {
				Some(event) if wanted(&event) => return Some(event),
				Some(event) => self.backlog.borrow_mut().push_back(event),
				None => {
					let left = deadline.saturating_duration_since(Instant::now());
					if left.is_zero() {
						return None;
					}
					let mut pollfd = libc::pollfd {
						fd:      self.xcb.as_fd().as_raw_fd(),
						events:  libc::POLLIN,
						revents: 0,
					};
					// SAFETY: one initialized entry.
					unsafe { libc::poll(&mut pollfd, 1, left.as_millis().min(i32::MAX as u128) as i32) };
				},
			}
		}
	}

	/// The current server time: a zero-length append to a property of
	/// `window` comes back as a `PropertyNotify` stamped with it (ICCCM's
	/// way to get a timestamp for a selection when no event carries one).
	pub fn server_time(&self, window: Window) -> u32 {
		let _ = self.xcb.change_property8(
			PropMode::APPEND,
			window,
			self.atoms.AIDEN_TIME,
			AtomEnum::INTEGER,
			&[],
		);
		let stamp = self.wait_for(Duration::from_millis(500), |event| {
			matches!(event, Event::PropertyNotify(e)
				if e.window == window && e.atom == self.atoms.AIDEN_TIME && e.state == Property::NEW_VALUE)
		});
		match stamp {
			Some(Event::PropertyNotify(e)) => {
				self.time.set(e.time);
				e.time
			},
			_ => self.time.get(),
		}
	}

	/// Re-reads the monitors and their refresh rates.
	fn read_monitors(&self) {
		*self.monitors.borrow_mut() = monitors(self.xcb, self.root);
	}

	/// Re-reads the window manager's work area of the current desktop.
	fn read_workarea(&self) {
		let cardinals = |atom| {
			self
				.xcb
				.get_property(false, self.root, atom, AtomEnum::CARDINAL, 0, 1024)
				.ok()
				.and_then(|cookie| cookie.reply().ok())
				.and_then(|reply| reply.value32().map(Iterator::collect::<Vec<u32>>))
		};
		let desktop = cardinals(self.atoms._NET_CURRENT_DESKTOP)
			.and_then(|d| d.first().copied())
			.unwrap_or(0) as usize;
		let area = cardinals(self.atoms._NET_WORKAREA).and_then(|areas| {
			let area = areas.get(desktop * 4..desktop * 4 + 4)?;
			Some([area[0] as i32, area[1] as i32, area[2] as i32, area[3] as i32])
		});
		self.workarea.set(area);
	}

	/// The refresh period (seconds) of the monitor holding most of `rect`
	/// (pixels), 1/60 when unknown.
	pub fn refresh_period(&self, rect: [i32; 4]) -> f64 {
		let [x, y, w, h] = rect;
		let (cx, cy) = (x + w / 2, y + h / 2);
		let monitors = self.monitors.borrow();
		let refresh = monitors
			.iter()
			.find(|m| {
				let [mx, my, mw, mh] = m.rect;
				(mx..mx + mw).contains(&cx) && (my..my + mh).contains(&cy)
			})
			.or_else(|| monitors.iter().find(|m| m.primary))
			.map_or_default(|m| m.refresh);
		if refresh > 1.0 {
			1.0 / refresh
		} else {
			1.0 / 60.0
		}
	}

	/// The monitors in points (pixels over the scale), `RandR`'s primary one
	/// marked, their work areas cut to the window manager's.
	pub fn displays(&self) -> Vec<Display> {
		let scale = self.scale.get();
		let points = |[x, y, w, h]: [i32; 4]| DRect {
			x: f64::from(x) / scale,
			y: f64::from(y) / scale,
			w: f64::from(w) / scale,
			h: f64::from(h) / scale,
		};
		self
			.monitors
			.borrow()
			.iter()
			.map(|monitor| {
				let work = self
					.workarea
					.get()
					.and_then(|area| intersect(monitor.rect, area))
					.unwrap_or(monitor.rect);
				Display {
					frame: points(monitor.rect).as_rect(),
					work_area: points(work).as_rect(),
					scale,
					primary: monitor.primary,
				}
			})
			.collect()
	}

	/// The pointer's position on the screen in points.
	pub fn cursor_position(&self) -> Option<DVec2> {
		let reply = self.xcb.query_pointer(self.root).ok()?.reply().ok()?;
		let scale = self.scale.get();
		Some(DVec2 { x: f64::from(reply.root_x) / scale, y: f64::from(reply.root_y) / scale })
	}

	/// Starts (`on`) or stops delivering every key down and wheel notch on
	/// the display as global input (raw `XInput` 2 events on the root).
	#[cfg(feature = "global-input")]
	pub fn monitor_input(&self, on: bool) {
		input::monitor(self.xcb, self.root, on);
	}

	/// Seconds since the user's last input (`MIT-SCREEN-SAVER`).
	pub fn idle_seconds(&self) -> Option<f64> {
		if !self.screensaver {
			return None;
		}
		let reply = self
			.xcb
			.screensaver_query_info(self.root)
			.ok()?
			.reply()
			.ok()?;
		Some(f64::from(reply.ms_since_user_input) / 1000.0)
	}

	/// Handles `event` from the server.
	fn handle(&self, shared: &Rc<Shared>, event: Event) {
		if self.data.handle(self, shared, &event) {
			return;
		}
		if self.ime.handle(self, shared, &event) {
			return;
		}
		match event {
			Event::Expose(e) if e.count == 0 => {
				if let Some(win) = Self::window_of(shared, e.window) {
					win.expose();
				} else {
					web::exposed(shared, e.window);
				}
			},
			Event::ShmCompletion(e) => web::put_done(shared, e.drawable, e.shmseg),
			Event::ConfigureNotify(e) => {
				if let Some(win) = Self::window_of(shared, e.window)
					&& let Some(toplevel) = win.x11()
				{
					toplevel.configure_notify(&win, &e);
				}
			},
			Event::MapNotify(e) => {
				if let Some(win) = Self::window_of(shared, e.window)
					&& let Some(toplevel) = win.x11()
				{
					toplevel.mapped(&win, true);
				}
			},
			Event::UnmapNotify(e) => {
				if let Some(win) = Self::window_of(shared, e.window)
					&& let Some(toplevel) = win.x11()
				{
					toplevel.mapped(&win, false);
				}
			},
			Event::VisibilityNotify(e) => {
				if let Some(win) = Self::window_of(shared, e.window)
					&& let Some(toplevel) = win.x11()
				{
					toplevel.visibility_changed(&win, e.state);
				}
			},
			Event::PropertyNotify(e) if e.window == self.root => {
				if e.atom == self.atoms.RESOURCE_MANAGER {
					let scale = read_scale(self.xcb);
					if self.scale.replace(scale) != scale {
						tracing::debug!(scale, "scale changed");
						for win in shared.all_windows() {
							if let Some(toplevel) = win.x11() {
								toplevel.rescaled(&win);
							}
						}
					}
				} else if e.atom == self.atoms._NET_WORKAREA
					|| e.atom == self.atoms._NET_CURRENT_DESKTOP
				{
					self.read_workarea();
				}
			},
			Event::PropertyNotify(e) => {
				if (e.atom == self.atoms._NET_WM_STATE
					|| e.atom == self.atoms.WM_STATE
					|| e.atom == self.atoms._NET_WM_ALLOWED_ACTIONS)
					&& let Some(win) = Self::window_of(shared, e.window)
					&& let Some(toplevel) = win.x11()
				{
					toplevel.state_changed(&win);
				}
			},
			Event::ClientMessage(e) if e.type_ == self.atoms.WM_PROTOCOLS => {
				let [protocol, time, low, high, _] = e.data.as_data32();
				if protocol == self.atoms.WM_DELETE_WINDOW {
					if let Some(win) = Self::window_of(shared, e.window) {
						win.request_close();
					}
				} else if protocol == self.atoms._NET_WM_PING {
					let reply = ClientMessageEvent { window: self.root, ..e };
					let _ = self.xcb.send_event(
						false,
						self.root,
						EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
						reply,
					);
				} else if protocol == self.atoms._NET_WM_SYNC_REQUEST {
					if time != 0 {
						self.time.set(time);
					}
					if let Some(win) = Self::window_of(shared, e.window)
						&& let Some(toplevel) = win.x11()
					{
						toplevel.sync_request(u64::from(high) << 32 | u64::from(low));
					}
				}
			},
			Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
				self.read_monitors();
				tracing::debug!(monitors = self.monitors.borrow().len(), "monitors changed");
				// A mode change may change a monitor's refresh rate alone.
				for win in shared.all_windows() {
					if let Some(toplevel) = win.x11() {
						toplevel.update_period();
					}
				}
			},
			Event::Error(err) => {
				tracing::debug!(error = ?err.error_kind, request = err.major_opcode, "X request failed");
			},
			event => input::handle(self, shared, event),
		}
	}
}

/// The rectangle both `a` and `b` cover, if any.
fn intersect(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
	let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
	let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
	(x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// Pixels per point: the desktop's `Xft.dpi` over 96, else 1.
fn read_scale(xcb: &XCBConnection) -> f64 {
	let Ok(Some(database)) = x11rb::resource_manager::new_from_resource_manager(xcb) else {
		return 1.0;
	};
	database
		.get_string("Xft.dpi", "")
		.and_then(|dpi| dpi.trim().parse::<f64>().ok())
		.filter(|dpi| dpi.is_finite() && *dpi > 0.0)
		.map_or(1.0, |dpi| dpi / 96.0)
}

/// `RandR`'s monitors with the refresh rates of the CRTCs showing them; the
/// whole screen at 60 Hz without `RandR` 1.5.
fn monitors(xcb: &XCBConnection, root: Window) -> Vec<Monitor> {
	let crtcs: Vec<([i32; 4], f64)> = xcb
		.randr_get_screen_resources_current(root)
		.ok()
		.and_then(|cookie| cookie.reply().ok())
		.map_or_default(|resources| {
			resources
				.crtcs
				.iter()
				.filter_map(|&crtc| {
					let info = xcb
						.randr_get_crtc_info(crtc, resources.config_timestamp)
						.ok()?
						.reply()
						.ok()?;
					let mode = resources.modes.iter().find(|m| m.id == info.mode)?;
					let dots = f64::from(mode.htotal) * f64::from(mode.vtotal);
					let refresh = if dots > 0.0 {
						f64::from(mode.dot_clock) / dots
					} else {
						0.0
					};
					let rect = [
						i32::from(info.x),
						i32::from(info.y),
						i32::from(info.width),
						i32::from(info.height),
					];
					Some((rect, refresh))
				})
				.collect()
		});
	let refresh_of = |rect: [i32; 4]| {
		crtcs
			.iter()
			.filter(|(crtc, _)| intersect(*crtc, rect).is_some())
			.map(|(_, refresh)| *refresh)
			.fold(0.0, f64::max)
	};
	let mut monitors: Vec<Monitor> = xcb
		.randr_get_monitors(root, true)
		.ok()
		.and_then(|cookie| cookie.reply().ok())
		.map_or_default(|reply| {
			reply
				.monitors
				.iter()
				.filter(|m| m.width > 0 && m.height > 0)
				.map(|m| {
					let rect = [i32::from(m.x), i32::from(m.y), i32::from(m.width), i32::from(m.height)];
					Monitor { rect, primary: m.primary, refresh: refresh_of(rect) }
				})
				.collect()
		});
	if monitors.is_empty() {
		let screen = &xcb.setup().roots[0];
		let rect = [0, 0, i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels)];
		monitors.push(Monitor { rect, primary: true, refresh: refresh_of(rect) });
	}
	monitors.sort_by_key(|m| !m.primary);
	if !monitors.iter().any(|m| m.primary) {
		monitors[0].primary = true;
	}
	monitors
}

/// Opens the first window with `options` driven by `app` on the X server
/// and runs the loop until the last window closed or the app quit; exits
/// with status 1 when the server is unusable.
pub fn run(options: &WindowOptions, app: Box<dyn App>) -> ! {
	let (xcb, screen) = connection().unwrap_or_else(|err| fail(&err.to_string()));
	tracing::info!("X server connection established");
	let x = Rc::new(Conn::new(xcb, screen).unwrap_or_else(|err| fail(&err)));
	let shared = Rc::new(Shared::new(Server::X11(Rc::clone(&x))).unwrap_or_else(|err| fail(&err)));
	*shared.seat.xkb.borrow_mut() = Some(input::keyboard(&x));
	shared.server.open(&shared, options, app);
	// Launches forwarded while the first window opened heard that this
	// instance still starts; they wait for it.
	let waker = Arc::clone(&shared.waker);
	crate::instance::set_waker(move || waker.send(Message::SecondInstance));
	loop {
		let span = tracing::trace_span!("dispatch").entered();
		while let Some(event) = x.next_event() {
			x.handle(&shared, event);
		}
		shared.service();
		drop(span);
		if shared.finished() {
			break;
		}
		x.flush();
		// Waits while servicing (a clipboard read in a frame) may have kept
		// events for later, and replies read meanwhile may have queued some
		// in libxcb: handle them before sleeping on a socket that has nothing
		// more to say.
		if !x.backlog.borrow().is_empty() {
			continue;
		}
		match x.xcb.poll_for_event() {
			Ok(Some(event)) => {
				x.backlog.borrow_mut().push_back(event);
				continue;
			},
			Ok(None) => {},
			Err(err) => fail(&format!("the X connection broke: {err}")),
		}
		let polled = shared.poll(x.xcb.as_fd());
		shared.after_poll(polled);
	}
	shared.close_all();
	let _ = x.xcb.flush();
	crate::finish_exit_work();
	std::process::exit(0)
}

/// The raw `xcb_connection_t` of `xcb`.
fn raw(xcb: &XCBConnection) -> NonNull<c_void> {
	NonNull::new(xcb.get_raw_xcb_connection()).expect("an open connection has its xcb_connection_t")
}
