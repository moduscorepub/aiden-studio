//! Operational-transform sequencing between one authority and its replicas
//! (Jupiter / Google Docs style, not a CRDT).
//!
//! The [`Server`] (the file hub) numbers every change: version `v` is the
//! text after `v` changes. A client sends a change made against the version
//! it last saw (`base`); the server transforms it over every change
//! sequenced since `base` and appends it. Changes already sequenced win ties
//! (their inserts go first).
//!
//! A [`Client`] (a window's replica) applies local changes at once and keeps
//! at most one change in flight: the composition of local edits waits in
//! `pending` until the in-flight one is acknowledged. A remote change is
//! transformed over the in-flight and pending ones (and they over it) before
//! it is applied locally; the client transforms exactly as the server
//! would, so by TP1 all replicas converge.
//!
//! Reconnection: the client re-sends its in-flight change with the same
//! sequence number ([`Client::resend_from_acked`]). The hub keeps the last
//! sequence number applied per client, and re-acknowledges a duplicate
//! instead of applying it twice.

use std::{collections::VecDeque, fmt};

use crate::change::{ChangeSet, Side};

/// Why the server refused a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtError {
	/// The base version is newer than the server's.
	Future {
		/// The change's base.
		base:    u64,
		/// The server's version.
		version: u64,
	},
	/// The base version's history was trimmed: the client must re-open.
	Stale {
		/// The change's base.
		base:   u64,
		/// The oldest base still accepted.
		oldest: u64,
	},
	/// The change was made against a text of another length than the text
	/// at its base version.
	BaseLen {
		/// Length at the base version.
		expected: usize,
		/// The change's base length.
		actual:   usize,
	},
}

impl fmt::Display for OtError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		use aiden_i18n::tr;

		let message = match *self {
			Self::Future { base, version } => tr!("ot.future", base = base, version = version),
			Self::Stale { base, oldest } => tr!("ot.stale", base = base, oldest = oldest),
			Self::BaseLen { expected, actual } => {
				tr!("ot.base_len", expected = expected, actual = actual)
			},
		};
		f.write_str(&message)
	}
}

impl std::error::Error for OtError {}

/// The authority's sequencer: current version, text length and the changes
/// since the oldest base a client may still send against.
#[derive(Clone, Debug)]
pub struct Server {
	/// Current version.
	version: u64,
	/// Current text length.
	len:     usize,
	/// Version the first kept change applies to.
	oldest:  u64,
	/// Changes `oldest..version`, in order.
	ops:     VecDeque<ChangeSet>,
}

impl Server {
	/// A sequencer at version 0 over a text of `len` bytes.
	#[must_use]
	pub const fn new(len: usize) -> Self {
		Self::at(0, len)
	}

	/// A sequencer at `version` over a text of `len` bytes (a restored
	/// buffer).
	#[must_use]
	pub const fn at(version: u64, len: usize) -> Self {
		Self { version, len, oldest: version, ops: VecDeque::new() }
	}

	/// Current version.
	#[must_use]
	pub const fn version(&self) -> u64 {
		self.version
	}

	/// Current text length.
	#[must_use]
	pub const fn len(&self) -> usize {
		self.len
	}

	/// Whether the text is empty.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.len == 0
	}

	/// The oldest base version still accepted.
	#[must_use]
	pub const fn oldest(&self) -> u64 {
		self.oldest
	}

	/// Sequences `changes` made against version `base`: returns the new
	/// version and the change transformed to apply to the current text
	/// (unchanged when `base` is current). Apply it to the authority's text
	/// and broadcast it. For untrusted peers use [`Server::transform`],
	/// [`ChangeSet::check`] against the text, then [`Server::commit`].
	///
	/// # Errors
	///
	/// As [`Server::transform`]; the server is unchanged.
	pub fn receive(&mut self, base: u64, changes: &ChangeSet) -> Result<(u64, ChangeSet), OtError> {
		let c = self.transform(base, changes)?;
		Ok((self.commit(c.clone()), c))
	}

	/// `changes` made against version `base`, transformed to apply to the
	/// current text, without sequencing it.
	///
	/// # Errors
	///
	/// [`OtError::Future`], [`OtError::Stale`] or [`OtError::BaseLen`].
	pub fn transform(&self, base: u64, changes: &ChangeSet) -> Result<ChangeSet, OtError> {
		if base > self.version {
			return Err(OtError::Future { base, version: self.version });
		}
		if base < self.oldest {
			return Err(OtError::Stale { base, oldest: self.oldest });
		}
		let skip = (base - self.oldest) as usize;
		let expected = self.ops.get(skip).map_or(self.len, ChangeSet::base_len);
		if changes.base_len() != expected {
			return Err(OtError::BaseLen { expected, actual: changes.base_len() });
		}
		let mut c = changes.clone();
		for op in self.ops.iter().skip(skip) {
			c = c.transform(op, Side::Right);
		}
		Ok(c)
	}

	/// Sequences `changes`, made against the current text (a result of
	/// [`Server::transform`]); returns the new version.
	///
	/// # Panics
	///
	/// When `changes.base_len()` is not the current length.
	pub fn commit(&mut self, changes: ChangeSet) -> u64 {
		assert_eq!(changes.base_len(), self.len, "commit: change is not against the current text");
		self.version += 1;
		self.len = changes.new_len();
		self.ops.push_back(changes);
		self.version
	}

	/// Forgets changes older than `oldest_base`, bounding the history. A
	/// client's bases never decrease, so the minimum over clients of the
	/// last base received from each (the version it opened at before its
	/// first change) is safe even with changes still in transit.
	pub fn trim(&mut self, oldest_base: u64) {
		let to = oldest_base.min(self.version);
		while self.oldest < to {
			self.ops.pop_front();
			self.oldest += 1;
		}
	}
}

