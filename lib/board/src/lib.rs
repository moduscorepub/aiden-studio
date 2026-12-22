//! The task board engine behind Aiden's board block: a Markdown task file
//! (a repo's `TODO.md`, an Obsidian Kanban board, any `.md` with `- [ ]`
//! items) read as lanes of cards, edited, and written back.
//!
//! The file is the board: [`Board::parse`] never fails (anything it does not
//! recognize is prose it keeps), and [`Board::to_markdown`] writes back what
//! it read byte for byte, with every edit touching only the lines it changes.
//!
//! # Format
//!
//! - A level-2 heading (`## Title`, up to three spaces in, closing `#`s
//!   allowed) starts a **lane**.
//! - Under a lane heading, every list item (`-`, `*`, `+`, `1.`, `1)`) is a
//!   **card** when it starts left of the previous card's content column (the
//!   first card: at most three spaces in). Its first line is `- [ ] text`
//!   (open), `- [x] text` (done; `X` and the cancelled `-` count as done too,
//!   any other mark is open and kept) or a plain `- text`.
//! - Before the first lane heading only task items (with a checkbox) start
//!   cards, in an untitled lane; every other line there is the board's preamble
//!   (a title, a description, a YAML frontmatter).
//! - A card's **body**, its notes, is what follows its first line: indented
//!   lines, blank lines followed by more indented lines, and lazy continuation
//!   lines right after it. Task items in the body are the card's **subtasks**.
//! - Fenced code (```` ``` ````, `~~~`) and a leading frontmatter (`---` …
//!   `---`) are opaque: nothing inside them is a lane or a card.
//! - A lane whose cards are separated by blank lines is **loose** and keeps one
//!   blank line between its cards; one without is tight. Prose between two
//!   cards stays with the card above it; the lines between a heading and the
//!   first card and after the last card stay with the lane.
//! - A `**Complete**` line under a lane heading marks the lane complete, and an
//!   Obsidian Kanban settings block (`%% kanban:settings` … `%%`) stays at the
//!   end of the file whichever lanes move.
//! - Line endings (LF or CRLF) and the final newline are kept.
//!
//! # The done lane
//!
//! [`Board::done_lane`] is the first lane marked complete, else the first
//! whose title is *Done*, *Complete*, *Completed*, *Finished*, *Closed* or
//! *Shipped* (any case, trailing punctuation and emoji ignored). With one,
//! marking a card done moves it there and moving a card there marks it done;
//! moving a card out of it, or reopening it, marks it open.
//!
//! # Example
//!
//! ```
//! use aiden_board::Board;
//!
//! let mut board = Board::parse("## Todo\n- [ ] Write docs #docs\n\n## Done\n");
//! let card = board.lanes[0].cards[0].id;
//! assert_eq!(board.card(card).unwrap().meta().tags, ["docs"]);
//!
//! board.set_done(card, true);
//! assert_eq!(board.to_markdown(), "## Todo\n\n## Done\n\n- [x] Write docs #docs\n");
//! ```

mod i18n;

mod date;
mod edit;
mod history;
mod ids;
mod line;
mod meta;
mod parse;
mod write;

pub use date::Date;
pub use history::History;
pub use meta::{Meta, Span};

/// A card's identity on its board; clones (and so undo) keep it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CardId(pub u64);

/// A lane's identity on its board; clones (and so undo) keep it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LaneId(pub u64);

/// A task file read as lanes of cards, with every line it does not model
/// kept for writing it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
	/// The lanes in file order; an untitled lane, when there is one, is
	/// first.
	pub lanes:     Vec<Lane>,
	/// Lines before the first lane.
	preamble:      Vec<String>,
	/// Lines after the last lane: an Obsidian Kanban settings block.
	epilogue:      Vec<String>,
	/// Whether lines end in CRLF.
	crlf:          bool,
	/// Whether the last line ends in a line break.
	final_newline: bool,
	/// The next card or lane id.
	next:          u64,
}

/// A column of cards: a level-2 heading and the list items under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
	/// Its identity on the board.
	pub id:       LaneId,
	/// The heading's text; `None` for the tasks before the first heading.
	pub title:    Option<String>,
	/// Whether a `**Complete**` line marks it as the done lane.
	pub complete: bool,
	/// The cards in file order.
	pub cards:    Vec<Card>,
	/// The heading line as written.
	heading:      Option<String>,
	/// Lines between the heading and the first card.
	intro:        Vec<String>,
	/// Lines after the last card.
	outro:        Vec<String>,
	/// Whether a blank line separates its cards.
	loose:        bool,
}

/// A task: a list item with its notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
	/// Its identity on the board.
	pub id:   CardId,
	/// The first line's text after the bullet and checkbox.
	pub text: String,
	/// The checkbox mark (`' '` open, `'x'` done), `None` without a checkbox.
	pub mark: Option<char>,
	/// The indentation, bullet and spacing before the checkbox.
	prefix:   String,
	/// The notes and subtasks under the first line, as written.
	body:     Vec<String>,
	/// Prose between this card and the next, which moves with it.
	after:    Vec<String>,
}

impl Board {
	/// Reads a task file; anything that is not a lane or a card is prose it
	/// keeps.
	pub fn parse(text: &str) -> Self {
		parse::parse(text)
	}

