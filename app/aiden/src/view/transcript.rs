//! Copying text selected in a terminal's cells or surfaces (omp's chat
//! transcript, a lens) on PCs, ahead of the composer's keys
//! ([`super::composer`]) and the program's.
//!
//! Ctrl+C copies the selection and lets go of it, as Windows Terminal does,
//! so the next Ctrl+C interrupts the program as ever; with nothing selected
//! there Ctrl+C reaches the program (`^C`). Ctrl+Shift+C copies as before,
//! cells included.

use aiden_ui::{Key, KeyPress};

use super::Aiden;

/// Whether `press` copies the text selected in the focused pane
/// (`TermHost::grid_keeps`): Ctrl alone with C on a PC keyboard while
/// there is some.
pub fn takes(app: &Aiden, press: &KeyPress) -> bool {
	let m = press.mods;
	if !m.primary || m.secondary || m.alt || m.shift {
		return false;
	}
	matches!(press.latin_key(), Key::Char('c' | 'C'))
		&& app.session.settings.keyboard().is_pc()
		&& super::composer::focused_grid(app).is_some_and(|id| selects(app, id))
}

/// A drag across cells and command blocks belongs to the screen; a drag
/// inside a block belongs to the document.
fn selects(app: &Aiden, id: u64) -> bool {
	if app.session.pane(id).is_some_and(|p| {
		p.term
			.as_ref()
			.or(p.ended.as_ref())
			.is_some_and(|t| t.screen().has_selection())
	}) {
		return true;
	}
	let (Some(grid), Some(sel)) = (app.stage.grid(&app.ui, id), app.ui.input().selection()) else {
		return false;
	};
	sel.anchor != sel.focus
		&& app.ui.contains(sel.anchor.node)
		&& app.ui.ancestors(sel.anchor.node).any(|a| a == grid.root())
		&& !aiden_ui::input::selection_text(&app.ui).is_empty()
}

/// Copies the text selected in the focused pane, flashing it, and
/// lets go of the selection; false when `press` is not that copy
/// ([`takes`]).
pub fn key(app: &mut Aiden, press: &KeyPress) -> bool {
	if !takes(app, press) {
		return false;
	}
	let Some(id) = super::composer::focused_grid(app) else {
		return false;
	};
	let Some(handle) = app.stage.grid_handle(id) else {
		return false;
	};
	let term = app
		.session
		.pane_mut(id)
		.and_then(|p| p.term.as_mut().or(p.ended.as_mut()));
	let outcome = handle
		.with_grid(&mut app.ui, |grid, ui| {
			let outcome = grid.copy_outcome(ui, term.as_deref(), true);
			if outcome == aiden_termview::CopyOutcome::Copied
				&& let Some(term) = term
				&& term.screen().has_selection()
			{
				term.screen_mut().clear_selection();
				grid.draw(ui, term);
			}
			outcome
		})
		.unwrap_or(aiden_termview::CopyOutcome::None);
	match outcome {
		aiden_termview::CopyOutcome::None => return false,
		aiden_termview::CopyOutcome::Copied => app.ui.clear_selection(),
		aiden_termview::CopyOutcome::Deferred => {},
	}
	app.render();
	true
}
