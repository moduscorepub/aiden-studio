//! The `CLIPBOARD` selection, on the event thread.
//!
//! An invisible window owns the clipboard after
//! [`crate::source::Source::set_clipboard`] and answers other programs'
//! requests for it (`TARGETS`, `TIMESTAMP`, `UTF8_STRING`, `STRING`). When
//! another program takes the clipboard (`XFixes` selection notifications,
//! else a poll of the owner every second), the window converts it to
//! `UTF8_STRING` (`STRING` when the owner has no UTF-8), incrementally
//! (`INCR`) when it is large, and leaves the text for the session.

use std::time::{Duration, Instant};

use x11rb::{
	connection::{Connection, RequestConnection},
	protocol::{
		Event,
		xfixes::{ConnectionExt as _, SelectionEventMask},
		xproto::{
			AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property,
			SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Timestamp, Window,
			WindowClass,
		},
	},
	rust_connection::RustConnection,
	wrapper::ConnectionExt as _,
};

use super::{SetClipboard, Shared, failed, failed_id, gone};
use crate::{Failure, FailureKind};

/// How long a conversion of another program's clipboard may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(2);

/// How often the owner is polled without `XFixes`.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Most clipboard bytes read from another program.
const MAX_BYTES: usize = 64 << 20;

/// The atoms the clipboard speaks.
struct Atoms {
	/// `CLIPBOARD`.
	clipboard: u32,
	/// `TARGETS`.
	targets:   u32,
	/// `TIMESTAMP`.
	timestamp: u32,
	/// `UTF8_STRING`.
	utf8:      u32,
	/// `INCR`.
	incr:      u32,
	/// Where conversions of other programs' clipboards land.
	property:  u32,
	/// The property appended to for a server timestamp.
	stamp:     u32,
}

/// The clipboard text this window owns.
struct Owned {
	/// The text.
	text:  String,
	/// When the window took the clipboard.
	since: Timestamp,
}

/// A conversion of another program's clipboard under way.
struct Fetch {
	/// The target asked for.
	target:  u32,
	/// When it was asked for.
	started: Instant,
	/// The bytes so far of an incremental (`INCR`) transfer.
	incr:    Option<Vec<u8>>,
}

/// The clipboard's window and state.
pub(super) struct Clipboard {
	/// The invisible window.
	window:  Window,
	/// Atoms.
	atoms:   Atoms,
	/// What the window owns.
	owned:   Option<Owned>,
	/// Text to own once the server's time arrives.
	pending: Option<SetClipboard>,
	/// A conversion under way.
	fetch:   Option<Fetch>,
	/// The clipboard changed again during [`Clipboard::fetch`].
	again:   bool,
	/// Without `XFixes`: the last owner seen and when to look again.
	poll:    Option<(Window, Instant)>,
}

impl Clipboard {
	/// Creates the window on `root`; `xfixes`: the server notifies clipboard
	/// changes.
	pub(super) fn new(conn: &RustConnection, root: Window, xfixes: bool) -> Result<Self, Failure> {
		let names: [&[u8]; 7] = [
			b"CLIPBOARD",
			b"TARGETS",
			b"TIMESTAMP",
			b"UTF8_STRING",
			b"INCR",
			b"AIDEN_SCREEN_CLIPBOARD",
			b"AIDEN_SCREEN_TIME",
		];
		let cookies = names
			.iter()
			.map(|name| conn.intern_atom(false, name))
			.collect::<Result<Vec<_>, _>>()
			.map_err(gone)?;
		let mut atoms = [0; 7];
		for (atom, cookie) in atoms.iter_mut().zip(cookies) {
			*atom = cookie.reply().map_err(failed)?.atom;
		}
		let [clipboard, targets, timestamp, utf8, incr, property, stamp] = atoms;
		let atoms = Atoms { clipboard, targets, timestamp, utf8, incr, property, stamp };
		let window = conn.generate_id().map_err(failed_id)?;
		conn
			.create_window(
				0,
				window,
				root,
				-1,
				-1,
				1,
				1,
				0,
				WindowClass::INPUT_ONLY,
				0,
				&CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
			)
			.map_err(gone)?;
		let poll = if xfixes {
			conn
				.xfixes_select_selection_input(
					window,
					atoms.clipboard,
					SelectionEventMask::SET_SELECTION_OWNER
						| SelectionEventMask::SELECTION_WINDOW_DESTROY
						| SelectionEventMask::SELECTION_CLIENT_CLOSE,
				)
				.map_err(gone)?;
			None
		} else {
			let owner = conn
				.get_selection_owner(atoms.clipboard)
				.map_err(gone)?
				.reply()
				.map_err(failed)?
				.owner;
			Some((owner, Instant::now() + POLL_INTERVAL))
		};
		Ok(Self { window, atoms, owned: None, pending: None, fetch: None, again: false, poll })
	}

