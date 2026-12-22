//! Notifications: operation results, fetch reports and errors, queued for
//! the host to show (Aiden turns each into a toast).

use crate::{ops::CommitOutcome, repos::Place};

/// How a notification reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
	/// Something finished (`Checked out main`).
	Success,
	/// Neutral information (`Fetched 3 remotes`).
	Info,
	/// Something failed.
	Error,
}

/// One notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
	/// Severity.
	pub level:  Level,
	/// Headline.
	pub text:   String,
	/// Detail (git's message, a path, …).
	pub sub:    String,
	/// Commit details and the worktree they are for, if this is a commit result.
	pub commit: Option<(Place, CommitOutcome)>,
}

/// The notifications not yet shown, oldest first.
#[derive(Clone, Debug, Default)]
pub struct Notes {
	/// Waiting for [`Notes::take_fresh`].
	fresh: Vec<Note>,
}

impl Notes {
	/// Queues a note.
	pub fn push(&mut self, level: Level, text: impl Into<String>, sub: impl Into<String>) {
		// Only the level: headlines can carry the user's own text.
		tracing::debug!(?level, pending = self.fresh.len() + 1, "note queued");
		self
			.fresh
			.push(Note { level, text: text.into(), sub: sub.into(), commit: None });
	}

	/// Queues a successful commit with its typed details.
	pub(crate) fn committed(&mut self, place: Place, text: String, commit: CommitOutcome) {
		self.fresh.push(Note {
			level: Level::Success,
			text,
			sub: String::new(),
			commit: Some((place, commit)),
		});
	}

	/// How many notes wait to be shown.
	pub const fn pending(&self) -> usize {
		self.fresh.len()
	}

	/// Takes the notes waiting to be shown.
	pub fn take_fresh(&mut self) -> Vec<Note> {
		std::mem::take(&mut self.fresh)
	}
}
