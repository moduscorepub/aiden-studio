//! The browser editor's incremental highlighter. It keeps exact parser
//! checkpoints even for offscreen rows, but caches spans around the viewport
//! only. A far jump paints provisionally while the exact pass catches up.

use std::{collections::BTreeMap, ops::Range, sync::Arc};

use parking_lot::Mutex;

use super::{Exact, Grammar, HighlightStream, Lang, Lines, Run, syntax::push_merged, web};

const CHECKPOINT: usize = 32;
const MARGIN: usize = 32;
const SPECULATE: usize = 256;

/// Incremental highlighting of an editable browser text.
pub struct Tracker {
	shared:  Arc<Shared>,
	shown:   BTreeMap<usize, (Vec<Run>, Exact)>,
	changed: Option<Range<usize>>,
}

struct Shared {
	state: Mutex<State>,
	wake:  Box<dyn Fn() + Send + Sync>,
}

struct State {
	grammar: Grammar,
	lang:    Resolution,
	text:    Arc<dyn Lines>,
	front:   Cursor,
	marks:   Vec<Cursor>,
	window:  Range<usize>,
	replay:  Option<Replay>,
	out:     Vec<Published>,
	row:     String,
	buf:     String,
	paused:  bool,
	queued:  bool,
}

#[derive(Clone)]
enum Resolution {
	Unloaded,
	Plain,
	Grammar(Lang),
}

impl Resolution {
	fn grammar(&self) -> Option<Lang> {
		match self {
			Self::Grammar(lang) => Some(lang.clone()),
			Self::Unloaded | Self::Plain => None,
		}
	}
}

#[derive(Clone)]
struct Cursor {
	line:   usize,
	parser: HighlightStream,
}

/// Painting rows already passed by the frontier, or guessing ahead of it.
struct Replay {
	cursor: Cursor,
	rows:   Range<usize>,
	exact:  Exact,
}

struct Published {
	line:  usize,
	runs:  Vec<Run>,
	exact: Exact,
}

impl Tracker {
	/// Starts highlighting the snapshot, waking the view for visible results.
	pub fn start(
		grammar: Grammar,
		text: Arc<dyn Lines>,
		wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		let shared = Arc::new(Shared {
			state: Mutex::new(State {
				grammar,
				lang: Resolution::Unloaded,
				text,
				front: Cursor::fresh(None, 0),
				marks: Vec::new(),
				window: 0..0,
				replay: None,
				out: Vec::new(),
				row: String::new(),
				buf: String::new(),
				paused: false,
				queued: false,
			}),
			wake:  Box::new(wake),
		});
		shared.schedule();
		Self { shared, shown: BTreeMap::new(), changed: None }
	}

	/// Replaces the snapshot. Parser state and colors before `at` survive.
	pub fn edit(&mut self, text: Arc<dyn Lines>, at: usize, _removed: usize, _inserted: usize) {
		self.invalidate(at);
		let mut state = self.shared.state.lock();
		state.text = text;
		state.out.retain(|p| p.line < at);
		if at < state.front.line {
			let kept = state.marks.partition_point(|c| c.line <= at);
			state.marks.truncate(kept);
			state.front = state.checkpoint(at);
		}
		let missing = self.missing(&state.window);
		state.plan(missing);
		drop(state);
		self.shared.schedule();
	}

	/// Asks for viewport rows. The capped line prefix is cached independent
	/// of horizontal scroll so only a new row band needs more work.
	pub fn want(&mut self, rows: Range<usize>, _cols: Option<usize>) {
		let mut state = self.shared.state.lock();
		let len = state.text.len();
		let start = rows.start.min(len);
		let end = rows.end.clamp(start, len);
		if start == end || (state.window.start <= start && end <= state.window.end) {
			return;
		}
		state.window = start.saturating_sub(MARGIN)..end.saturating_add(MARGIN).min(len);
		self.shown.retain(|line, _| state.window.contains(line));
		let missing = self.missing(&state.window);
		state.plan(missing);
		drop(state);
		self.shared.schedule();
	}

	/// Pulls spans published since the previous call; the affected rows.
	pub fn sync(&mut self) -> Option<Range<usize>> {
		let mut state = self.shared.state.lock();
		if state.paused {
			return None;
		}
		let mut changed = self.changed.take();
		let State { out, window, .. } = &mut *state;
		for Published { line, runs, exact } in out.drain(..) {
			if !window.contains(&line) {
				continue;
			}
			let slot = self.shown.entry(line).or_insert_with(|| {
				mark(&mut changed, line..line + 1);
				(Vec::new(), exact)
			});
			if slot.0 != runs || slot.1 != exact {
				mark(&mut changed, line..line + 1);
				*slot = (runs, exact);
			}
		}
		changed
	}

