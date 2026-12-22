//! The canvas messages of the daemon protocol: what a window asks the
//! canvas hub of a host ([`Request`]) and what the hub tells it
//! ([`Reply`]).
//!
//! They travel inside the daemon's frames as
//! [`daemon::wire::Request::Canvas`](crate::daemon::wire::Request::Canvas)
//! and [`daemon::wire::Reply::Canvas`](crate::daemon::wire::Reply::Canvas)
//! (protocol level [`CANVAS_LEVEL`](crate::daemon::wire::CANVAS_LEVEL)), as
//! the protobuf messages of `proto/canvas.proto` ([`crate::pb::canvas`]):
//! the conversions here are the only place that reads or writes them, and
//! they follow the compatibility rules of [`crate::daemon::wire`]. An
//! in-process hub takes the same values without encoding them.
//!
//! # The conversation
//!
//! - [`Request::Open`] → [`Reply::Snapshot`]: the canvas as the hub holds it
//!   (loaded from disk first, created when missing), the sequence number of the
//!   last change it took, and how many changes of the opening client it holds;
//!   or [`Reply::Failed`].
//! - [`Request::Push`] carries a window's change (a `Change` as JSON) with the
//!   client id of the window's document that made it (one per open: two
//!   documents of a window send their changes independently) and its number
//!   (counting up per client). The hub applies it after every change that
//!   arrived before it and relays it to every window holding the canvas as
//!   [`Reply::Changed`] with the next sequence number; its origin takes it as
//!   the acknowledgement. A change that does not decode, or that comes from a
//!   connection that may only look or does not hold the canvas, is
//!   [`Reply::Refused`] to its origin and changes nothing.
//! - [`Request::Close`] lets go of one open; [`Request::Delete`] deletes the
//!   canvas for good: every window still holding it gets [`Reply::Failed`] with
//!   id 0 and [`Error::Deleted`].
//!
//! A snapshot (assets and all) can outgrow a daemon frame
//! ([`MAX_FRAME`](crate::daemon::wire::MAX_FRAME)), so a hub sends one larger
//! than its piece size as [`Reply::Piece`]s ([`Reply::split`]), back to back,
//! and the window's link puts them together again ([`Assembler`]).

use bytes::Bytes;

use crate::{daemon::wire::DecodeError, pb::canvas as pb};

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
	/// Reading or writing the canvas's files failed, as the OS said.
	Io(String),
	/// The stored canvas does not decode, or a newer build wrote it.
	Unreadable(String),
	/// A pushed change is not a change.
	Malformed(String),
	/// The canvas was deleted.
	Deleted,
	/// The canvas is not open on this connection.
	NotOpen,
	/// This connection may only look.
	ReadOnly,
	/// The name is not `canvas:<32 hex digits>`.
	BadName,
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Io(error) => f.write_str(error),
			Self::Unreadable(error) => write!(f, "the canvas cannot be read: {error}"),
			Self::Malformed(error) => write!(f, "not a canvas change: {error}"),
			Self::Deleted => f.write_str("the canvas was deleted"),
			Self::NotOpen => f.write_str("the canvas is not open"),
			Self::ReadOnly => f.write_str("this connection may only view canvases"),
			Self::BadName => f.write_str("not a canvas name"),
		}
	}
}

impl std::error::Error for Error {}

/// What a window asks a canvas hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
	/// Open `canvas` (created when missing), answered by [`Reply::Snapshot`]
	/// or [`Reply::Failed`] carrying `id`. Opening again under an `id` the
	/// connection holds (a window resyncing) answers again and holds it
	/// once.
	Open {
		/// The window's id for this open (its document: the same across
		/// resyncs).
		id:     u64,
		/// The canvas (`canvas:<id>`).
		canvas: String,
		/// The client id of the window's document opening it: the snapshot
		/// says how many of its changes the canvas holds.
		client: u64,
	},
	/// Apply `change` to `canvas`.
	Push {
		/// The canvas.
		canvas: String,
		/// The client id of the window's document that made it.
		client: u64,
		/// The change's number at that client (counting up).
		number: u64,
		/// A `aiden_canvas::model::Change` as JSON.
		change: Bytes,
	},
	/// Open `id` of `canvas` is over.
	Close {
		/// The open.
		id:     u64,
		/// The canvas.
		canvas: String,
	},
	/// Delete `canvas` and its files for good.
	Delete {
		/// The canvas.
		canvas: String,
	},
}

