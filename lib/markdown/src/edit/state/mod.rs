//! Editor state: selections, transactions and applying them.
//!
//! A port of `prosemirror-state` with `prosemirror-gapcursor`'s selection,
//! and the parts of Tiptap's core that live in its state plugins:
//! input-rule undo and the clear-document rule.
//!
//! An [`EditorState`] is immutable: its [`tr`](EditorState::tr) starts a
//! [`Transaction`] (a [`Transform`](crate::edit::transform::Transform) plus
//! selection, stored marks and [`Meta`]), and
//! [`apply`](EditorState::apply) makes the next state.

mod selection;
#[expect(clippy::module_inception, reason = "the module is named after its main type")]
mod state;
#[cfg(test)]
mod tests;
mod transaction;

pub use self::{
	selection::{Selection, find_gap_cursor_from, gap_cursor_valid, selection_to_insertion_end},
	state::{AppendHook, EditorState},
	transaction::{Checkpoint, Meta, RuleUndo, Transaction, UiEvent},
};
