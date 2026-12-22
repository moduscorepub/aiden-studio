//! Input methods on X11 through XIM, the X Input Method protocol, served by
//! the input method `XMODIFIERS` names (`@im=ibus`, `@im=fcitx`, …).
//!
//! XIM rather than the input methods' D-Bus interfaces: every X11 input
//! method serves it (`IBus` through `ibus-x11`, Fcitx 4 and 5, uim, kime…),
//! the session already names it in `XMODIFIERS`, and it travels over the X
//! connection the loop reads anyway, so it needs no thread, bus or second
//! socket and never waits: requests go out as client messages or window
//! properties and everything the server says comes back as events. (The
//! `xim` crate's client is built on x11rb 0.13 and decodes only the UTF-8
//! segments of compound text, which `ibus-x11` sends CJK text without.)
//!
//! Nothing happens until a text field is focused. Without `XMODIFIERS` (or
//! with `@im=none`) this is inert and keys go straight to xkbcommon (compose
//! and dead keys included). With one, the first focused field connects to
//! the server listed in the root's `XIM_SERVERS`, opens the input method,
//! picks an on-the-spot style when offered (`XIMPreeditCallbacks`, else
//! over-the-spot) and creates an input context per window. While a window
//! has keyboard focus and a caret, its context is focused with the spot
//! under the caret; key presses and releases go to the server
//! (`XIM_FORWARD_EVENT`) instead of [`Win::key`] and come back the same way
//! when the input method does not use them (or sends keys of its own), to
//! reach [`Win::key`] with the modifiers they were pressed with. Preedit
//! (`XIM_PREEDIT_DRAW`, caret moves, done) and commits (`XIM_COMMIT`)
//! arrive in compound text, decoded here (UTF-8 segments and the ISO 2022
//! sets Xlib's conversions pick: ISO 8859, JIS X 0201/0208/0212,
//! KS C 5601, GB 2312, and extended segments such as KOI8-R or Big5), and
//! reach [`Win::ime_done`]. Losing focus or the caret unfocuses and resets
//! the context; text the server sends a context without focus is dropped.
//! A server that goes away (its windows are destroyed) or stops answering
//! (several key presses without a message for a second) is dropped and the
//! keys it left unanswered are typed directly, until a window gains keyboard
//! focus again or an input method registers in `XIM_SERVERS` (a server not
//! found is looked for again the same way). Trigger keys (XIM's dynamic event
//! flow) are not used: every key goes to the server, which the input
//! methods still served over XIM handle.

use std::{
	cell::RefCell,
	collections::VecDeque,
	time::{Duration, Instant},
};

use encoding_rs::Encoding;
use x11rb::{
	connection::Connection as _,
	protocol::{
		Event, xinput,
		xproto::{
			self, AtomEnum, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent,
			ConnectionExt as _, CreateWindowAux, EventMask, KeyButMask, PropMode, Window, WindowClass,
		},
	},
	wrapper::ConnectionExt as _,
};

use super::Conn;
use crate::linux::{shared::Shared, window::Win};

// XIM requests (major opcodes).
const CONNECT: u8 = 1;
const CONNECT_REPLY: u8 = 2;
const DISCONNECT: u8 = 3;
const ERROR: u8 = 20;
const OPEN: u8 = 30;
const OPEN_REPLY: u8 = 31;
const REGISTER_TRIGGERKEYS: u8 = 34;
const SET_EVENT_MASK: u8 = 37;
const ENCODING_NEGOTIATION: u8 = 38;
const ENCODING_NEGOTIATION_REPLY: u8 = 39;
const GET_IM_VALUES: u8 = 44;
const GET_IM_VALUES_REPLY: u8 = 45;
const CREATE_IC: u8 = 50;
const CREATE_IC_REPLY: u8 = 51;
const DESTROY_IC: u8 = 52;
const SET_IC_VALUES: u8 = 54;
const SET_IC_FOCUS: u8 = 58;
const UNSET_IC_FOCUS: u8 = 59;
const FORWARD_EVENT: u8 = 60;
const SYNC: u8 = 61;
const SYNC_REPLY: u8 = 62;
const COMMIT: u8 = 63;
const RESET_IC: u8 = 64;
const PREEDIT_START: u8 = 73;
const PREEDIT_START_REPLY: u8 = 74;
const PREEDIT_DRAW: u8 = 75;
const PREEDIT_CARET: u8 = 76;
const PREEDIT_CARET_REPLY: u8 = 77;
const PREEDIT_DONE: u8 = 78;

/// `XIM_FORWARD_EVENT` / `XIM_COMMIT` flag: the sender waits for
/// `XIM_SYNC_REPLY`.
const SYNCHRONOUS: u16 = 1;
/// `XIM_COMMIT` flag: a string follows.
const LOOKUP_CHARS: u16 = 2;
/// `XIM_COMMIT` flag: a keysym follows.
const LOOKUP_KEYSYM: u16 = 4;
/// `XIM_PREEDIT_DRAW` status: the draw only deletes.
const NO_STRING: u32 = 1;
/// `XIM_ERROR` flag: the input context id is valid.
const IC_VALID: u16 = 2;
/// Core event mask bits of key presses and releases (`XIM_SET_EVENT_MASK`).
const KEY_PRESS: u32 = 1;
/// See [`KEY_PRESS`].
const KEY_RELEASE: u32 = 2;

// Input styles (`XIMStyle`).
const PREEDIT_CALLBACKS: u32 = 0x0002;
const PREEDIT_POSITION: u32 = 0x0004;
const PREEDIT_NOTHING: u32 = 0x0008;
const PREEDIT_NONE: u32 = 0x0010;
const STATUS_NOTHING: u32 = 0x0400;
const STATUS_NONE: u32 = 0x0800;
/// Styles in the order taken: on-the-spot preedit drawn by the app, then
/// over-the-spot drawn by the input method at the spot, then none.
const STYLES: [u32; 6] = [
	PREEDIT_CALLBACKS | STATUS_NOTHING,
	PREEDIT_CALLBACKS | STATUS_NONE,
	PREEDIT_POSITION | STATUS_NOTHING,
	PREEDIT_POSITION | STATUS_NONE,
	PREEDIT_NOTHING | STATUS_NOTHING,
	PREEDIT_NONE | STATUS_NONE,
];

/// The largest message a client message carries (format 8).
const CLIENT_MESSAGE_BYTES: usize = 20;
/// Window properties larger messages travel in, used in turn so the server
/// reads one before it is written again.
const PROPERTIES: usize = 16;
/// Keys remembered after going to the server (their repeat flag, and the
/// unanswered ones to type when the server stalls).
const SENT: usize = 64;
/// Key presses the server may leave unanswered for [`SILENCE`] before it
/// counts as stuck.
const UNANSWERED: usize = 4;
/// See [`UNANSWERED`].
const SILENCE: Duration = Duration::from_secs(1);

/// The connection to the XIM server and the windows' input contexts.
pub struct Ime {
	/// The server `XMODIFIERS` names; `None` leaves keys to xkbcommon.
	server: Option<String>,
	/// The connection and what it serves.
	state:  RefCell<State>,
}

/// What [`Ime`] tracks.
#[derive(Default)]
struct State {
	/// The connection, from the first focused field on.
	session: Option<Session>,
	/// No server of that name answered, or it stopped answering: wait for
	/// `XIM_SERVERS` to change or a window to gain keyboard focus.
	absent:  bool,
	/// The window with keyboard focus, as last synced.
	focused: Option<Window>,
	/// The window whose field takes text (focused, with a caret) and the
	/// spot under the caret in its pixels.
	target:  Option<(Window, [i16; 2])>,
	/// The keyboard's state as XKB last reported it.
	xkb:     Option<XkbState>,
}

