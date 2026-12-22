//! Board edits: each changes only the lines it is about, keeping the file's
//! spacing (blank lines around cards and between lanes) where it was.

use crate::{
	Board, Card, CardId, Lane, LaneId,
	line::{self, COMPLETE},
};

impl Board {
	/// Adds an open task (done in the done lane) at `at` in a lane, written
	/// like the cards around it; line breaks in `text` become spaces. A
	/// board without lanes gains an untitled one.
	pub fn insert_card(&mut self, lane: usize, at: usize, text: &str) -> CardId {
		if self.lanes.is_empty() {
			let id = LaneId(self.id());
			self.lanes.push(Lane {
				id,
				title: None,
				complete: false,
				cards: Vec::new(),
				heading: None,
				intro: Vec::new(),
				outro: Vec::new(),
				loose: false,
			});
		}
		let lane = lane.min(self.lanes.len() - 1);
		let mark = if self.done_lane() == Some(lane) {
			'x'
		} else {
			' '
		};
		let id = CardId(self.id());
		let card = Card {
			id,
			text: one_line(text),
			mark: Some(mark),
			prefix: self.bullet(lane, at),
			body: Vec::new(),
			after: Vec::new(),
		};
		self.place(lane, at, card);
		id
	}

	/// Sets a card's text (line breaks become spaces); `false` when there is
	/// no such card or the text is unchanged.
	pub fn set_text(&mut self, id: CardId, text: &str) -> bool {
		let text = one_line(text);
		match self.card_mut(id) {
			Some(card) if card.text != text => {
				card.text = text;
				true
			},
			_ => false,
		}
	}

	/// Sets a card's notes, indented to its content column (or the tab its
	/// notes were indented with); empty notes remove the body. `false` when
	/// there is no such card or the notes are unchanged.
	pub fn set_notes(&mut self, id: CardId, notes: &str) -> bool {
		let Some(card) = self.card_mut(id) else {
			return false;
		};
		let lines: Vec<&str> = xutf::lines_str(notes, xutf::LineEnds::Lf)
			.map(|line| line.text())
			.collect();
		let lines = &lines[..lines.len() - line::trailing_blanks(&lines)];
		let indent = match line::common_indent(&card.body) {
			Some(tab) if tab.starts_with('\t') => tab.to_string(),
			_ => " ".repeat(card.column()),
		};
		let body: Vec<String> = lines
			.iter()
			.map(|line| {
				if line::is_blank(line) {
					String::new()
				} else {
					format!("{indent}{line}")
				}
			})
			.collect();
		if body == card.body {
			return false;
		}
		card.body = body;
		true
	}

	/// Checks or unchecks the `n`th subtask of a card; `false` when there
	/// is no such subtask.
	pub fn toggle_subtask(&mut self, id: CardId, n: usize) -> bool {
		let Some(card) = self.card_mut(id) else {
			return false;
		};
		let Some((i, line)) = line::tasks(&card.body).nth(n).map(|(i, item)| {
			let mark = if line::is_done(item.mark) { ' ' } else { 'x' };
			let start = item.prefix.len();
			let end = start + 1 + item.mark.map_or_default(char::len_utf8);
			let line = &card.body[i];
			(i, format!("{}[{mark}{}", &line[..start], &line[end..]))
		}) else {
			return false;
		};
		card.body[i] = line;
		true
	}

	/// Marks a card done or open. With a done lane, a card marked done moves
	/// to its top and a card reopened there moves to the top of the first
	/// other lane. Returns the card's new place.
	pub fn set_done(&mut self, id: CardId, done: bool) -> Option<(usize, usize)> {
		let (lane, i) = self.find(id)?;
		let target = match self.done_lane() {
			Some(d) if done && lane != d => Some(d),
			Some(d) if !done && lane == d => (0..self.lanes.len()).find(|&l| l != d),
			_ => None,
		};
		let Some(target) = target else {
			mark(&mut self.lanes[lane].cards[i], done);
			return Some((lane, i));
		};
		let mut card = self.lanes[lane].cards.remove(i);
		mark(&mut card, done);
		Some(self.place(target, 0, card))
	}

