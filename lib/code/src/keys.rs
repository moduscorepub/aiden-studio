//! The editor's key table (the house convention: one documented table per
//! app; hosts' keymaps point here for file views).
//!
//! Most text keys come from the platform's text system as editing commands
//! (macOS `doCommandBySelector:`, so custom `DefaultKeyBinding.dict`
//! bindings work): arrows, ⌥ word moves, ⌘←/→ row start/end, ⌘↑/↓ and ⇧Home
//! / ⇧End document ends, ⇞/⇟ (and ⌥⇞/⌥⇟, ⌃V) pages, Home/End, ⇧ variants
//! extending, ⌫ ⌦ ⌥⌫ ⌘⌫ ⌘⌦ (to the row's end; at its end, as ⌃K), ⏎, ⌘A,
//! ⌘C ⌘X ⌘V, ⌘Z ⇧⌘Z, Esc (PCs: Ctrl+Shift+Delete for ⌘⌦). In the code view,
//! typing and these commands hide the pointer until the mouse moves; ⌫ in a
//! line's leading spaces deletes back to the previous indent stop, and a `)`
//! `]` `}` typed after nothing but blanks takes its opener's indentation. The
//! chords below have no text-system command, so the view takes them from
//! the key press itself (`CodePolicy::chord`, by default [`chord`] over
//! [`Chord::DEFAULTS`]; a host that rebinds keys names chords by
//! [`Chord::id`]); the host sees every key first and keeps its own chords
//! (`CodePolicy::keeps`).
//!
//! | Keys | Code view | Hex view |
//! |---|---|---|
//! | ⌥↑ / ⌥↓ | move the selected lines up / down | — |
//! | ⌥⇧↑ / ⌥⇧↓ | duplicate the selected lines (selection on the upper / lower copy) | — |
//! | ⌃⇧↑ / ⌃⇧↓ | add a caret on the row above / below | — |
//! | ⌃⌥← / ⌃⌥→ (⇧ extends) | previous subword start / next subword end (camelCase humps, acronyms, digits, `snake_case` and `kebab-case` parts) | — |
//! | ⌃⌥⌫ / ⌃⌥⌦ | delete to the previous subword start / next subword end | — |
//! | ⌃⇧→ / ⌃⇧← | expand selection (subword, word, string contents, string, bracket contents, brackets, outward, whole lines, document) / shrink it back to the previous one | — |
//! | ⌘L | select the carets' whole lines, line breaks included (again: one more line; code views take it from the host's location field) | — |
//! | ⌃J (hosts on PCs: Ctrl+J) | join each selection's lines (a caret's line with the next): each line break and the blanks around it become one space (none before `)` `]` `}` or a blank line); the carets go to the last join | — |
//! | ⌘D | select the word, then add the next occurrence | — |
//! | ⌥⌘D | skip to the next occurrence | — |
//! | ⇧⌘L | select every occurrence | — |
//! | ⌥⇧I | a caret at each line end of the selections | — |
//! | ⌘/ | toggle line comments | — |
//! | Tab / ⇧Tab | indent / outdent (a caret inserts one indent unit) | — |
//! | ⌘Z / ⇧⌘Z | undo / redo | — |
//! | ⌃K | delete to the line's end (at its end: the line break) into the kill buffer, shared by every code view and apart from the clipboard; presses with no other edit or caret move between them add to it | — |
//! | ⌃Y | insert the kill buffer at every caret (one piece per caret when the carets that killed them were as many) | — |
//! | ⌥F5 / ⇧⌥F5 | next / previous git change (wrapping) | — |
//! | ⌥Z | toggle soft wrap (persisted per kind by the host) | — |
//! | ⌘F / ⌥⌘F | find / find and replace | find (hex bytes `48 65` or text) |
//! | ⌘G / ⇧⌘G, ⏎ / ⇧⏎ in the find field | next / previous match | next / previous match |
//! | ⌥⌘⏎ in the find field | replace all (one undo step) | — |
//! | ⌘E | use the selection for find (code blocks only; Markdown blocks toggle their mode) | — |
//! | ⌃G | go to line (`120`, `120:8`, `-10`) | go to offset (`0x1f00`, `4096`) |
//! | ⌘⏎ / ⌥⌘⏎ | a new line below / above each caret's line, the line itself unsplit: below indented as ⏎ at its end would (a level more after an opener), above as the line (a level more before a closer); ⌘⏎ leaves an inline code block (Markdown) instead | — |
//! | Esc | one layer: a dragged selection, find bar, extra carets, the selection, an inline block | find bar, selection |
//! | ⌥⌘[ / ⌥⌘] | fold / unfold at the carets (the innermost range around a caret, every range starting in a multi-line selection) | — |
//! | ⌥⌘\ | toggle the fold at the primary caret | — |
//! | ⇧⌥⌘[ / ⇧⌥⌘] | fold all / unfold all | — |
//! | ⌘C | copy (carets copy their lines) | copy the selected bytes as hex |
//! | ↑ ↓ ← → (⇧ extends) | caret motion | byte motion |
//! | ⇞ / ⇟ (⇧ extends) | caret a viewport of rows less one up / down, the view scrolling with it (at the ends: the first / last line, then the document's start / end) | caret a page of rows up / down |
//! | Home / End | smart line start (first non-blank, then column 0) / line end (PCs: ⌃ the document's ends) | row start / end (PCs) |
//!
//! Rendered Markdown takes find's chords (⌘F, ⌘G / ⇧⌘G, Use Selection for
//! Find) too, searching the text it draws (the Markdown view's keys).
//!
//! Pointer: click places the caret, drag selects characters, double-click
//! and drag words, triple-click lines, four clicks everything; ⇧-click
//! extends the selection by the last pick's unit (words after a
//! double-click, lines after a triple-click or the gutter); ⌥-click adds a
//! caret, ⌥-drag a column box, ⇧⌥-drag a column box from the selection's
//! anchor, the middle button drags a column box too and a middle click
//! pastes the primary selection there (Linux, where a selection becomes the
//! primary selection once it stops changing); a press in the gutter
//! selects its line (⇧ extends by lines); pressing in the selection and
//! resting 300 ms before dragging moves its text (a quicker drag selects
//! from the press), ⌥ (PC: Ctrl) held at the drop copies it, Esc cancels;
//! dragging
//! past the text's edges scrolls, sideways too. ⌘ (PC: Ctrl) over a URL or
//! path underlines it, ⌘-click opens it; the secondary button opens the
//! menu. The pointer is the arrow over the gutter, the I-beam over the
//! text. Pinch changes the shared font size. Git changes: a press on a
//! change's marker in the gutter shows or hides its old lines inline (the
//! peek where the diff shows in the gutter only); the pointer over a change
//! shows its hover bar (Show old / Hide old, Stage, Revert). Folding: the
//! pointer over the gutter shows ▾ beside foldable lines (folded ones keep
//! ▸); a press on a chevron folds or unfolds, a press on a folded line's
//! `⋯` chip (or on the closer a folded block shows after it, `fn x() {⋯}`)
//! unfolds it.
//!
//! However it is made, a lone selection on one line (not only blanks, at
//! most 1,000 bytes) tints the other places its exact text appears — whole
//! words only when it is a whole word — and, once it rests 100 ms, ticks
//! them on the scrollbar; find's marks replace them while it has a query,
//! and several selections show none.