/// What a canvas hub tells a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
	/// The answer to [`Request::Open`] `id`.
	Snapshot {
		/// The open.
		id:       u64,
		/// The canvas.
		canvas:   String,
		/// The sequence number of the last change the snapshot holds.
		seq:      u64,
		/// The number of the opening client's last change it holds (0:
		/// none).
		applied:  u64,
		/// A `aiden_canvas::model::Snapshot` as JSON, asset bytes and all.
		snapshot: Bytes,
	},
	/// `canvas` took change `seq`.
	Changed {
		/// The canvas.
		canvas: String,
		/// Its sequence number.
		seq:    u64,
		/// The client that pushed it.
		client: u64,
		/// Its number at that client.
		number: u64,
		/// The change as pushed (JSON).
		change: Bytes,
	},
	/// The window's change `number` to `canvas` was not applied.
	Refused {
		/// The canvas.
		canvas: String,
		/// The change.
		number: u64,
		/// Why.
		error:  Error,
	},
	/// Open `id` failed, or (`id` 0) `canvas` is gone for every window
	/// holding it.
	Failed {
		/// The open (0: not an answer).
		id:     u64,
		/// The canvas.
		canvas: String,
		/// Why.
		error:  Error,
	},
	/// Bytes `at..at + piece.len()` of the `size` bytes of a
	/// [`Reply::Snapshot`] too large for one frame, the rest of its fields
	/// as that says ([`Reply::split`], [`Assembler`]).
	Piece {
		/// The open.
		id:      u64,
		/// The canvas.
		canvas:  String,
		/// The sequence number of the last change the snapshot holds.
		seq:     u64,
		/// The number of the opening client's last change it holds.
		applied: u64,
		/// The whole snapshot's length.
		size:    u64,
		/// Where this piece starts in it.
		at:      u64,
		/// The bytes.
		piece:   Bytes,
	},
}

impl Reply {
	/// This reply as a daemon connection carries it: a [`Reply::Snapshot`]
	/// larger than `max` bytes (at least 1) as [`Reply::Piece`]s of at most
	/// `max` bytes each, in order; anything else as itself.
	pub fn split(self, max: usize) -> Vec<Self> {
		let max = max.max(1);
		match self {
			Self::Snapshot { id, canvas, seq, applied, snapshot } if snapshot.len() > max => {
				let size = snapshot.len() as u64;
				(0..snapshot.len())
					.step_by(max)
					.map(|at| Self::Piece {
						id,
						canvas: canvas.clone(),
						seq,
						applied,
						size,
						at: at as u64,
						piece: snapshot.slice(at..snapshot.len().min(at + max)),
					})
					.collect()
			},
			other => vec![other],
		}
	}
}

/// Puts the [`Reply::Piece`]s a link hears back together into the
/// [`Reply::Snapshot`] they were ([`Reply::split`]).
#[derive(Debug, Default)]
pub struct Assembler {
	/// The snapshot coming in pieces, so far.
	partial: Option<Partial>,
}

/// A snapshot coming in pieces.
#[derive(Debug)]
struct Partial {
	/// The open.
	id:      u64,
	/// The canvas.
	canvas:  String,
	/// Its sequence number.
	seq:     u64,
	/// The opening client's changes it holds.
	applied: u64,
	/// Its whole length.
	size:    u64,
	/// The bytes so far.
	bytes:   Vec<u8>,
}