	/// The cached spans of `line`, if it was in the requested rows.
	pub fn spans(&self, line: usize) -> Option<(&[Run], Exact)> {
		self
			.shown
			.get(&line)
			.map(|(runs, exact)| (runs.as_slice(), *exact))
	}

	/// Immediately lexes a short edit if its start state and this frame's
	/// foreground slot are available. Otherwise the queued exact pass does it.
	pub fn lex_now(&mut self, line: usize, text: &str) -> bool {
		let mut state = self.shared.state.lock();
		if state.paused
			|| text.len() > 512
			|| state.front.line != line
			|| !state.front.parser.supported()
			|| !state.window.contains(&line)
			|| !web::claim_now()
		{
			return false;
		}
		let mut parser = state.front.parser.clone();
		if let Some(runs) = lex(&mut parser, text, &mut state.buf, true) {
			self.shown.insert(line, (runs, Exact::Exact));
		}
		true
	}

	/// Lines known exactly, of the text's lines.
	pub fn progress(&self) -> (usize, usize) {
		let state = self.shared.state.lock();
		let len = state.text.len();
		let known = if matches!(state.lang, Resolution::Plain) {
			len
		} else {
			state.front.line.min(len)
		};
		(known, len)
	}

	/// Switches grammars, discarding the previous parser and spans.
	pub fn set_grammar(&mut self, grammar: Grammar) {
		let mut state = self.shared.state.lock();
		if state.grammar == grammar {
			return;
		}
		state.grammar = grammar;
		state.lang = Resolution::Unloaded;
		state.front = Cursor::fresh(None, 0);
		state.marks.clear();
		state.replay = None;
		state.out.clear();
		drop(state);
		self.invalidate(0);
		self.shared.schedule();
	}

	/// Pauses work and publication while the view moves.
	pub fn pause(&mut self, on: bool) {
		let mut state = self.shared.state.lock();
		if state.paused == on {
			return;
		}
		state.paused = on;
		let published = !state.out.is_empty();
		drop(state);
		if !on {
			self.shared.schedule();
			if published {
				(self.shared.wake)();
			}
		}
	}

	fn invalidate(&mut self, from: usize) {
		if let Some((&last, _)) = self
			.shown
			.last_key_value()
			.filter(|(line, _)| **line >= from)
		{
			mark(&mut self.changed, from..last + 1);
			self.shown.retain(|&line, _| line < from);
		}
	}

	fn missing(&self, rows: &Range<usize>) -> Option<usize> {
		let mut line = rows.start;
		for (&at, (_, exact)) in self.shown.range(rows.clone()) {
			if at != line || *exact != Exact::Exact {
				break;
			}
			line += 1;
		}
		(line < rows.end).then_some(line)
	}
}

impl Shared {
	fn schedule(self: &Arc<Self>) {
		let mut state = self.state.lock();
		if state.queued || !state.has_work() {
			return;
		}
		state.queued = true;
		drop(state);
		let weak = Arc::downgrade(self);
		web::schedule(move || weak.upgrade().is_some_and(|shared| shared.step()));
	}

	fn step(&self) -> bool {
		let mut state = self.state.lock();
		let before = state.out.len();
		if !state.paused {
			state.step();
		}
		let more = state.has_work();
		state.queued = more;
		let published = state.out.len() > before;
		drop(state);
		if published {
			(self.wake)();
		}
		more
	}
}

impl State {
	fn has_work(&self) -> bool {
		!self.paused
			&& match self.lang {
				Resolution::Unloaded => !self.text.is_empty(),
				Resolution::Plain => false,
				Resolution::Grammar(_) => self.replay.is_some() || self.front.line < self.text.len(),
			}
	}

	fn checkpoint(&self, line: usize) -> Cursor {
		let i = self.marks.partition_point(|c| c.line <= line);
		self.marks[..i]
			.last()
			.cloned()
			.unwrap_or_else(|| Cursor::fresh(self.lang.grammar(), 0))
	}