/// The keyboard's modifiers and layout as XKB reports them.
#[derive(Clone, Copy)]
struct XkbState {
	/// Depressed, latched and locked modifiers.
	mods:   [u32; 3],
	/// Depressed, latched and locked layouts.
	groups: [u32; 3],
	/// The effective state as a core event's state field.
	core:   u16,
}

/// How far the connection got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
	/// `_XIM_XCONNECT` sent, waiting for the server's window.
	XConnect,
	/// `XIM_CONNECT` sent.
	Connect,
	/// `XIM_OPEN` sent.
	Open,
	/// Asked for the input styles.
	Styles,
	/// Input contexts can be made.
	Ready,
}

/// A connection to the server.
struct Session {
	/// How far it got.
	stage:      Stage,
	/// The window owning the server's selection.
	owner:      Window,
	/// The transport.
	link:       Link,
	/// The input method's id.
	im:         u16,
	/// The ids of the attributes used.
	attrs:      Attrs,
	/// The input style contexts are made with.
	style:      u32,
	/// The windows' input contexts, in the order they were asked for.
	contexts:   Vec<Context>,
	/// Keys sent, oldest first.
	sent:       VecDeque<Sent>,
	/// How many of the latest [`sent`](Self::sent) keys went out since the
	/// server last said anything.
	unanswered: usize,
	/// Presses among them.
	presses:    usize,
	/// When the first of them went out.
	silent:     Option<Instant>,
}

/// The X transport of a session: client messages and window properties.
struct Link {
	/// Our window the server writes to.
	client:   Window,
	/// The server's window for this client (`0` until it is known).
	comm:     Window,
	/// The largest message that goes in a client message.
	limit:    usize,
	/// `_XIM_PROTOCOL`.
	protocol: u32,
	/// `_XIM_MOREDATA`.
	moredata: u32,
	/// `_XIM_XCONNECT`.
	xconnect: u32,
	/// Properties for large messages, interned as first used.
	props:    Vec<u32>,
	/// The property the next large message goes in.
	next:     usize,
	/// The message being written.
	buf:      Vec<u8>,
	/// A message arriving in pieces (`_XIM_MOREDATA`).
	partial:  Vec<u8>,
}

/// Ids of the input method's attributes this uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Attrs {
	/// `queryInputStyle` (input method).
	query_style:   Option<u16>,
	/// `inputStyle`.
	input_style:   Option<u16>,
	/// `clientWindow`.
	client_window: Option<u16>,
	/// `focusWindow`.
	focus_window:  Option<u16>,
	/// `preeditAttributes`.
	preedit:       Option<u16>,
	/// `spotLocation`.
	spot:          Option<u16>,
}

/// A window's input context.
struct Context {
	/// The window (`0` once closed while its context was being made).
	window:      Window,
	/// The context's id, once the server made it.
	id:          Option<u16>,
	/// The server refused to make it.
	failed:      bool,
	/// The server was told it has focus.
	focused:     bool,
	/// The spot the server was told.
	spot:        Option<[i16; 2]>,
	/// Events the server wants (`XIM_SET_EVENT_MASK`).
	forward:     u32,
	/// Events the server wants synchronously.
	sync:        u32,
	/// The preedit.
	preedit:     Vec<char>,
	/// Its caret in characters.
	caret:       i32,
	/// The caret shows.
	caret_shown: bool,
}

/// A key event sent to the server.
#[derive(Clone, Copy, Debug)]
struct Sent {
	/// The window it was for.
	window:  Window,
	/// The X keycode.
	keycode: u8,
	/// A press.
	down:    bool,
	/// A repeat of the key held.
	repeat:  bool,
	/// Its server time.
	time:    u32,
	/// The core state (modifiers, layout) it was pressed with.
	state:   u16,
}

/// What a message from the server does to a window, run once the state is
/// no longer borrowed (the app may set text input again in between).
enum Action {
	/// A key reaches the window.
	Key(Sent),
	/// Preedit and commits reach the window.
	Text {
		/// The window.
		window:  Window,
		/// The preedit (byte offsets of its caret).
		preedit: Option<(String, i32, i32)>,
		/// Committed text.
		commit:  Option<String>,
	},
}

impl Ime {
	/// No connection yet; the server's name from `XMODIFIERS`.
	pub fn new() -> Self {
		let server = std::env::var("XMODIFIERS")
			.ok()
			.and_then(|value| server_name(&value));
		if let Some(server) = &server {
			tracing::debug!(server, "XIM server named");
		}
		Self { server, state: RefCell::new(State::default()) }
	}

	/// Handles `event` when it is the input method's: its messages, its
	/// windows going away, `XIM_SERVERS` changing; notes the keyboard state.
	/// Whether it was consumed.
	pub fn handle(&self, x: &Conn, shared: &Shared, event: &Event) -> bool {
		if self.server.is_none() {
			return false;
		}
		let mut actions = Vec::new();
		let consumed = match event {
			Event::XkbStateNotify(e) => {
				self.state.borrow_mut().xkb = Some(XkbState {
					mods:   [
						u32::from(e.base_mods),
						u32::from(e.latched_mods),
						u32::from(e.locked_mods),
					],
					groups: [e.base_group as u32, e.latched_group as u32, u32::from(e.locked_group)],
					core:   core_state(u32::from(e.mods), u32::from(e.group)),
				});
				false
			},
			Event::PropertyNotify(e) if e.window == x.root => {
				if e.atom == x.atom("XIM_SERVERS") {
					self.servers_changed(x);
				}
				false
			},
			Event::ClientMessage(e) => self.client_message(x, e, &mut actions),
			Event::DestroyNotify(e) => self.destroyed(x, e.window, &mut actions),
			_ => false,
		};
		self.run(shared, actions);
		consumed
	}

	/// Focuses `window`'s input context with the spot under `win`'s caret
	/// while it has keyboard focus, a caret and the input method on, else
	/// unfocuses and resets it.
	pub fn sync_text_input(&self, x: &Conn, win: &Win, window: Window) {
		if self.server.is_none() {
			return;
		}
		let focused = win.shared.seat.keyboard_focus.get() == Some(win.id);
		let scale = x.scale.get();
		let spot = win
			.caret
			.get()
			.filter(|_| focused && win.ime.get())
			.map(|caret| [pixel(caret.x * scale), pixel((caret.y + caret.h) * scale)]);
		let mut state = self.state.borrow_mut();
		if focused && state.focused != Some(window) {
			// Gaining focus retries a server given up on (one that stopped
			// answering, or was not there yet): Fcitx 5 keeps serving without
			// registering again, so waiting for `XIM_SERVERS` alone would
			// leave input methods off until the app restarts.
			state.focused = Some(window);
			state.absent = false;
		} else if !focused && state.focused == Some(window) {
			state.focused = None;
		}
		match spot {
			Some(spot) => state.target = Some((window, spot)),
			None if state.target.is_some_and(|(target, _)| target == window) => state.target = None,
			None => {},
		}
		self.reconcile(x, &mut state);
	}

