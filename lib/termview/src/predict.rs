//! Predictive local echo for panes whose program is far away (mosh-style).
//!
//! On a slow link every keystroke waits a round trip before its echo
//! shows. The [`Predictor`] guesses what the echo will be — a printable
//! character appears at the cursor, backspace erases the one before it, ←
//! and → move the cursor — and the grid draws the guess at once, underlined
//! while the link is slow. When the real screen catches up each guess is
//! judged: one that came true is dropped
//! (the screen now shows it anyway), one that did not throws every guess
//! away at once, so a wrong guess never outlives the echo that disproves
//! it by more than the patience below.
//!
//! # Rules
//!
//! These follow mosh's `PredictionEngine` (`src/frontend/terminaloverlay.cc`
//! and `terminaloverlay.h` in mobile-shell/mosh, "adaptive" display
//! preference), with its constants:
//!
//! - **When to show.** Guesses show while the smoothed RTT is above
//!   [`SRTT_TRIGGER_HIGH`] (30 ms) and stop once it drops to
//!   [`SRTT_TRIGGER_LOW`] (20 ms) with nothing pending (hysteresis). They are
//!   underlined ("flagged") above [`FLAG_TRIGGER_HIGH`] (80 ms) until the RTT
//!   falls to [`FLAG_TRIGGER_LOW`] (50 ms).
//! - **Glitches.** A guess still unconfirmed after [`GLITCH_THRESHOLD`] (250
//!   ms) shows guesses even on a fast link; one unconfirmed after
//!   [`GLITCH_FLAG_THRESHOLD`] (5 s) also flags them. Each guess confirmed
//!   quickly (at most one per [`GLITCH_REPAIR_MININTERVAL`], 150 ms) repairs
//!   the trigger by one; [`GLITCH_REPAIR_COUNT`] (10) repairs cure it.
//! - **Epochs.** Guesses belong to an epoch; one shows only once some guess of
//!   its epoch came true (until then it is *tentative*). Anything the predictor
//!   cannot model — ↵, a control character, an escape sequence, a paste, a
//!   character that is not narrow, typing in the last column — starts a new
//!   epoch. The first epoch starts tentative too, so after ↵ nothing typed
//!   shows until the program echoes it: a password prompt (echo off) never
//!   shows a guessed character.
//! - **Mispredictions.** A wrong confirmed guess (or a wrong cursor) discards
//!   every guess and starts a new, tentative epoch; a wrong tentative guess
//!   discards its epoch and later ones.
//! - **Resets.** A resize discards every guess.
//!
//! Aiden's additions: like mosh, guesses are made whatever the program — a
//! shell at its prompt, a running command, a full-screen program in the
//! alternate screen; keys a program does not echo (vim's `j` or `dd`) never
//! confirm an epoch, so their guesses never show. Guesses are only made on
//! the live screen (never while scrolled back) and only for ASCII (mosh's
//! "width 1" test without a width table). They go at the real cursor, shown
//! or hidden: a program drawing its own cursor (omp's input box) keeps the
//! hidden one where typing goes, and one that parks it elsewhere never
//! echoes there, so its guesses never show. A guessed cursor never shows
//! while the program hides its own.
//!
//! Since any program may be reading, a guess confirms its epoch only when
//! nothing but an echo explains the screen: the real cursor moved past its
//! cell, as typing moves it (or stays in the last column, its wrap
//! pending), and the character did not sit just right of the cell (a
//! deletion, vim's `x`, pulls it in too); a guessed `*` never confirms,
//! since password prompts that show typing draw one for every character.
//! And once the program moves the cursor off the rows typing reached, or
//! those rows take other lines ([`Screen::line_generation`]: the screen
//! scrolled, a full-screen program redrew), what was guessed of the line
//! no longer holds: guesses wait for an echo again, so input a program then
//! reads without echo (a password asked on a new line) never shows.
//!
//! Guesses cover only the typed characters and the cursor: where mosh also
//! shifts the rest of the line (right on a keystroke, left on backspace),
//! Aiden leaves it to the program,
//! because shells draw their own text after the cursor — suggestions from
//! history, a right prompt — that no guess can foresee and that must never
//! count as a misprediction. Nor do guesses ever reach into the prompt: ⌫
//! and ← stop at the start of the input, which a shell at its prompt
//! reports with `OSC 133;B` ([`Screen::input_start`]); without that mark (a
//! running program), at the leftmost cell the real cursor sat at when a key
//! was typed on this line (a line editor's cursor never leaves its input).
//! A line editor ignores ⌫ there, so a guessed erasure past it would show
//! the prompt gone until the echo proved it wrong. ⌫ at the start of a row
//! whose input began on an earlier one erases the previous row's last cell,
//! as line editors do.
//!
//! A typed character is drawn over whatever its cell shows until the echo
//! arrives; an erased cell the program redraws
//! with the line's rest is taken as it comes. Mosh judges a guess once the
//! server acknowledged the keystroke's frame; Aiden's link has no such
//! acknowledgement, so a guess that came true is taken as soon as the
//! screen shows it — once its cell changed since the keystroke, text or
//! look, since a suggestion may already show the very character, dim — and
//! one that did not is judged wrong once the echo is
//! overdue: [`patience`] after its keystroke (twice the RTT plus
//! [`SLACK_MS`], which equals the glitch threshold so a slow server still
//! trips the glitch trigger before its guesses are judged).
//!
//! # Example
//!
//! ```ignore
//! predictor.set_echo(Some(Echo { srtt: 120.0 }));
//! predictor.key(Stroke::Char('l'), term.screen(), ui.now); // before writing it
//! // … output arrives …
//! predictor.cull(term.screen(), ui.now);
//! let runs = predictor.overlay(row, screen.runs(row));
//! let caret = predictor.cursor().or(screen.cursor());
//! ```

use aiden_term::{Run, Screen, Underline};

/// Smoothed RTT (ms) above which guesses show.
pub const SRTT_TRIGGER_HIGH: f64 = 30.0;
/// Smoothed RTT (ms) at or below which guesses stop showing (once none is
/// pending).
pub const SRTT_TRIGGER_LOW: f64 = 20.0;
/// Smoothed RTT (ms) above which shown guesses are underlined.
pub const FLAG_TRIGGER_HIGH: f64 = 80.0;
/// Smoothed RTT (ms) at or below which guesses are no longer underlined.
pub const FLAG_TRIGGER_LOW: f64 = 50.0;
/// A guess unconfirmed this long (ms) is a glitch: guesses show.
pub const GLITCH_THRESHOLD: f64 = 250.0;
/// Quick confirmations that cure the glitch trigger.
pub const GLITCH_REPAIR_COUNT: u32 = 10;
/// Least time (ms) between two confirmations that repair the trigger.
pub const GLITCH_REPAIR_MININTERVAL: f64 = 150.0;
/// A guess unconfirmed this long (ms) also underlines guesses.
pub const GLITCH_FLAG_THRESHOLD: f64 = 5000.0;
/// Slack (ms) on top of two round trips before an echo is overdue.
pub const SLACK_MS: f64 = GLITCH_THRESHOLD;

/// What password prompts that show typing draw for every character
/// (pinentry, sudo's `pwfeedback`): a guessed one looks just like its
/// echo, so it never confirms an epoch.
const MASK: &str = "*";

/// How long (ms) after a keystroke its echo is overdue on a link with
/// smoothed RTT `srtt` (Aiden's stand-in for mosh's frame acknowledgement).
pub fn patience(srtt: f64) -> f64 {
	srtt.max(0.0) * 2.0 + SLACK_MS
}

/// What the host knows about a pane whose program is far away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Echo {
	/// Smoothed round-trip time to the program (ms).
	pub srtt: f64,
}

