//! The phone's Undo for an edit a finger made at once in a file's code view
//! (`CodeAction::Undoable`): Replace All, a reverted change.
//! A toast names the scope (`Replaced 2 in sample.rs`) and its Undo runs
//! the view's own undo.

use aiden_code::{Undoable, keys::Chord};

use crate::view::{
	Aiden, phone, phone_sheet,
	touch::{self, Haptic},
};

/// Shows the Undo toast for `what` in code view `slot` of file block `id`
/// (the phone only).
pub(super) fn offer(app: &mut Aiden, id: u64, slot: u32, what: Undoable) {
	let _ = slot;
	if !phone::on(app) {
		return;
	}
	let name = app
		.session
		.pane(id)
		.and_then(|p| p.file())
		.and_then(|b| b.file.path.file_name())
		.map_or_else(|| "the file".to_owned(), |n| n.to_string_lossy().into_owned());
	let text = scope(what, &name);
	phone_sheet::undo_toast(app, &text, move |app| {
		if let Some(code) = super::views::code_handle(app, id) {
			aiden_code::run_chord(&mut app.ui, code, Chord::Undo);
		}
		touch::haptic(app, Haptic::Light);
	});
}

/// The toast's words for `what` in file `name`.
fn scope(what: Undoable, name: &str) -> String {
	match what {
		Undoable::Replaced(n) => aiden_i18n::tr!(
			"files_companion.file_undo.replaced_n_in_name",
			n = n,
			name = aiden_i18n::Arg::display(&name)
		),
		Undoable::Reverted(1) => aiden_i18n::tr!(
			"files_companion.file_undo.reverted_1_line_in_name",
			name = aiden_i18n::Arg::display(&name)
		),
		Undoable::Reverted(n) => aiden_i18n::tr!(
			"files_companion.file_undo.reverted_n_lines_in_name",
			n = n,
			name = aiden_i18n::Arg::display(&name)
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn scope_counts_lines_in_the_singular_only_for_one() {
		assert_eq!(scope(Undoable::Reverted(1), "a.rs"), "Reverted 1 line in a.rs");
		assert_eq!(scope(Undoable::Reverted(3), "a.rs"), "Reverted 3 lines in a.rs");
		assert_eq!(scope(Undoable::Replaced(2), "a.rs"), "Replaced 2 in a.rs");
	}
}