/// A change on its way to the server.
#[derive(Clone, Copy, Debug)]
pub struct Outgoing<'a> {
	/// Server version it was made against.
	pub base:    u64,
	/// The client's sequence number (the server acknowledges by it).
	pub seq:     u64,
	/// The change.
	pub changes: &'a ChangeSet,
}

/// A replica's sync state: acknowledged version, one change in flight and
/// the local changes composed behind it.
#[derive(Clone, Debug)]
pub struct Client {
	/// Server version this replica includes.
	acked:    u64,
	/// Sent, not yet acknowledged: sequence number and change.
	inflight: Option<(u64, ChangeSet)>,
	/// Local changes not sent yet, composed.
	pending:  Option<ChangeSet>,
	/// Last sequence number used.
	seq:      u64,
}

impl Client {
	/// A replica of server version `version`.
	#[must_use]
	pub const fn new(version: u64) -> Self {
		Self { acked: version, inflight: None, pending: None, seq: 0 }
	}

	/// The server version this replica includes.
	#[must_use]
	pub const fn version(&self) -> u64 {
		self.acked
	}

	/// Same as [`Client::version`].
	#[must_use]
	pub const fn acked(&self) -> u64 {
		self.acked
	}

	/// The change in flight.
	#[must_use]
	pub fn inflight(&self) -> Option<&ChangeSet> {
		self.inflight.as_ref().map(|(_, c)| c)
	}

	/// The in-flight change's sequence number.
	#[must_use]
	pub fn inflight_seq(&self) -> Option<u64> {
		self.inflight.as_ref().map(|&(seq, _)| seq)
	}

	/// Local changes not sent yet.
	#[must_use]
	pub const fn pending(&self) -> Option<&ChangeSet> {
		self.pending.as_ref()
	}

	/// Whether the server has every local change.
	#[must_use]
	pub const fn is_synced(&self) -> bool {
		self.inflight.is_none() && self.pending.is_none()
	}

	/// Records a change already applied locally.
	pub fn local(&mut self, changes: &ChangeSet) {
		if changes.is_empty() {
			return;
		}
		self.pending = Some(match self.pending.take() {
			Some(p) => p.compose(changes),
			None => changes.clone(),
		});
	}

	/// Moves the pending changes in flight and returns them to send; `None`
	/// while a change is in flight or nothing is pending.
	pub fn send(&mut self) -> Option<Outgoing<'_>> {
		if self.inflight.is_some() {
			return None;
		}
		let changes = self.pending.take()?;
		self.seq += 1;
		let (seq, changes) = self.inflight.insert((self.seq, changes));
		Some(Outgoing { base: self.acked, seq: *seq, changes })
	}

	/// The server sequenced the in-flight change as `version`.
	pub fn ack(&mut self, version: u64) {
		debug_assert!(self.inflight.is_some(), "ack without a change in flight");
		self.inflight = None;
		self.acked = version;
	}

	/// Another replica's change, sequenced as `version`: returns it
	/// transformed to apply to this replica's text (map selections and
	/// history through the result). `None`, changing nothing, when it was
	/// made against another text than the one this replica's own unacked
	/// changes start from: the replica is out of step with the server and
	/// must be read again.
	pub fn remote(&mut self, version: u64, changes: &ChangeSet) -> Option<ChangeSet> {
		let base = self
			.inflight
			.as_ref()
			.map(|(_, c)| c)
			.or(self.pending.as_ref())
			.map(ChangeSet::base_len);
		if base.is_some_and(|base| base != changes.base_len()) {
			return None;
		}
		let mut r = changes.clone();
		if let Some((_, c)) = &mut self.inflight {
			let r2 = r.transform(c, Side::Left);
			*c = c.transform(&r, Side::Right);
			r = r2;
		}
		if let Some(c) = &mut self.pending {
			let r2 = r.transform(c, Side::Left);
			*c = c.transform(&r, Side::Right);
			r = r2;
		}
		self.acked = version;
		Some(r)
	}

	/// After a reconnect: the in-flight change again, same sequence number,
	/// against the acknowledged version (the server dedupes by sequence).
	#[must_use]
	pub fn resend_from_acked(&self) -> Option<Outgoing<'_>> {
		self
			.inflight
			.as_ref()
			.map(|(seq, changes)| Outgoing { base: self.acked, seq: *seq, changes })
	}
}

#[cfg(test)]
mod tests;
