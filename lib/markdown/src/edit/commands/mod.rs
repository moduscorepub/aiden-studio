//! Editing commands, chained on one transaction.
//!
//! A command reads the transaction's current document and selection (what
//! the chain sees), decides whether it applies, and, unless [`Cx::dry`],
//! changes the transaction. A command returning false leaves the transaction
//! as it found it, so commands chain (`a(cx) && b(cx)`) and [`first`] tries
//! alternatives. [`run`] applies a command; [`can`] checks it without
//! changing anything.
//!
//! - [`base`] — `prosemirror-commands`.
//! - [`list`] — `prosemirror-schema-list` and the list commands, to-do items.
//! - [`core`] — core commands and helpers.
//! - [`blocks`] — per-extension commands (headings, quotes, callouts, code
//!   blocks, links, tables, block moves).

pub mod base;
pub mod blocks;
pub mod core;
pub mod list;
#[cfg(test)]
mod tests;

use crate::edit::{
	model::Node,
	state::{EditorState, Selection, Transaction},
	transform::StepError,
};

/// A direction for [`Layout::end_of_textblock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
	/// Visually left.
	Left,
	/// Visually right.
	Right,
	/// Up a line.
	Up,
	/// Down a line.
	Down,
	/// Backward in document order.
	Backward,
	/// Forward in document order.
	Forward,
}

/// What commands need from the view's layout.
pub trait Layout {
	/// Whether the caret of `selection` in `doc` is at the end of its
	/// textblock in direction `dir` (on the first or last visual line for
	/// up and down).
	fn end_of_textblock(&self, doc: &Node, selection: Selection, dir: Dir) -> bool;
}

/// What a command works on.
pub struct Cx<'a> {
	/// The transaction it reads and changes.
	pub tr:     &'a mut Transaction,
	/// Only check whether the command applies; change nothing.
	pub dry:    bool,
	/// The view's layout, for commands that need visual lines.
	pub layout: Option<&'a dyn Layout>,
}

/// A command without parameters. Commands with parameters are functions
/// returning `impl Fn(&mut Cx<'_>) -> bool`.
pub type Command = fn(&mut Cx<'_>) -> bool;

impl Cx<'_> {
	/// The current document.
	pub fn doc(&self) -> Node {
		self.tr.doc().clone()
	}

	/// The current selection.
	pub fn selection(&self) -> Selection {
		self.tr.selection()
	}

	/// Whether the caret is at the end of its textblock in direction `dir`
	/// per the layout; `None` without a layout (commands then fall back
	/// to positions, as `ProseMirror`'s do without a view).
	pub fn end_of_textblock(&self, dir: Dir) -> Option<bool> {
		self
			.layout
			.map(|l| l.end_of_textblock(self.tr.doc(), self.tr.selection(), dir))
	}

	/// Runs `f` on the transaction (nothing when dry), rolling it back if
	/// `f` fails; returns whether the command applies (`true` when dry,
	/// else whether `f` succeeded).
	pub fn apply(&mut self, f: impl FnOnce(&mut Transaction) -> Result<(), StepError>) -> bool {
		if self.dry {
			return true;
		}
		let cp = self.tr.checkpoint();
		match f(self.tr) {
			Ok(()) => true,
			Err(e) => {
				tracing::warn!("command step failed: {e}");
				self.tr.rollback(cp);
				false
			},
		}
	}
}

/// Runs `cmds` in order until one returns true, rolling the transaction
/// back after each that fails.
pub fn first(cx: &mut Cx<'_>, cmds: &[&dyn Fn(&mut Cx<'_>) -> bool]) -> bool {
	for cmd in cmds {
		let cp = cx.tr.checkpoint();
		if cmd(cx) {
			return true;
		}
		cx.tr.rollback(cp);
	}
	false
}

/// Runs `cmd` on a transaction from `state`: the transaction when it
/// applies.
pub fn run(
	state: &EditorState,
	cmd: impl Fn(&mut Cx<'_>) -> bool,
	layout: Option<&dyn Layout>,
) -> Option<Transaction> {
	let mut tr = state.tr();
	let ok = cmd(&mut Cx { tr: &mut tr, dry: false, layout });
	ok.then_some(tr)
}

/// Whether `cmd` applies to `state` (a dry run).
pub fn can(state: &EditorState, cmd: impl Fn(&mut Cx<'_>) -> bool) -> bool {
	let mut tr = state.tr();
	cmd(&mut Cx { tr: &mut tr, dry: true, layout: None })
}