impl Assembler {
	/// `reply` as the window takes it: the piece completing a snapshot as
	/// that [`Reply::Snapshot`], an earlier piece (or one that does not
	/// follow the pieces before it, dropped) as nothing, anything else as
	/// itself.
	pub fn take(&mut self, reply: Reply) -> Option<Reply> {
		let Reply::Piece { id, canvas, seq, applied, size, at, piece } = reply else {
			return Some(reply);
		};
		if at == 0 {
			let mut bytes = Vec::new();
			// A host's word on the size is a hint: the bytes still have to
			// come.
			let _ = bytes.try_reserve_exact(usize::try_from(size).unwrap_or(0));
			self.partial = Some(Partial { id, canvas: canvas.clone(), seq, applied, size, bytes });
		}
		let follows = self.partial.as_ref().is_some_and(|p| {
			(p.id, p.canvas.as_str(), p.seq, p.applied, p.size)
				== (id, canvas.as_str(), seq, applied, size)
				&& p.bytes.len() as u64 == at
				&& at + piece.len() as u64 <= size
		});
		if !follows {
			tracing::warn!(canvas = %canvas, id, at, "canvas snapshot piece out of order; dropped");
			self.partial = None;
			return None;
		}
		let partial = self.partial.as_mut()?;
		partial.bytes.extend_from_slice(&piece);
		if (partial.bytes.len() as u64) < partial.size {
			return None;
		}
		let Partial { id, canvas, seq, applied, bytes, .. } = self.partial.take()?;
		Some(Reply::Snapshot { id, canvas, seq, applied, snapshot: Bytes::from(bytes) })
	}

	/// Forgets a snapshot half come (its link dropped: the open is asked
	/// again).
	pub fn reset(&mut self) {
		self.partial = None;
	}
}

impl From<&Request> for pb::Request {
	fn from(request: &Request) -> Self {
		use pb::request::{Close, Delete, Kind, Open, Push};
		let kind = match request {
			Request::Open { id, canvas, client } => {
				Kind::Open(Open { id: *id, canvas: canvas.clone(), client: *client })
			},
			Request::Push { canvas, client, number, change } => Kind::Push(Push {
				canvas: canvas.clone(),
				client: *client,
				number: *number,
				change: change.clone(),
			}),
			Request::Close { id, canvas } => {
				Kind::Close(Close { id: *id, canvas: canvas.clone() })
			},
			Request::Delete { canvas } => Kind::Delete(Delete { canvas: canvas.clone() }),
		};
		Self { kind: Some(kind) }
	}
}

impl TryFrom<pb::Request> for Request {
	type Error = DecodeError;

	fn try_from(request: pb::Request) -> Result<Self, DecodeError> {
		use pb::request::Kind;
		Ok(match request.kind.ok_or(DecodeError::Unknown)? {
			Kind::Open(m) => Self::Open { id: m.id, canvas: m.canvas, client: m.client },
			Kind::Push(m) => {
				Self::Push { canvas: m.canvas, client: m.client, number: m.number, change: m.change }
			},
			Kind::Close(m) => Self::Close { id: m.id, canvas: m.canvas },
			Kind::Delete(m) => Self::Delete { canvas: m.canvas },
		})
	}
}

impl From<&Reply> for pb::Reply {
	fn from(reply: &Reply) -> Self {
		use pb::reply::{Changed, Failed, Kind, Piece, Refused, Snapshot};
		let kind = match reply {
			Reply::Snapshot { id, canvas, seq, applied, snapshot } => Kind::Snapshot(Snapshot {
				id:       *id,
				canvas:   canvas.clone(),
				seq:      *seq,
				applied:  *applied,
				snapshot: snapshot.clone(),
			}),
			Reply::Changed { canvas, seq, client, number, change } => Kind::Changed(Changed {
				canvas: canvas.clone(),
				seq:    *seq,
				client: *client,
				number: *number,
				change: change.clone(),
			}),
			Reply::Refused { canvas, number, error } => Kind::Refused(Refused {
				canvas: canvas.clone(),
				number: *number,
				error:  Some(error.into()),
			}),
			Reply::Failed { id, canvas, error } => {
				Kind::Failed(Failed { id: *id, canvas: canvas.clone(), error: Some(error.into()) })
			},
			Reply::Piece { id, canvas, seq, applied, size, at, piece } => Kind::Piece(Piece {
				id:      *id,
				canvas:  canvas.clone(),
				seq:     *seq,
				applied: *applied,
				size:    *size,
				at:      *at,
				piece:   piece.clone(),
			}),
		};
		Self { kind: Some(kind) }
	}
}