/// A keystroke as the predictor models it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
	/// A typed character.
	Char(char),
	/// ⌫ (DEL).
	Backspace,
	/// ←.
	Left,
	/// →.
	Right,
	/// ↵.
	Enter,
	/// Anything else sent to the program (control keys, pastes, chords).
	Other,
}

/// How a guess compares with the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
	/// Not judged yet.
	Pending,
	/// It came true and it was news: its epoch is confirmed.
	Correct,
	/// It came true but proves nothing (it matched before, or it guessed a
	/// blank or an unknown cell).
	NoCredit,
	/// It did not come true in time.
	Wrong,
}

/// A guess of one cell.
#[derive(Clone, Debug)]
struct CellGuess {
	/// Screen row.
	row:      u16,
	/// Screen column.
	col:      u16,
	/// What the cell will hold (a one-column run at `col`): a typed
	/// character, or a blank where one was erased.
	guess:    Run,
	/// What the cell showed (text and look) when each keystroke touched it.
	original: Vec<Run>,
	/// The guessed character showed just right of the cell when it was
	/// guessed: a deletion pulling the line left shows it in the cell too.
	pulled:   bool,
	/// Its epoch.
	epoch:    u64,
	/// When it was first made (ms).
	made:     f64,
	/// When the last keystroke touching it was sent (ms).
	sent:     f64,
}

/// A guess of the cursor.
#[derive(Clone, Copy, Debug)]
struct CursorGuess {
	/// Screen row.
	row:   u16,
	/// Screen column.
	col:   u16,
	/// Its epoch.
	epoch: u64,
	/// When the last keystroke moving it was sent (ms).
	sent:  f64,
}

/// The rows typing reached on its line (see [`Predictor::line`]).
#[derive(Clone, Copy, Debug)]
struct Reach {
	/// [`Screen::line_generation`] when they were reached: once it moved,
	/// the rows hold other lines.
	generation: u64,
	/// The first row.
	top:        u16,
	/// The last row.
	bottom:     u16,
}

/// Mosh-style predictive local echo for one grid (see the module docs).
#[derive(Clone, Debug)]
pub struct Predictor {
	/// The link, `None` for a local program (never predicts).
	echo:      Option<Echo>,
	/// Cell guesses, at most one per cell.
	cells:     Vec<CellGuess>,
	/// Cursor guesses, oldest first (one per epoch).
	cursors:   Vec<CursorGuess>,
	/// The epoch new guesses join.
	epoch:     u64,
	/// The newest epoch a guess of which came true.
	confirmed: u64,
	/// The RTT is high enough to show guesses.
	srtt_on:   bool,
	/// Shown guesses are underlined.
	flagging:  bool,
	/// Glitch trigger (see the module docs).
	glitch:    u32,
	/// When a quick confirmation last repaired the glitch trigger (ms).
	repaired:  f64,
	/// The screen's size when last seen.
	size:      (u16, u16),
	/// The leftmost cell (row, column) the real cursor sat at when a key was
	/// typed since the line started: the input reaches at least that far
	/// left (the bound of ⌫ and ← without an `OSC 133;B` mark).
	floor:     Option<(u16, u16)>,
	/// The rows the line reached since it started: where the real cursor
	/// sat at a keystroke or a guess moved it. The real cursor anywhere
	/// else, or those rows scrolled, was the program's doing, not the
	/// typing's.
	line:      Option<Reach>,
	/// The program showed its cursor when last judged.
	caret:     bool,
}

impl Default for Predictor {
	fn default() -> Self {
		Self {
			echo:      None,
			cells:     Vec::new(),
			cursors:   Vec::new(),
			epoch:     1,
			confirmed: 0,
			srtt_on:   false,
			flagging:  false,
			glitch:    0,
			repaired:  f64::NEG_INFINITY,
			size:      (0, 0),
			floor:     None,
			line:      None,
			caret:     true,
		}
	}
}

impl Predictor {
	/// Sets the link (`None`: the program is local; every guess goes).
	pub fn set_echo(&mut self, echo: Option<Echo>) {
		if echo.is_none() && self.echo.is_some() {
			self.reset();
		}
		self.echo = echo;
	}

	/// Whether guesses may be made on `screen` now: far away, on the live
	/// screen (main or alternate, whatever runs).
	const fn armed(&self, screen: &Screen) -> bool {
		self.echo.is_some() && screen.display_offset() == 0
	}

	/// Whether any guess is outstanding (the grid keeps ticking to judge
	/// it).
	pub const fn pending(&self) -> bool {
		!self.cells.is_empty() || !self.cursors.is_empty()
	}

	/// Whether guesses are drawn at all (RTT or glitch trigger).
	const fn showing(&self) -> bool {
		self.srtt_on || self.glitch > 0
	}

	/// Drops every guess and starts a tentative epoch (mosh `reset`).
	fn reset(&mut self) {
		self.cells.clear();
		self.cursors.clear();
		self.new_line();
	}

	/// Forgets what the typing learned of its line: a new one starts, and
	/// guesses on it wait for an echo.
	const fn new_line(&mut self) {
		self.tentative();
		self.floor = None;
		self.line = None;
	}

	/// Widens the line's rows to take row `row` of `screen`.
	fn reach(&mut self, screen: &Screen, row: u16) {
		let generation = screen.line_generation();
		self.line = Some(match self.line {
			Some(line) if line.generation == generation => {
				Reach { top: line.top.min(row), bottom: line.bottom.max(row), ..line }
			},
			_ => Reach { generation, top: row, bottom: row },
		});
	}

	/// Whether the real cursor on `screen` is still on the line typing
	/// reached (or typing reached none yet).
	fn on_line(&self, screen: &Screen) -> bool {
		self.line.is_none_or(|line| {
			line.generation == screen.line_generation()
				&& screen
					.cursor_cell()
					.is_some_and(|(row, _)| (line.top..=line.bottom).contains(&row))
		})
	}

	/// The leftmost cell of the input on `screen`, and whether the shell
	/// reported it (`OSC 133;B`) rather than the predictor learning it
	/// (see [`Self::floor`]).
	fn input_start(&self, screen: &Screen) -> (Option<(u16, u16)>, bool) {
		match screen.input_start() {
			Some(at) => (Some(at), true),
			None => (self.floor, false),
		}
	}

	/// The cell before the guessed cursor at (`row`, `col`) on a `cols` wide
	/// screen when it still holds input: on the same row, or the previous
	/// row's last when the input began on an earlier row. `None` (and, when
	/// the bound was only learned, later guesses wait for an echo) at the
	/// start of the input.
	fn step_back(&mut self, screen: &Screen, row: u16, col: u16) -> Option<(u16, u16)> {
		let (start, reported) = self.input_start(screen);
		match start {
			Some(start) if start < (row, col) => Some(if col > 0 {
				(row, col - 1)
			} else {
				(row - 1, screen.cols() - 1)
			}),
			_ => {
				if !reported {
					// The input may reach further left than learned.
					self.tentative();
				}
				None
			},
		}
	}

	/// Guesses made from now on start tentative (mosh `become_tentative`).
	const fn tentative(&mut self) {
		self.epoch += 1;
	}

	/// Drops the guesses of epoch `epoch` and later; the cursor guess
	/// restarts from the real cursor (mosh `kill_epoch`).
	fn kill_epoch(&mut self, epoch: u64, screen: &Screen, now: f64) {
		self.cells.retain(|c| c.epoch < epoch);
		self.cursors.retain(|c| c.epoch < epoch);
		if let Some((row, col)) = screen.cursor_cell() {
			self
				.cursors
				.push(CursorGuess { row, col, epoch: self.epoch, sent: now });
		}
	}