	/// Sends a key event of `window`'s focused input context to the server;
	/// `false` (the caller handles the key) without one, or for keys the
	/// server does not take.
	pub fn filter_key(
		&self,
		x: &Conn,
		shared: &Shared,
		e: &xinput::KeyPressEvent,
		down: bool,
		repeat: bool,
	) -> bool {
		if self.server.is_none() {
			return false;
		}
		let mut stalled = Vec::new();
		let filtered = {
			let mut state = self.state.borrow_mut();
			let Some(session) = state.session.as_mut().filter(|s| s.stage == Stage::Ready) else {
				return false;
			};
			let bit = if down { KEY_PRESS } else { KEY_RELEASE };
			let Some((id, sync)) = session
				.contexts
				.iter()
				.find(|c| c.window == e.event && c.focused && c.forward & bit != 0)
				.and_then(|c| Some((c.id?, c.sync & bit != 0)))
			else {
				return false;
			};
			if down
				&& session.presses >= UNANSWERED
				&& session
					.silent
					.is_some_and(|since| since.elapsed() >= SILENCE)
			{
				tracing::warn!(
					server = self.server.as_deref(),
					keys = session.unanswered,
					"the input method stopped answering; typing without it until the window is focused \
					 again"
				);
				let skip = session.sent.len() - session.unanswered;
				stalled.extend(session.sent.iter().skip(skip).map(|&key| Action::Key(key)));
				close(x, &mut state, true);
				state.absent = true;
				false
			} else {
				let key = Sent {
					window: e.event,
					keycode: e.detail as u8,
					down,
					repeat,
					time: e.time,
					state: core_state(e.mods.effective, u32::from(e.group.effective)),
				};
				let event = xproto::KeyPressEvent {
					response_type: if down {
						xproto::KEY_PRESS_EVENT
					} else {
						xproto::KEY_RELEASE_EVENT
					},
					detail:        key.keycode,
					sequence:      0,
					time:          e.time,
					root:          e.root,
					event:         e.event,
					child:         x11rb::NONE,
					root_x:        (e.root_x >> 16) as i16,
					root_y:        (e.root_y >> 16) as i16,
					event_x:       (e.event_x >> 16) as i16,
					event_y:       (e.event_y >> 16) as i16,
					state:         KeyButMask::from(key.state),
					same_screen:   true,
				};
				let wire: [u8; 32] = (&event).into();
				let im = session.im;
				let buf = session.link.start(FORWARD_EVENT);
				put16(buf, im);
				put16(buf, id);
				put16(buf, if sync { SYNCHRONOUS } else { 0 });
				put16(buf, 0);
				buf.extend_from_slice(&wire);
				session.link.send(x);
				session.remember(key);
				true
			}
		};
		self.run(shared, stalled);
		filtered
	}

	/// `window` is being destroyed: its input context goes too.
	pub fn forget(&self, x: &Conn, window: Window) {
		if self.server.is_none() {
			return;
		}
		let mut state = self.state.borrow_mut();
		if state.target.is_some_and(|(target, _)| target == window) {
			state.target = None;
		}
		let Some(session) = state.session.as_mut() else {
			return;
		};
		let Some(index) = session.contexts.iter().position(|c| c.window == window) else {
			return;
		};
		match session.contexts[index].id {
			Some(id) => {
				session.contexts.remove(index);
				let im = session.im;
				let buf = session.link.start(DESTROY_IC);
				put16(buf, im);
				put16(buf, id);
				session.link.send(x);
			},
			// Replies come in order: keep the place of the one coming.
			None => session.contexts[index].window = x11rb::NONE,
		}
	}

	/// Brings the server in line with the target: connects, makes, focuses,
	/// moves and unfocuses input contexts.
	fn reconcile(&self, x: &Conn, state: &mut State) {
		let target = state.target;
		if state.session.is_none() {
			if target.is_some() && !state.absent {
				self.connect(x, state);
			}
			return;
		}
		let Some(session) = state.session.as_mut() else {
			return;
		};
		if session.stage != Stage::Ready {
			return;
		}
		let Session { link, contexts, im, attrs, style, .. } = session;
		for context in contexts.iter_mut() {
			let Some(id) = context.id else {
				continue;
			};
			match target.filter(|(window, _)| *window == context.window) {
				Some((_, spot)) => {
					if context.spot != Some(spot)
						&& let (Some(preedit), Some(location)) = (attrs.preedit, attrs.spot)
					{
						let buf = link.start(SET_IC_VALUES);
						put16(buf, *im);
						put16(buf, id);
						let at = buf.len();
						put16(buf, 0);
						put16(buf, 0);
						put_spot(buf, preedit, location, spot);
						let len = buf.len() - at - 4;
						patch16(buf, at, len);
						link.send(x);
					}
					context.spot = Some(spot);
					if !context.focused {
						tracing::debug!(ic = id, ?spot, "input context focused");
						context.focused = true;
						let buf = link.start(SET_IC_FOCUS);
						put16(buf, *im);
						put16(buf, id);
						link.send(x);
					}
				},
				None if context.focused => {
					tracing::debug!(ic = id, "input context unfocused and reset");
					context.focused = false;
					context.preedit.clear();
					context.caret = 0;
					for op in [UNSET_IC_FOCUS, RESET_IC] {
						let buf = link.start(op);
						put16(buf, *im);
						put16(buf, id);
						link.send(x);
					}
				},
				None => {},
			}
		}
		let Some((window, spot)) = target else {
			return;
		};
		if contexts.iter().any(|c| c.window == window) {
			return;
		}
		let (Some(input_style), Some(client_window)) = (attrs.input_style, attrs.client_window)
		else {
			return;
		};
		let buf = link.start(CREATE_IC);
		put16(buf, *im);
		let at = buf.len();
		put16(buf, 0);
		put_attr32(buf, input_style, *style);
		put_attr32(buf, client_window, window);
		if let Some(focus_window) = attrs.focus_window {
			put_attr32(buf, focus_window, window);
		}
		if let (Some(preedit), Some(location)) = (attrs.preedit, attrs.spot) {
			put_spot(buf, preedit, location, spot);
		}
		let len = buf.len() - at - 2;
		patch16(buf, at, len);
		link.send(x);
		contexts.push(Context {
			window,
			id: None,
			failed: false,
			focused: false,
			spot: Some(spot),
			forward: KEY_PRESS | KEY_RELEASE,
			sync: 0,
			preedit: Vec::new(),
			caret: 0,
			caret_shown: true,
		});
	}

	/// Finds the server in `XIM_SERVERS` and asks it for a connection
	/// (`_XIM_XCONNECT`); notes it absent when there is none.
	fn connect(&self, x: &Conn, state: &mut State) {
		let Some(name) = self.server.as_deref() else {
			return;
		};
		let servers = x.atom("XIM_SERVERS");
		let selection = x.atom(&format!("@server={name}"));
		let listed = x
			.xcb
			.get_property(false, x.root, servers, AtomEnum::ATOM, 0, 1024)
			.ok()
			.and_then(|cookie| cookie.reply().ok())
			.and_then(|reply| {
				reply
					.value32()
					.map(|mut atoms| atoms.any(|atom| atom == selection))
			})
			.unwrap_or(false);
		let owner = if listed {
			x.xcb
				.get_selection_owner(selection)
				.ok()
				.and_then(|cookie| cookie.reply().ok())
				.map_or(x11rb::NONE, |reply| reply.owner)
		} else {
			x11rb::NONE
		};
		if owner == x11rb::NONE {
			tracing::debug!(server = name, "no XIM server");
			state.absent = true;
			return;
		}
		let Ok(client) = x.xcb.generate_id() else {
			state.absent = true;
			return;
		};
		let _ = x.xcb.create_window(
			0,
			client,
			x.root,
			0,
			0,
			1,
			1,
			0,
			WindowClass::INPUT_ONLY,
			0,
			&CreateWindowAux::new(),
		);
		let _ = x.xcb.change_window_attributes(
			owner,
			&ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
		);
		let link = Link {
			client,
			comm: x11rb::NONE,
			limit: CLIENT_MESSAGE_BYTES,
			protocol: x.atom("_XIM_PROTOCOL"),
			moredata: x.atom("_XIM_MOREDATA"),
			xconnect: x.atom("_XIM_XCONNECT"),
			props: Vec::new(),
			next: 0,
			buf: Vec::new(),
			partial: Vec::new(),
		};
		let event = ClientMessageEvent {
			response_type: xproto::CLIENT_MESSAGE_EVENT,
			format:        32,
			sequence:      0,
			window:        owner,
			type_:         link.xconnect,
			data:          ClientMessageData::from([client, 0, 0, 0, 0]),
		};
		let _ = x.xcb.send_event(false, owner, EventMask::NO_EVENT, event);
		tracing::debug!(server = name, owner, "connecting to the XIM server");
		state.session = Some(Session {
			stage: Stage::XConnect,
			owner,
			link,
			im: 0,
			attrs: Attrs::default(),
			style: STYLES[0],
			contexts: Vec::new(),
			sent: VecDeque::new(),
			unanswered: 0,
			presses: 0,
			silent: None,
		});
	}