	fn plan(&mut self, missing: Option<usize>) {
		self.replay = None;
		let (Some(start), Some(lang)) = (missing, self.lang.grammar()) else {
			return;
		};
		let end = self.window.end.min(self.text.len());
		if start >= end {
			return;
		}
		self.replay = if start < self.front.line {
			Some(Replay {
				cursor: self.checkpoint(start),
				rows:   start..end.min(self.front.line),
				exact:  Exact::Exact,
			})
		} else if start - self.front.line > SPECULATE {
			Some(Replay {
				cursor: Cursor::fresh(Some(lang), start.saturating_sub(MARGIN)),
				rows:   start..end,
				exact:  Exact::Speculative,
			})
		} else {
			None
		};
	}

	fn step(&mut self) {
		if matches!(self.lang, Resolution::Unloaded) {
			let Some(lang) = self.grammar.resolve_in(&super::syntax::current()) else {
				self.lang = Resolution::Plain;
				return;
			};
			self.front = Cursor::fresh(Some(lang.clone()), 0);
			self.lang = Resolution::Grammar(lang);
			self.plan((!self.window.is_empty()).then_some(self.window.start));
		}
		let (cursor, rows, exact) = if let Some(replay) = &mut self.replay {
			(&mut replay.cursor, &replay.rows, replay.exact)
		} else if self.front.line < self.text.len() {
			let at = self.front.line;
			if at > 0 && at.is_multiple_of(CHECKPOINT) && self.marks.last().is_none_or(|c| c.line < at)
			{
				self.marks.push(self.front.clone());
			}
			(&mut self.front, &self.window, Exact::Exact)
		} else {
			return;
		};
		let line = cursor.line;
		self.text.line(line, &mut self.row);
		if let Some(runs) = lex(&mut cursor.parser, &self.row, &mut self.buf, rows.contains(&line)) {
			self.out.push(Published { line, runs, exact });
		}
		cursor.line += 1;
		if self
			.replay
			.as_ref()
			.is_some_and(|r| r.cursor.line == r.rows.end)
		{
			self.replay = None;
		}
	}
}

impl Cursor {
	fn fresh(lang: Option<Lang>, line: usize) -> Self {
		Self { line, parser: HighlightStream::new(lang) }
	}
}

fn mark(changed: &mut Option<Range<usize>>, rows: Range<usize>) {
	if let Some(changed) = changed {
		changed.start = changed.start.min(rows.start);
		changed.end = changed.end.max(rows.end);
	} else {
		*changed = Some(rows);
	}
}

fn lex(
	parser: &mut HighlightStream,
	line: &str,
	buf: &mut String,
	paint: bool,
) -> Option<Vec<Run>> {
	buf.clear();
	buf.push_str(web::line_prefix(line));
	buf.push('\n');
	if !paint {
		parser.scan(buf, None);
		return None;
	}
	let mut runs = Vec::new();
	parser.scan(
		buf,
		Some(&mut |token, range| {
			let narrow = |n| u32::try_from(n).expect("highlight lines are capped");
			push_merged(&mut runs, token, narrow(range.start)..narrow(range.end));
		}),
	);
	Some(runs)
}

#[cfg(test)]
mod tests {
	use wasm_bindgen_test::wasm_bindgen_test;

	use super::*;
	use crate::Token;

	struct Text([&'static str; 3]);

	impl Lines for Text {
		fn len(&self) -> usize {
			self.0.len()
		}

		fn line(&self, i: usize, out: &mut String) {
			out.clear();
			out.push_str(self.0[i]);
		}
	}

	#[wasm_bindgen_test]
	fn editing_a_multiline_opener_reparses_following_rows() {
		let row = "let café = \"🦀\";";
		let old = Arc::new(Text(["/* open", row, "tail"]));
		let new = Arc::new(Text(["let a = 1;", row, "tail"]));
		let mut tracker = Tracker::start(Grammar::Name(String::from("rust")), old, || {});
		tracker.want(0..3, None);
		web::drain();
		tracker.sync().expect("initial visible runs");
		assert_eq!(
			tracker.spans(1).unwrap().0[0],
			(Token::Comment, 0..u32::try_from(row.len()).unwrap())
		);

		tracker.edit(new, 0, 1, 1);
		web::drain();
		assert!(tracker.sync().unwrap().contains(&1));
		let (runs, exact) = tracker.spans(1).unwrap();
		assert_eq!(exact, Exact::Exact);
		assert_eq!(runs[0], (Token::Keyword, 0..3));
		let emoji = u32::try_from(row.find('🦀').unwrap()).unwrap();
		assert!(
			runs
				.iter()
				.any(|(token, r)| *token == Token::String && r.contains(&emoji))
		);
	}
}
