//! SQLite engines on the daemon's machine ([`Client::sqlite_session`]).

use std::collections::BTreeMap;

use aiden_db::sqlite::ops::{Event, Op, Status, Ticket};
use aiden_hash::HashMap;

use super::*;
use crate::daemon::sqlite::SqliteRequest;

/// Why a SQLite op submitted while the link is down fails at once.
pub(super) const SQLITE_UNREACHABLE: &str = "The host is unreachable";

/// Why a transfer stopped when its connection dropped.
const SQLITE_TRANSFER_DROPPED: &str = "The connection to the host dropped during the transfer";

/// A window file going up to the host ([`SqliteSession::upload`]).
struct SqliteUpload {
	/// What's left to read (`None` once all went).
	reader: Option<Box<dyn std::io::Read + Send>>,
	/// Bytes sent.
	sent:   u64,
	/// Bytes the host staged.
	acked:  u64,
}

impl std::fmt::Debug for SqliteUpload {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SqliteUpload")
			.field("reading", &self.reader.is_some())
			.field("sent", &self.sent)
			.field("acked", &self.acked)
			.finish()
	}
}

impl SqliteUpload {
	/// The host staged all of it.
	const fn staged(&self) -> bool {
		self.reader.is_none() && self.acked == self.sent
	}
}

/// A file an export streams back from the host ([`SqliteSession::download`]).
#[derive(Debug, Default)]
struct SqliteDownload {
	/// The bytes so far.
	bytes: Vec<u8>,
	/// The last arrived.
	done:  bool,
	/// Why it can't finish.
	error: Option<String>,
}

/// The uploads `op` reads ([`aiden_db::sqlite::import::Source::Staged`]).
fn staged_uploads(op: &Op) -> Vec<u64> {
	use aiden_db::sqlite::import::Source;
	let staged = |source: &Source| match source {
		Source::Staged(upload) => Some(*upload),
		Source::File(_) | Source::Text(_) => None,
	};
	match op {
		Op::CsvPreview { source, .. }
		| Op::CsvDecide { source, .. }
		| Op::CsvImport { source, .. }
		| Op::SqlImport { source, .. } => staged(source).into_iter().collect(),
		Op::CsvSimilar { sources, .. } => sources.iter().filter_map(staged).collect(),
		_ => Vec::new(),
	}
}

/// What a [`SqliteSession`] shares with the reader.
#[derive(Debug)]
pub(super) struct SqliteTrack {
	/// The block whose database the session holds.
	block: u64,
	/// The mirror of the host's statement log (it locks itself).
	log:   aiden_db::sqlite::conn::Log,
	/// The ops, events and transfers, which change together.
	state: Mutex<SqliteState>,
}

/// What a [`SqliteTrack`] keeps under its one lock.
#[derive(Debug, Default)]
struct SqliteState {
	/// An engine runs for it on the host (an open was sent and not lost):
	/// a new connection resumes it.
	open:      bool,
	/// The next op's ticket.
	next:      Ticket,
	/// The newest event number applied (0: none).
	seq:       u64,
	/// Ops not done yet by ticket, to go again when the host never got
	/// them or to fail when they are lost.
	held:      BTreeMap<Ticket, Op>,
	/// The connection status the last op reported (for failed ops' replies).
	status:    Status,
	/// Events not drained yet, with their tickets.
	events:    VecDeque<(Ticket, Event)>,
	/// Why the host lost its engine (and its unwritten changes), not taken
	/// yet.
	lost:      Option<String>,
	/// The window watches the database file ([`SqliteSession::watch`]).
	watching:  bool,
	/// The watched file changed on the host, not taken yet.
	changed:   bool,
	/// The last upload or download id given out.
	transfers: u64,
	/// Uploads by id, until the session ends.
	uploads:   HashMap<u64, SqliteUpload>,
	/// Downloads by id, until taken.
	downloads: HashMap<u64, SqliteDownload>,
	/// Held ops not sent yet, in order: the first waits for its uploads.
	deferred:  VecDeque<Ticket>,
}

impl SqliteState {
	/// Gives out the next op's ticket.
	const fn ticket(&mut self) -> Ticket {
		let ticket = self.next;
		self.next += 1;
		ticket
	}

