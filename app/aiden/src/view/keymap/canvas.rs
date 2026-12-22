//! Canvas block chords: the `canvas.ID` keymap actions, which run in the
//! focused canvas block (`crate::view::canvas`) and list in the palette
//! while one has focus.
//!
//! The actions are the canvas editor's commands
//! ([`aiden_canvas::editor::Command`], named by [`Command::id`], with the
//! keys [`Command::keys`] gives them) plus the clipboard's. They apply while
//! the canvas holds the keys outside its text editor; there the text keeps
//! them, and outside a canvas block they reach whatever has focus, so the
//! single-letter tool keys never reach a terminal. Space (pan), Esc, ⏎,
//! ⌫, Tab (the next shape) and the arrows (⌘: the nearest shape that way)
//! are no chords: the canvas takes them itself.
//!
//! | keys | action |
//! |---|---|
//! | V S H D ⇧D E/X K A L P T N R O | select, lasso, hand, draw, highlight, erase, laser pointer, arrow, line, polygon, text, note, rectangle, ellipse |
//! | Q | keep the tool selected |
//! | ⌘Z / ⇧⌘Z (PCs: Ctrl+Z / Ctrl+Y) | undo / redo |
//! | ⌘C ⌘X ⌘V ⇧⌘V (PCs: Ctrl+Alt+Shift+V) | copy, cut, paste, paste in place |
//! | ⇧⌘C (PCs: Ctrl+Alt+Shift+C) | copy the selection (else the canvas) as a PNG |
//! | ⌘D ⌘A | duplicate, select all |
//! | ⌘G / ⇧⌘G, ⇧L (⇧⌘L) | group (a lone group: ungroup) / ungroup, lock |
//! | ] [ / ⌘] ⌘[ | forward / backward, to the front / back |
//! | ⌥A ⌥H ⌥D, ⌥W ⌥V ⌥S | align left, centers, right, top, middles, bottom |
//! | ⌥⇧H ⌥⇧V, ⇧H ⇧V | distribute, flip horizontally / vertically |
//! | ⌥F ⌥⇧F | solid fill, pattern fill |
//! | ⇧. ⇧, | rotate 15° clockwise / counterclockwise |
//! | ⇧1 ⇧2 ⇧0 ⌘= ⌘- (= -) | zoom to fit, to the selection, to 100%, in, out |

use std::borrow::Cow;

use aiden_canvas::{
	editor::{Command, Tool},
	model::{Look, Paper},
};

/// A canvas block action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
	/// An editor command.
	Run(Command),
	/// Copy the selection.
	Copy,
	/// Cut the selection.
	Cut,
	/// Paste at the view's center.
	Paste,
	/// Paste where the copied shapes were.
	PasteInPlace,
	/// Copy the selection (else the whole canvas) as a PNG picture.
	CopyAsPng,
}

/// The clipboard chords' defaults (the editor's commands bring their own).
/// PCs keep Ctrl+Shift+V and Ctrl+Shift+C the terminal's paste and copy, so
/// paste in place and copy as PNG add Alt.
const CLIPBOARD: [(&str, Chord); 7] = [
	("cmd+c", Chord::Copy),
	("cmd+x", Chord::Cut),
	("cmd+v", Chord::Paste),
	("apple:shift+cmd+v", Chord::PasteInPlace),
	("pc:ctrl+alt+shift+v", Chord::PasteInPlace),
	(Chord::COPY_AS_PNG[0], Chord::CopyAsPng),
	(Chord::COPY_AS_PNG[1], Chord::CopyAsPng),
];

/// The default keys of every chord, in the keymap's syntax.
pub fn defaults() -> impl Iterator<Item = (&'static str, Chord)> {
	Command::DEFAULTS
		.iter()
		.map(|&(keys, c)| (keys, Chord::Run(c)))
		.chain(CLIPBOARD)
}

impl Chord {
	/// [`Chord::CopyAsPng`]'s default keys (the object menu shows them too).
	pub const COPY_AS_PNG: &[&str] = &["apple:shift+cmd+c", "pc:ctrl+alt+shift+c"];

