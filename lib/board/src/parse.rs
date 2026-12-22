//! Reading a board: one pass over the lines, sorting each into the preamble,
//! a lane's heading, intro or outro, a card's first line, body, or the prose
//! after it.

use std::mem;

use crate::{
	Board, Card, CardId, Lane, LaneId,
	line::{self, Fence, Item},
};

/// The column a lane's first card must start left of: at most three spaces
/// in.
const FIRST_CARD: usize = 4;

/// Reads `text` as a board.
pub fn parse(text: &str) -> Board {
	let breaks = text.matches('\n').count();
	let crlf = text.matches("\r\n").count() * 2 > breaks;
	let lines: Vec<&str> = match text.strip_suffix('\n').unwrap_or(text) {
		_ if text.is_empty() => Vec::new(),
		body => body
			.split('\n')
			.map(|line| line.strip_suffix('\r').unwrap_or(line))
			.collect(),
	};
	let start = frontmatter(&lines).map_or_default(|end| end + 1);
	let end = epilogue(&lines, start);
	let mut scan = Scan {
		preamble: lines[..start].iter().map(ToString::to_string).collect(),
		lanes:    Vec::new(),
		lane:     None,
		mode:     Mode::Preamble,
		fence:    None,
		next:     1,
	};
	for line in &lines[start..end] {
		scan.line(line);
	}
	scan.finish_lane();
	// A lane with fewer than two cards shows no spacing: it follows the
	// board's.
	let loose = scan
		.lanes
		.iter()
		.any(|(lane, spaced)| *spaced && lane.loose);
	let lanes = scan
		.lanes
		.into_iter()
		.map(|(lane, spaced)| if spaced { lane } else { Lane { loose, ..lane } })
		.collect();
	Board {
		lanes,
		preamble: scan.preamble,
		epilogue: lines[end..].iter().map(ToString::to_string).collect(),
		crlf,
		final_newline: text.is_empty() || text.ends_with('\n'),
		next: scan.next,
	}
}

/// The index of the line closing a leading YAML frontmatter.
fn frontmatter(lines: &[&str]) -> Option<usize> {
	if lines.first()?.trim_end() != "---" {
		return None;
	}
	lines
		.iter()
		.skip(1)
		.position(|line| matches!(line.trim_end(), "---" | "..."))
		.map(|i| i + 1)
}

/// Where a trailing Obsidian Kanban settings block (with the `***` above
/// it) starts; `lines.len()` without one.
fn epilogue(lines: &[&str], start: usize) -> usize {
	let end = lines.len() - line::trailing_blanks(lines);
	if end <= start + 1 || lines[end - 1].trim() != "%%" {
		return lines.len();
	}
	// Obsidian writes the settings as a fenced JSON block.
	let Some(settings) = (start..end - 1)
		.rev()
		.find(|&i| lines[i].trim() == "%% kanban:settings" && Fence::open(lines[i + 1]).is_some())
	else {
		return lines.len();
	};
	let above = settings - line::trailing_blanks(&lines[start..settings]);
	if above > start && line::thematic_break(lines[above - 1]) {
		above - 1
	} else {
		settings
	}
}

/// What the scan is reading.
enum Mode<'a> {
	/// Lines before the first card or lane heading.
	Preamble,
	/// Lines between a lane heading and its first card.
	Intro,
	/// A card's body; blank lines wait in `pending` until an indented line
	/// claims them for the body.
	Body {
		/// Blank lines not yet known to be the body's.
		pending: Vec<&'a str>,
		/// A fence opened inside the body.
		fence:   Option<Fence>,
	},
	/// Lines after a card's body, up to the next card or heading.
	Gap,
}

/// A lane being read.
struct Building {
	/// Its identity.
	id:      LaneId,
	/// The heading line, `None` for the untitled lane.
	heading: Option<String>,
	/// The heading's title.
	title:   Option<String>,
	/// Lines before the first card.
	intro:   Vec<String>,
	/// Its cards, each with the lines after its body.
	cards:   Vec<(Card, Vec<String>)>,
}

/// The scan's state.
struct Scan<'a> {
	/// Lines before the first lane.
	preamble: Vec<String>,
	/// The finished lanes, each with whether it had spacing to read.
	lanes:    Vec<(Lane, bool)>,
	/// The lane being read.
	lane:     Option<Building>,
	/// What the current line continues.
	mode:     Mode<'a>,
	/// A fence opened outside any card body.
	fence:    Option<Fence>,
	/// The next id.
	next:     u64,
}