	/// Gives out the next upload or download id.
	const fn transfer(&mut self) -> u64 {
		self.transfers += 1;
		self.transfers
	}

	/// Whether one of `uploads` is still going up (one that's gone doesn't
	/// wait).
	fn staging(&self, uploads: &[u64]) -> bool {
		uploads
			.iter()
			.any(|u| self.uploads.get(u).is_some_and(|up| !up.staged()))
	}

	/// Whether `op` waits to be sent: an op before it waits, or an upload
	/// it reads isn't staged yet.
	fn defers(&self, op: &Op) -> bool {
		!self.deferred.is_empty() || self.staging(&staged_uploads(op))
	}

	/// Answers every op held with its failed reply for `why`.
	fn fail_all(&mut self, why: &str) {
		for (ticket, op) in std::mem::take(&mut self.held) {
			if matches!(op, Op::Open { .. }) {
				self.open = false;
			}
			let reply = op.failed(why.to_owned(), self.status.clone());
			self
				.events
				.push_back((ticket, Event::Done(Box::new(reply))));
		}
		self.deferred.clear();
		self.uploads.clear();
		self.fail_downloads(why);
	}

	/// Marks the downloads still coming failed for `why`.
	fn fail_downloads(&mut self, why: &str) {
		for download in self.downloads.values_mut() {
			if !download.done && download.error.is_none() {
				download.error = Some(why.to_owned());
			}
		}
	}
}

impl SqliteTrack {
	/// A track for block `block`.
	pub(super) fn new(block: u64) -> Self {
		Self {
			block,
			log: aiden_db::sqlite::conn::Log::default(),
			state: Mutex::new(SqliteState { next: 1, ..SqliteState::default() }),
		}
	}

	/// The request that runs `op` under `ticket`: an [`Op::Open`]
	/// (re)starts the engine.
	fn request(&self, ticket: Ticket, op: &Op) -> SqliteRequest {
		use crate::daemon::sqlite::{REMOTE_CELL_BYTES, REMOTE_PAGE_BYTES};
		if matches!(op, Op::Open { .. }) {
			SqliteRequest::Open {
				ticket,
				op: Box::new(op.clone()),
				caps: aiden_db::sqlite::ops::PageCaps {
					bytes:      Some(REMOTE_PAGE_BYTES),
					cell_bytes: Some(REMOTE_CELL_BYTES),
				},
				nonce: client_nonce(),
				block: self.block,
			}
		} else {
			SqliteRequest::Op { ticket, op: Box::new(op.clone()) }
		}
	}

	/// Adopts the engine as session `id` on `shared` (a new connection, or
	/// the link came back) when one runs: `Resume` after the last event
	/// applied; the ops it never got go again once it answers
	/// [`crate::daemon::sqlite::SqliteReply::Resumed`].
	pub(super) fn reconnect(&self, shared: &Shared, id: u64) {
		let state = self.state.lock();
		if state.open {
			send_sqlite(shared, id, &SqliteRequest::Resume {
				nonce: client_nonce(),
				block: self.block,
				seen:  state.seq,
			});
		}
	}

	/// Sends upload `upload`'s next chunks as session `id` on `shared` while
	/// less than [`crate::daemon::sqlite::UPLOAD_IN_FLIGHT`] is
	/// unacknowledged; a file that can't be read fails the upload (and the
	/// ops waiting for it).
	fn pump(&self, state: &mut SqliteState, shared: &Shared, id: u64, upload: u64) {
		use std::io::Read as _;

		use aiden_encoding::base64::{Engine as _, STANDARD};

		use crate::daemon::sqlite::{TRANSFER_CHUNK, UPLOAD_IN_FLIGHT};
		let Some(up) = state.uploads.get_mut(&upload) else {
			return;
		};
		let mut buf = Vec::new();
		let mut failed = None;
		while let Some(reader) = &mut up.reader
			&& up.sent - up.acked < UPLOAD_IN_FLIGHT
		{
			buf.resize(TRANSFER_CHUNK, 0);
			let mut n = 0;
			while n < buf.len() {
				match reader.read(&mut buf[n..]) {
					Ok(0) => break,
					Ok(k) => n += k,
					Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
					Err(e) => {
						failed = Some(e.to_string());
						break;
					},
				}
			}
			if failed.is_some() {
				break;
			}
			let done = n < TRANSFER_CHUNK;
			send_sqlite(shared, id, &SqliteRequest::Upload {
				upload,
				offset: up.sent,
				data: STANDARD.encode(&buf[..n]),
				done,
			});
			up.sent += u64::try_from(n).unwrap_or(u64::MAX);
			if done {
				up.reader = None;
			}
		}
		if let Some(why) = failed {
			state.uploads.remove(&upload);
			tracing::warn!(upload, %why, "can't read a file to upload");
			self.release(state, shared, id, &format!("Couldn't read the file: {why}"));
		}
	}

