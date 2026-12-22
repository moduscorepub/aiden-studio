//! SQLite sessions' payloads ([`super::wire::Request::Sqlite`],
//! [`super::wire::Reply::Sqlite`]): JSON, as notebook sessions' are.
//!
//! A SQLite block on another host holds a session with that host's daemon,
//! which runs the block's engine (`aiden_db::sqlite::Db`): the window sends
//! the same [`Op`]s it would hand an in-process engine and hears their
//! [`Event`]s back numbered ([`SqliteReply::Event`]), with the statement log
//! mirrored ([`SqliteReply::Log`]). An engine outlives its window's
//! connection: when the window goes without closing, the daemon parks it
//! (unwritten changes included) under the window's actor, window key,
//! client nonce and block, keeping its events, and the window's next
//! connection adopts it ([`SqliteRequest::Resume`]). Built on every target:
//! the window side runs everywhere.

use serde::{Deserialize, Serialize};
use aiden_db::sqlite::{
	conn::Entry,
	ops::{Event, Op, PageCaps, Ticket},
};

/// Bytes of cell data one page carries at most from another host.
pub const REMOTE_PAGE_BYTES: usize = 4 << 20;

/// Bytes of one text or blob cell sent from another host (longer ones are
/// cut, the full value fetched when needed).
pub const REMOTE_CELL_BYTES: usize = 64 << 10;

/// Rows per page at most from another host.
pub const REMOTE_CHUNK: usize = 1000;

/// Bytes of a window file one [`SqliteRequest::Upload`] or
/// [`SqliteReply::Chunk`] carries at most.
pub const TRANSFER_CHUNK: usize = 1 << 20;

/// Bytes of an upload the window keeps unacknowledged at most.
pub const UPLOAD_IN_FLIGHT: u64 = 4 << 20;

/// [`SqliteReply::Chunk`]s a transfer may send before the window's first
/// [`SqliteRequest::Credit`].
pub const FIRST_CREDIT: u32 = 4;

/// What a window asks a SQLite session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SqliteRequest {
	/// Start the session's engine (any it holds closes) with `caps`, then
	/// run `op` (an [`Op::Open`]) under `ticket`; `nonce` and `block` key it
	/// when it parks.
	Open {
		/// The open's ticket.
		ticket: Ticket,
		/// The [`Op::Open`].
		op:     Box<Op>,
		/// What a page may carry.
		caps:   PageCaps,
		/// The window's client nonce (`Client::nonce`).
		nonce:  u128,
		/// The block.
		block:  u64,
	},
	/// Run `op` under `ticket` after the ops before it.
	Op {
		/// Its ticket.
		ticket: Ticket,
		/// The op.
		op:     Box<Op>,
	},
	/// Interrupt the running statement (out of band).
	Interrupt,
	/// Give up on `ticket` (out of band).
	Cancel {
		/// The ticket.
		ticket: Ticket,
	},
	/// Skip [`Op::Page`]/[`Op::Count`] ops of `model` older than
	/// `generation` (out of band).
	Stale {
		/// The model.
		model:      u32,
		/// Its current generation.
		generation: u64,
	},
	/// Watch the open database's file on the host (`on`), or stop: changes
	/// answer [`SqliteReply::Changed`] (the read-only refresh).
	Watch {
		/// Watch it.
		on: bool,
	},
	/// Adopt block `block`'s parked engine, keyed by this client's actor,
	/// its window key, `nonce` and `block`, replaying the events after
	/// `seen`. Live engines are never adopted. Answered by
	/// [`SqliteReply::Resumed`] after the replay, or [`SqliteReply::Lost`].
	Resume {
		/// The window's client nonce (`Client::nonce`).
		nonce: u128,
		/// The block.
		block: u64,
		/// The last event number the window applied.
		seen:  u64,
	},
	/// End the session; its engine closes without writing (not parked).
	Close,
	/// Bytes of window file `upload` (base64) from `offset`, `done` on the
	/// last: the host stages them for
	/// [`aiden_db::sqlite::import::Source::Staged`], acknowledging each with
	/// [`SqliteReply::Uploaded`].
	Upload {
		/// The upload's id (the window's).
		upload: u64,
		/// Where the bytes go in the file.
		offset: u64,
		/// The bytes, base64.
		data:   String,
		/// The file ends with them.
		done:   bool,
	},
	/// The window takes `chunks` more [`SqliteReply::Chunk`]s of `transfer`.
	Credit {
		/// The transfer ([`aiden_db::sqlite::ops::Dest::Window`]).
		transfer: u64,
		/// How many more.
		chunks:   u32,
	},
}

/// What a SQLite session reports.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SqliteReply {
	/// One event of the op under `ticket`, numbered from 1 for replay.
	Event {
		/// Its number.
		seq:    u64,
		/// The op's ticket.
		ticket: Ticket,
		/// The event.
		event:  Event,
	},
	/// Statement log entries since the last.
	Log(Vec<Entry>),
	/// The watched database file changed on the host
	/// ([`SqliteRequest::Watch`]).
	Changed,
	/// The parked engine was adopted and what the window missed replayed;
	/// `ticket` is the last op it received (later ones never reached it and
	/// go again).
	Resumed {
		/// The last ticket received.
		ticket: Ticket,
	},
	/// No parked engine for this key (expired, its backlog overflowed, the
	/// daemon restarted): its unwritten changes are lost.
	Lost(String),
	/// No engine for this session (too many open, too many ops queued, a
	/// malformed request), and why; its ops in flight are lost.
	Failed(String),
	/// Upload `upload` is staged up to `offset`.
	Uploaded {
		/// The upload.
		upload: u64,
		/// Bytes staged.
		offset: u64,
	},
	/// Bytes of the file an op exported to
	/// [`aiden_db::sqlite::ops::Dest::Window`] `transfer` (base64) from
	/// `offset`, `done` on the last; all of them arrive before the op's
	/// [`Event::Done`].
	Chunk {
		/// The transfer.
		transfer: u64,
		/// Where the bytes are in the file.
		offset:   u64,
		/// The bytes, base64.
		data:     String,
		/// The file ends with them.
		done:     bool,
	},
}

#[cfg(test)]
mod tests {
	use aiden_db::sqlite::ops::{Event, Op, Reply};

	use super::{SqliteReply, SqliteRequest};

	#[test]
	fn payloads_round_trip_as_json() {
		let request = SqliteRequest::Op {
			ticket: 7,
			op:     Box::new(Op::Value { sql: String::from("SELECT 1") }),
		};
		let json = serde_json::to_string(&request).unwrap();
		let SqliteRequest::Op { ticket: 7, op } = serde_json::from_str(&json).unwrap() else {
			panic!("{json}");
		};
		assert!(matches!(*op, Op::Value { ref sql } if sql == "SELECT 1"));
		let reply = SqliteReply::Event {
			seq:    3,
			ticket: 7,
			event:  Event::Done(Box::new(Reply::Value(Ok(aiden_db::sqlite::Value::Integer(1))))),
		};
		let json = serde_json::to_string(&reply).unwrap();
		assert!(matches!(serde_json::from_str(&json).unwrap(), SqliteReply::Event {
			seq:    3,
			ticket: 7,
			event:  Event::Done(_),
		}));
		let resume = SqliteRequest::Resume { nonce: u128::MAX, block: 2, seen: 9 };
		let json = serde_json::to_string(&resume).unwrap();
		assert!(matches!(serde_json::from_str(&json).unwrap(), SqliteRequest::Resume {
			nonce: u128::MAX,
			block: 2,
			seen:  9,
		}));
	}
}
