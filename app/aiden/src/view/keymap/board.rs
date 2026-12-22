//! Board block chords: the `board.ID` keymap actions, which run in the
//! focused board block (`crate::view::board`) and list in the palette while
//! one has focus.
//!
//! The keys apply while a board block has focus outside its text fields (a
//! card's title or notes, the filter); there the fields keep them, and
//! outside a board block they reach whatever has focus, so the
//! single-letter keys never reach a terminal. The arrows and their Vim
//! letters move the selection, ⌥ or ⇧ with them moves the card, as in
//! Trello and Obsidian Kanban.
//!
//! | keys | action |
//! |---|---|
//! | ↑ K / ↓ J | select the card above / below |
//! | ← H / → L | select a card in the lane to the left / right (in List: the previous / next lane) |
//! | Home / End | select the first / last card |
//! | ⌥↑ ⇧K / ⌥↓ ⇧J | move the card up / down |
//! | ⌥← ⇧H / ⌥→ ⇧L | move the card to the previous / next lane |
//! | Space X | mark done or open |
//! | ⏎ F2 | edit the card's title |
//! | N O / ⇧N ⇧O | new card below / above |
//! | ⌫ ⌦ | delete the card |
//! | ⌘Z / ⇧⌘Z (PCs: Ctrl+Z / Ctrl+Y) | undo / redo a board change |
//! | ⌘I I | card details (notes, subtasks) |
//! | / | filter cards |
//! | V | switch between the board and the list |
//! | ⇧X | hide done cards |
//! | Esc | clear the selection |
//!
//! The lane chords (new, rename, move, delete, done lane) and Open as
//! Markdown have no keys: the palette and the lane menus run them.

use aiden_macros::keymap;

/// A board block action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
	/// Select the card above.
	#[key(label = "files_companion.keymap_board.select_card_above", keys = ["up", "k"])]
	Up,
	/// Select the card below.
	#[key(label = "files_companion.keymap_board.select_card_below", keys = ["down", "j"])]
	Down,
	/// Select a card in the previous lane.
	#[key(label = "files_companion.keymap_board.select_card_in_the_previous_lane", keys = ["left", "h"])]
	Left,
	/// Select a card in the next lane.
	#[key(label = "files_companion.keymap_board.select_card_in_the_next_lane", keys = ["right", "l"])]
	Right,
	/// Select the first card.
	#[key(label = "files_companion.keymap_board.select_first_card", keys = ["home"])]
	First,
	/// Select the last card.
	#[key(label = "files_companion.keymap_board.select_last_card", keys = ["end"])]
	Last,
	/// Move the selected card up its lane.
	#[key(label = "files_companion.keymap_board.move_card_up", keys = ["alt+up", "shift+k"])]
	MoveUp,
	/// Move the selected card down its lane.
	#[key(label = "files_companion.keymap_board.move_card_down", keys = ["alt+down", "shift+j"])]
	MoveDown,
	/// Move the selected card to the previous lane.
	#[key(
		label = "files_companion.keymap_board.move_card_to_the_previous_lane",
		keys = ["alt+left", "shift+h"],
	)]
	MoveLeft,
	/// Move the selected card to the next lane.
	#[key(
		label = "files_companion.keymap_board.move_card_to_the_next_lane",
		keys = ["alt+right", "shift+l"],
	)]
	MoveRight,
	/// Mark the selected card done, or open again.
	#[key(label = "files_companion.keymap_board.mark_done_or_open", keys = ["space", "x"])]
	Toggle,
	/// Edit the selected card's title.
	#[key(label = "files_companion.keymap_board.edit_card_title", keys = ["enter", "f2"])]
	Edit,
	/// Add a card below the selected one.
	#[key(label = "files_companion.keymap_board.new_card_below", keys = ["n", "o"])]
	NewBelow,
	/// Add a card above the selected one.
	#[key(label = "files_companion.keymap_board.new_card_above", keys = ["shift+n", "shift+o"])]
	NewAbove,
	/// Delete the selected card.
	#[key(label = "files_companion.keymap_board.delete_card", keys = ["backspace", "delete"])]
	Delete,
	/// Undo the last board change.
	#[key(label = "files_companion.keymap_board.undo_board_change", keys = ["cmd+z"])]
	Undo,
	/// Redo the last undone board change.
	#[key(
		label = "files_companion.keymap_board.redo_board_change",
		keys = ["apple:shift+cmd+z", "pc:ctrl+y"],
	)]
	Redo,
	/// Open the selected card's details (notes, subtasks).
	#[key(label = "files_companion.keymap_board.card_details", keys = ["cmd+i", "i"])]
	Details,
	/// Focus the filter field.
	#[key(label = "files_companion.keymap_board.filter_cards", keys = ["/"])]
	Filter,
	/// Switch between the board and the list view.
	#[key(label = "files_companion.keymap_board.switch_board_list_view", keys = ["v"])]
	SwitchView,
	/// Hide or show done cards.
	#[key(label = "files_companion.keymap_board.hide_done_cards", keys = ["shift+x"])]
	HideDone,
	/// Clear the selection (and the filter).
	#[key(label = "files_companion.keymap_board.clear_selection", keys = ["escape"])]
	Clear,
	/// Add a lane after the selected card's.
	#[key(label = "files_companion.keymap_board.new_lane")]
	NewLane,
	/// Rename the selected card's lane.
	#[key(label = "files_companion.keymap_board.rename_lane")]
	RenameLane,
	/// Move the selected card's lane left.
	#[key(label = "files_companion.keymap_board.move_lane_left")]
	MoveLaneLeft,
	/// Move the selected card's lane right.
	#[key(label = "files_companion.keymap_board.move_lane_right")]
	MoveLaneRight,
	/// Delete the selected card's lane.
	#[key(label = "files_companion.keymap_board.delete_lane")]
	DeleteLane,
	/// Mark the selected card's lane as the done lane, or not.
	#[key(label = "files_companion.keymap_board.done_lane")]
	DoneLane,
	/// Open the board's file in an editor.
	#[key(label = "files_companion.keymap_board.open_as_markdown")]
	OpenMarkdown,
}