	/// Takes keystroke `stroke`, about to be sent to the program showing
	/// `screen`, at time `now` (ms), and guesses its echo.
	pub fn key(&mut self, stroke: Stroke, screen: &Screen, now: f64) {
		if !self.armed(screen) {
			self.reset();
			return;
		}
		self.cull(screen, now);
		// Shown or hidden: a program drawing its own cursor (omp's input
		// box) keeps the real one, hidden, where typing goes.
		if let Some(at) = screen.cursor_cell() {
			self.floor = Some(self.floor.map_or(at, |floor| floor.min(at)));
			self.reach(screen, at.0);
		}
		self.guess_stroke(stroke, screen, now);
		if let Some(last) = self.cursors.last() {
			self.reach(screen, last.row);
		}
	}

	/// Guesses the echo of keystroke `stroke`, sent at `now` (ms) to the
	/// program showing `screen`.
	fn guess_stroke(&mut self, stroke: Stroke, screen: &Screen, now: f64) {
		match stroke {
			Stroke::Char(ch) if ch.is_ascii_graphic() || ch == ' ' => self.insert(ch, screen, now),
			Stroke::Backspace => self.backspace(screen, now),
			Stroke::Left => {
				let Some(at) = self.cursor_guess(screen, now) else {
					return;
				};
				let CursorGuess { row, col, .. } = self.cursors[at];
				if col > 0
					&& let Some((row, col)) = self.step_back(screen, row, col)
				{
					let cursor = &mut self.cursors[at];
					(cursor.row, cursor.col, cursor.sent) = (row, col, now);
				}
			},
			Stroke::Right => {
				let cols = screen.cols();
				let Some(at) = self.cursor_guess(screen, now) else {
					return;
				};
				let cursor = &mut self.cursors[at];
				if cursor.col + 1 < cols {
					cursor.col += 1;
					cursor.sent = now;
				}
			},
			Stroke::Enter => {
				// The line goes on to the next row (typing ahead lands there)
				// but its input starts afresh.
				self.tentative();
				self.floor = None;
				self.newline(screen, now);
			},
			Stroke::Char(_) => self.tentative(),
			// Anything (↑, ^U, ^L, ^C) may redraw the line or start a new one.
			Stroke::Other => self.new_line(),
		}
	}

	/// The index of the newest cursor guess, made from the real cursor (or
	/// the last guess) when there is none in the current epoch (mosh
	/// `init_cursor`). The real cursor counts shown or hidden: programs
	/// hide it while they redraw or draw their own over it, and a keystroke
	/// then is still typed at it.
	fn cursor_guess(&mut self, screen: &Screen, now: f64) -> Option<usize> {
		let epoch = self.epoch;
		let (row, col) = match self.cursors.last() {
			Some(last) if last.epoch == epoch => return Some(self.cursors.len() - 1),
			Some(last) => (last.row, last.col),
			None => screen.cursor_cell()?,
		};
		self
			.cursors
			.push(CursorGuess { row, col, epoch, sent: now });
		Some(self.cursors.len() - 1)
	}

	/// Guesses `guess` for cell (`row`, `col`), afresh for this keystroke:
	/// it joins the current epoch and remembers what the screen shows there.
	fn guess(&mut self, row: u16, col: u16, guess: Run, actual: &Cells, now: f64) {
		let epoch = self.epoch;
		let original = actual.seen(col);
		let pulled = actual.text(col.saturating_add(1)) == guess.text;
		if let Some(cell) = self.cells.iter_mut().find(|c| c.row == row && c.col == col) {
			cell.guess = guess;
			cell.pulled = pulled;
			cell.epoch = epoch;
			cell.sent = now;
			cell.original.push(original);
		} else {
			self.cells.push(CellGuess {
				row,
				col,
				guess,
				original: vec![original],
				pulled,
				epoch,
				made: now,
				sent: now,
			});
		}
	}

	/// What cell (`row`, `col`) will show as far as guesses go: the guess
	/// there, else the screen.
	fn expected(&self, row: u16, col: u16, actual: &Cells) -> Run {
		self
			.cells
			.iter()
			.find(|c| c.row == row && c.col == col)
			.map_or_else(|| actual.run(col), |c| c.guess.clone())
	}

	/// A printable character at the cursor, drawn over its cell. What
	/// follows it on the line is the program's to redraw (see the module
	/// docs).
	fn insert(&mut self, ch: char, screen: &Screen, now: f64) {
		let cols = screen.cols();
		let Some(at) = self.cursor_guess(screen, now) else {
			return;
		};
		let CursorGuess { row, col, .. } = self.cursors[at];
		if row >= screen.rows() || col >= cols {
			self.tentative();
			return;
		}
		if col + 1 >= cols {
			// The last column is tricky: shells put the character there,
			// editors show a wrap mark.
			self.tentative();
		}
		let actual = Cells::of(screen, row);
		// The character takes the look of the one to its left.
		let mut run = if col > 0 {
			self.expected(row, col - 1, &actual)
		} else {
			actual.run(col)
		};
		run.text = ch.to_string();
		run.col = col;
		run.selected = false;
		self.guess(row, col, run, &actual, now);
		let cursor = &mut self.cursors[at];
		cursor.sent = now;
		if col + 1 < cols {
			cursor.col += 1;
		} else {
			self.newline(screen, now);
		}
	}

	/// ⌫ at the cursor: the cursor steps back and the character there is
	/// guessed gone (a blank drawn over it), never past the start of the
	/// input. What follows it on the line is the program's to redraw.
	fn backspace(&mut self, screen: &Screen, now: f64) {
		let Some(at) = self.cursor_guess(screen, now) else {
			return;
		};
		let CursorGuess { row, col, .. } = self.cursors[at];
		let Some((row, col)) = self.step_back(screen, row, col) else {
			return;
		};
		let cursor = &mut self.cursors[at];
		(cursor.row, cursor.col, cursor.sent) = (row, col, now);
		if row >= screen.rows() {
			return;
		}
		let actual = Cells::of(screen, row);
		self.guess(row, col, blank(col), &actual, now);
	}

	/// ↵ (or a wrap): the cursor to the start of the next row. Scrolling at
	/// the bottom row is not guessed.
	fn newline(&mut self, screen: &Screen, now: f64) {
		let rows = screen.rows();
		let Some(at) = self.cursor_guess(screen, now) else {
			return;
		};
		let cursor = &mut self.cursors[at];
		cursor.sent = now;
		if cursor.row + 1 < rows {
			cursor.col = 0;
			cursor.row += 1;
		} else {
			self.cursors.remove(at);
		}
	}

