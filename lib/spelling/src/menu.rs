//! The Electron-style text-field context menu: [`text_field_menu`] opens it,
//! [`text_field_action`] handles its rows.

use std::cell::RefCell;

use aiden_platform::{Action, Menu, Role};
use aiden_ui::{Misspelling, NodeId, Tag};
use aiden_window::Doc;

/// Prefix of the text-field menu's guess action ids (`…guess.0` to `…guess.4`).
const GUESS: &str = "aiden.spelling.guess.";
/// Action id of `Learn Spelling`.
const LEARN: &str = "aiden.spelling.learn";
/// Action id of `Ignore Spelling`.
const IGNORE: &str = "aiden.spelling.ignore";
/// Action id of the disabled `No Guesses Found` row.
const NO_GUESSES: &str = "aiden.spelling.none";
/// Most guesses the text-field menu offers.
const MAX_GUESSES: usize = 5;

/// The misspelled word a text-field menu was opened over, kept until one of
/// its rows is chosen.
#[derive(Clone, Debug)]
struct FieldMenu {
	/// The text field.
	field:       NodeId,
	/// The word.
	misspelling: Misspelling,
	/// The guesses offered, in row order.
	guesses:     Vec<String>,
}

thread_local! {
	/// The misspelled word the last [`text_field_menu`] was opened over (on
	/// this UI thread), until one of its rows is chosen.
	static FIELD_MENU: RefCell<Option<FieldMenu>> = const { RefCell::new(None) };
}

/// Opens the text-field context menu of text field `field` at viewport
/// point `(x, y)` (a secondary press).
///
/// Its rows: spelling guesses (at most five, or a disabled `No Guesses
/// Found`), `Learn Spelling` and `Ignore Spelling` when the point is over a
/// misspelled word, then Cut, Copy, Paste and Select All. Focuses the field
/// first (the edit roles act on the focused field). Returns `false`,
/// showing nothing, when `field` is not a text field or the document has no
/// [`Menus`](aiden_window::Menus).
pub fn text_field_menu<D: Doc>(doc: &mut D, field: NodeId, x: f32, y: f32) -> bool {
	let ui = doc.ui();
	if !ui.contains(field) || !ui.node(field).tag().is_some_and(Tag::is_text_field) {
		return false;
	}
	if ui.focused() != Some(field) {
		ui.focus(field);
	}
	let misspelling = ui.misspelling_at(field, x, y);
	let context = misspelling.map(|misspelling| {
		let mut guesses = ui.spelling_guesses(field, &misspelling);
		guesses.truncate(MAX_GUESSES);
		FieldMenu { field, misspelling, guesses }
	});
	let mut menu = Menu::default();
	if let Some(context) = &context {
		if context.guesses.is_empty() {
			menu = menu.item(Action {
				enabled: false,
				..Action::new(NO_GUESSES, aiden_i18n::tr!("menu.no_guesses",))
			});
		}
		for (i, guess) in context.guesses.iter().enumerate() {
			menu = menu.item(Action::new(format!("{GUESS}{i}"), guess.clone()));
		}
		menu = menu
			.separator()
			.item(Action::new(LEARN, aiden_i18n::tr!("menu.learn")))
			.item(Action::new(IGNORE, aiden_i18n::tr!("menu.ignore")))
			.separator();
	}
	let menu = menu
		.role(Role::Cut)
		.role(Role::Copy)
		.role(Role::Paste)
		.separator()
		.role(Role::SelectAll);
	let Some(menus) = doc.menus() else {
		return false;
	};
	FIELD_MENU.set(context);
	menus.popup(menu, x, y);
	true
}

/// Handles a row of the menu [`text_field_menu`] opened, chosen as the
/// action `id`; call it first thing in `Doc::menu_action`.
///
/// A guess replaces the misspelled word (one undo step, `Input` fires),
/// `Learn Spelling` and `Ignore Spelling` go to the checker. Returns whether
/// `id` was one of those rows.
pub fn text_field_action<D: Doc>(doc: &mut D, id: &str) -> bool {
	if !id.starts_with("aiden.spelling.") {
		return false;
	}
	let Some(context) = FIELD_MENU.take() else {
		return true;
	};
	let FieldMenu { field, misspelling, guesses } = context;
	let ui = doc.ui();
	match id {
		LEARN => ui.learn_spelling(&misspelling.word),
		IGNORE => ui.ignore_spelling(&misspelling.word),
		_ => {
			let guess = id
				.strip_prefix(GUESS)
				.and_then(|i| i.parse::<usize>().ok())
				.and_then(|i| guesses.get(i));
			let current = ui.contains(field)
				&& ui.input_value(field).get(misspelling.range.clone())
					== Some(misspelling.word.as_str());
			if let Some(guess) = guess
				&& current
				&& ui.replace_misspelling(field, misspelling.range, guess)
			{
				doc.ui().dispatch_pending();
			}
		},
	}
	true
}