	/// Sends session `id`'s deferred ops whose uploads are staged on
	/// `shared`, in order; those naming an upload that's gone fail for
	/// `why`.
	fn release(&self, state: &mut SqliteState, shared: &Shared, id: u64, why: &str) {
		while let Some(&ticket) = state.deferred.front() {
			let Some(op) = state.held.get(&ticket) else {
				state.deferred.pop_front();
				continue;
			};
			let needs = staged_uploads(op);
			if state.staging(&needs) {
				break;
			}
			state.deferred.pop_front();
			if needs.iter().all(|u| state.uploads.contains_key(u)) {
				send_sqlite(shared, id, &self.request(ticket, op));
			} else if let Some(op) = state.held.remove(&ticket) {
				let reply = op.failed(why.to_owned(), state.status.clone());
				state
					.events
					.push_back((ticket, Event::Done(Box::new(reply))));
			}
		}
	}

	/// Files session `id`'s reply ([`crate::daemon::sqlite::SqliteReply`]
	/// JSON), sending on `shared` what an adopted engine never got (in
	/// order), the uploads' next chunks and the downloads' credit.
	pub(super) fn file(&self, shared: &Shared, id: u64, json: &str) {
		use aiden_db::sqlite::ops::Reply;

		use crate::daemon::sqlite::SqliteReply;
		let reply = match serde_json::from_str::<SqliteReply>(json) {
			Ok(reply) => reply,
			Err(error) => {
				tracing::warn!(id, %error, "malformed sqlite reply");
				return;
			},
		};
		match reply {
			SqliteReply::Event { seq, ticket, event } => {
				let mut state = self.state.lock();
				// A replay of what arrived already.
				if seq <= state.seq {
					return;
				}
				state.seq = seq;
				if let Event::Done(reply) = &event {
					state.held.remove(&ticket);
					let status = match &**reply {
						Reply::Opened(Ok(opened)) => Some(&opened.status),
						Reply::Landed(landed) => Some(&landed.status),
						Reply::Paused(paused) => Some(&paused.status),
						_ => None,
					};
					if let Some(status) = status {
						status.clone_into(&mut state.status);
					}
					if let Reply::Opened(opened) = &**reply {
						state.open = opened.is_ok();
					}
				}
				state.events.push_back((ticket, event));
			},
			SqliteReply::Log(entries) => self.log.extend(entries),
			SqliteReply::Changed => self.state.lock().changed = true,
			SqliteReply::Resumed { ticket } => {
				// Held while sending, so an op submitted meanwhile neither
				// goes twice nor overtakes these.
				let mut state = self.state.lock();
				let state = &mut *state;
				// Transfers under way went with the old connection.
				state.uploads.retain(|_, up| up.staged());
				state.fail_downloads(SQLITE_TRANSFER_DROPPED);
				for (&t, op) in state.held.range(ticket.saturating_add(1)..) {
					if !state.deferred.contains(&t) {
						send_sqlite(shared, id, &self.request(t, op));
					}
				}
				self.release(state, shared, id, SQLITE_TRANSFER_DROPPED);
			},
			SqliteReply::Uploaded { upload, offset } => {
				let mut state = self.state.lock();
				let Some(up) = state.uploads.get_mut(&upload) else {
					return;
				};
				up.acked = up.acked.max(offset);
				if up.staged() {
					self.release(&mut state, shared, id, SQLITE_TRANSFER_DROPPED);
				} else {
					self.pump(&mut state, shared, id, upload);
				}
			},
			SqliteReply::Chunk { transfer, offset, data, done } => {
				use aiden_encoding::base64::{Engine as _, STANDARD};
				let more = {
					let mut state = self.state.lock();
					let Some(download) = state.downloads.get_mut(&transfer) else {
						return;
					};
					if download.error.is_some() || download.done {
						return;
					}
					match STANDARD.decode(&data) {
						Ok(bytes) if u64::try_from(download.bytes.len()).ok() == Some(offset) => {
							download.bytes.extend_from_slice(&bytes);
							download.done = done;
						},
						Ok(_) => download.error = Some(String::from("The file arrived out of order")),
						Err(error) => download.error = Some(format!("The file arrived damaged: {error}")),
					}
					!download.done && download.error.is_none()
				};
				if more {
					send_sqlite(shared, id, &SqliteRequest::Credit { transfer, chunks: 1 });
				}
			},
			SqliteReply::Lost(why) => {
				let mut state = self.state.lock();
				state.fail_all(&why);
				state.open = false;
				state.seq = 0;
				state.lost = Some(why);
			},
			SqliteReply::Failed(why) => self.state.lock().fail_all(&why),
		}
	}
}