	/// An input method (re)registered or left: look for it again.
	fn servers_changed(&self, x: &Conn) {
		let mut state = self.state.borrow_mut();
		state.absent = false;
		if state
			.session
			.as_ref()
			.is_some_and(|s| s.stage != Stage::Ready)
		{
			close(x, &mut state, false);
		}
		if state.session.is_none() {
			self.reconcile(x, &mut state);
		}
	}

	/// A client message to our window: the server's connection reply or a
	/// message. Whether it was ours.
	fn client_message(&self, x: &Conn, e: &ClientMessageEvent, actions: &mut Vec<Action>) -> bool {
		let mut state = self.state.borrow_mut();
		let Some(session) = state.session.as_mut().filter(|s| s.link.client == e.window) else {
			return false;
		};
		let link = &mut session.link;
		if e.type_ == link.xconnect && e.format == 32 && session.stage == Stage::XConnect {
			let [comm, _, _, limit, _] = e.data.as_data32();
			link.comm = comm;
			link.limit = if limit == 0 {
				CLIENT_MESSAGE_BYTES
			} else {
				limit as usize
			};
			if comm != session.owner {
				let _ = x.xcb.change_window_attributes(
					comm,
					&ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
				);
			}
			let buf = link.start(CONNECT);
			buf.push(if cfg!(target_endian = "little") {
				b'l'
			} else {
				b'B'
			});
			buf.push(0);
			put16(buf, 1);
			put16(buf, 0);
			put16(buf, 0);
			link.send(x);
			session.stage = Stage::Connect;
		} else if e.type_ == link.moredata && e.format == 8 {
			link.partial.extend_from_slice(&e.data.as_data8());
		} else if e.type_ == link.protocol {
			let message = match e.format {
				8 => {
					let mut message = std::mem::take(&mut link.partial);
					message.extend_from_slice(&e.data.as_data8());
					message
				},
				32 => {
					let [length, property, ..] = e.data.as_data32();
					read_property(x, link.client, property, length as usize)
				},
				_ => Vec::new(),
			};
			let size = message
				.get(2..)
				.and_then(<[u8]>::first_chunk)
				.map_or_default(|&len| 4 + usize::from(u16::from_ne_bytes(len)) * 4);
			if size >= 4
				&& let Some(packet) = message.get(..size)
			{
				self.receive(x, &mut state, packet, actions);
			}
		}
		true
	}

	/// One of the server's windows was destroyed: the input method is gone.
	fn destroyed(&self, x: &Conn, window: Window, actions: &mut Vec<Action>) -> bool {
		let mut state = self.state.borrow_mut();
		let Some(session) = state
			.session
			.as_ref()
			.filter(|s| s.owner == window || (s.link.comm == window && window != x11rb::NONE))
		else {
			return false;
		};
		tracing::info!(server = self.server.as_deref(), "the input method went away");
		actions.extend(
			session
				.contexts
				.iter()
				.filter(|c| c.focused && !c.preedit.is_empty())
				.map(|c| Action::Text { window: c.window, preedit: None, commit: None }),
		);
		close(x, &mut state, false);
		state.absent = true;
		true
	}