impl TryFrom<pb::Reply> for Reply {
	type Error = DecodeError;

	fn try_from(reply: pb::Reply) -> Result<Self, DecodeError> {
		use pb::reply::Kind;
		Ok(match reply.kind.ok_or(DecodeError::Unknown)? {
			Kind::Snapshot(m) => Self::Snapshot {
				id:       m.id,
				canvas:   m.canvas,
				seq:      m.seq,
				applied:  m.applied,
				snapshot: m.snapshot,
			},
			Kind::Changed(m) => Self::Changed {
				canvas: m.canvas,
				seq:    m.seq,
				client: m.client,
				number: m.number,
				change: m.change,
			},
			Kind::Refused(m) => Self::Refused {
				canvas: m.canvas,
				number: m.number,
				error:  m.error.ok_or(DecodeError::Malformed)?.try_into()?,
			},
			Kind::Failed(m) => Self::Failed {
				id:     m.id,
				canvas: m.canvas,
				error:  m.error.ok_or(DecodeError::Malformed)?.try_into()?,
			},
			Kind::Piece(m) => Self::Piece {
				id:      m.id,
				canvas:  m.canvas,
				seq:     m.seq,
				applied: m.applied,
				size:    m.size,
				at:      m.at,
				piece:   m.piece,
			},
		})
	}
}

impl From<&Error> for pb::Error {
	fn from(error: &Error) -> Self {
		use pb::error::Kind;
		let (kind, message) = match error {
			Error::Io(message) => (Kind::Io, message.clone()),
			Error::Unreadable(message) => (Kind::Unreadable, message.clone()),
			Error::Malformed(message) => (Kind::Malformed, message.clone()),
			Error::Deleted => (Kind::Deleted, String::new()),
			Error::NotOpen => (Kind::NotOpen, String::new()),
			Error::ReadOnly => (Kind::ReadOnly, String::new()),
			Error::BadName => (Kind::BadName, String::new()),
		};
		Self { kind: kind.into(), message }
	}
}

impl TryFrom<pb::Error> for Error {
	type Error = DecodeError;

	fn try_from(error: pb::Error) -> Result<Self, DecodeError> {
		use pb::error::Kind;
		Ok(match Kind::try_from(error.kind).map_err(|_| DecodeError::Unknown)? {
			Kind::Unspecified => return Err(DecodeError::Malformed),
			Kind::Io => Self::Io(error.message),
			Kind::Unreadable => Self::Unreadable(error.message),
			Kind::Malformed => Self::Malformed(error.message),
			Kind::Deleted => Self::Deleted,
			Kind::NotOpen => Self::NotOpen,
			Kind::ReadOnly => Self::ReadOnly,
			Kind::BadName => Self::BadName,
		})
	}
}

#[cfg(test)]
mod tests {
	use prost::Message as _;

	use super::*;
	use crate::daemon::wire::{Reply as DaemonReply, Request as DaemonRequest};

