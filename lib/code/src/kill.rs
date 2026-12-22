//! The kill buffer: what ⌃K deleted, for ⌃Y to insert. One per UI thread,
//! shared by every code view as macOS text views share theirs, and apart
//! from the clipboard. A ⌃K in the view the last one left, with no edit or
//! caret move since, adds to it ([`super::edit::append_kill`]).

use std::cell::RefCell;

use smallvec::SmallVec;
use aiden_textbuf::Selections;
use aiden_ui::NodeId;

/// Where a kill leaves its view: the next kill appends when it starts
/// there.
pub struct Spot {
	/// The view's root node.
	pub root:    NodeId,
	/// The document's version.
	pub version: u64,
	/// The view's selections.
	pub sels:    Selections,
}

impl Spot {
	/// Whether `other` is the same place (selection goals aside).
	fn same(&self, other: &Self) -> bool {
		self.root == other.root && self.version == other.version && self.sels.same_ranges(&other.sels)
	}
}

/// The buffer and where the kill that filled it left off.
#[derive(Default)]
struct Buffer {
	/// One piece per caret that killed it.
	pieces: SmallVec<[String; 1]>,
	/// Where the last kill left its view.
	after:  Option<Spot>,
}

thread_local! {
	/// The UI thread's kill buffer.
	static BUFFER: RefCell<Buffer> = RefCell::default();
}

/// Keeps `killed` (one piece per selection) from a kill made at `before`,
/// appended to the buffer when `before` is where the last kill left off;
/// `after` is where this one leaves.
pub fn store(before: &Spot, killed: SmallVec<[String; 1]>, after: Spot) {
	BUFFER.with_borrow_mut(|b| {
		b.pieces = if b.after.as_ref().is_some_and(|last| last.same(before)) {
			super::edit::append_kill(std::mem::take(&mut b.pieces), killed)
		} else {
			killed
		};
		b.after = Some(after);
	});
}

/// The pieces ⌃Y inserts (none before the first kill).
pub fn pieces() -> SmallVec<[String; 1]> {
	BUFFER.with_borrow(|b| b.pieces.clone())
}