	/// Handles a message from the server.
	fn receive(&self, x: &Conn, state: &mut State, packet: &[u8], actions: &mut Vec<Action>) {
		let Some(session) = state.session.as_mut() else {
			return;
		};
		session.unanswered = 0;
		session.presses = 0;
		session.silent = None;
		let mut r = Reader { data: packet, at: 4 };
		let mut reconcile = false;
		match packet[0] {
			CONNECT_REPLY if session.stage == Stage::Connect => {
				let locale = locale();
				let locale = &locale.as_bytes()[..locale.len().min(255)];
				let buf = session.link.start(OPEN);
				buf.push(locale.len() as u8);
				buf.extend_from_slice(locale);
				session.link.send(x);
				session.stage = Stage::Open;
			},
			OPEN_REPLY if session.stage == Stage::Open => {
				let Some((im, attrs)) = parse_open(&mut r) else {
					tracing::warn!("malformed XIM_OPEN_REPLY");
					return;
				};
				session.im = im;
				session.attrs = attrs;
				// Compound text is what servers send; asking keeps Xlib's order.
				let buf = session.link.start(ENCODING_NEGOTIATION);
				put16(buf, im);
				put16(buf, 14);
				buf.push(13);
				buf.extend_from_slice(b"COMPOUND_TEXT");
				pad(buf);
				put16(buf, 0);
				put16(buf, 0);
				session.link.send(x);
				if let Some(query) = attrs.query_style {
					let buf = session.link.start(GET_IM_VALUES);
					put16(buf, im);
					put16(buf, 2);
					put16(buf, query);
					session.link.send(x);
					session.stage = Stage::Styles;
				} else {
					session.ready(self.server.as_deref(), STYLES[0]);
					reconcile = true;
				}
			},
			GET_IM_VALUES_REPLY if session.stage == Stage::Styles => {
				let offered = parse_styles(&mut r).unwrap_or_default();
				session.ready(self.server.as_deref(), choose_style(&offered));
				reconcile = true;
			},
			ENCODING_NEGOTIATION_REPLY => {
				r.skip(4);
				tracing::debug!(index = r.u16(), "XIM encoding negotiated");
			},
			CREATE_IC_REPLY => {
				r.skip(2);
				let Some(id) = r.u16() else {
					return;
				};
				let Some(index) = session
					.contexts
					.iter()
					.position(|c| c.id.is_none() && !c.failed)
				else {
					return;
				};
				if session.contexts[index].window == x11rb::NONE {
					session.contexts.remove(index);
					let im = session.im;
					let buf = session.link.start(DESTROY_IC);
					put16(buf, im);
					put16(buf, id);
					session.link.send(x);
				} else {
					tracing::debug!(
						ic = id,
						window = session.contexts[index].window,
						"input context made"
					);
					session.contexts[index].id = Some(id);
					reconcile = true;
				}
			},
			SET_EVENT_MASK => {
				r.skip(2);
				let (Some(ic), Some(forward), Some(sync)) = (r.u16(), r.u32(), r.u32()) else {
					return;
				};
				let all = !session.contexts.iter().any(|c| c.id == Some(ic));
				for context in session
					.contexts
					.iter_mut()
					.filter(|c| all || c.id == Some(ic))
				{
					context.forward = forward;
					context.sync = sync;
				}
			},
			FORWARD_EVENT => {
				r.skip(2);
				let (Some(ic), Some(flag)) = (r.u16(), r.u16()) else {
					return;
				};
				r.skip(2);
				if let Some(key) = session.returned(ic, r.bytes(32)) {
					actions.push(Action::Key(key));
				}
				if flag & SYNCHRONOUS != 0 {
					session.sync_reply(x, ic);
				}
			},
			COMMIT => {
				r.skip(2);
				let (Some(ic), Some(flag)) = (r.u16(), r.u16()) else {
					return;
				};
				let keysym = if flag & LOOKUP_KEYSYM != 0 {
					r.skip(2);
					r.u32()
				} else {
					None
				};
				let text = if flag & LOOKUP_CHARS != 0 {
					r.u16()
						.and_then(|len| r.bytes(usize::from(len)))
						.map(decode_ctext)
				} else {
					keysym.and_then(keysym_char).map(String::from)
				};
				if let Some(context) = session.context(ic).filter(|c| c.focused)
					&& let Some(text) = text
				{
					// The preedit shows again when the server draws it: a commit
					// usually replaces it, and a stale one would show twice.
					actions.push(Action::Text {
						window:  context.window,
						preedit: None,
						commit:  Some(text),
					});
				}
				if flag & SYNCHRONOUS != 0 {
					session.sync_reply(x, ic);
				}
			},
			SYNC => {
				r.skip(2);
				if let Some(ic) = r.u16() {
					session.sync_reply(x, ic);
				}
			},
			PREEDIT_START => {
				r.skip(2);
				let Some(ic) = r.u16() else {
					return;
				};
				if let Some(context) = session.context(ic) {
					context.preedit.clear();
					context.caret = 0;
					context.caret_shown = true;
				}
				let im = session.im;
				let buf = session.link.start(PREEDIT_START_REPLY);
				put16(buf, im);
				put16(buf, ic);
				put32(buf, u32::MAX);
				session.link.send(x);
			},
			PREEDIT_DRAW => {
				r.skip(2);
				let (Some(ic), Some(caret), Some(first), Some(length), Some(status)) =
					(r.u16(), r.i32(), r.i32(), r.i32(), r.u32())
				else {
					return;
				};
				let text = if status & NO_STRING == 0 {
					r.u16()
						.and_then(|len| r.bytes(usize::from(len)))
						.map(decode_ctext)
				} else {
					None
				};
				let Some(context) = session.context(ic) else {
					return;
				};
				splice(&mut context.preedit, first, length, text.as_deref().unwrap_or(""));
				context.caret = caret.clamp(0, context.preedit.len() as i32);
				if context.focused {
					actions.push(Action::Text {
						window:  context.window,
						preedit: context.shown(),
						commit:  None,
					});
				}
			},
			PREEDIT_CARET => {
				r.skip(2);
				let (Some(ic), Some(position), Some(direction), Some(style)) =
					(r.u16(), r.i32(), r.u32(), r.u32())
				else {
					return;
				};
				let Some(context) = session.context(ic) else {
					return;
				};
				let len = context.preedit.len() as i32;
				context.caret = match direction {
					0 => context.caret + 1,
					1 => context.caret - 1,
					8 => 0,
					9 => len,
					10 => position,
					_ => context.caret,
				}
				.clamp(0, len);
				context.caret_shown = style != 0;
				let caret = context.caret;
				if context.focused {
					actions.push(Action::Text {
						window:  context.window,
						preedit: context.shown(),
						commit:  None,
					});
				}
				let im = session.im;
				let buf = session.link.start(PREEDIT_CARET_REPLY);
				put16(buf, im);
				put16(buf, ic);
				put32(buf, caret as u32);
				session.link.send(x);
			},
			PREEDIT_DONE => {
				r.skip(2);
				let Some(context) = r.u16().and_then(|ic| session.context(ic)) else {
					return;
				};
				let shown = !context.preedit.is_empty();
				context.preedit.clear();
				context.caret = 0;
				if context.focused && shown {
					actions.push(Action::Text { window: context.window, preedit: None, commit: None });
				}
			},
			REGISTER_TRIGGERKEYS => {
				tracing::debug!("the XIM server registers trigger keys; forwarding every key");
			},
			ERROR => {
				r.skip(2);
				let (ic, flag, code) = (r.u16(), r.u16(), r.u16());
				tracing::warn!(stage = ?session.stage, ?ic, ?code, "XIM error");
				match session.stage {
					Stage::XConnect | Stage::Connect | Stage::Open => {
						close(x, state, true);
						state.absent = true;
						return;
					},
					Stage::Styles => {
						session.ready(self.server.as_deref(), STYLES[0]);
						reconcile = true;
					},
					Stage::Ready => {
						if flag.is_some_and(|flag| flag & IC_VALID == 0)
							&& let Some(context) = session
								.contexts
								.iter_mut()
								.find(|c| c.id.is_none() && !c.failed)
						{
							context.failed = true;
						}
					},
				}
			},
			_ => {},
		}
		if reconcile {
			self.reconcile(x, state);
		}
	}

	/// Runs `actions` on the windows.
	fn run(&self, shared: &Shared, actions: Vec<Action>) {
		for action in actions {
			match action {
				Action::Key(key) => self.replay(shared, key),
				Action::Text { window, preedit, commit } => {
					tracing::debug!(
						window,
						preedit = preedit.as_ref().map(|(text, ..)| text.chars().count()),
						cursor = preedit.as_ref().map(|&(_, cursor, _)| cursor),
						commit = commit.as_ref().map(|text| text.chars().count()),
						"input method text (characters)"
					);
					tracing::trace!(?preedit, ?commit, "input method text");
					if let Some(win) = Conn::window_of(shared, window) {
						win.ime_done(preedit, commit);
					}
				},
			}
		}
	}

	/// Hands a key the server returned (or stalled on) to its window, with
	/// the modifiers and layout it was pressed with: the keyboard's state
	/// may have moved on while the server had it.
	fn replay(&self, shared: &Shared, key: Sent) {
		let Some(win) = Conn::window_of(shared, key.window) else {
			return;
		};
		let Some(code) = u32::from(key.keycode).checked_sub(8) else {
			return;
		};
		let latest = self.state.borrow().xkb.filter(|xkb| xkb.core != key.state);
		let seat = &shared.seat;
		let set = |mods: [u32; 3], groups: [u32; 3]| {
			if let Some(xkb) = seat.xkb.borrow().as_ref() {
				xkb.set_modifiers(mods, groups);
				seat.held.set(xkb.held());
			}
		};
		if latest.is_some() {
			let (mods, group) = core_split(key.state);
			set([mods, 0, 0], [group, 0, 0]);
		}
		win.key(code, key.down, key.repeat);
		if let Some(latest) = latest {
			set(latest.mods, latest.groups);
		}
	}
}

impl Session {
	/// The handshake is over: contexts are made with `style`.
	fn ready(&mut self, server: Option<&str>, style: u32) {
		self.style = style;
		self.stage = Stage::Ready;
		tracing::info!(server, style = format_args!("{style:#x}"), "input method connected");
	}

	/// The context with id `ic`.
	fn context(&mut self, ic: u16) -> Option<&mut Context> {
		self.contexts.iter_mut().find(|c| c.id == Some(ic))
	}

	/// Remembers a key sent.
	fn remember(&mut self, key: Sent) {
		if self.sent.len() == SENT {
			self.sent.pop_front();
		}
		self.sent.push_back(key);
		self.unanswered = (self.unanswered + 1).min(self.sent.len());
		if key.down {
			self.presses += 1;
			self.silent.get_or_insert_with(Instant::now);
		}
	}

	/// The key in core event `wire` the server returned for context `ic`:
	/// one sent (with its repeat flag; older ones were consumed), or one of
	/// the input method's own.
	fn returned(&mut self, ic: u16, wire: Option<&[u8]>) -> Option<Sent> {
		let mut r = Reader { data: wire?, at: 0 };
		let kind = r.u8()? & 0x7f;
		let keycode = r.u8()?;
		r.skip(2);
		let time = r.u32()?;
		r.skip(4);
		let event = r.u32()?;
		r.skip(12);
		let state = r.u16()?;
		let down = match kind {
			xproto::KEY_PRESS_EVENT => true,
			xproto::KEY_RELEASE_EVENT => false,
			_ => return None,
		};
		let window = self
			.contexts
			.iter()
			.find(|c| c.id == Some(ic) && c.window != x11rb::NONE)
			.map_or(event, |c| c.window);
		let sent = self
			.sent
			.iter()
			.position(|s| s.time == time && s.keycode == keycode && s.down == down);
		let repeat = sent.is_some_and(|index| {
			let repeat = self.sent[index].repeat;
			self.sent.drain(..=index);
			repeat
		});
		Some(Sent { window, keycode, down, repeat, time, state })
	}