use std::{collections::HashMap, sync::LazyLock};

use aiden_macros::keymap;
use aiden_ui::{KeyPress, Shortcut};

/// An editor chord ([`chord`]), named in a host's keymap by [`Chord::id`]
/// (`add_next_occurrence`).
///
/// One default key binds two chords only where the view picks one by its
/// layout: ⌘⏎ leaves an inline view and opens a line below in a block view
/// ([`chord`] gives the first).
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
	/// ⌥↑ (false) / ⌥↓ (true).
	#[key(of = false, id = "move_lines_up", keys = ["alt+up"])]
	#[key(of = true, id = "move_lines_down", keys = ["alt+down"])]
	MoveLines(bool),
	/// ⌥⇧↑ (false) / ⌥⇧↓ (true).
	#[key(of = false, id = "duplicate_lines_up", keys = ["alt+shift+up"])]
	#[key(of = true, id = "duplicate_lines_down", keys = ["alt+shift+down"])]
	DuplicateLines(bool),
	/// ⌃⇧↑ (false) / ⌃⇧↓ (true).
	#[key(of = false, id = "add_caret_above", keys = ["ctrl+shift+up"])]
	#[key(of = true, id = "add_caret_below", keys = ["ctrl+shift+down"])]
	AddCaret(bool),
	/// ⌘D.
	#[key(id = "add_next_occurrence", keys = ["cmd+d"])]
	AddNext,
	/// ⌥⌘D.
	#[key(id = "skip_occurrence", keys = ["alt+cmd+d"])]
	SkipNext,
	/// ⇧⌘L.
	#[key(id = "select_all_occurrences", keys = ["shift+cmd+l"])]
	SelectAllMatches,
	/// ⌘L: select the carets' lines (again: one more).
	#[key(keys = ["cmd+l"])]
	SelectLine,
	/// ⌥⇧I.
	#[key(id = "carets_at_line_ends", keys = ["alt+shift+i"])]
	LineEnds,
	/// ⌘/.
	#[key(id = "toggle_comment", keys = ["cmd+/"])]
	Comment,
	/// Tab (false) / ⇧Tab (true).
	#[key(of = false, id = "indent", keys = ["tab"])]
	#[key(of = true, id = "outdent", keys = ["shift+tab"])]
	Indent(bool),
	/// ⌘Z.
	#[key(keys = ["cmd+z"])]
	Undo,
	/// ⇧⌘Z.
	#[key(keys = ["shift+cmd+z"])]
	Redo,
	/// Esc.
	#[key(keys = ["escape"])]
	Escape,
	/// ⌘⏎ in inline views (block views open a line below on it,
	/// [`Chord::NewLine`]).
	#[key(id = "leave_inline_block", keys = ["cmd+enter"])]
	Leave,
	/// ⌘⏎ (false: below; block views) / ⌥⌘⏎ (true: above): a new line.
	#[key(of = false, id = "newline_below", keys = ["cmd+enter"])]
	#[key(of = true, id = "newline_above", keys = ["alt+cmd+enter"])]
	NewLine(bool),
	/// ⌥Z.
	#[key(id = "toggle_wrap", keys = ["alt+z"])]
	Wrap,
	/// ⌘F (false) / ⌥⌘F (true: with replace).
	#[key(of = false, id = "find", keys = ["cmd+f"])]
	#[key(of = true, id = "find_replace", keys = ["alt+cmd+f"])]
	Find(bool),
	/// ⌃G.
	#[key(id = "go_to_line", keys = ["ctrl+g"])]
	Goto,
	/// ⌘G (false) / ⇧⌘G (true: backwards).
	#[key(of = false, id = "find_next", keys = ["cmd+g"])]
	#[key(of = true, id = "find_previous", keys = ["shift+cmd+g"])]
	FindStep(bool),
	/// ⌘E.
	#[key(id = "use_selection_for_find", keys = ["cmd+e"])]
	UseSelection,
	/// ⌃K: delete to the line's end into the kill buffer.
	#[key(id = "delete_to_line_end", keys = ["ctrl+k"])]
	KillLine,
	/// ⌃Y: insert the kill buffer.
	#[key(keys = ["ctrl+y"])]
	Yank,
	/// ⌃J.
	#[key(keys = ["ctrl+j"])]
	JoinLines,
	/// ⌥F5 (false) / ⇧⌥F5 (true: backwards).
	#[key(of = false, id = "next_change", keys = ["alt+f5"])]
	#[key(of = true, id = "previous_change", keys = ["alt+shift+f5"])]
	StepChange(bool),
	/// ⌃⌥← (false) / ⌃⌥→ (true): to the previous subword start / next
	/// subword end.
	#[key(of = false, id = "subword_left", keys = ["ctrl+alt+left"])]
	#[key(of = true, id = "subword_right", keys = ["ctrl+alt+right"])]
	SubwordMove(bool),
	/// ⌃⌥⇧← (false) / ⌃⌥⇧→ (true): extend by a subword.
	#[key(of = false, id = "select_subword_left", keys = ["ctrl+alt+shift+left"])]
	#[key(of = true, id = "select_subword_right", keys = ["ctrl+alt+shift+right"])]
	SubwordSelect(bool),
	/// ⌃⌥⌫ (false) / ⌃⌥⌦ (true: forward): delete a subword.
	#[key(of = false, id = "delete_subword_backward", keys = ["ctrl+alt+backspace"])]
	#[key(of = true, id = "delete_subword_forward", keys = ["ctrl+alt+delete"])]
	SubwordDelete(bool),
	/// ⌃⇧→.
	#[key(id = "expand_selection", keys = ["ctrl+shift+right"])]
	Expand,
	/// ⌃⇧←.
	#[key(id = "shrink_selection", keys = ["ctrl+shift+left"])]
	Shrink,
	/// ⌥⌘[: fold at the carets.
	#[key(keys = ["alt+cmd+["])]
	Fold,
	/// ⌥⌘]: unfold at the carets.
	#[key(keys = ["alt+cmd+]"])]
	Unfold,
	/// ⌥⌘\: fold or unfold at the primary caret.
	#[key(keys = ["alt+cmd+\\"])]
	ToggleFold,
	/// ⇧⌥⌘[.
	#[key(keys = ["alt+shift+cmd+["])]
	FoldAll,
	/// ⇧⌥⌘].
	#[key(keys = ["alt+shift+cmd+]"])]
	UnfoldAll,
}