	/// Owns the clipboard with `request`'s text once the server says what
	/// time it is (an empty append to a property of the window).
	pub(super) fn set(
		&mut self,
		conn: &RustConnection,
		request: SetClipboard,
	) -> Result<(), Failure> {
		if let Some(superseded) = self.pending.replace(request) {
			let _ = superseded.done.send(Ok(()));
		}
		conn
			.change_property8(PropMode::APPEND, self.window, self.atoms.stamp, AtomEnum::INTEGER, &[])
			.map_err(gone)?;
		Ok(())
	}

	/// Handles `event` when it concerns the clipboard.
	pub(super) fn handle(
		&mut self,
		conn: &RustConnection,
		shared: &Shared,
		event: Event,
	) -> Result<(), Failure> {
		match event {
			Event::PropertyNotify(e) if e.window == self.window => {
				if e.atom == self.atoms.stamp && e.state == Property::NEW_VALUE {
					self.own(conn, e.time)?;
				} else if e.atom == self.atoms.property && e.state == Property::NEW_VALUE {
					self.chunk(conn, shared)?;
				}
			},
			Event::SelectionRequest(e) if e.owner == self.window => self.answer(conn, &e)?,
			Event::SelectionClear(e)
				if e.owner == self.window && e.selection == self.atoms.clipboard =>
			{
				self.owned = None;
			},
			Event::SelectionNotify(e)
				if e.requestor == self.window && e.selection == self.atoms.clipboard =>
			{
				self.converted(conn, shared, e.property)?;
			},
			Event::XfixesSelectionNotify(e)
				if e.window == self.window && e.selection == self.atoms.clipboard =>
			{
				self.changed(conn, e.owner, e.selection_timestamp)?;
			},
			_ => {},
		}
		Ok(())
	}

	/// Gives up a conversion that takes too long and polls the owner without
	/// `XFixes`; returns when it wants to run again.
	pub(super) fn tick(
		&mut self,
		conn: &RustConnection,
		now: Instant,
	) -> Result<Option<Instant>, Failure> {
		if let Some(fetch) = &self.fetch
			&& now >= fetch.started + FETCH_TIMEOUT
		{
			tracing::debug!("x11 clipboard conversion timed out");
			self.fetch = None;
			conn
				.delete_property(self.window, self.atoms.property)
				.map_err(gone)?;
			if std::mem::take(&mut self.again) {
				self.start(conn, x11rb::CURRENT_TIME)?;
			}
		}
		if let Some((last, at)) = self.poll
			&& now >= at
		{
			let owner = conn
				.get_selection_owner(self.atoms.clipboard)
				.map_err(gone)?
				.reply()
				.map_err(failed)?
				.owner;
			self.poll = Some((owner, now + POLL_INTERVAL));
			if owner != last {
				self.changed(conn, owner, x11rb::CURRENT_TIME)?;
			}
		}
		let fetch = self
			.fetch
			.as_ref()
			.map(|fetch| fetch.started + FETCH_TIMEOUT);
		let poll = self.poll.map(|(_, at)| at);
		Ok(match (fetch, poll) {
			(Some(a), Some(b)) => Some(a.min(b)),
			(a, b) => a.or(b),
		})
	}