	/// Answers a synchronous message about context `ic`.
	fn sync_reply(&mut self, x: &Conn, ic: u16) {
		let im = self.im;
		let buf = self.link.start(SYNC_REPLY);
		put16(buf, im);
		put16(buf, ic);
		self.link.send(x);
	}
}

impl Context {
	/// The preedit as the window shows it: text and the byte offset of the
	/// caret (`-1`: hidden).
	fn shown(&self) -> Option<(String, i32, i32)> {
		if self.preedit.is_empty() {
			return None;
		}
		let cursor = if self.caret_shown {
			byte_offset(&self.preedit, self.caret)
		} else {
			-1
		};
		Some((self.preedit.iter().collect(), cursor, cursor))
	}
}

impl Link {
	/// Starts message `opcode` (its length is filled in on sending).
	fn start(&mut self, opcode: u8) -> &mut Vec<u8> {
		self.buf.clear();
		self.buf.extend_from_slice(&[opcode, 0, 0, 0]);
		&mut self.buf
	}

	/// Sends the message started: in a client message when it fits, else in
	/// a property of the server's window.
	fn send(&mut self, x: &Conn) {
		pad(&mut self.buf);
		let words = (self.buf.len() - 4) / 4;
		self.buf[2..4].copy_from_slice(&(words as u16).to_ne_bytes());
		let (format, data) = if self.buf.len() <= self.limit.min(CLIENT_MESSAGE_BYTES) {
			let mut data = [0; CLIENT_MESSAGE_BYTES];
			data[..self.buf.len()].copy_from_slice(&self.buf);
			(8, ClientMessageData::from(data))
		} else {
			let property = self.property(x);
			let _ = x.xcb.change_property8(
				PropMode::APPEND,
				self.comm,
				property,
				AtomEnum::STRING,
				&self.buf,
			);
			(32, ClientMessageData::from([self.buf.len() as u32, property, 0, 0, 0]))
		};
		let event = ClientMessageEvent {
			response_type: xproto::CLIENT_MESSAGE_EVENT,
			format,
			sequence: 0,
			window: self.comm,
			type_: self.protocol,
			data,
		};
		let _ = x
			.xcb
			.send_event(false, self.comm, EventMask::NO_EVENT, event);
	}

	/// The property the next large message goes in.
	fn property(&mut self, x: &Conn) -> u32 {
		let index = self.next % PROPERTIES;
		self.next = index + 1;
		if let Some(&atom) = self.props.get(index) {
			return atom;
		}
		let atom = x.atom(&format!("_AIDEN_XIM_{index}"));
		self.props.push(atom);
		atom
	}
}

/// Drops the connection (telling the server when it is still there) and
/// its window.
fn close(x: &Conn, state: &mut State, disconnect: bool) {
	let Some(mut session) = state.session.take() else {
		return;
	};
	if disconnect && session.link.comm != x11rb::NONE {
		session.link.start(DISCONNECT);
		session.link.send(x);
	}
	let _ = x.xcb.destroy_window(session.link.client);
}

/// The first `length` bytes of `property` on `window`, deleted; data
/// appended after them (the next messages) is put back for their turn.
fn read_property(x: &Conn, window: Window, property: u32, length: usize) -> Vec<u8> {
	let Some(reply) = x
		.xcb
		.get_property(true, window, property, AtomEnum::ANY, 0, u32::MAX / 4)
		.ok()
		.and_then(|cookie| cookie.reply().ok())
	else {
		return Vec::new();
	};
	let mut data = reply.value;
	if data.len() > length {
		let _ =
			x.xcb
				.change_property8(PropMode::PREPEND, window, property, reply.type_, &data[length..]);
		data.truncate(length);
	}
	data
}

/// The XIM server's name in `XMODIFIERS` (`@im=name`); `None` for none.
fn server_name(modifiers: &str) -> Option<String> {
	let name = modifiers
		.split('@')
		.find_map(|part| part.strip_prefix("im="))?
		.trim();
	(!name.is_empty() && name != "none").then(|| name.to_owned())
}

/// The locale the input method is opened in.
fn locale() -> String {
	["LC_ALL", "LC_CTYPE", "LANG"]
		.iter()
		.find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
		.unwrap_or_else(|| "C".to_owned())
}

/// The first of [`STYLES`] the server offers, else the first it offers.
fn choose_style(offered: &[u32]) -> u32 {
	STYLES
		.iter()
		.copied()
		.find(|style| offered.contains(style))
		.or_else(|| offered.first().copied())
		.unwrap_or(STYLES[0])
}

/// A core event's state field: modifiers and the layout (bits 13–14).
const fn core_state(mods: u32, group: u32) -> u16 {
	(mods & 0xff) as u16 | (((group & 3) as u16) << 13)
}

/// The modifiers and layout of a core event's state field.
pub const fn core_split(state: u16) -> (u32, u32) {
	((state & 0xff) as u32, ((state >> 13) & 3) as u32)
}

/// A pixel coordinate in an `INT16`.
fn pixel(value: f64) -> i16 {
	value
		.round()
		.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

/// The character a committed keysym types: Latin-1 and Unicode keysyms.
const fn keysym_char(keysym: u32) -> Option<char> {
	match keysym {
		0x20..=0x7e | 0xa0..=0xff => char::from_u32(keysym),
		0x0100_0000..=0x0110_ffff => char::from_u32(keysym - 0x0100_0000),
		_ => None,
	}
}

/// The byte offset of character `caret` in `chars`.
fn byte_offset(chars: &[char], caret: i32) -> i32 {
	let count = usize::try_from(caret).unwrap_or(0).min(chars.len());
	chars[..count].iter().map(|c| c.len_utf8()).sum::<usize>() as i32
}

/// Replaces `length` characters of `preedit` from `first` by `text`
/// (`XIM_PREEDIT_DRAW`).
fn splice(preedit: &mut Vec<char>, first: i32, length: i32, text: &str) {
	let start = usize::try_from(first).unwrap_or(0).min(preedit.len());
	let end = start
		.saturating_add(usize::try_from(length).unwrap_or(0))
		.min(preedit.len());
	preedit.splice(start..end, text.chars());
}

/// The input method's id and the ids of the attributes used, from
/// `XIM_OPEN_REPLY`.
fn parse_open(r: &mut Reader) -> Option<(u16, Attrs)> {
	let im = r.u16()?;
	let mut attrs = Attrs::default();
	let len = usize::from(r.u16()?);
	let end = r.at + len;
	while r.at < end {
		let (id, name) = r.attr()?;
		if name == b"queryInputStyle" {
			attrs.query_style = Some(id);
		}
	}
	r.at = end;
	let len = usize::from(r.u16()?);
	r.skip(2);
	let end = r.at + len;
	while r.at < end {
		let (id, name) = r.attr()?;
		let slot = match name {
			b"inputStyle" => &mut attrs.input_style,
			b"clientWindow" => &mut attrs.client_window,
			b"focusWindow" => &mut attrs.focus_window,
			b"preeditAttributes" => &mut attrs.preedit,
			b"spotLocation" => &mut attrs.spot,
			_ => continue,
		};
		*slot = Some(id);
	}
	Some((im, attrs))
}

/// The input styles in `XIM_GET_IM_VALUES_REPLY` (`queryInputStyle`).
fn parse_styles(r: &mut Reader) -> Option<Vec<u32>> {
	// The input method's id, the list's length, the one attribute's id.
	r.skip(6);
	let len = usize::from(r.u16()?);
	let mut value = Reader { data: r.bytes(len)?, at: 0 };
	let count = value.u16()?;
	value.skip(2);
	(0..count).map(|_| value.u32()).collect()
}

/// Reads XIM's native-order fields.
struct Reader<'a> {
	/// The message.
	data: &'a [u8],
	/// The next byte's offset (padding is to multiples of 4 from the start).
	at:   usize,
}