impl<'a> Scan<'a> {
	/// Reads one line.
	fn line(&mut self, line: &'a str) {
		if let Some(fence) = self.fence {
			if fence.closes(line) {
				self.fence = None;
			}
			self.sink(line);
			return;
		}
		let card = self.card_start(line);
		if let Mode::Body { pending, fence } = &mut self.mode {
			let Some((last, gap)) = self.lane.as_mut().and_then(|lane| lane.cards.last_mut()) else {
				return;
			};
			if let Some(open) = *fence {
				last.body.extend(pending.drain(..).map(String::from));
				last.body.push(line.to_string());
				if open.closes(line::content(line)) {
					*fence = None;
				}
				return;
			}
			if card.is_none() && line::is_blank(line) {
				pending.push(line);
				return;
			}
			let lazy = pending.is_empty() && line::is_lazy(line);
			if card.is_none() && (line::is_indented(line) || lazy) {
				last.body.extend(pending.drain(..).map(String::from));
				last.body.push(line.to_string());
				*fence = Fence::open(line::content(line));
				return;
			}
			gap.extend(pending.drain(..).map(String::from));
			self.mode = Mode::Gap;
		}
		if let Some(title) = line::lane_heading(line) {
			self.finish_lane();
			let id = LaneId(self.id());
			self.lane = Some(Building {
				id,
				heading: Some(line.to_string()),
				title: Some(title.to_string()),
				intro: Vec::new(),
				cards: Vec::new(),
			});
			self.mode = Mode::Intro;
		} else if let Some(item) = card {
			self.start_card(item);
		} else {
			self.fence = Fence::open(line);
			self.sink(line);
		}
	}

	/// The card `line` starts, if any: a list item left of the previous
	/// card's content column (a task, before the first heading).
	fn card_start(&self, line: &'a str) -> Option<Item<'a>> {
		let item = line::item(line)?;
		let limit = match (&self.mode, &self.lane) {
			(Mode::Body { .. } | Mode::Gap, Some(lane)) => lane
				.cards
				.last()
				.map_or(FIRST_CARD, |(card, _)| card.column()),
			_ => FIRST_CARD,
		};
		let untitled = self.lane.as_ref().is_none_or(|lane| lane.heading.is_none());
		(item.indent < limit && (item.mark.is_some() || !untitled)).then_some(item)
	}

	/// Opens a card, in a new untitled lane before the first heading.
	fn start_card(&mut self, item: Item<'_>) {
		if self.lane.is_none() {
			let id = LaneId(self.id());
			self.lane =
				Some(Building { id, heading: None, title: None, intro: Vec::new(), cards: Vec::new() });
		}
		let id = CardId(self.id());
		let card = Card {
			id,
			text: item.text.to_string(),
			mark: item.mark,
			prefix: item.prefix.to_string(),
			body: Vec::new(),
			after: Vec::new(),
		};
		if let Some(lane) = &mut self.lane {
			lane.cards.push((card, Vec::new()));
		}
		self.mode = Mode::Body { pending: Vec::new(), fence: None };
	}

	/// Adds a line outside any card body where the scan is.
	fn sink(&mut self, line: &str) {
		let line = line.to_string();
		match (&self.mode, &mut self.lane) {
			(Mode::Preamble, _) | (_, None) => self.preamble.push(line),
			(Mode::Intro, Some(lane)) => lane.intro.push(line),
			(Mode::Body { .. } | Mode::Gap, Some(lane)) => match lane.cards.last_mut() {
				Some((_, gap)) => gap.push(line),
				None => lane.intro.push(line),
			},
		}
	}

	/// Ends the lane being read: the lines after each card become the prose
	/// that moves with it (spacing aside), the last card's the lane's outro.
	fn finish_lane(&mut self) {
		let Some(mut building) = self.lane.take() else {
			return;
		};
		if let Mode::Body { pending, .. } = mem::replace(&mut self.mode, Mode::Gap)
			&& let Some((_, gap)) = building.cards.last_mut()
		{
			gap.extend(pending.into_iter().map(String::from));
		}
		self.lanes.push(build(building));
	}

	/// A fresh id.
	const fn id(&mut self) -> u64 {
		let id = self.next;
		self.next += 1;
		id
	}
}

/// A finished lane, with whether it had spacing between cards to read.
fn build(building: Building) -> (Lane, bool) {
	let Building { id, heading, title, mut intro, cards: read } = building;
	// A lane without cards: its trailing blank lines separate it from the
	// next lane, like a last card's.
	let mut outro = if read.is_empty() {
		intro.split_off(intro.len() - line::trailing_blanks(&intro))
	} else {
		Vec::new()
	};
	let spaced = read.len() > 1;
	let last = read.len().saturating_sub(1);
	let mut loose = false;
	let mut cards = Vec::with_capacity(read.len());
	for (i, (mut card, mut gap)) in read.into_iter().enumerate() {
		if i == last {
			outro = gap;
		} else {
			let kept = gap.len() - line::trailing_blanks(&gap);
			loose |= kept < gap.len();
			gap.truncate(kept);
			card.after = gap;
		}
		cards.push(card);
	}
	let complete = heading.is_some() && intro.iter().any(|line| line::is_complete(line));
	(Lane { id, title, complete, cards, heading, intro, outro, loose }, spaced)
}