	/// Every chord, in palette order.
	pub fn all() -> Vec<Self> {
		let mut all: Vec<Self> = Command::ALL.iter().map(|&c| Self::Run(c)).collect();
		// The clipboard after Redo, as in an Edit menu.
		let at = all
			.iter()
			.position(|&c| c == Self::Run(Command::Redo))
			.map_or(all.len(), |i| i + 1);
		all.splice(at..at, [Self::Cut, Self::Copy, Self::Paste, Self::PasteInPlace, Self::CopyAsPng]);
		all
	}

	/// Its name after `canvas.` (`tool_rect`, `bring_to_front`, `copy`).
	pub const fn id(self) -> &'static str {
		match self {
			Self::Run(command) => command.id(),
			Self::Copy => "copy",
			Self::Cut => "cut",
			Self::Paste => "paste",
			Self::PasteInPlace => "paste_in_place",
			Self::CopyAsPng => "copy_as_png",
		}
	}

	/// The chord [`Chord::id`] names.
	pub fn from_id(id: &str) -> Option<Self> {
		match id {
			"copy" => Some(Self::Copy),
			"cut" => Some(Self::Cut),
			"paste" => Some(Self::Paste),
			"paste_in_place" => Some(Self::PasteInPlace),
			"copy_as_png" => Some(Self::CopyAsPng),
			_ => Command::from_id(id).map(Self::Run),
		}
	}

	/// What the palette and the Keyboard page call it.
	pub fn label(self) -> Cow<'static, str> {
		match self {
			Self::Copy => aiden_i18n::tr!("files_companion.keymap_canvas.copy"),
			Self::Cut => aiden_i18n::tr!("files_companion.keymap_canvas.cut"),
			Self::Paste => aiden_i18n::tr!("files_companion.keymap_canvas.paste"),
			Self::PasteInPlace => aiden_i18n::tr!("files_companion.keymap_canvas.paste_in_place"),
			Self::CopyAsPng => aiden_i18n::tr!("files_companion.keymap_canvas.copy_as_png"),
			Self::Run(Command::Tool(Tool::Select)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.select_tool")
			},
			Self::Run(Command::Tool(Tool::Lasso)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.lasso_tool")
			},
			Self::Run(Command::Tool(Tool::Hand)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.hand_tool")
			},
			Self::Run(Command::Tool(Tool::Draw)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.draw_tool")
			},
			Self::Run(Command::Tool(Tool::Highlight)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.highlighter")
			},
			Self::Run(Command::Tool(Tool::Eraser)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.eraser")
			},
			Self::Run(Command::Tool(Tool::Text)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.text_tool")
			},
			Self::Run(Command::Look(Look::Clean)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.clean_look")
			},
			Self::Run(Command::Look(Look::Mono)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.mono_look")
			},
			Self::Run(Command::Look(Look::Sketch)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.hand_drawn_look")
			},
			Self::Run(Command::Paper(Paper::Dots)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.dotted_paper")
			},
			Self::Run(Command::Paper(Paper::Grid)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.grid_paper")
			},
			Self::Run(Command::Paper(Paper::Lines)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.lined_paper")
			},
			Self::Run(Command::Paper(Paper::None)) => {
				aiden_i18n::tr!("files_companion.keymap_canvas.plain_paper")
			},
			Self::Run(command) => command.label(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{Chord, defaults};

	#[test]
	fn chord_names_round_trip_and_are_unique() {
		let all = Chord::all();
		for chord in &all {
			assert_eq!(Chord::from_id(chord.id()), Some(*chord), "{}", chord.id());
		}
		let mut ids: Vec<&str> = all.iter().map(|c| c.id()).collect();
		ids.sort_unstable();
		ids.dedup();
		assert_eq!(ids.len(), all.len(), "two chords share a name");
		let mut keys: Vec<&str> = defaults().map(|(keys, _)| keys).collect();
		let count = keys.len();
		keys.sort_unstable();
		keys.dedup();
		assert_eq!(keys.len(), count, "two chords share default keys");
	}
}
