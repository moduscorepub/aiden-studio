//! Whether a byte sits in a string or comment token, asked byte after byte.
//!
//! Bracket scans (matching, folding, closer indentation, expanding the
//! selection) ask it for thousands of bytes in a row. [`Quotes`] keeps the
//! line it last answered for (its bytes and number, for one text version)
//! and an index into that line's spans, so the next byte of the same line
//! costs a step through the spans instead of two line lookups and a scan
//! of them; a scan moving byte by byte, either way, walks each line's spans
//! once. A scan that counts lines itself tells it the line
//! ([`Quotes::get_on`]) and never has it looked up.

use std::cell::Cell;

use aiden_highlight::{Run, Token};
use aiden_textbuf::Rope;

/// The line a [`Quotes`] last answered for.
#[derive(Clone, Copy, Debug)]
struct Place {
	/// The text version and length it was found in.
	text:  (u64, usize),
	/// The line.
	line:  usize,
	/// Its first byte and the next line's (`usize::MAX` on the last line).
	bytes: (usize, usize),
	/// The index of the first span ending past the byte last asked about.
	span:  usize,
}

/// A string-or-comment test that remembers the line it last answered for
/// (see the module docs).
#[derive(Debug, Default)]
pub struct Quotes {
	/// The line last answered for.
	place: Cell<Option<Place>>,
}

impl Quotes {
	/// Whether byte `at` of `text` (version `version`) sits in a string or
	/// comment token, `spans` giving a line's highlight spans (`None`: not
	/// highlighted, so nothing is quoted).
	pub fn get<'a>(
		&self,
		text: &Rope,
		version: u64,
		at: usize,
		spans: impl FnOnce(usize) -> Option<&'a [Run]>,
	) -> bool {
		let key = (version, text.len());
		let place = match self.place.get() {
			Some(p) if p.text == key && p.bytes.0 <= at && at < p.bytes.1 => p,
			_ => {
				let line = text.byte_to_line(at);
				let next = if line + 1 < text.len_lines() {
					text.line_to_byte(line + 1)
				} else {
					usize::MAX
				};
				Place { text: key, line, bytes: (text.line_to_byte(line), next), span: 0 }
			},
		};
		self.answer(place, at, spans)
	}

	/// [`Self::get`] for byte `at` of line `line`, which starts at byte
	/// `start`: a scan that knows the line saves looking it up.
	pub fn get_on<'a>(
		&self,
		text: &Rope,
		version: u64,
		line: usize,
		start: usize,
		at: usize,
		spans: impl FnOnce(usize) -> Option<&'a [Run]>,
	) -> bool {
		let key = (version, text.len());
		let place = match self.place.get() {
			Some(p) if p.text == key && p.line == line => p,
			// The line's end unknown: [`Self::get`] looks the line up.
			_ => Place { text: key, line, bytes: (start, start), span: 0 },
		};
		self.answer(place, at, spans)
	}

	/// The answer for byte `at` on `place`'s line, which it then keeps.
	fn answer<'a>(
		&self,
		mut place: Place,
		at: usize,
		spans: impl FnOnce(usize) -> Option<&'a [Run]>,
	) -> bool {
		let quoted = spans(place.line).is_some_and(|runs| {
			let local = u32::try_from(at - place.bytes.0).unwrap_or(u32::MAX);
			quoted_in(runs, local, &mut place.span)
		});
		self.place.set(Some(place));
		quoted
	}
}

/// Whether line byte `local` sits in a string or comment span of `runs`
/// (in order, not overlapping), moving `span` from where the last call
/// left it to the first span ending past `local`.
fn quoted_in(runs: &[Run], local: u32, span: &mut usize) -> bool {
	let mut i = (*span).min(runs.len());
	while i < runs.len() && runs[i].1.end <= local {
		i += 1;
	}
	while i > 0 && runs[i - 1].1.end > local {
		i -= 1;
	}
	*span = i;
	runs
		.get(i)
		.is_some_and(|(t, r)| r.start <= local && Token::is_text(*t))
}

#[cfg(test)]
mod tests {
	use aiden_textbuf::Builder;

	use super::*;

	/// Whether `local` sits in a string or comment span of `runs`, by
	/// looking at every span.
	fn slow(runs: &[Run], local: u32) -> bool {
		runs
			.iter()
			.any(|(t, r)| Token::is_text(*t) && r.start <= local && local < r.end)
	}

	#[test]
	fn a_long_scan_either_way_answers_like_looking_at_every_span() {
		// Lines of code, a string and a trailing comment, with a gap
		// between spans; long enough for a 20 KB scan.
		let line = "let s = \"a{b\" + f(x); // c}";
		let runs: Vec<Run> = vec![
			(Token::Keyword, 0..3),
			(Token::Operator, 6..7),
			(Token::String, 8..13),
			(Token::Function, 16..17),
			(Token::Punctuation, 17..18),
			(Token::Comment, 22..27),
		];
		let mut b = Builder::new();
		let mut lines = 0;
		while lines * (line.len() + 1) < 24_000 {
			b.push(line);
			b.push("\n");
			lines += 1;
		}
		let text = b.finish();
		// Every other line unhighlighted.
		let spans = |l: usize| l.is_multiple_of(2).then_some(runs.as_slice());
		let slow_at = |at: usize| {
			let l = text.byte_to_line(at);
			spans(l).is_some_and(|r| slow(r, (at - text.line_to_byte(l)) as u32))
		};
		let quotes = Quotes::default();
		let forward: Vec<bool> = (0..text.len())
			.map(|at| quotes.get(&text, 1, at, spans))
			.collect();
		let expect: Vec<bool> = (0..text.len()).map(slow_at).collect();
		assert_eq!(forward, expect);
		assert!(expect.iter().any(|&q| q) && expect.iter().any(|&q| !q));
		let back: Vec<bool> = (0..text.len())
			.rev()
			.map(|at| quotes.get(&text, 1, at, spans))
			.collect();
		assert!(back.into_iter().rev().eq(expect.iter().copied()));
		// Told the line, the same answers, and a lookup after it still right.
		let told: Vec<bool> = (0..text.len())
			.map(|at| {
				let line = text.byte_to_line(at);
				quotes.get_on(&text, 1, line, text.line_to_byte(line), at, spans)
			})
			.collect();
		assert_eq!(told, expect);
		assert_eq!(quotes.get(&text, 1, 10, spans), slow_at(10));
		// Jumps, and a new version of the same length starts over.
		for at in [5, 20_000, 9, 23_000, 0, text.len()] {
			assert_eq!(quotes.get(&text, 2, at, spans), slow_at(at), "{at}");
		}
	}
}
