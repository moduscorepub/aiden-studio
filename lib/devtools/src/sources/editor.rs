//! The Sources editors: one [`File`] per open tab (a stylesheet or a
//! snippet) with its [`CodeHandle`] over a shared [`Document`].

use std::{cell::RefCell, rc::Rc, sync::Arc};

use aiden_code::{CodeHandle, Document};
use aiden_ui::{Key as UiKey, KeyPress, NodeId};

use super::SheetError;

/// What an open tab edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
	/// A stylesheet of the inspected document.
	Sheet(String),
	/// A Luau snippet, by number.
	Snippet(u32),
}

impl Key {
	/// The navigator item's id.
	pub fn item_id(&self) -> String {
		match self {
			Self::Sheet(name) => format!("sheet:{name}"),
			Self::Snippet(n) => format!("snip:{n}"),
		}
	}

	/// The key a navigator item id names.
	pub fn from_item(id: &str) -> Option<Self> {
		if let Some(name) = id.strip_prefix("sheet:") {
			return Some(Self::Sheet(name.to_owned()));
		}
		id.strip_prefix("snip:")?.parse().ok().map(Self::Snippet)
	}
}

/// One open tab.
pub struct File {
	/// What it edits.
	pub key:     Key,
	/// The editor id its tab was mounted with.
	pub id:      u64,
	/// The mounted code view handle.
	pub code:    CodeHandle,
	/// Its text document, shared with `code` as its
	/// [`aiden_code::CodeSource`].
	pub doc:     Rc<RefCell<Document>>,
	/// The tab in the strip.
	pub tab:     NodeId,
	/// The tab's label.
	pub label:   String,
	/// The element holding the view (shown while active).
	pub pane:    NodeId,
	/// The document version last sent to the agent (sheets).
	pub applied: u64,
	/// The document version last saved (to disk, or the snippet store).
	pub saved:   u64,
	/// The sheet text last loaded from the agent.
	pub shown:   Option<Arc<str>>,
	/// The parse errors shown as diagnostics.
	pub errors:  Vec<SheetError>,
	/// A line and column to go to once the view has laid out.
	pub goto:    Option<(u32, u32)>,
}

impl File {
	/// Edits not yet saved.
	pub fn dirty(&self) -> bool {
		self.doc.borrow().version != self.saved
	}
}

/// Whether `press` is ⌘ (Ctrl off macOS) with `key` and no other modifier.
pub fn command(press: &KeyPress, key: UiKey) -> bool {
	let mods = press.mods;
	let cmd = mods.primary;
	let same = match (&press.key, &key) {
		(UiKey::Char(a), UiKey::Char(b)) => a.eq_ignore_ascii_case(b),
		(a, b) => a == b,
	};
	cmd && !mods.shift && !mods.alt && same
}

/// The panel's chords the code views leave to it: ⌘S save, ⌘W close,
/// ⌘⏎ run.
pub fn panel_chord(press: &KeyPress) -> bool {
	[UiKey::Char('s'), UiKey::Char('w'), UiKey::Enter]
		.iter()
		.any(|key| command(press, *key))
}
