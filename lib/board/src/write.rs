//! Writing a board back to Markdown.

use crate::{Board, Card, Lane};

/// The board's file text.
pub fn markdown(board: &Board) -> String {
	let mut out = Out {
		text:  String::with_capacity(estimate(board)),
		eol:   if board.crlf { "\r\n" } else { "\n" },
		lines: 0,
	};
	out.all(&board.preamble);
	for lane in &board.lanes {
		lane_lines(&mut out, lane);
	}
	out.all(&board.epilogue);
	if board.final_newline && out.lines > 0 {
		out.text.push_str(out.eol);
	}
	out.text
}

/// A lane's lines: heading, intro, cards and outro.
fn lane_lines(out: &mut Out, lane: &Lane) {
	if let Some(heading) = &lane.heading {
		out.line(heading);
	}
	out.all(&lane.intro);
	for (i, card) in lane.cards.iter().enumerate() {
		if i > 0 && lane.loose {
			out.line("");
		}
		card_lines(out, card);
	}
	out.all(&lane.outro);
}

/// A card's first line, body and the prose after it.
fn card_lines(out: &mut Out, card: &Card) {
	out.start();
	out.text.push_str(&card.prefix);
	if let Some(mark) = card.mark {
		out.text.push('[');
		out.text.push(mark);
		out.text.push(']');
		if !card.text.is_empty() {
			out.text.push(' ');
		}
	}
	out.text.push_str(&card.text);
	out.all(&card.body);
	out.all(&card.after);
}

/// Roughly the bytes the board writes.
fn estimate(board: &Board) -> usize {
	let lines = |lines: &[String]| lines.iter().map(|line| line.len() + 2).sum::<usize>();
	let cards = |lane: &Lane| {
		lane
			.cards
			.iter()
			.map(|card| {
				card.prefix.len() + card.text.len() + 6 + lines(&card.body) + lines(&card.after)
			})
			.sum::<usize>()
	};
	let lanes = board.lanes.iter().map(|lane| {
		lane
			.heading
			.as_ref()
			.map_or_default(|heading| heading.len() + 2)
			+ lines(&lane.intro)
			+ lines(&lane.outro)
			+ cards(lane)
	});
	lines(&board.preamble) + lines(&board.epilogue) + lanes.sum::<usize>()
}

/// Text being written, line by line.
struct Out {
	/// The text so far.
	text:  String,
	/// The line ending.
	eol:   &'static str,
	/// Lines started so far.
	lines: usize,
}

impl Out {
	/// Starts a line, ending the previous one.
	fn start(&mut self) {
		if self.lines > 0 {
			self.text.push_str(self.eol);
		}
		self.lines += 1;
	}

	/// Writes a whole line.
	fn line(&mut self, line: &str) {
		self.start();
		self.text.push_str(line);
	}

	/// Writes whole lines.
	fn all(&mut self, lines: &[String]) {
		for line in lines {
			self.line(line);
		}
	}
}