	/// The file as Markdown: the text it was read from, with its edits.
	pub fn to_markdown(&self) -> String {
		write::markdown(self)
	}

	/// A new board's file: lanes *Todo*, *Doing* and *Done*.
	pub fn template() -> Self {
		let todo = aiden_i18n::tr!("columns.todo");
		let doing = aiden_i18n::tr!("columns.doing");
		let done = aiden_i18n::tr!("columns.done");
		let mut board = Self::parse(&format!("## {todo}\n\n## {doing}\n\n## {done}\n"));
		// A translated title may not identify the done lane on another machine.
		if !is_done_title(&done) {
			board.set_complete(2, true);
		}
		board
	}

	/// The lane done cards belong in: the first lane marked complete, else
	/// the first titled like *Done*.
	pub fn done_lane(&self) -> Option<usize> {
		self
			.lanes
			.iter()
			.position(|lane| lane.complete)
			.or_else(|| {
				self
					.lanes
					.iter()
					.position(|lane| lane.title.as_deref().is_some_and(is_done_title))
			})
	}

	/// The lane and index of a card.
	pub fn find(&self, id: CardId) -> Option<(usize, usize)> {
		self.lanes.iter().enumerate().find_map(|(l, lane)| {
			lane
				.cards
				.iter()
				.position(|card| card.id == id)
				.map(|i| (l, i))
		})
	}

	/// A card by id.
	pub fn card(&self, id: CardId) -> Option<&Card> {
		self.find(id).map(|(l, i)| &self.lanes[l].cards[i])
	}

	/// How many cards are open and how many done.
	pub fn counts(&self) -> (usize, usize) {
		let cards = self.lanes.iter().flat_map(|lane| &lane.cards);
		cards.fold((0, 0), |(open, done), card| {
			if card.done() {
				(open, done + 1)
			} else {
				(open + 1, done)
			}
		})
	}

	/// A card's notes: its body without the indentation its lines share,
	/// trailing blank lines dropped; empty for an unknown card.
	pub fn notes(&self, id: CardId) -> String {
		self.card(id).map_or_default(Card::notes)
	}
}

/// Whether a lane title names the done lane.
fn is_done_title(title: &str) -> bool {
	let name = title
		.trim_matches(|c: char| !c.is_alphanumeric())
		.to_lowercase();
	matches!(name.as_str(), "done" | "complete" | "completed" | "finished" | "closed" | "shipped")
}

impl Card {
	/// Whether it is done (`x`, `X`, or cancelled `-`).
	pub const fn done(&self) -> bool {
		line::is_done(self.mark)
	}

	/// Tags, due date and inline spans read from its text.
	pub fn meta(&self) -> Meta {
		meta::parse(&self.text)
	}

	/// How many of its subtasks are done, of how many; `None` without any.
	pub fn subtasks(&self) -> Option<(usize, usize)> {
		let (done, total) = line::tasks(&self.body).fold((0, 0), |(done, total), (_, item)| {
			(done + usize::from(line::is_done(item.mark)), total + 1)
		});
		(total > 0).then_some((done, total))
	}

	/// Its subtasks in order (as [`Board::toggle_subtask`] counts them):
	/// whether each is done and its text.
	pub fn subtask_list(&self) -> Vec<(bool, String)> {
		line::tasks(&self.body)
			.map(|(_, item)| (line::is_done(item.mark), item.text.trim().to_string()))
			.collect()
	}

	/// Whether its body holds notes besides subtasks and blank lines.
	pub fn has_notes(&self) -> bool {
		let lines = self
			.body
			.iter()
			.filter(|line| !line::is_blank(line))
			.count();
		lines > line::tasks(&self.body).count()
	}

	/// Whether it matches a filter: every word does, a `#tag` word as the
	/// prefix of one of its tags, any other (an issue reference like `#123`
	/// too) as part of its text or notes (case ignored).
	pub fn matches(&self, query: &str) -> bool {
		let mut tags: Option<Vec<String>> = None;
		let mut haystack: Option<String> = None;
		query.split_whitespace().all(|word| {
			let tag = word
				.strip_prefix('#')
				.filter(|tag| tag.chars().any(|c| !c.is_ascii_digit()));
			if let Some(tag) = tag {
				let tag = tag.to_lowercase();
				let tags = tags.get_or_insert_with(|| {
					self
						.meta()
						.tags
						.iter()
						.map(|tag| tag.to_lowercase())
						.collect()
				});
				tags.iter().any(|t| t.starts_with(&tag))
			} else {
				let haystack = haystack.get_or_insert_with(|| {
					let mut text = self.text.to_lowercase();
					for line in &self.body {
						text.push('\n');
						text.push_str(&line.to_lowercase());
					}
					text
				});
				haystack.contains(&word.to_lowercase())
			}
		})
	}

	/// The body without its shared indentation, trailing blank lines
	/// dropped.
	fn notes(&self) -> String {
		let body = &self.body[..self.body.len() - line::trailing_blanks(&self.body)];
		let indent = line::common_indent(body).map_or_default(str::len);
		let mut notes = String::new();
		for (i, line) in body.iter().enumerate() {
			if i > 0 {
				notes.push('\n');
			}
			if !line::is_blank(line) {
				notes.push_str(&line[indent..]);
			}
		}
		notes
	}

	/// The column its body is indented to.
	fn column(&self) -> usize {
		line::content_column(&self.prefix)
	}
}
