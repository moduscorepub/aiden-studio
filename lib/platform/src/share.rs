//! Sharing with the system (Electron's `ShareMenu` and the `shareMenu`
//! role): the macOS sharing services (Mail, Messages, `AirDrop`, Notes, …), the
//! Windows share sheet and the Web Share API. Shown by
//! [`Host::share`](crate::Host::share) or as a menu row
//! ([`MenuItem::Share`](crate::MenuItem::Share)); the outcome arrives as
//! [`Event::ShareFinished`](crate::Event::ShareFinished).

use std::path::PathBuf;

/// What to share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareData {
	/// Title (subject of a mail, the share sheet's heading).
	pub title: Option<String>,
	/// Text.
	pub text:  Option<String>,
	/// URLs.
	pub urls:  Vec<String>,
	/// Files by path (macOS, Windows).
	pub files: Vec<PathBuf>,
}

impl ShareData {
	/// Whether there is nothing to share (the title alone does not count).
	pub const fn is_empty(&self) -> bool {
		self.text.is_none() && self.urls.is_empty() && self.files.is_empty()
	}
}

/// A menu row sharing `data`: on macOS a submenu of the services that can
/// share it; elsewhere one row opening the system share UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareMenu {
	/// The row's label (`Share`).
	pub label: String,
	/// What it shares.
	pub data:  ShareData,
}