impl<'a> Reader<'a> {
	/// The next `len` bytes.
	fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
		let bytes = self.data.get(self.at..self.at.checked_add(len)?)?;
		self.at += len;
		Some(bytes)
	}

	/// The next `N` bytes.
	fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
		let bytes = *self.data.get(self.at..)?.first_chunk()?;
		self.at += N;
		Some(bytes)
	}

	/// Skips `len` bytes.
	const fn skip(&mut self, len: usize) {
		self.at += len;
	}

	/// Skips to a multiple of 4.
	const fn pad(&mut self) {
		self.at = self.at.next_multiple_of(4);
	}

	/// A `CARD8`.
	fn u8(&mut self) -> Option<u8> {
		self.bytes(1).map(|b| b[0])
	}

	/// A `CARD16`.
	fn u16(&mut self) -> Option<u16> {
		self.array().map(u16::from_ne_bytes)
	}

	/// A `CARD32`.
	fn u32(&mut self) -> Option<u32> {
		self.array().map(u32::from_ne_bytes)
	}

	/// An `INT32`.
	fn i32(&mut self) -> Option<i32> {
		self.u32().map(|v| v as i32)
	}

	/// An `XIMATTR`/`XICATTR`: its id and name.
	fn attr(&mut self) -> Option<(u16, &'a [u8])> {
		let id = self.u16()?;
		self.skip(2);
		let len = usize::from(self.u16()?);
		let name = self.bytes(len)?;
		self.pad();
		Some((id, name))
	}
}

/// Appends a `CARD16`.
fn put16(buf: &mut Vec<u8>, value: u16) {
	buf.extend_from_slice(&value.to_ne_bytes());
}

/// Appends a `CARD32`.
fn put32(buf: &mut Vec<u8>, value: u32) {
	buf.extend_from_slice(&value.to_ne_bytes());
}

/// Overwrites the `CARD16` at `at` with `value`.
fn patch16(buf: &mut [u8], at: usize, value: usize) {
	buf[at..at + 2].copy_from_slice(&(value as u16).to_ne_bytes());
}

/// Pads to a multiple of 4.
fn pad(buf: &mut Vec<u8>) {
	buf.resize(buf.len().next_multiple_of(4), 0);
}

/// Appends an `XICATTRIBUTE` holding a `CARD32`.
fn put_attr32(buf: &mut Vec<u8>, id: u16, value: u32) {
	put16(buf, id);
	put16(buf, 4);
	put32(buf, value);
}

/// Appends `preeditAttributes` holding `spotLocation`.
fn put_spot(buf: &mut Vec<u8>, preedit: u16, location: u16, [x, y]: [i16; 2]) {
	put16(buf, preedit);
	put16(buf, 8);
	put16(buf, location);
	put16(buf, 4);
	buf.extend_from_slice(&x.to_ne_bytes());
	buf.extend_from_slice(&y.to_ne_bytes());
}

// ------------------------------------------------------------ compound text

/// A character set compound text designates into GL or GR.
#[derive(Clone, Copy)]
enum Charset {
	/// ASCII (GL), ISO 8859-1's upper half (GR).
	Latin1,
	/// JIS X 0201 Roman: ASCII with ¥ and ‾.
	JisRoman,
	/// JIS X 0201 katakana.
	JisKana,
	/// A 96-character upper half of a single-byte encoding.
	Upper(&'static Encoding),
	/// A 94×94 set whose EUC form (with the high bits set, after `prefix`)
	/// the encoding decodes.
	Double(&'static Encoding, Option<u8>),
	/// A set not decoded, characters of `width` bytes.
	Unknown(usize),
}

/// The 94-character set of final byte `f`.
const fn set94(f: u8) -> Charset {
	match f {
		b'B' => Charset::Latin1,
		b'J' => Charset::JisRoman,
		b'I' => Charset::JisKana,
		_ => Charset::Unknown(1),
	}
}

/// The 96-character set of final byte `f`.
fn set96(f: u8) -> Charset {
	let encoding = match f {
		b'A' => return Charset::Latin1,
		b'B' => encoding_rs::ISO_8859_2,
		b'C' => encoding_rs::ISO_8859_3,
		b'D' => encoding_rs::ISO_8859_4,
		b'L' => encoding_rs::ISO_8859_5,
		b'G' => encoding_rs::ISO_8859_6,
		b'F' => encoding_rs::ISO_8859_7,
		b'H' => encoding_rs::ISO_8859_8,
		b'M' => encoding_rs::WINDOWS_1254,
		b'V' => encoding_rs::ISO_8859_10,
		b'T' => encoding_rs::WINDOWS_874,
		b'Y' => encoding_rs::ISO_8859_13,
		b'_' => encoding_rs::ISO_8859_14,
		b'b' => encoding_rs::ISO_8859_15,
		b'f' => encoding_rs::ISO_8859_16,
		_ => return Charset::Unknown(1),
	};
	Charset::Upper(encoding)
}

/// The 94×94 set of final byte `f`.
fn set94x94(f: u8) -> Charset {
	match f {
		b'A' => Charset::Double(encoding_rs::GBK, None),
		b'@' | b'B' => Charset::Double(encoding_rs::EUC_JP, None),
		b'C' => Charset::Double(encoding_rs::EUC_KR, None),
		b'D' => Charset::Double(encoding_rs::EUC_JP, Some(0x8f)),
		_ => Charset::Unknown(2),
	}
}

/// The encoding an extended segment names (`koi8-r`, `big5-0`, …).
fn segment_encoding(name: &[u8]) -> Option<&'static Encoding> {
	let name = name.to_ascii_lowercase();
	let name = name.strip_suffix(b"-0").unwrap_or(&name);
	Encoding::for_label(name).or_else(|| (name == b"big5hkscs").then_some(encoding_rs::BIG5))
}

/// Decoded text being collected, runs of one encoding decoded together.
#[derive(Default)]
struct Decoded {
	/// The text so far.
	text:     String,
	/// Bytes in [`encoding`](Self::encoding) not decoded yet.
	run:      Vec<u8>,
	/// Their encoding.
	encoding: Option<&'static Encoding>,
}

impl Decoded {
	/// Decodes the run.
	fn flush(&mut self) {
		if let Some(encoding) = self.encoding.take() {
			self
				.text
				.push_str(&encoding.decode_without_bom_handling(&self.run).0);
			self.run.clear();
		}
	}

	/// Appends `c`.
	fn char(&mut self, c: char) {
		self.flush();
		self.text.push(c);
	}

	/// Appends `bytes` in `encoding`.
	fn encoded(&mut self, encoding: &'static Encoding, bytes: &[u8]) {
		if self.encoding != Some(encoding) {
			self.flush();
			self.encoding = Some(encoding);
		}
		self.run.extend_from_slice(bytes);
	}