	/// Judges the guesses against `screen` at `now` (ms), after output or
	/// on a frame; true when what shows may have changed.
	pub fn cull(&mut self, screen: &Screen, now: f64) -> bool {
		let _span = tracing::trace_span!("prediction_update").entered();
		let Some(echo) = self.echo else {
			return false;
		};
		let before = (
			self.srtt_on,
			self.flagging,
			self.glitch > 0,
			self.cells.len(),
			self.cursors.len(),
			self.confirmed,
		);
		let size = (screen.cols(), screen.rows());
		// After a resize the learned line is in the old size's coordinates
		// (and a shell redraws its prompt). Scrolled back, or the program
		// moved the cursor off the line typing reached (output, a question
		// on a new line, the line scrolled away under it), the guesses are
		// stale and what comes next may not echo (a password).
		if size != self.size || !self.armed(screen) || !self.on_line(screen) {
			self.size = size;
			self.reset();
		}
		self.caret = screen.cursor().is_some();
		if echo.srtt > SRTT_TRIGGER_HIGH {
			self.srtt_on = true;
		} else if self.srtt_on && echo.srtt <= SRTT_TRIGGER_LOW && !self.pending() {
			self.srtt_on = false;
		}
		if echo.srtt > FLAG_TRIGGER_HIGH {
			self.flagging = true;
		} else if echo.srtt <= FLAG_TRIGGER_LOW {
			self.flagging = false;
		}
		if self.glitch > GLITCH_REPAIR_COUNT {
			self.flagging = true;
		}
		let patience = patience(echo.srtt);
		let cursor = screen.cursor_cell();
		let wrap = screen.wrap_pending();
		let mut rows: Vec<(u16, Cells)> = Vec::new();
		let mut i = 0;
		while i < self.cells.len() {
			let row = self.cells[i].row;
			let at = if let Some(at) = rows.iter().position(|(r, _)| *r == row) {
				at
			} else {
				rows.push((row, Cells::of(screen, row)));
				rows.len() - 1
			};
			let actual = &rows[at].1;
			let cell = &self.cells[i];
			match judge_cell(cell, actual, (cursor, wrap), size, now - cell.sent >= patience) {
				Verdict::Wrong => {
					if cell.epoch > self.confirmed {
						let epoch = cell.epoch;
						self.kill_epoch(epoch, screen, now);
						i = 0;
					} else {
						self.reset();
						break;
					}
				},
				verdict @ (Verdict::Correct | Verdict::NoCredit) => {
					if verdict == Verdict::Correct {
						self.confirmed = self.confirmed.max(cell.epoch);
						if now - cell.made < GLITCH_THRESHOLD
							&& self.glitch > 0
							&& now - GLITCH_REPAIR_MININTERVAL >= self.repaired
						{
							self.glitch -= 1;
							self.repaired = now;
						}
					}
					self.cells.swap_remove(i);
				},
				Verdict::Pending => {
					let age = now - cell.made;
					if age >= GLITCH_FLAG_THRESHOLD {
						self.glitch = GLITCH_REPAIR_COUNT * 2;
					} else if age >= GLITCH_THRESHOLD && self.glitch < GLITCH_REPAIR_COUNT {
						self.glitch = GLITCH_REPAIR_COUNT;
					}
					i += 1;
				},
			}
		}
		// A newer guess the cursor reached outdates older ones (an epoch
		// begun mid-line, as at a wrap, leaves its predecessor's behind).
		if let Some(newest) = self
			.cursors
			.iter()
			.rposition(|c| judge_cursor(c, cursor, size, false) == Verdict::Correct)
		{
			self.cursors.drain(..newest);
		}
		if let Some(last) = self.cursors.last()
			&& judge_cursor(last, cursor, size, now - last.sent >= patience) == Verdict::Wrong
		{
			self.reset();
		}
		self
			.cursors
			.retain(|c| judge_cursor(c, cursor, size, now - c.sent >= patience) == Verdict::Pending);
		let after = (
			self.srtt_on,
			self.flagging,
			self.glitch > 0,
			self.cells.len(),
			self.cursors.len(),
			self.confirmed,
		);
		before != after
	}

	/// `runs` (row `row` of the live screen) with the shown guesses drawn
	/// over them (mosh `ConditionalOverlayCell::apply`): a guess that
	/// differs from the screen replaces its cell, underlined while flagging;
	/// a blank guessed over a blank is never flagged.
	pub fn overlay(&self, row: u16, runs: Vec<Run>) -> Vec<Run> {
		if !self.showing()
			|| !self
				.cells
				.iter()
				.any(|c| c.row == row && c.epoch <= self.confirmed)
		{
			return runs;
		}
		let cols = self.size.0;
		let mut cells = Cells::from_runs(runs, cols);
		for guess in self
			.cells
			.iter()
			.filter(|c| c.row == row && c.epoch <= self.confirmed)
		{
			let actual = cells.run(guess.col);
			let blank = |run: &Run| run.text.trim().is_empty();
			if guess.guess.text == actual.text && guess.guess.pen == actual.pen {
				continue;
			}
			let mut run = guess.guess.clone();
			if self.flagging && !(blank(&run) && blank(&actual)) {
				run.pen.underline = Underline::Straight;
			}
			cells.set(guess.col, run);
		}
		cells.into_runs()
	}

	/// Where the cursor shows when a guess moved it; never while the
	/// program hides its cursor.
	pub fn cursor(&self) -> Option<(u16, u16)> {
		if !self.showing() || !self.caret {
			return None;
		}
		self
			.cursors
			.iter()
			.rev()
			.find(|c| c.epoch <= self.confirmed)
			.map(|c| (c.row, c.col))
	}
}

/// Judges cell guess `cell` against the row's `actual` cells and the real
/// cursor (its cell, and whether its wrap is pending) on a screen of
/// `size`; `late`: its echo is overdue (mosh `get_validity`, confirming
/// early when the screen already shows the guess).
fn judge_cell(
	cell: &CellGuess,
	actual: &Cells,
	cursor: (Option<(u16, u16)>, bool),
	size: (u16, u16),
	late: bool,
) -> Verdict {
	if cell.row >= size.1 || cell.col >= size.0 {
		return Verdict::Wrong;
	}
	let now = actual.seen(cell.col);
	let guess = &cell.guess;
	let blank = guess.text.trim().is_empty();
	let matches = now.text == guess.text;
	// The cell still shows what it did when the key was sent: no echo yet,
	// even when that is the very character (a suggestion's, drawn dim).
	if cell.original.last().is_some_and(|o| same(o, &now)) {
		return match (late, blank || matches) {
			(false, _) => Verdict::Pending,
			(true, true) => Verdict::NoCredit,
			(true, false) => Verdict::Wrong,
		};
	}
	if matches {
		// A blank is too easy to match by accident to confirm anything; so
		// is a character the line could have pulled in from the right (vim's
		// `x` deleting the one before it), one the cursor did not move past
		// (a redraw in place), and a mask, which a hidden password shows
		// for every character.
		return if blank
			|| cell.original.iter().any(|o| same(o, &now))
			|| cell.pulled
			|| guess.text == MASK
			|| !passed(cell, cursor)
		{
			Verdict::NoCredit
		} else {
			Verdict::Correct
		};
	}
	if blank {
		// An erased character's cell that the program redrew with something
		// else: the line moved in from the right (or a suggestion changed).
		return Verdict::NoCredit;
	}
	if late {
		Verdict::Wrong
	} else {
		Verdict::Pending
	}
}

/// Whether the real cursor (its cell, and whether its wrap is pending)
/// moved past cell guess `cell`, as echoing a typed character moves it (in
/// the last column it stays, its wrap pending).
fn passed(cell: &CellGuess, (cursor, wrap): (Option<(u16, u16)>, bool)) -> bool {
	let at = (cell.row, cell.col);
	cursor.is_some_and(|cursor| cursor > at || cursor == at && wrap)
}

/// Whether two cells show the same: text and look.
fn same(a: &Run, b: &Run) -> bool {
	a.text == b.text && a.pen == b.pen
}

/// Judges cursor guess `guess` against the real `cursor` on a screen of
/// `size`; `late`: its echo is overdue.
fn judge_cursor(
	guess: &CursorGuess,
	cursor: Option<(u16, u16)>,
	size: (u16, u16),
	late: bool,
) -> Verdict {
	if guess.row >= size.1 || guess.col >= size.0 {
		return Verdict::Wrong;
	}
	if cursor == Some((guess.row, guess.col)) {
		return Verdict::Correct;
	}
	if late {
		Verdict::Wrong
	} else {
		Verdict::Pending
	}
}

