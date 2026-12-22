//! The editor state and applying transactions (`ProseMirror`'s `state.ts`,
//! with the clear-document rule and input-rule state built in).

use std::sync::Arc;

use super::{
	selection::Selection,
	transaction::{RuleUndo, Transaction},
};
use crate::edit::{
	commands::{Cx, core},
	model::{MarkSet, Node},
};

/// A hook that may append a transaction after others were applied
/// (`ProseMirror`'s `appendTransaction`): it gets the transactions it has not
/// seen yet, the state before them and the state after.
pub type AppendHook = fn(&[Transaction], &EditorState, &EditorState) -> Option<Transaction>;

/// The append hooks every state runs, in order.
const HOOKS: [AppendHook; 1] = [clear_document];

/// An editor state: a document, a selection, the stored marks and the last
/// input rule's undo record. Immutable; [`EditorState::apply`] makes the
/// next one.
#[derive(Clone, Debug)]
pub struct EditorState {
	/// The document.
	pub doc:          Node,
	/// The selection.
	pub selection:    Selection,
	/// Marks the next typed text gets (`None`: the marks at the caret).
	pub stored_marks: Option<MarkSet>,
	/// The input rule applied by the last transaction, if nothing changed
	/// since (Backspace undoes it).
	pub rule_undo:    Option<Arc<RuleUndo>>,
}

impl EditorState {
	/// A state for `doc` with the caret at its start.
	pub fn new(doc: Node) -> Self {
		let selection = Selection::at_start(&doc);
		Self { doc, selection, stored_marks: None, rule_undo: None }
	}

	/// A state for `doc` with `selection`.
	pub const fn with_selection(doc: Node, selection: Selection) -> Self {
		Self { doc, selection, stored_marks: None, rule_undo: None }
	}

	/// A transaction starting at this state.
	pub fn tr(&self) -> Transaction {
		Transaction::new(self)
	}

	/// The state after `tr` and whatever the append hooks add.
	#[must_use]
	pub fn apply(&self, tr: Transaction) -> Self {
		self.apply_transaction(tr).0
	}

	/// The state after `root` and the transactions the append hooks add,
	/// with every transaction applied (`root` first). Hooks run again on
	/// new transactions until none appends.
	pub fn apply_transaction(&self, root: Transaction) -> (Self, Vec<Transaction>) {
		let mut new_state = self.apply_inner(&root);
		let mut trs = vec![root];
		// Per hook: the state it last saw and how many transactions.
		let mut seen: Option<Vec<(Self, usize)>> = None;
		loop {
			let mut have_new = false;
			for (i, hook) in HOOKS.iter().enumerate() {
				let (n, old_state) = match &seen {
					Some(s) => (s[i].1, s[i].0.clone()),
					None => (0, self.clone()),
				};
				let appended = if n < trs.len() {
					hook(&trs[n..], &old_state, &new_state)
				} else {
					None
				};
				if let Some(mut tr) = appended {
					tr.meta.appended = true;
					let s = seen.get_or_insert_with(|| {
						(0..HOOKS.len())
							.map(|j| {
								if j < i {
									(new_state.clone(), trs.len())
								} else {
									(self.clone(), 0)
								}
							})
							.collect()
					});
					new_state = new_state.apply_inner(&tr);
					trs.push(tr);
					s[i] = (new_state.clone(), trs.len());
					have_new = true;
				} else if let Some(s) = &mut seen {
					s[i] = (new_state.clone(), trs.len());
				}
			}
			if !have_new {
				return (new_state, trs);
			}
		}
	}

	/// The state after `tr` alone.
	fn apply_inner(&self, tr: &Transaction) -> Self {
		debug_assert!(
			tr.before().ptr_eq(&self.doc) || *tr.before() == self.doc,
			"applying a mismatched transaction"
		);
		let selection = tr.selection();
		let stored_marks = if selection.cursor().is_some() {
			tr.stored_marks().cloned()
		} else {
			None
		};
		let rule_undo = match &tr.meta.input_rule {
			Some(r) => Some(r.clone()),
			None if tr.selection_set() || tr.doc_changed() => None,
			None => self.rule_undo.clone(),
		};
		Self { doc: tr.doc().clone(), selection, stored_marks, rule_undo }
	}
}

/// The clear-document rule (`core/src/extensions/keymap.ts`): when
/// everything was selected and the change left the document empty, clear
/// the remaining block back to a paragraph.
fn clear_document(
	trs: &[Transaction],
	old: &EditorState,
	new: &EditorState,
) -> Option<Transaction> {
	if trs.iter().any(|t| t.meta.composition.is_some()) {
		return None;
	}
	let doc_changes = trs.iter().any(|t| t.doc_changed()) && old.doc != new.doc;
	let ignore = trs.iter().any(|t| t.meta.prevent_clear_document);
	if !doc_changes || ignore {
		return None;
	}
	let sel = old.selection;
	let all_from = Selection::at_start(&old.doc).from();
	let all_end = Selection::at_end(&old.doc).to();
	if sel.empty() || sel.from() != all_from || sel.to() != all_end {
		return None;
	}
	if !core::is_node_empty(&new.doc, true, false) {
		return None;
	}
	let mut tr = new.tr();
	let mut cx = Cx { tr: &mut tr, dry: false, layout: None };
	core::clear_nodes(&mut cx);
	tr.doc_changed().then_some(tr)
}
