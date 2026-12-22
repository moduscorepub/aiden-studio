//! Jupyter's `set_next_input` payload: a running cell asks for its next
//! input (`%load`, `set_next_input(text, replace)`). Replacing puts the
//! text in the running cell as one edit its editor undoes (⌘Z); otherwise
//! a new code cell holding it goes below the cell (Z undoes it), the
//! selection staying where it was.

use aiden_notebook::CellKind;
use aiden_textbuf::{ChangeSet, EditKind, Selections, Transaction};

use super::code_id;
use crate::view::Aiden;

/// Applies block `id`'s pending next inputs; whether any landed.
pub fn apply(app: &mut Aiden, id: u64) -> bool {
	let asks = match app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
	{
		Some(view) if !view.kernel.set_inputs.is_empty() => {
			std::mem::take(&mut view.kernel.set_inputs)
		},
		_ => return false,
	};
	for (cell, text, replace) in asks {
		tracing::debug!(id, cell, replace, len = text.len(), "notebook set_next_input");
		if replace {
			replace_source(app, id, cell, &text);
		} else {
			insert_below(app, id, cell, &text);
		}
	}
	true
}

/// Replaces cell `cell`'s source with `text`, undoably, the caret at its
/// end.
fn replace_source(app: &mut Aiden, id: u64, cell: u32, text: &str) {
	let tx = {
		let Aiden { ui, stage, .. } = app;
		let Some(view) = stage.registered_mut::<crate::view::notebook::NotebookView>(id) else {
			return;
		};
		let Some(c) = view.model.as_mut().and_then(|m| m.get_mut(cell)) else {
			return;
		};
		let mut cell_doc = c.doc.borrow_mut();
		let len = cell_doc.text.len();
		let code = view.views.get_mut(cell).and_then(|v| v.code);
		let before = code
			.and_then(|c| c.view(ui))
			.map_or_else(|| Selections::caret(len), |v| v.selections().clone());
		let tx = Transaction {
			changes: ChangeSet::replace(len, 0..len, text),
			before,
			after: Selections::caret(text.len()),
			kind: EditKind::Replace,
			at_ms: ui.now,
		};
		match code {
			Some(code) => {
				code.with_data(ui, &mut *cell_doc, |ui, v, d| v.apply(ui, d, &tx));
			},
			None => cell_doc.apply(&tx),
		}
		tx
	};
	super::edited(app, code_id(id, cell), &tx);
}

/// Inserts a code cell holding `text` below cell `cell` (undoably), the
/// selection kept.
fn insert_below(app: &mut Aiden, id: u64, cell: u32, text: &str) {
	let Some(model) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.model.as_mut())
	else {
		return;
	};
	let at = model.index(cell).map_or(model.cells.len(), |i| i + 1);
	let fresh = model.blank(CellKind::Code, text);
	let kept = model.selection;
	model.replace(at..at, vec![fresh], kept);
}