/// One slot of an exploded row.
#[derive(Clone, Debug)]
enum Slot {
	/// A narrow cell as a one-column run.
	Cell(Run),
	/// A wide character as a two-column run (never overdrawn).
	Wide(Run),
	/// The second column of a wide character.
	Covered,
	/// Part of run `index`, whose widths are not known here (a sized block,
	/// or text whose wide characters cannot be told apart): kept whole,
	/// never overdrawn.
	Keep(usize),
}

/// A row exploded into one slot per column, so guesses can replace cells.
#[derive(Clone, Debug)]
struct Cells {
	/// The row's runs.
	runs:  Vec<Run>,
	/// One slot per column.
	slots: Vec<Slot>,
}

impl Cells {
	/// Row `row` of `screen`.
	fn of(screen: &Screen, row: u16) -> Self {
		Self::from_runs(screen.runs(row), screen.cols())
	}

	/// `runs` exploded across `cols` columns (blanks past their end). A run
	/// mixing widths is split when taking every non-ASCII character as wide
	/// accounts for its columns (the common case: CJK among ASCII).
	fn from_runs(runs: Vec<Run>, cols: u16) -> Self {
		let mut slots: Vec<Slot> = (0..cols).map(|c| Slot::Cell(blank(c))).collect();
		for (index, run) in runs.iter().enumerate() {
			let chars = run.text.chars().count();
			let wide = run.text.chars().filter(|c| !c.is_ascii()).count();
			let one = |ch: char, col: u16, cols: u16| {
				let mut cell = run.clone();
				cell.text = ch.to_string();
				cell.col = col;
				cell.cols = cols;
				cell
			};
			let mut put = |col: u16, slot: Slot| {
				if let Some(at) = slots.get_mut(usize::from(col)) {
					*at = slot;
				}
			};
			if run.multicell.is_some()
				|| !run.clusters.is_empty()
				|| chars + wide != usize::from(run.cols) && chars != usize::from(run.cols)
			{
				for col in run.col..run.col.saturating_add(run.cols) {
					put(col, Slot::Keep(index));
				}
				continue;
			}
			let narrow = chars == usize::from(run.cols);
			let mut col = run.col;
			for ch in run.text.chars() {
				if narrow || ch.is_ascii() {
					put(col, Slot::Cell(one(ch, col, 1)));
					col = col.saturating_add(1);
				} else {
					put(col, Slot::Wide(one(ch, col, 2)));
					put(col.saturating_add(1), Slot::Covered);
					col = col.saturating_add(2);
				}
			}
		}
		Self { runs, slots }
	}

	/// Column `col` as a one-column run (a blank past the row or over a
	/// wide or kept cell).
	fn run(&self, col: u16) -> Run {
		match self.slots.get(usize::from(col)) {
			Some(Slot::Cell(run)) => run.clone(),
			_ => blank(col),
		}
	}

	/// Column `col` as the predictor compares it: its look ([`Self::run`])
	/// with the text it shows ([`Self::text`]).
	fn seen(&self, col: u16) -> Run {
		let mut run = self.run(col);
		run.text = self.text(col);
		run
	}

	/// The text column `col` shows (a space when blank, nothing for a wide
	/// character's second column).
	fn text(&self, col: u16) -> String {
		match self.slots.get(usize::from(col)) {
			Some(Slot::Cell(run) | Slot::Wide(run)) => run.text.clone(),
			Some(Slot::Keep(index)) => self.runs[*index].text.clone(),
			Some(Slot::Covered) => String::new(),
			None => String::from(" "),
		}
	}

	/// Draws `run` at `col` unless a wide or kept cell covers it.
	fn set(&mut self, col: u16, run: Run) {
		if let Some(slot @ Slot::Cell(_)) = self.slots.get_mut(usize::from(col)) {
			*slot = Slot::Cell(run);
		}
	}

	/// The slots merged back into runs: neighboring narrow cells with the
	/// same look join, wide and kept runs come back whole, trailing default
	/// blanks go.
	fn into_runs(self) -> Vec<Run> {
		let end = self
			.slots
			.iter()
			.rposition(|s| !matches!(s, Slot::Cell(run) if *run == blank(run.col)))
			.map_or_default(|last| last + 1);
		let mut out: Vec<Run> = Vec::new();
		let mut kept: Option<usize> = None;
		for slot in self.slots.into_iter().take(end) {
			match slot {
				Slot::Keep(index) => {
					if kept != Some(index) {
						out.push(self.runs[index].clone());
						kept = Some(index);
					}
				},
				Slot::Covered => {},
				Slot::Wide(run) => {
					kept = None;
					out.push(run);
				},
				Slot::Cell(cell) => {
					kept = None;
					match out.last_mut() {
						Some(run)
							if run.multicell.is_none()
								&& run.col + run.cols == cell.col
								&& run.text.chars().count() == usize::from(run.cols)
								&& (run.pen, run.link, run.mark, run.selected)
									== (cell.pen, cell.link, cell.mark, cell.selected) =>
						{
							run.text.push_str(&cell.text);
							run.cols += 1;
						},
						_ => out.push(cell),
					}
				},
			}
		}
		out
	}
}