	/// Moves a card to `at` (counted without it) in a lane. Moving it into
	/// the done lane marks it done, out of it open. Returns its new place.
	pub fn move_card(&mut self, id: CardId, lane: usize, at: usize) -> Option<(usize, usize)> {
		let (from, i) = self.find(id)?;
		let lane = lane.min(self.lanes.len() - 1);
		let mut card = self.lanes[from].cards.remove(i);
		if lane != from {
			let done = self.done_lane();
			if done == Some(lane) {
				mark(&mut card, true);
			} else if done == Some(from) {
				mark(&mut card, false);
			}
		}
		Some(self.place(lane, at, card))
	}

	/// Removes a card, with its notes and the prose after it.
	pub fn remove_card(&mut self, id: CardId) -> Option<Card> {
		let (lane, i) = self.find(id)?;
		Some(self.lanes[lane].cards.remove(i))
	}

	/// Adds an empty lane at `at` (after the untitled lane, which stays
	/// first).
	pub fn insert_lane(&mut self, at: usize, title: &str) -> LaneId {
		let mut at = at.min(self.lanes.len());
		if at == 0 && self.lanes.first().is_some_and(|lane| lane.title.is_none()) {
			at = 1;
		}
		let gap = self.lane_gap();
		// A lane added last takes over the file's trailing blank lines.
		let outro = if at == self.lanes.len() {
			self.lanes.last_mut().map_or_default(|last| {
				let tail = line::trailing_blanks(&last.outro);
				set_trailing_blanks(&mut last.outro, gap);
				tail
			})
		} else {
			gap
		};
		if at == 0 {
			self.space_preamble();
		}
		let title = one_line(title).trim().to_string();
		let id = LaneId(self.id());
		let loose = self.lanes.iter().any(|lane| lane.loose);
		self.lanes.insert(at, Lane {
			id,
			heading: Some(heading(&title)),
			title: Some(title),
			complete: false,
			cards: Vec::new(),
			intro: Vec::new(),
			outro: vec![String::new(); outro],
			loose,
		});
		id
	}

	/// Retitles a lane; the untitled lane gains a heading. `false` when
	/// there is no such lane or the title is unchanged.
	pub fn rename_lane(&mut self, lane: usize, title: &str) -> bool {
		let title = one_line(title).trim().to_string();
		let Some(l) = self.lanes.get(lane) else {
			return false;
		};
		if l.heading.is_some() && l.title.as_deref() == Some(title.as_str()) {
			return false;
		}
		if l.heading.is_none() {
			self.space_preamble();
		}
		let l = &mut self.lanes[lane];
		l.heading = Some(heading(&title));
		l.title = Some(title);
		true
	}

	/// Moves a lane from one place to another, the untitled lane staying
	/// first; `false` when nothing moves.
	pub fn move_lane(&mut self, from: usize, to: usize) -> bool {
		let n = self.lanes.len();
		let untitled = self.lanes.first().is_some_and(|lane| lane.title.is_none());
		if from >= n || to >= n || from == to || untitled && (from == 0 || to == 0) {
			return false;
		}
		let last = self.lanes[n - 1].id;
		let lane = self.lanes.remove(from);
		self.lanes.insert(to, lane);
		// The last lane's trailing blank lines end the file (or lead into
		// the settings block): they stay at the end.
		if let Some(old) = self.lanes.iter().position(|lane| lane.id == last)
			&& old != n - 1
		{
			let tail = line::trailing_blanks(&self.lanes[old].outro);
			let gap = line::trailing_blanks(&self.lanes[n - 1].outro);
			set_trailing_blanks(&mut self.lanes[old].outro, gap);
			set_trailing_blanks(&mut self.lanes[n - 1].outro, tail);
		}
		true
	}

	/// Removes a lane with its cards.
	pub fn remove_lane(&mut self, lane: usize) -> Option<Lane> {
		if lane >= self.lanes.len() {
			return None;
		}
		let removed = self.lanes.remove(lane);
		if lane == self.lanes.len()
			&& let Some(last) = self.lanes.last_mut()
		{
			set_trailing_blanks(&mut last.outro, line::trailing_blanks(&removed.outro));
		}
		Some(removed)
	}