	/// Takes the clipboard at server time `time` for the pending text.
	fn own(&mut self, conn: &RustConnection, time: Timestamp) -> Result<(), Failure> {
		let Some(request) = self.pending.take() else {
			return Ok(());
		};
		conn
			.set_selection_owner(self.window, self.atoms.clipboard, time)
			.map_err(gone)?;
		let owner = conn
			.get_selection_owner(self.atoms.clipboard)
			.map_err(gone)?
			.reply()
			.map_err(failed)?
			.owner;
		let result = if owner == self.window {
			self.owned = Some(Owned { text: request.text, since: time });
			Ok(())
		} else {
			Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("x11.clipboard_held")))
		};
		let _ = request.done.send(result);
		Ok(())
	}

	/// Answers another program's request for the clipboard.
	fn answer(&self, conn: &RustConnection, e: &SelectionRequestEvent) -> Result<(), Failure> {
		// Obsolete clients name no property: the target is the property.
		let property = if e.property == x11rb::NONE {
			e.target
		} else {
			e.property
		};
		let converted = self.convert(conn, e, property)?;
		let notify = SelectionNotifyEvent {
			response_type: SELECTION_NOTIFY_EVENT,
			sequence:      0,
			time:          e.time,
			requestor:     e.requestor,
			selection:     e.selection,
			target:        e.target,
			property:      if converted { property } else { x11rb::NONE },
		};
		conn
			.send_event(false, e.requestor, EventMask::NO_EVENT, notify)
			.map_err(gone)?;
		Ok(())
	}

	/// Writes the owned text to `property` of the requestor as `e.target`;
	/// whether it could.
	fn convert(
		&self,
		conn: &RustConnection,
		e: &SelectionRequestEvent,
		property: u32,
	) -> Result<bool, Failure> {
		let Some(owned) = &self.owned else {
			return Ok(false);
		};
		if e.selection != self.atoms.clipboard
			|| (e.time != x11rb::CURRENT_TIME && e.time < owned.since)
		{
			return Ok(false);
		}
		// Room for the text in one ChangeProperty request.
		let room = conn.maximum_request_bytes().saturating_sub(32);
		let target = e.target;
		let atoms = &self.atoms;
		if target == atoms.targets {
			let targets = [atoms.targets, atoms.timestamp, atoms.utf8, AtomEnum::STRING.into()];
			conn
				.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::ATOM, &targets)
				.map_err(gone)?;
		} else if target == atoms.timestamp {
			conn
				.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::INTEGER, &[
					owned.since,
				])
				.map_err(gone)?;
		} else if target == atoms.utf8 && owned.text.len() <= room {
			conn
				.change_property8(
					PropMode::REPLACE,
					e.requestor,
					property,
					atoms.utf8,
					owned.text.as_bytes(),
				)
				.map_err(gone)?;
		} else if target == u32::from(AtomEnum::STRING) && owned.text.len() <= room {
			let latin1: Vec<u8> = owned
				.text
				.chars()
				.map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
				.collect();
			conn
				.change_property8(PropMode::REPLACE, e.requestor, property, AtomEnum::STRING, &latin1)
				.map_err(gone)?;
		} else {
			return Ok(false);
		}
		Ok(true)
	}

	/// The clipboard now belongs to `owner`: converts it unless that is this
	/// window or nobody.
	fn changed(
		&mut self,
		conn: &RustConnection,
		owner: Window,
		time: Timestamp,
	) -> Result<(), Failure> {
		if owner == self.window || owner == x11rb::NONE {
			return Ok(());
		}
		if self.fetch.is_some() {
			self.again = true;
			return Ok(());
		}
		self.start(conn, time)
	}

	/// Asks the owner for the clipboard as `UTF8_STRING`.
	fn start(&mut self, conn: &RustConnection, time: Timestamp) -> Result<(), Failure> {
		self.request(conn, self.atoms.utf8, time)
	}

	/// Asks the owner for the clipboard as `target`.
	fn request(
		&mut self,
		conn: &RustConnection,
		target: u32,
		time: Timestamp,
	) -> Result<(), Failure> {
		conn
			.convert_selection(self.window, self.atoms.clipboard, target, self.atoms.property, time)
			.map_err(gone)?;
		self.fetch = Some(Fetch { target, started: Instant::now(), incr: None });
		Ok(())
	}

	/// The owner answered a conversion: `property` holds it (`NONE`: refused).
	fn converted(
		&mut self,
		conn: &RustConnection,
		shared: &Shared,
		property: u32,
	) -> Result<(), Failure> {
		let Some(fetch) = &self.fetch else {
			return Ok(());
		};
		if property == x11rb::NONE {
			if fetch.target == self.atoms.utf8 {
				return self.request(conn, AtomEnum::STRING.into(), x11rb::CURRENT_TIME);
			}
			return self.done(conn, shared, None);
		}
		let reply = conn
			.get_property(true, self.window, self.atoms.property, AtomEnum::ANY, 0, u32::MAX / 4)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		if reply.type_ == self.atoms.incr {
			// Deleting the property (above) asks for the first chunk.
			if let Some(fetch) = &mut self.fetch {
				fetch.incr = Some(Vec::new());
				fetch.started = Instant::now();
			}
			return Ok(());
		}
		let text = decode(reply.type_, &reply.value);
		self.done(conn, shared, Some(text))
	}

	/// A chunk of an incremental transfer arrived (empty: the end).
	fn chunk(&mut self, conn: &RustConnection, shared: &Shared) -> Result<(), Failure> {
		let Some(Fetch { incr: Some(_), .. }) = &self.fetch else {
			return Ok(());
		};
		let reply = conn
			.get_property(true, self.window, self.atoms.property, AtomEnum::ANY, 0, u32::MAX / 4)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		let Some(Fetch { incr: Some(bytes), started, target }) = &mut self.fetch else {
			return Ok(());
		};
		if reply.value.is_empty() {
			let text = decode(*target, bytes);
			return self.done(conn, shared, Some(text));
		}
		if bytes.len() + reply.value.len() > MAX_BYTES {
			tracing::debug!("x11 clipboard too large, dropped");
			return self.done(conn, shared, None);
		}
		bytes.extend_from_slice(&reply.value);
		*started = Instant::now();
		Ok(())
	}

	/// A conversion ended with `text` (`None`: no text).
	fn done(
		&mut self,
		conn: &RustConnection,
		shared: &Shared,
		text: Option<String>,
	) -> Result<(), Failure> {
		self.fetch = None;
		if let Some(text) = text {
			*shared.clipboard.lock() = Some(text);
		}
		if std::mem::take(&mut self.again) {
			self.start(conn, x11rb::CURRENT_TIME)?;
		}
		Ok(())
	}
}

/// Text from a property of type `kind`: Latin-1 for `STRING`, else UTF-8.
fn decode(kind: u32, bytes: &[u8]) -> String {
	if kind == u32::from(AtomEnum::STRING) {
		bytes.iter().map(|&b| char::from(b)).collect()
	} else {
		String::from_utf8_lossy(bytes).into_owned()
	}
}
