//! Companion blocks: the window's conversation with Companion as a chat in a block.
//!
//! The conversation is the window's (one Companion per window,
//! `view::companion`); a Companion block keeps nothing of its own but that it is
//! one, which the published structure records so it comes back. It names no
//! directory ([`Session::place`]): Companion works across the window, so its
//! header, the status line and the tab bar show no place for it.

use super::{Body, Pane, Session};

/// What a Companion block calls itself (its header, tab and palette rows).
pub const TITLE: &str = "Companion";

impl Pane {
	/// A Companion block in `cwd` (the directory of the pane it opened beside,
	/// never shown).
	pub(super) fn companion_block(id: u64, cwd: std::path::PathBuf) -> Self {
		Self { body: Body::Companion, ..Self::new(id, cwd, None) }
	}

	/// Whether it is a Companion block.
	pub const fn is_companion(&self) -> bool {
		matches!(self.body, Body::Companion)
	}
}

impl Session {
	/// Opens a Companion block beside the focused pane (no tab open: a tab of its
	/// own); it takes focus. Returns its id.
	pub fn new_companion(&mut self) -> u64 {
		tracing::debug!(kind = "companion", "companion block requested");
		let cwd = self.start_dir();
		let focus = self.focus_id();
		let id = self.id();
		self.push_pane(Pane::companion_block(id, cwd));
		self.open_beside(focus, id);
		id
	}
}