/// Sends SQLite session `id` `request` ([`Request::Sqlite`]); nothing goes
/// to a daemon below [`wire::SQLITE_LEVEL`].
fn send_sqlite(shared: &Shared, id: u64, request: &SqliteRequest) {
	if shared.level() < wire::SQLITE_LEVEL {
		return;
	}
	match serde_json::to_string(request) {
		Ok(json) => shared.send(&Request::Sqlite { id, json }),
		Err(error) => tracing::warn!(id, %error, "cannot encode a sqlite request"),
	}
}

/// A SQLite block's engine on a daemon's machine
/// ([`Client::sqlite_session`]), driven like an in-process one.
pub struct SqliteSession {
	/// Its id on the connection, and the connection: locked before the
	/// track's state, never while holding it.
	link:  Mutex<(u64, Arc<Shared>)>,
	/// What arrived for it.
	track: Arc<SqliteTrack>,
}

impl SqliteSession {
	/// Why the host lost the engine with its unwritten changes since the
	/// last call (its ops failed; the block opens again).
	pub fn take_lost(&self) -> Option<String> {
		self.track.state.lock().lost.take()
	}

	/// Watches the open database's file on the host (`on`), or stops: a
	/// change shows in [`Self::take_changed`]. Kept across reopens.
	pub fn watch(&self, on: bool) {
		let (id, shared) = &*self.link.lock();
		let mut state = self.track.state.lock();
		if std::mem::replace(&mut state.watching, on) != on {
			send_sqlite(shared, *id, &SqliteRequest::Watch { on });
		}
	}

	/// Whether the watched file changed on the host since the last call.
	pub fn take_changed(&self) -> bool {
		std::mem::take(&mut self.track.state.lock().changed)
	}

	/// Moves the session to `client`, a new connection to the same daemon
	/// (after [`Update::Lost`], a redial reached it again): an open engine
	/// is resumed after the last event applied (parking).
	pub fn reattach(&self, client: &Client) {
		let mut link = self.link.lock();
		if Arc::ptr_eq(&link.1, &client.shared) {
			return;
		}
		link.1.subsystems().sqlites.remove(link.0);
		let id = client
			.shared
			.subsystems()
			.sqlites
			.insert(Arc::clone(&self.track));
		*link = (id, Arc::clone(&client.shared));
		self.track.reconnect(&link.1, id);
	}

	/// Sends `request` on the current connection.
	fn send(&self, request: &SqliteRequest) {
		let (id, shared) = &*self.link.lock();
		send_sqlite(shared, *id, request);
	}

	/// Starts uploading a window file read from `reader` to the host:
	/// [`aiden_db::sqlite::import::Source::Staged`] with the id returned reads
	/// it there (ops naming it go once it's staged). It stays staged until
	/// the session ends.
	pub fn upload(&self, reader: impl std::io::Read + Send + 'static) -> u64 {
		let (id, shared) = &*self.link.lock();
		let mut state = self.track.state.lock();
		let upload = state.transfer();
		state.uploads.insert(upload, SqliteUpload {
			reader: Some(Box::new(reader)),
			sent:   0,
			acked:  0,
		});
		self.track.pump(&mut state, shared, *id, upload);
		upload
	}