	/// Marks a titled lane complete (the done lane) or not with its
	/// `**Complete**` line; `false` when nothing changes.
	pub fn set_complete(&mut self, lane: usize, on: bool) -> bool {
		let Some(l) = self.lanes.get_mut(lane) else {
			return false;
		};
		if l.heading.is_none() || l.complete == on {
			return false;
		}
		if on {
			if l.intro.is_empty() {
				l.intro.push(String::new());
			}
			l.intro.push(COMPLETE.to_string());
		} else {
			l.intro.retain(|line| !line::is_complete(line));
		}
		l.complete = on;
		true
	}

	/// A card by id, to edit.
	fn card_mut(&mut self, id: CardId) -> Option<&mut Card> {
		let (lane, i) = self.find(id)?;
		Some(&mut self.lanes[lane].cards[i])
	}

	/// Puts a card at `at` (clamped) in a lane, spacing an empty lane's
	/// first card from the heading above it and the lane below.
	fn place(&mut self, lane: usize, at: usize, card: Card) -> (usize, usize) {
		if self.lanes[lane].cards.is_empty() {
			let after_text = match (self.lanes[lane].intro.last(), &self.lanes[lane].heading) {
				(Some(last), _) => !line::is_blank(last) && !line::is_complete(last),
				(None, Some(_)) => true,
				(None, None) => self
					.preamble
					.last()
					.is_some_and(|last| !line::is_blank(last)),
			};
			let below = lane + 1 < self.lanes.len() || !self.epilogue.is_empty();
			let l = &mut self.lanes[lane];
			if after_text {
				// Prefer a blank line the lane already has below over adding
				// one, so an empty lane's spacing is shared.
				if l.outro.len() > 1 && line::is_blank(&l.outro[0]) {
					l.outro.remove(0);
				}
				l.intro.push(String::new());
			}
			if below && l.outro.is_empty() {
				l.outro.push(String::new());
			}
		}
		let cards = &mut self.lanes[lane].cards;
		let at = at.min(cards.len());
		cards.insert(at, card);
		(lane, at)
	}

	/// The bullet a new card at `at` in a lane is written with: the card
	/// above's, else the lane's first, else the board's first, else `- `.
	fn bullet(&self, lane: usize, at: usize) -> String {
		let cards = &self.lanes[lane].cards;
		let near = cards.get(at.min(cards.len()).saturating_sub(1));
		let any = || self.lanes.iter().find_map(|lane| lane.cards.first());
		let mut prefix = near
			.or_else(any)
			.map_or_else(|| "- ".to_string(), |card| card.prefix.clone());
		if !prefix.ends_with([' ', '\t']) {
			prefix.push(' ');
		}
		prefix
	}

	/// The blank lines between a lane and the next heading: the first
	/// non-last lane's, else one.
	fn lane_gap(&self) -> usize {
		match self.lanes.split_last() {
			Some((_, [first, ..])) => line::trailing_blanks(&first.outro),
			_ => 1,
		}
	}

	/// Ends a preamble that is about to meet a heading with a blank line.
	fn space_preamble(&mut self) {
		if self
			.preamble
			.last()
			.is_some_and(|last| !line::is_blank(last))
		{
			self.preamble.push(String::new());
		}
	}

	/// A fresh id.
	const fn id(&mut self) -> u64 {
		let id = self.next;
		self.next += 1;
		id
	}
}

/// Marks a card done (`x`) or open (`' '`), keeping a mark that already
/// says so.
const fn mark(card: &mut Card, done: bool) {
	if card.done() != done {
		card.mark = Some(if done { 'x' } else { ' ' });
	}
}

/// A lane heading line.
fn heading(title: &str) -> String {
	if title.is_empty() {
		"##".to_string()
	} else {
		format!("## {title}")
	}
}

/// `text` on one line: line breaks become spaces.
fn one_line(text: &str) -> String {
	xutf::lines_str(text, xutf::LineEnds::Lf)
		.map(|line| line.text())
		.collect::<Vec<_>>()
		.join(" ")
}

/// Ends `lines` with exactly `n` blank lines.
fn set_trailing_blanks(lines: &mut Vec<String>, n: usize) {
	lines.truncate(lines.len() - line::trailing_blanks(lines));
	lines.resize(lines.len() + n, String::new());
}
