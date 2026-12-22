//! Spell checking of a document's text fields on every driver, as a
//! `aiden-window` extension, and the Electron-style text-field context
//! menu.
//!
//! [`aiden_ui`] marks misspelled words and queues the fields to check
//! ([`Document::take_spell_requests`](aiden_ui::Document::take_spell_requests));
//! the [`Spelling`] extension the app registers
//! (`#[app(extensions = [..., aiden_spelling::Spelling])]`) checks them for
//! every document its drivers show:
//!
//! - A window installs the platform's checker (`NSSpellChecker`,
//!   `ISpellChecker`; see [`aiden_platform::spelling`]) when it attaches and
//!   checks on a worker thread: debounced, latest text only per field, results
//!   applied on the UI thread through the driver's wake (dropped when the
//!   field's text changed meanwhile). A document turns it off from
//!   `Doc::attached` with
//!   [`set_spell_checker(None)`](aiden_ui::Document::set_spell_checker). The
//!   web has no spelling service a canvas can reach, so web windows check
//!   nothing unless the app installs a checker.
//! - A headless session checks synchronously after every update against a
//!   deterministic dictionary that scenarios set, so shots are stable: every
//!   word is spelled right until `spelling WORD…` marks `WORD`s as misspelled
//!   (case-insensitively; `WORD=GUESS,GUESS` also gives its replacement
//!   guesses), `spelling` alone marks nothing again and `spelling off` turns
//!   checking off. Over `--control`, the same word swaps a live window's
//!   checker for such a dictionary.
//!
//! The control protocol's `tree` shows the misspelled words a field marks as
//! its `misspelled` list.
//!
//! [`text_field_menu`] opens the text-field context menu Electron apps build
//! from `context-menu` params: up to five spelling guesses, `Learn Spelling`
//! and `Ignore Spelling` when the pointer is over a misspelled word, then
//! Cut, Copy, Paste and Select All. Its rows come back through
//! `Doc::menu_action`, where [`text_field_action`] handles them (choosing a
//! guess replaces the word as one undoable edit that fires `Input`):
//!
//! ```ignore
//! // A secondary-button `PointerDown` handler on a text field:
//! ui.on(field, EventKind::PointerDown, move |notes: &mut Notes, event| {
//! 	if event.button == PointerButton::Secondary {
//! 		aiden_spelling::text_field_menu(notes, field, event.x, event.y);
//! 	}
//! });
//!
//! impl Doc for Notes {
//! 	fn menu_action(&mut self, id: &str) {
//! 		if aiden_spelling::text_field_action(self, id) {
//! 			return;
//! 		}
//! 		// The app's own actions.
//! 	}
//! }
//! ```

#[cfg(native)]
mod dictionary;
mod extension;
mod i18n;
mod menu;
#[cfg(native)]
mod worker;

pub use extension::Spelling;
pub use menu::{text_field_action, text_field_menu};