	#[test]
	fn every_canvas_message_round_trips_through_a_daemon_frame() {
		let canvas = super::super::canvas_name(0x1234);
		let change = Bytes::from_static(br#"{"ops":[]}"#);
		let requests = [
			Request::Open { id: 1, canvas: canvas.clone(), client: u64::MAX },
			Request::Push { canvas: canvas.clone(), client: 2, number: 3, change: change.clone() },
			Request::Close { id: 4, canvas: canvas.clone() },
			Request::Delete { canvas: canvas.clone() },
		];
		for request in requests {
			let framed = DaemonRequest::Canvas(request);
			assert_eq!(DaemonRequest::decode(Bytes::from(framed.encode())), Ok(framed));
		}
		let errors = [
			Error::Io(String::from("disk full")),
			Error::Unreadable(String::from("format 9")),
			Error::Malformed(String::from("expected `{`")),
			Error::Deleted,
			Error::NotOpen,
			Error::ReadOnly,
			Error::BadName,
		];
		let mut replies = vec![
			Reply::Snapshot {
				id:       4,
				canvas:   canvas.clone(),
				seq:      5,
				applied:  6,
				snapshot: Bytes::from_static(br#"{"format":1}"#),
			},
			Reply::Changed { canvas: canvas.clone(), seq: 7, client: 8, number: 9, change },
			Reply::Piece {
				id:      4,
				canvas:  canvas.clone(),
				seq:     5,
				applied: 6,
				size:    30,
				at:      10,
				piece:   Bytes::from_static(b"0123456789"),
			},
		];
		for error in errors {
			replies.push(Reply::Refused { canvas: canvas.clone(), number: 10, error: error.clone() });
			replies.push(Reply::Failed { id: 0, canvas: canvas.clone(), error });
		}
		for reply in replies {
			let framed = DaemonReply::Canvas(reply);
			assert_eq!(framed.route(), None, "control traffic");
			assert_eq!(DaemonReply::decode(Bytes::from(framed.encode())), Ok(framed));
		}
	}

	#[test]
	fn a_snapshot_split_into_frames_is_put_back_together() {
		let canvas = super::super::canvas_name(7);
		let json: Vec<u8> = (0..1000u32)
			.map(|n| b"{}[],:\"ab"[n as usize % 9])
			.collect();
		let snapshot = Reply::Snapshot {
			id:       3,
			canvas:   canvas.clone(),
			seq:      9,
			applied:  2,
			snapshot: Bytes::from(json),
		};
		let parts = snapshot.clone().split(64);
		assert_eq!(parts.len(), 16, "1000 bytes in pieces of 64");
		let mut assembler = Assembler::default();
		let mut whole = Vec::new();
		for part in parts {
			let Reply::Piece { piece, .. } = &part else {
				panic!("a piece: {part:?}");
			};
			assert!(piece.len() <= 64);
			// Through a daemon frame, as a remote window hears it.
			let framed = DaemonReply::decode(Bytes::from(DaemonReply::Canvas(part).encode()));
			let Ok(DaemonReply::Canvas(part)) = framed else {
				panic!("a canvas reply: {framed:?}");
			};
			whole.extend(assembler.take(part));
		}
		assert_eq!(whole, std::slice::from_ref(&snapshot));
		// A small one goes whole; other replies pass.
		let small =
			Reply::Snapshot { id: 1, canvas, seq: 0, applied: 0, snapshot: Bytes::from_static(b"{}") };
		assert_eq!(small.clone().split(64), std::slice::from_ref(&small));
		assert_eq!(assembler.take(small.clone()), Some(small));
		// A link that dropped mid-snapshot starts over; a piece that does not
		// follow is dropped, and so is what came before it.
		let parts = snapshot.clone().split(400);
		assert_eq!(assembler.take(parts[0].clone()), None);
		assembler.reset();
		assert_eq!(assembler.take(parts[1].clone()), None);
		assert_eq!(assembler.take(parts[2].clone()), None);
		assert_eq!(assembler.take(parts[0].clone()), None);
		assert_eq!(assembler.take(parts[2].clone()), None);
		assert_eq!(assembler.take(parts[1].clone()), None);
		let again: Vec<Reply> = parts
			.into_iter()
			.filter_map(|p| assembler.take(p))
			.collect();
		assert_eq!(again, [snapshot]);
	}

	#[test]
	fn a_newer_error_kind_is_unknown_and_a_missing_one_malformed() {
		let error = |kind| pb::Error { kind, message: String::new() };
		assert_eq!(Error::try_from(error(99)), Err(DecodeError::Unknown));
		assert_eq!(Error::try_from(error(0)), Err(DecodeError::Malformed));
		let refused = pb::Reply {
			kind: Some(pb::reply::Kind::Refused(pb::reply::Refused {
				canvas: String::new(),
				number: 1,
				error:  None,
			})),
		};
		let bytes = Bytes::from(refused.encode_to_vec());
		let decoded = Reply::try_from(pb::Reply::decode(bytes).expect("protobuf"));
		assert_eq!(decoded, Err(DecodeError::Malformed));
	}
}