	/// A transfer for [`aiden_db::sqlite::ops::Dest::Window`]: the file the
	/// op exports streams back, taken with [`Self::take_download`] once the
	/// op is done.
	pub fn download(&self) -> u64 {
		let mut state = self.track.state.lock();
		let transfer = state.transfer();
		state.downloads.insert(transfer, SqliteDownload::default());
		transfer
	}

	/// Download `transfer`'s bytes (forgetting it), or why they didn't all
	/// arrive.
	///
	/// # Errors
	/// When the file didn't all arrive (the export failed, the connection
	/// dropped).
	pub fn take_download(&self, transfer: u64) -> Result<Vec<u8>, String> {
		let taken = self.track.state.lock().downloads.remove(&transfer);
		match taken {
			Some(SqliteDownload { bytes, done: true, error: None }) => Ok(bytes),
			Some(SqliteDownload { error: Some(why), .. }) => Err(why),
			_ => Err(String::from("The file didn't arrive from the host")),
		}
	}
}

impl aiden_db::sqlite::ops::Engine for SqliteSession {
	fn submit(&self, op: Op) -> Ticket {
		let (id, shared) = &*self.link.lock();
		if shared.sqlite_down() {
			let ticket = {
				let mut state = self.track.state.lock();
				let ticket = state.ticket();
				let reply = op.failed(SQLITE_UNREACHABLE.to_owned(), state.status.clone());
				state
					.events
					.push_back((ticket, Event::Done(Box::new(reply))));
				ticket
			};
			shared.notify(Capability::Sqlite);
			shared.wake();
			return ticket;
		}
		let open = matches!(op, Op::Open { .. });
		if open {
			// The new engine starts a log of its own.
			for source in [
				aiden_db::sqlite::conn::Source::User,
				aiden_db::sqlite::conn::Source::App,
				aiden_db::sqlite::conn::Source::Error,
			] {
				self.track.log.clear(source);
			}
		}
		// Held while sending, so a resend after `Resumed` keeps the order.
		let mut state = self.track.state.lock();
		let ticket = state.ticket();
		if open {
			state.open = true;
		} else if state.defers(&op) {
			// It goes once the uploads it reads are staged.
			state.held.insert(ticket, op);
			state.deferred.push_back(ticket);
			return ticket;
		}
		let request = self.track.request(ticket, &op);
		state.held.insert(ticket, op);
		send_sqlite(shared, *id, &request);
		// A new engine on the host watches as the old one did.
		if open && state.watching {
			send_sqlite(shared, *id, &SqliteRequest::Watch { on: true });
		}
		ticket
	}

	fn drain(&self) -> Vec<(Ticket, Event)> {
		self.track.state.lock().events.drain(..).collect()
	}

	fn interrupt(&self) {
		self.send(&SqliteRequest::Interrupt);
	}

	fn cancel(&self, ticket: Ticket) {
		self.send(&SqliteRequest::Cancel { ticket });
	}

	fn stale(&self, model: u32, generation: u64) {
		self.send(&SqliteRequest::Stale { model, generation });
	}

	fn log(&self) -> &aiden_db::sqlite::conn::Log {
		&self.track.log
	}

	fn chunk(&self, preferred: usize) -> usize {
		preferred.min(crate::daemon::sqlite::REMOTE_CHUNK)
	}

	fn busy(&self) -> bool {
		!self.track.state.lock().held.is_empty()
	}
}

impl Drop for SqliteSession {
	fn drop(&mut self) {
		let (id, shared) = &*self.link.get_mut();
		shared.subsystems().sqlites.remove(*id);
		send_sqlite(shared, *id, &SqliteRequest::Close);
	}
}

impl Client {
	/// A session for block `block`'s database on the daemon's machine:
	/// nothing runs there until its [`Op::Open`]; replies wake the window;
	/// dropping it sends `Close`.
	pub fn sqlite_session(&self, block: u64) -> SqliteSession {
		let track = Arc::new(SqliteTrack::new(block));
		let id = self.shared.subsystems().sqlites.insert(Arc::clone(&track));
		SqliteSession { link: Mutex::new((id, Arc::clone(&self.shared))), track }
	}
}