	/// Appends graphic byte `b` (GL or GR, `upper`) of `set`, reading a
	/// second byte from `bytes` at `at` for two-byte sets; the offset after.
	fn graphic(&mut self, set: Charset, b: u8, upper: bool, bytes: &[u8], at: usize) -> usize {
		match set {
			Charset::Latin1 => self.char(char::from(b)),
			Charset::JisRoman => self.char(match b & 0x7f {
				0x5c => '¥',
				0x7e => '‾',
				c => char::from(c),
			}),
			Charset::JisKana => self.encoded(encoding_rs::EUC_JP, &[0x8e, b | 0x80]),
			Charset::Upper(encoding) if upper => self.encoded(encoding, &[b]),
			Charset::Upper(_) => self.char(char::from(b)),
			Charset::Double(encoding, prefix) => {
				let Some(&second) = bytes.get(at) else {
					self.char(char::REPLACEMENT_CHARACTER);
					return at;
				};
				match prefix {
					Some(prefix) => self.encoded(encoding, &[prefix, b | 0x80, second | 0x80]),
					None => self.encoded(encoding, &[b | 0x80, second | 0x80]),
				}
				return at + 1;
			},
			Charset::Unknown(width) => {
				self.char(char::REPLACEMENT_CHARACTER);
				return (at + width - 1).min(bytes.len());
			},
		}
		at
	}
}

/// Text in compound text (`COMPOUND_TEXT`, what XIM servers send).
fn decode_ctext(bytes: &[u8]) -> String {
	const ESC: u8 = 0x1b;
	const CSI: u8 = 0x9b;
	let mut out = Decoded::default();
	let (mut gl, mut gr) = (Charset::Latin1, Charset::Latin1);
	let mut at = 0;
	while let Some(&b) = bytes.get(at) {
		at += 1;
		match b {
			ESC => {
				let start = at;
				while bytes.get(at).is_some_and(|b| (0x20..=0x2f).contains(b)) {
					at += 1;
				}
				let Some(&last) = bytes.get(at) else {
					break;
				};
				let intermediates = &bytes[start..at];
				at += 1;
				match (intermediates, last) {
					(b"%", b'G') => {
						let rest = &bytes[at..];
						let end = rest
							.array_windows()
							.position(|w| w == b"\x1b%@")
							.unwrap_or(rest.len());
						out.flush();
						out.text.push_str(&String::from_utf8_lossy(&rest[..end]));
						at += (end + 3).min(rest.len());
					},
					(b"%/", b'0'..=b'4') => {
						let (Some(&m), Some(&l)) = (bytes.get(at), bytes.get(at + 1)) else {
							break;
						};
						let len = (usize::from(m & 0x7f) << 7) | usize::from(l & 0x7f);
						let end = (at + 2 + len).min(bytes.len());
						let segment = &bytes[at + 2..end];
						at = end;
						let Some(stx) = segment.iter().position(|&b| b == 0x02) else {
							continue;
						};
						match segment_encoding(&segment[..stx]) {
							Some(encoding) => {
								out.flush();
								out.text
									.push_str(&encoding.decode_without_bom_handling(&segment[stx + 1..]).0);
							},
							None => out.char(char::REPLACEMENT_CHARACTER),
						}
					},
					(b"(", f) => gl = set94(f),
					(b")", f) => gr = set94(f),
					(b"-", f) => gr = set96(f),
					(b"$" | b"$(", f) => gl = set94x94(f),
					(b"$)", f) => gr = set94x94(f),
					_ => {},
				}
			},
			CSI => {
				while bytes.get(at).is_some_and(|b| (0x20..=0x3f).contains(b)) {
					at += 1;
				}
				at += 1;
			},
			b'\t' | b'\n' | b' ' => out.char(char::from(b)),
			0x21..=0x7e => at = out.graphic(gl, b, false, bytes, at),
			0xa0..=0xff => at = out.graphic(gr, b, true, bytes, at),
			_ => {},
		}
	}
	out.flush();
	out.text
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn compound_text_decodes_the_sets_xlib_picks() {
		assert_eq!(decode_ctext(b"caf\xe9 ok"), "café ok");
		assert_eq!(decode_ctext(b"\x1b%G\xe6\x97\xa5\xe6\x9c\xac\x1b%@x"), "日本x");
		// JIS X 0208 in GL, back to ASCII.
		assert_eq!(decode_ctext(b"\x1b$(B\x46\x7c\x4b\x5c\x38\x6c\x1b(Bok"), "日本語ok");
		assert_eq!(decode_ctext(b"\x1b$(B\x24\x4b\x24\x5b\x24\x73"), "にほん");
		assert_eq!(decode_ctext(b"\x1b$(C\x47\x51"), "한");
		assert_eq!(decode_ctext(b"\x1b$)A\xd6\xd0"), "中");
		assert_eq!(decode_ctext(b"\x1b-F\xe1"), "α");
		assert_eq!(decode_ctext(b"\x1b)I\xb1"), "ｱ");
		assert_eq!(decode_ctext(b"\x1b%/1\x80\x88koi8-r\x02\xc1"), "а");
	}

	#[test]
	fn truncated_compound_text_does_not_panic() {
		assert_eq!(decode_ctext(b"a\x1b"), "a");
		assert_eq!(decode_ctext(b"\x1b$(B\x46"), "\u{fffd}");
		assert_eq!(decode_ctext(b"\x1b%/1\x80"), "");
		assert_eq!(decode_ctext(b"\x1b%G\xe6\x97"), "\u{fffd}");
	}

	#[test]
	fn preedit_draws_splice_characters_and_carets_count_bytes() {
		let mut preedit = Vec::new();
		splice(&mut preedit, 0, 0, "n");
		splice(&mut preedit, 0, 1, "に");
		splice(&mut preedit, 1, 0, "ほん");
		assert_eq!(preedit.iter().collect::<String>(), "にほん");
		assert_eq!(byte_offset(&preedit, 1), 3);
		assert_eq!(byte_offset(&preedit, 3), 9);
		assert_eq!(byte_offset(&preedit, 7), 9, "past the end clamps");
		splice(&mut preedit, 2, 5, "");
		assert_eq!(preedit.iter().collect::<String>(), "にほ");
		splice(&mut preedit, -1, 1, "x");
		assert_eq!(preedit.iter().collect::<String>(), "xほ");
	}

	#[test]
	fn core_state_carries_modifiers_and_layout() {
		// Shift + Mod2 (NumLock), second layout.
		let state = core_state(0x11, 1);
		assert_eq!(state, 0x11 | 1 << 13);
		assert_eq!(core_split(state), (0x11, 1));
		// XI2 reports modifiers above the core eight; the core state drops them.
		assert_eq!(core_state(0x1_0004, 4), 0x04);
	}

	#[test]
	fn xmodifiers_names_the_server() {
		assert_eq!(server_name("@im=ibus").as_deref(), Some("ibus"));
		assert_eq!(server_name("@foo=bar@im=fcitx").as_deref(), Some("fcitx"));
		assert_eq!(server_name("@im=none"), None);
		assert_eq!(server_name("@im="), None);
		assert_eq!(server_name(""), None);
	}

	#[test]
	fn on_the_spot_is_preferred() {
		let ibus = [
			PREEDIT_POSITION | STATUS_NOTHING,
			PREEDIT_CALLBACKS | STATUS_NOTHING,
			PREEDIT_NOTHING | STATUS_NOTHING,
		];
		assert_eq!(choose_style(&ibus), PREEDIT_CALLBACKS | STATUS_NOTHING);
		assert_eq!(choose_style(&[PREEDIT_POSITION | STATUS_NONE]), PREEDIT_POSITION | STATUS_NONE);
		assert_eq!(choose_style(&[0x0101]), 0x0101);
		assert_eq!(choose_style(&[]), PREEDIT_CALLBACKS | STATUS_NOTHING);
	}

	#[test]
	fn keysyms_commit_latin1_and_unicode() {
		assert_eq!(keysym_char(0x61), Some('a'));
		assert_eq!(keysym_char(0xe9), Some('é'));
		assert_eq!(keysym_char(0x0100_20ac), Some('€'));
		assert_eq!(keysym_char(0xff0d), None);
	}
}