/// A default blank cell at `col`.
fn blank(col: u16) -> Run {
	Run {
		text: String::from(" "),
		clusters: Vec::new(),
		pen: Default::default(),
		link: 0,
		mark: 0,
		selected: false,
		col,
		cols: 1,
		multicell: None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A 20×4 screen showing prompt `$ ` with the cursor after it.
	fn prompt() -> Screen {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"$ ");
		screen
	}

	/// A predictor on a link with `srtt` ms.
	fn far(srtt: f64) -> Predictor {
		let mut p = Predictor::default();
		p.set_echo(Some(Echo { srtt }));
		p
	}

	/// The text row `row` shows with `p`'s guesses drawn over it, trailing
	/// blanks trimmed.
	fn shown(p: &Predictor, screen: &Screen, row: u16) -> String {
		let text: String = p
			.overlay(row, screen.runs(row))
			.iter()
			.map(|r| r.text.as_str())
			.collect();
		text.trim_end().to_owned()
	}

	/// The text of row 0's underlined runs (the guesses, on a slow link).
	fn underlined(p: &Predictor, screen: &Screen) -> String {
		p.overlay(0, screen.runs(0))
			.iter()
			.filter(|r| r.pen.underline == Underline::Straight)
			.map(|r| r.text.as_str())
			.collect()
	}

	/// Types `text` from `now` (1 ms a key) and returns the time after it.
	fn type_text(p: &mut Predictor, screen: &Screen, text: &str, mut now: f64) -> f64 {
		for ch in text.chars() {
			p.key(Stroke::Char(ch), screen, now);
			now += 1.0;
		}
		now
	}

	/// Judges `p` once every echo from before `now` is overdue; returns
	/// that time.
	fn settle(p: &mut Predictor, screen: &Screen, now: f64) -> f64 {
		let later = now + patience(p.echo.map_or_default(|e| e.srtt)) + 1.0;
		p.cull(screen, later);
		later
	}

	/// Leaves `p` with a confirmed epoch and nothing pending: types `x`,
	/// which the program echoes, then erases it on both sides.
	fn confirm(p: &mut Predictor, screen: &mut Screen) -> f64 {
		p.cull(screen, 0.0);
		let now = type_text(p, screen, "x", 0.0);
		screen.feed(b"x");
		p.cull(screen, now);
		p.key(Stroke::Backspace, screen, now);
		screen.feed(b"\x08 \x08");
		let now = settle(p, screen, now);
		assert!(!p.pending(), "the setup's guesses all came true");
		now
	}

	#[test]
	fn the_first_guess_waits_for_an_echo_then_later_ones_show_until_confirmed() {
		let mut screen = prompt();
		let mut p = far(120.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "ls", 0.0);
		assert_eq!(shown(&p, &screen, 0), "$", "the first epoch is tentative");
		assert_eq!(p.cursor(), None);
		screen.feed(b"l");
		assert!(p.cull(&screen, now + 120.0));
		assert_eq!(shown(&p, &screen, 0), "$ ls", "the echo confirms the epoch: `s` shows");
		let underlined = p.overlay(0, screen.runs(0)).last().map(|r| r.pen.underline);
		assert_eq!(underlined, Some(Underline::Straight), "a slow link flags guesses");
		assert_eq!(p.cursor(), Some((0, 4)));
		screen.feed(b"s");
		p.cull(&screen, now + 125.0);
		assert_eq!(p.cursor(), None, "the real cursor caught up");
		let plain = p.overlay(0, screen.runs(0)).last().map(|r| r.pen.underline);
		assert_eq!(plain, Some(Underline::None), "the confirmed `s` is the program's own");
		settle(&mut p, &screen, now + 125.0);
		assert!(!p.pending(), "every guess was judged");
	}

	#[test]
	fn a_wrong_guess_rolls_everything_back_once_the_echo_is_overdue() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "ab", now);
		assert_eq!(shown(&p, &screen, 0), "$ ab");
		screen.feed(b"Z");
		p.cull(&screen, now + 50.0);
		assert_eq!(shown(&p, &screen, 0), "$ ab", "not overdue yet");
		let now = settle(&mut p, &screen, now);
		assert!(!p.pending(), "the misprediction dropped every guess");
		assert_eq!(shown(&p, &screen, 0), "$ Z");
		type_text(&mut p, &screen, "c", now);
		assert_eq!(shown(&p, &screen, 0), "$ Z", "after a misprediction guesses are tentative again");
	}

	#[test]
	fn nothing_typed_after_enter_shows_until_the_program_echoes_it() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		p.key(Stroke::Enter, &screen, now);
		screen.feed(b"\r\nPassword: ");
		let now = type_text(&mut p, &screen, "hunter2", now + 1.0);
		assert_eq!(shown(&p, &screen, 1), "Password:", "echo is off: no guess shows");
		assert_eq!(p.cursor(), None);
		settle(&mut p, &screen, now);
		assert!(!p.pending(), "the unechoed guesses were dropped");
	}

	#[test]
	fn backspace_and_arrows_move_the_guessed_cursor_and_erase_only_their_cell() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		screen.feed(b"abc\x1b[2D");
		p.cull(&screen, now);
		p.key(Stroke::Right, &screen, now);
		assert_eq!(p.cursor(), Some((0, 4)));
		p.key(Stroke::Backspace, &screen, now + 1.0);
		assert_eq!(p.cursor(), Some((0, 3)));
		assert_eq!(shown(&p, &screen, 0), "$ a c", "the rest of the line is the program's to move");
		p.key(Stroke::Left, &screen, now + 2.0);
		assert_eq!(p.cursor(), Some((0, 2)));
		screen.feed(b"\x1b[C\x08c \x08\x08\x08");
		p.cull(&screen, now + 3.0);
		assert_eq!(p.cursor(), None, "the echo confirmed the cursor");
		assert!(!p.pending(), "the erased cell took what the line moved into it");
		assert_eq!(shown(&p, &screen, 0), "$ ac");
	}

	/// Sends `count` ⌫ from `now` (1 ms apart); returns the time after.
	fn hold_backspace(p: &mut Predictor, screen: &Screen, count: u32, mut now: f64) -> f64 {
		for _ in 0..count {
			p.key(Stroke::Backspace, screen, now);
			now += 1.0;
		}
		now
	}

	#[test]
	fn held_backspace_erases_the_typed_command_and_never_the_prompt() {
		let mut screen = prompt();
		let mut p = far(300.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "ls", now);
		screen.feed(b"ls");
		p.cull(&screen, now);
		let now = hold_backspace(&mut p, &screen, 6, now);
		assert_eq!(shown(&p, &screen, 0), "$", "`ls` is guessed gone, the prompt stays");
		assert_eq!(p.cursor(), Some((0, 2)), "the cursor stops where the input starts");
		// The shell erases `ls` and rings the bell for the rest.
		screen.feed(b"\x08 \x08\x08 \x08\x07\x07\x07\x07");
		let now = settle(&mut p, &screen, now);
		assert!(!p.pending(), "every guess came true");
		assert_eq!(shown(&p, &screen, 0), "$");
		assert_eq!(p.cursor(), None);
		let now = type_text(&mut p, &screen, "pwd", now);
		screen.feed(b"p");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "$ pwd", "the echo confirms typing again");
	}

	#[test]
	fn the_shells_input_mark_bounds_erasing_text_it_drew() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		// ↑ recalled a command: the shell drew it, nothing typed it.
		p.key(Stroke::Other, &screen, now);
		screen.feed(b"ls -la");
		p.cull(&screen, now + 1.0);
		let now = type_text(&mut p, &screen, "h", now + 1.0);
		screen.feed(b"h");
		p.cull(&screen, now);
		hold_backspace(&mut p, &screen, 10, now);
		assert_eq!(shown(&p, &screen, 0), "$", "the whole recalled command is guessed gone");
		assert_eq!(p.cursor(), Some((0, 2)), "and no further than the mark");
	}

	#[test]
	fn held_backspace_follows_wrapped_input_back_to_its_start_only() {
		let mut screen = Screen::new(10, 4);
		screen.feed(b"$ ");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "abcdefghijk", now);
		screen.feed(b"abcdefghijk");
		p.cull(&screen, now);
		let now = hold_backspace(&mut p, &screen, 20, now);
		assert_eq!(shown(&p, &screen, 1), "", "the wrapped row is guessed gone");
		assert_eq!(shown(&p, &screen, 0), "$", "and the first row back to the prompt");
		assert_eq!(p.cursor(), Some((0, 2)));
		// The shell erases the line and puts the cursor after the prompt.
		screen.feed(b"\x1b[A\r\x1b[2C\x1b[J");
		p.cull(&screen, now);
		assert!(!p.pending(), "every guess came true");
		assert_eq!(shown(&p, &screen, 0), "$");
	}

	#[test]
	fn held_backspace_stops_after_a_prompt_filling_its_row_exactly() {
		let mut screen = Screen::new(10, 4);
		screen.feed(b"\x1b]133;A\x07$ 1234567>\x1b]133;B\x07");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "ab", now);
		screen.feed(b"ab");
		p.cull(&screen, now);
		hold_backspace(&mut p, &screen, 6, now);
		assert_eq!(shown(&p, &screen, 0), "$ 1234567>", "the prompt's last cell stays");
		assert_eq!(p.cursor(), Some((1, 0)), "the input starts on the next row");
	}

	#[test]
	fn a_resize_forgets_the_learned_input_start() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		screen.resize(30, 4);
		// The shell redraws a wider prompt for the new size.
		screen.feed(b"\r\x1b[K$$$ $ ");
		let now = type_text(&mut p, &screen, "a", now);
		screen.feed(b"a");
		p.cull(&screen, now);
		hold_backspace(&mut p, &screen, 6, now);
		assert_eq!(shown(&p, &screen, 0), "$$$ $", "the redrawn prompt stays");
		assert_eq!(p.cursor(), Some((0, 6)));
	}

	#[test]
	fn text_the_shell_draws_after_the_cursor_is_left_to_it() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		// `e` typed, and a suggestion after the cursor the way
		// zsh-autosuggestions draws one (dim, the cursor back before it).
		screen.feed(b"e\x1b[2mxit 3\x1b[0m\x1b[5D");
		p.cull(&screen, now);
		let now = type_text(&mut p, &screen, "cho", now);
		assert_eq!(shown(&p, &screen, 0), "$ echo 3", "the typed characters cover the suggestion");
		assert_eq!(underlined(&p, &screen), "cho", "only the typed characters are guesses");
		assert_eq!(p.cursor(), Some((0, 6)));
		p.cull(&screen, now + 150.0);
		assert_eq!(underlined(&p, &screen), "cho", "the suggestion is no misprediction");
		// The echo: the characters, and a new suggestion after them.
		screen.feed(b"cho\x1b[2m hello\x1b[0m\x1b[K\x1b[6D");
		p.cull(&screen, now + 200.0);
		assert!(!p.pending(), "every guess came true");
		assert_eq!(shown(&p, &screen, 0), "$ echo hello");
		assert_eq!(underlined(&p, &screen), "", "nothing is left over");
		type_text(&mut p, &screen, "x", now + 201.0);
		assert_eq!(underlined(&p, &screen), "x", "no reset: the next keystroke shows at once");
	}

	#[test]
	fn a_suggestion_already_showing_the_typed_characters_is_no_echo() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		// `e` typed, and a suggestion of what comes next, drawn dim.
		screen.feed(b"e\x1b[2mcho hi\x1b[0m\x1b[6D");
		p.cull(&screen, now);
		let now = type_text(&mut p, &screen, "cho", now);
		p.cull(&screen, now + 50.0);
		assert!(p.pending(), "the dim characters are the suggestion's, not the echo");
		assert_eq!(underlined(&p, &screen), "cho", "the guesses show over them");
		// The echo: the same characters, as typed text.
		screen.feed(b"cho");
		p.cull(&screen, now + 100.0);
		assert!(!p.pending(), "the echo confirmed them");
		assert_eq!(underlined(&p, &screen), "");
	}

	/// Redraws the input line `> {text}` on row 1 the way omp's TUI
	/// (pi-tui) does: the line cleared and written whole with a cursor of
	/// its own in reverse video after the text, the real cursor hidden and
	/// moved there.
	fn tui_input(screen: &mut Screen, text: &str) {
		let col = text.len() + 3;
		let line =
			format!("\x1b[?2026h\r\x1b[2K> {text}\x1b[7m \x1b[0m\x1b[{col}G\x1b[?25l\x1b[?2026l");
		screen.feed(line.as_bytes());
	}

	#[test]
	fn a_program_drawing_its_own_cursor_over_the_hidden_one_shows_guesses() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b[?25lomp\r\n");
		tui_input(&mut screen, "");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "hi", 0.0);
		assert_eq!(shown(&p, &screen, 1), ">", "the first epoch is tentative");
		tui_input(&mut screen, "h");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 1), "> hi", "the redrawn line confirms the epoch");
		assert_eq!(p.cursor(), None, "no guessed cursor while the program hides its own");
		tui_input(&mut screen, "hi");
		let now = settle(&mut p, &screen, now);
		assert!(!p.pending(), "every guess came true");
		let now = type_text(&mut p, &screen, "!", now);
		assert_eq!(shown(&p, &screen, 1), "> hi!", "the next keystroke shows at once");
		hold_backspace(&mut p, &screen, 5, now);
		assert_eq!(shown(&p, &screen, 1), ">", "⌫ stops where typing started");
	}

	#[test]
	fn a_program_parking_its_hidden_cursor_away_from_the_input_never_shows_a_guess() {
		// A TUI's input box drawn with a cursor of its own after `> `, the
		// real one hidden at the bottom.
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b[?1049h\x1b[?25l> \x1b[7m \x1b[m\x1b[4;1H");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let mut now = 0.0;
		for (key, echo) in [("h", "h"), ("i", "hi")] {
			now = type_text(&mut p, &screen, key, now);
			screen.feed(format!("\x1b[1;3H{echo}\x1b[7m \x1b[m\x1b[4;1H").as_bytes());
			p.cull(&screen, now);
			assert_eq!(shown(&p, &screen, 3), "", "no guess shows at the hidden cursor");
			assert_eq!(shown(&p, &screen, 0), format!("> {echo}"));
		}
		assert_eq!(p.cursor(), None);
		settle(&mut p, &screen, now);
		assert!(!p.pending(), "the unechoed guesses were dropped");
	}

	#[test]
	fn a_fast_link_tracks_guesses_without_showing_them() {
		let mut screen = prompt();
		let mut p = far(10.0);
		let now = confirm(&mut p, &mut screen);
		type_text(&mut p, &screen, "ab", now);
		assert!(p.pending(), "guesses are still judged");
		assert_eq!(shown(&p, &screen, 0), "$", "but not drawn below the RTT trigger");
		assert_eq!(p.cursor(), None);
	}

	#[test]
	fn a_slow_echo_on_a_fast_link_trips_the_glitch_trigger() {
		let mut screen = prompt();
		let mut p = far(10.0);
		let now = confirm(&mut p, &mut screen);
		type_text(&mut p, &screen, "a", now);
		p.cull(&screen, now + GLITCH_THRESHOLD + 1.0);
		assert_eq!(
			shown(&p, &screen, 0),
			"$ a",
			"an echo slower than the glitch threshold shows guesses"
		);
	}

	#[test]
	fn the_rtt_trigger_has_hysteresis() {
		let mut screen = prompt();
		let mut p = far(35.0);
		let now = confirm(&mut p, &mut screen);
		p.set_echo(Some(Echo { srtt: 25.0 }));
		let now = type_text(&mut p, &screen, "a", now);
		assert_eq!(shown(&p, &screen, 0), "$ a", "between the triggers it keeps showing");
		let plain = p.overlay(0, screen.runs(0)).last().map(|r| r.pen.underline);
		assert_eq!(plain, Some(Underline::None), "below the flag trigger guesses are not underlined");
		p.set_echo(Some(Echo { srtt: 15.0 }));
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "$ a", "never switched off while a guess shows");
		screen.feed(b"a");
		let now = settle(&mut p, &screen, now);
		type_text(&mut p, &screen, "b", now);
		assert_eq!(shown(&p, &screen, 0), "$ a", "off once nothing was pending");
	}

	#[test]
	fn a_running_program_that_echoes_shows_guesses_after_the_first_echo() {
		// A REPL started from a shell with integration: no input mark while
		// it runs.
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07python\r\n\x1b]133;C\x07>>> ");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "pr", 0.0);
		assert_eq!(shown(&p, &screen, 1), ">>>", "the first epoch is tentative");
		screen.feed(b"p");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 1), ">>> pr", "the echo confirms the epoch");
		assert_eq!(p.cursor(), Some((1, 6)));
		screen.feed(b"r");
		p.cull(&screen, now + 1.0);
		hold_backspace(&mut p, &screen, 6, now + 1.0);
		assert_eq!(shown(&p, &screen, 1), ">>>", "⌫ stops where typing started");
		assert_eq!(p.cursor(), Some((1, 4)));
	}

	#[test]
	fn an_editor_in_the_alternate_screen_shows_guesses_after_the_first_echo() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b[?1049h\x1b[2;1H~\x1b[3;1H~\x1b[H");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "hi", 0.0);
		assert_eq!(shown(&p, &screen, 0), "", "the first epoch is tentative");
		screen.feed(b"h");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "hi", "insert mode echoes: `i` shows");
		assert_eq!(p.cursor(), Some((0, 2)));
		screen.feed(b"i");
		let now = settle(&mut p, &screen, now);
		assert!(!p.pending(), "every guess came true");
		type_text(&mut p, &screen, "!", now);
		assert_eq!(shown(&p, &screen, 0), "hi!", "the next keystroke shows at once");
	}

	#[test]
	fn keys_a_full_screen_program_does_not_echo_never_show() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"\x1b[?1049haxb\r\nline two\x1b[H");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		// ⎋ into normal mode, then `x`: the next character moves into the
		// cell, the cursor stays.
		p.key(Stroke::Other, &screen, 0.0);
		let now = type_text(&mut p, &screen, "x", 1.0);
		screen.feed(b"\x1b[P");
		p.cull(&screen, now);
		// `j` moves down, `dd` deletes the line.
		let now = type_text(&mut p, &screen, "j", now);
		assert_eq!(shown(&p, &screen, 0), "xb", "a redrawn cell is no echo");
		screen.feed(b"\x1b[B");
		p.cull(&screen, now);
		let now = type_text(&mut p, &screen, "dd", now);
		screen.feed(b"\x1b[M");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "xb");
		assert_eq!(shown(&p, &screen, 1), "");
		assert_eq!(p.cursor(), None);
		settle(&mut p, &screen, now);
		assert!(!p.pending(), "the unechoed guesses were dropped");
		assert_eq!(shown(&p, &screen, 0), "xb");
	}

	#[test]
	fn a_password_a_running_program_asks_for_never_shows() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"Continue? [y/n] ");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "y", now);
		assert_eq!(shown(&p, &screen, 0), "Continue? [y/n] y", "the confirmed epoch shows it");
		// The answer echoes, the question for the password on a new line.
		screen.feed(b"y\r\nPassword: ");
		let now = type_text(&mut p, &screen, "hunter2", now);
		assert_eq!(shown(&p, &screen, 0), "Continue? [y/n] y");
		assert_eq!(shown(&p, &screen, 1), "Password:", "echo is off: no guess shows");
		assert_eq!(p.cursor(), None);
		settle(&mut p, &screen, now);
		assert!(!p.pending(), "the unechoed guesses were dropped");
	}

	#[test]
	fn a_password_masked_with_stars_never_shows() {
		// pinentry draws `*` for every character, advancing the cursor.
		let mut screen = Screen::new(30, 4);
		screen.feed(b"Passphrase: ");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "*ab", 0.0);
		screen.feed(b"*");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "Passphrase: *", "a mask confirms nothing");
		screen.feed(b"**");
		p.cull(&screen, now + 1.0);
		assert_eq!(shown(&p, &screen, 0), "Passphrase: ***");
		assert_eq!(p.cursor(), None);
	}

	#[test]
	fn a_password_asked_on_the_bottom_row_never_shows() {
		// The main screen, and a tmux pane: a region over the status line.
		let setups: [(&[u8], u16); 2] = [
			(b"1\r\n2\r\nContinue? [y/n] ", 3),
			(b"\x1b[?1049h\x1b[1;3r\x1b[4;1Hstatus\x1b[3;1HContinue? [y/n] ", 4),
		];
		for (setup, rows) in setups {
			let mut screen = Screen::new(20, rows);
			screen.feed(setup);
			let mut p = far(100.0);
			p.cull(&screen, 0.0);
			let now = type_text(&mut p, &screen, "y", 0.0);
			screen.feed(b"y");
			p.cull(&screen, now);
			// The answer echoed; the next question scrolls in under a
			// cursor that stays on its row, echo off.
			screen.feed(b"\r\nPassword: ");
			assert_eq!(screen.cursor_cell(), Some((2, 10)));
			let now = type_text(&mut p, &screen, "hunter2", now);
			assert_eq!(shown(&p, &screen, 2), "Password:", "echo is off: no guess shows");
			assert_eq!(p.cursor(), None);
			settle(&mut p, &screen, now);
			assert!(!p.pending(), "the unechoed guesses were dropped");
		}
	}

	#[test]
	fn keys_a_full_screen_program_takes_in_one_go_never_show() {
		// vim in normal mode on the `a` of `axb`: `x` deletes it (pulling
		// `x` in), then `l` moves right or `j` down, in one update.
		for (keys, output, row) in [("xl", "\x1b[P\x1b[C", 0), ("xj", "\x1b[P\x1b[B", 1)] {
			let mut screen = Screen::new(20, 4);
			screen.feed(b"\x1b[?1049haxb\r\nline two\x1b[H");
			let mut p = far(100.0);
			p.cull(&screen, 0.0);
			let now = type_text(&mut p, &screen, keys, 0.0);
			screen.feed(output.as_bytes());
			p.cull(&screen, now);
			assert_eq!(shown(&p, &screen, 0), "xb", "{keys}: no guess shows");
			assert_eq!(screen.cursor_cell().map(|c| c.0), Some(row));
			assert_eq!(p.cursor(), None);
		}
	}

	#[test]
	fn output_moving_the_cursor_off_the_line_drops_its_guesses_at_once() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "ab", now);
		// `a` echoes, and a job's notice moves the shell to a new prompt.
		screen.feed(b"a\r\n[1] done\r\n$ a");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 0), "$ a", "the guess left on the old line goes");
		assert!(!p.pending());
	}

	#[test]
	fn a_character_in_the_last_column_confirms_only_with_its_wrap_pending() {
		// A shell: typing reaches the last column, its wrap pending.
		let mut screen = Screen::new(10, 4);
		screen.feed(b"$ ");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "abcdefgh", now);
		screen.feed(b"abcdefgh");
		p.cull(&screen, now);
		type_text(&mut p, &screen, "i", now);
		assert_eq!(shown(&p, &screen, 1), "i", "the echo in the last column confirmed it");
		// vim on a wrapped line: `x` on its last column pulls the next
		// row's first character in, the cursor staying.
		let mut screen = Screen::new(10, 4);
		screen.feed(b"\x1b[?1049h123456789ax\x1b[1;10H");
		let mut p = far(100.0);
		p.cull(&screen, 0.0);
		let now = type_text(&mut p, &screen, "xl", 0.0);
		screen.feed(b"x\x1b[2;1H\x1b[K\x1b[1;10H");
		p.cull(&screen, now);
		assert_eq!(shown(&p, &screen, 1), "", "no guess shows on the next row");
		assert_eq!(p.cursor(), None);
	}

	#[test]
	fn scrolled_back_and_local_panes_never_guess() {
		let mut screen = Screen::new(20, 4);
		screen.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n$ ");
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		let now = type_text(&mut p, &screen, "a", now);
		assert!(p.pending());
		screen.scroll_display(2);
		p.cull(&screen, now);
		assert!(!p.pending(), "scrolling back drops the guesses");
		type_text(&mut p, &screen, "b", now);
		assert!(!p.pending(), "and makes none");
		screen.scroll_display(-2);
		p.set_echo(None);
		type_text(&mut p, &screen, "c", now + 1.0);
		assert!(!p.pending(), "local programs echo at once");
	}

	#[test]
	fn a_resize_drops_every_guess() {
		let mut screen = prompt();
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		type_text(&mut p, &screen, "ab", now);
		screen.resize(30, 4);
		assert!(p.cull(&screen, now + 3.0));
		assert!(!p.pending());
	}

	#[test]
	fn overlays_keep_wide_text_whole_and_merge_neighbors() {
		let mut screen = Screen::new(20, 2);
		screen.feed("$ 日本 ".as_bytes());
		let mut p = far(100.0);
		let now = confirm(&mut p, &mut screen);
		type_text(&mut p, &screen, "ab", now);
		let runs = p.overlay(0, screen.runs(0));
		let text: String = runs.iter().map(|r| r.text.as_str()).collect();
		assert_eq!(text, "$ 日本 ab");
		assert!(
			runs.iter().any(|r| r.text == "日" && r.cols == 2),
			"wide characters stay whole: {runs:?}"
		);
		assert!(
			runs.iter().any(|r| r.text == "ab" && r.cols == 2),
			"neighboring guesses merge: {runs:?}"
		);
	}
}