/// The editor chord `press` presses under [`Chord::DEFAULTS`] (a key's
/// first), if any.
pub fn chord(press: &KeyPress) -> Option<Chord> {
	static KEYS: LazyLock<HashMap<Shortcut, Chord>> = LazyLock::new(|| {
		let mut keys: HashMap<Shortcut, Chord> = HashMap::with_capacity(Chord::DEFAULTS.len());
		for &(spelled, c) in Chord::DEFAULTS {
			keys
				.entry(spelled.parse().expect("default editor chords parse"))
				.or_insert(c);
		}
		keys
	});
	Shortcut::pressed(press).find_map(|chord| KEYS.get(&chord).copied())
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Key, Modifiers};

	use super::*;

	/// Modifiers named by letters: `s`hift, `c`trl, `a`lt, `m`eta.
	fn m(held: &str) -> Modifiers {
		let has = |c| held.contains(c);
		Modifiers {
			shift:     has('s'),
			secondary: has('c'),
			alt:       has('a'),
			primary:   has('m'),
			alt_right: false,
		}
	}

	#[test]
	fn arrow_chords_differ_only_by_modifiers() {
		assert_eq!(chord(&KeyPress::new(Key::Up, m("a"))), Some(Chord::MoveLines(false)));
		assert_eq!(chord(&KeyPress::new(Key::Down, m("sa"))), Some(Chord::DuplicateLines(true)));
		assert_eq!(chord(&KeyPress::new(Key::Up, m("sc"))), Some(Chord::AddCaret(false)));
		// Plain and ⇧ arrows are the text system's.
		assert_eq!(chord(&KeyPress::new(Key::Up, m(""))), None);
		assert_eq!(chord(&KeyPress::new(Key::Down, m("s"))), None);
		assert_eq!(chord(&KeyPress::new(Key::Char('d'), m("am"))), Some(Chord::SkipNext));
		assert_eq!(chord(&KeyPress::new(Key::Char('z'), m("sm"))), Some(Chord::Redo));
		assert_eq!(chord(&KeyPress::new(Key::Char('z'), m("a"))), Some(Chord::Wrap));
	}

	#[test]
	fn every_default_parses_and_only_the_layout_chord_shares_keys() {
		let mut seen = Vec::new();
		for &(keys, c) in Chord::DEFAULTS {
			let shortcut: Shortcut = keys.parse().expect(keys);
			let shared = c == Chord::NewLine(false);
			assert!(shared || !seen.contains(&shortcut), "{keys} is bound twice");
			seen.push(shortcut);
		}
		// ⌘⏎ presses the inline views' chord; block views open a line below.
		let enter = KeyPress::new(Key::Enter, m("m"));
		assert_eq!(chord(&enter), Some(Chord::Leave));
		assert_eq!(chord(&KeyPress::new(Key::Enter, m("am"))), Some(Chord::NewLine(true)));
		assert_eq!(chord(&KeyPress::new(Key::Char('l'), m("m"))), Some(Chord::SelectLine));
		assert_eq!(chord(&KeyPress::new(Key::Char('l'), m("sm"))), Some(Chord::SelectAllMatches));
	}
}
