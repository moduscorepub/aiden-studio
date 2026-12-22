//! Console: the agent side, one bounded list of [`Entry`]s.
//!
//! It gathers the app's `tracing` log (the [`aiden_trace::ring`]), the
//! lines other domains log ([`Cx::log`]: CSS parse errors and the like) and
//! the Luau REPL's echoes, prints, results and errors ([`lua`]), grouping
//! consecutive repeats. The REPL is the `console-luau` feature; without it
//! the prompt's requests log that Luau is not available.
//!
//! Values reach the front-end as [`Remote`] previews; an expandable one
//! carries a handle the agent keeps, and [`Request::Expand`] publishes its
//! children ([`Model::props`]) only when a tree opens.

#[cfg(feature = "console-luau")]
mod lua;
#[cfg(feature = "console-luau")]
mod syntax;
#[cfg(all(test, feature = "console-luau"))]
mod tests;
pub mod view;

use std::collections::VecDeque;

use aiden_hash::HashMap;
use aiden_i18n::tr;
use aiden_ui::NodeId;

#[cfg(feature = "console-luau")]
use self::lua::{Out, Repl};
use crate::agent::{Cx, Level};

/// Entries the console keeps; older ones are counted in
/// [`Model::dropped`].
pub const LIMIT: usize = 1000;

/// Ms between looks at the app's log while nothing else serves the agent
/// (the console shows / it does not).
const POLL: [f64; 2] = [1000.0, 250.0];

/// What the Console panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:    u64,
	/// The newest [`LIMIT`] entries, oldest first.
	pub entries:    VecDeque<Entry>,
	/// Entries that fell off the front since the last clear.
	pub dropped:    u64,
	/// Bumped by every clear: the front-end drops its rows.
	pub epoch:      u64,
	/// Warnings among the entries, repeats included.
	pub warnings:   u32,
	/// Errors among the entries, repeats included.
	pub errors:     u32,
	/// Children of the values the front-end expanded, by handle.
	pub props:      HashMap<u32, Vec<Prop>>,
	/// The answer to the last [`Request::Complete`].
	pub completion: Completion,
	/// The last element `inspect()` revealed, numbered so the front-end
	/// reveals each once.
	pub reveal:     (u64, Option<NodeId>),
	/// Preserve log is on: `clear()` from code is refused.
	pub preserve:   bool,
}

/// What an [`Entry`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
	/// Code the REPL ran, echoed.
	Input,
	/// What the code returned.
	Result,
	/// A log line: `print`, the app's log, another domain's message, an
	/// error.
	Log,
}

/// One line of the console.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
	/// Its number: increasing, never reused.
	pub seq:    u64,
	/// Echo, result or log line.
	pub kind:   Kind,
	/// Severity (echoes and results are [`Level::Info`]).
	pub level:  Level,
	/// Where it comes from: a log target (`aiden_ui::paint`), a sheet
	/// (`theme.css`); empty for the REPL.
	pub source: String,
	/// The message (an echo: the code).
	pub text:   String,
	/// Values after the message (`print`'s arguments, a result).
	pub values: Vec<Remote>,
	/// An error's stack, innermost frame first.
	pub trace:  Vec<String>,
	/// How many times it arrived in a row (repeats are grouped).
	pub count:  u32,
	/// Local time of the last arrival (`12:04:31.250`).
	pub time:   String,
}

/// The type of a [`Remote`] value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ValueKind {
	/// `nil`.
	Nil,
	/// `true` / `false`.
	Boolean,
	/// A number.
	Number,
	/// A string, shown quoted.
	String,
	/// A string `print` was given, shown as is.
	Text,
	/// A function.
	Function,
	/// A table.
	Table,
	/// An element of the inspected document.
	Element,
	/// `document`, a sheet, a thread, a buffer, …
	Other,
}

/// A Luau value as the console shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Remote {
	/// Its type.
	pub kind: ValueKind,
	/// Its preview: `"text"`, `42`, `{a = 1, b = {…}}`, `div#app.card`.
	pub text: String,
	/// The element, for [`ValueKind::Element`].
	pub node: Option<NodeId>,
	/// The handle [`Request::Expand`] takes, when it has children.
	pub id:   Option<u32>,
}

/// One child of an expanded value.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prop {
	/// Its key (`name`, `1`, `[true]`).
	pub key:   String,
	/// Its value.
	pub value: Remote,
}

/// Tab completion for the prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Completion {
	/// The prompt text before the caret it answers.
	pub input: String,
	/// Where the word being completed starts in it (byte offset).
	pub start: usize,
	/// What may replace the word, sorted.
	pub items: Vec<String>,
}

/// What the Console panel (and Sources' snippets, Elements' "Store as
/// global variable") ask of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Evaluates Luau `code` against the inspected document, echoing it
	/// and its result or error to the console.
	Eval(String),
	/// Stores element `node` in the next free global (`$temp1`, …) and
	/// logs its name.
	Store(NodeId),
	/// Completes the word before the caret (the prompt text up to it).
	Complete(String),
	/// Publishes the children of the value with this handle.
	Expand(u32),
	/// Clears the console.
	Clear,
	/// Turns Preserve log on or off.
	Preserve(bool),
}

/// The agent's Console state for one inspected document.
#[derive(Default)]
pub struct State {
	/// The Luau VM, started at the first request that needs it.
	#[cfg(feature = "console-luau")]
	repl:             Option<Repl>,
	/// The REPL could not start: why (logged once).
	failed:           bool,
	/// The newest log ring record taken.
	seen:             u64,
	/// Whether to omit routine process diagnostics (not REPL output).
	pub(crate) quiet: bool,
	/// The last entry's number.
	next:             u64,
}

impl State {
	/// The REPL, started on first use; `None` (logged) when the VM cannot
	/// start.
	#[cfg(feature = "console-luau")]
	fn repl(&mut self, model: &mut Model) -> Option<&mut Repl> {
		if self.repl.is_none() && !self.failed {
			match Repl::new() {
				Ok(repl) => self.repl = Some(repl),
				Err(why) => {
					self.failed = true;
					let text = tr!("console.start_failed", reason = why.to_string());
					self.push(model, log_entry(Level::Error, "console", text));
				},
			}
		}
		self.repl.as_mut()
	}

	/// Appends `entry`, folding it into the last one when it repeats it.
	fn push(&mut self, model: &mut Model, mut entry: Entry) {
		if let Some(last) = model.entries.back_mut()
			&& repeats(last, &entry)
		{
			last.count += 1;
			last.time = entry.time;
			tally(model, entry.level, 1, true);
			return;
		}
		self.next += 1;
		entry.seq = self.next;
		let (level, count) = (entry.level, entry.count);
		model.entries.push_back(entry);
		tally(model, level, count, true);
		while model.entries.len() > LIMIT {
			if let Some(old) = model.entries.pop_front() {
				tally(model, old.level, old.count, false);
				model.dropped += 1;
			}
		}
	}

	/// Clears the list (values the REPL keeps for expansion too).
	fn clear(&mut self, model: &mut Model) {
		model.entries.clear();
		model.dropped = 0;
		model.warnings = 0;
		model.errors = 0;
		model.props.clear();
		model.epoch += 1;
		#[cfg(feature = "console-luau")]
		self.forget();
	}

	/// Drops the values the REPL keeps for expansion.
	#[cfg(feature = "console-luau")]
	fn forget(&mut self) {
		if let Some(repl) = &mut self.repl {
			repl.forget();
		}
	}

	/// Drops the published children of values the REPL no longer keeps.
	#[cfg(feature = "console-luau")]
	fn prune(&self, model: &mut Model) {
		if let Some(repl) = &self.repl {
			let oldest = repl.oldest();
			model.props.retain(|id, _| *id >= oldest);
		}
	}

	/// Evaluates `code` in the REPL and logs what it produced.
	#[cfg(feature = "console-luau")]
	fn eval(&mut self, cx: &mut Cx<'_>, model: &mut Model, code: &str) {
		if let Some(repl) = self.repl(model) {
			let outs = repl.eval(cx, code);
			self.output(model, outs);
		}
	}

	/// Without the `console-luau` feature there is no REPL: logs so once,
	/// as a VM that cannot start does.
	#[cfg(not(feature = "console-luau"))]
	fn eval(&mut self, _cx: &mut Cx<'_>, model: &mut Model, _code: &str) {
		self.unavailable(model);
	}

	/// Logs once that this build has no Luau.
	#[cfg(not(feature = "console-luau"))]
	fn unavailable(&mut self, model: &mut Model) {
		if !self.failed {
			self.failed = true;
			let text = tr!("console.unavailable").into_owned();
			self.push(model, log_entry(Level::Error, "console", text));
		}
	}

	/// Logs what an evaluation produced.
	#[cfg(feature = "console-luau")]
	fn output(&mut self, model: &mut Model, outs: Vec<Out>) {
		for out in outs {
			match out {
				Out::Print(values) => {
					let mut entry = log_entry(Level::Info, "", String::new());
					entry.values = values;
					self.push(model, entry);
				},
				Out::Result(values) => {
					let mut entry = log_entry(Level::Info, "", String::new());
					entry.kind = Kind::Result;
					entry.values = values;
					self.push(model, entry);
				},
				Out::Error { message, trace } => {
					let mut entry = log_entry(Level::Error, "", message);
					entry.trace = trace;
					self.push(model, entry);
				},
				Out::Clear if model.preserve => {
					let text = "clear() was prevented: Preserve log is on";
					self.push(model, log_entry(Level::Info, "", text.to_owned()));
				},
				Out::Clear => self.clear(model),
				Out::Reveal(node) => model.reveal = (model.reveal.0 + 1, Some(node)),
			}
		}
	}
}

/// Whether `next` repeats log line `last` (same level, source, message and
/// plain values).
fn repeats(last: &Entry, next: &Entry) -> bool {
	last.kind == Kind::Log
		&& next.kind == Kind::Log
		&& last.level == next.level
		&& last.source == next.source
		&& last.text == next.text
		&& last.trace == next.trace
		&& last.values.len() == next.values.len()
		&& last
			.values
			.iter()
			.zip(&next.values)
			.all(|(a, b)| a.id.is_none() && b.id.is_none() && a.text == b.text && a.node == b.node)
}

/// Counts `count` arrivals at `level` in or out of the issue counters.
const fn tally(model: &mut Model, level: Level, count: u32, add: bool) {
	let counter = match level {
		Level::Warn => &mut model.warnings,
		Level::Error => &mut model.errors,
		Level::Debug | Level::Info => return,
	};
	*counter = if add {
		*counter + count
	} else {
		counter.saturating_sub(count)
	};
}

/// A log line arriving now.
fn log_entry(level: Level, source: &str, text: String) -> Entry {
	Entry {
		seq: 0,
		kind: Kind::Log,
		level,
		source: source.to_owned(),
		text,
		values: Vec::new(),
		trace: Vec::new(),
		count: 1,
		time: clock(jiff::Timestamp::now()),
	}
}

/// `at` as local wall-clock time with milliseconds.
fn clock(at: jiff::Timestamp) -> String {
	at.to_zoned(jiff::tz::TimeZone::system())
		.strftime("%H:%M:%S%.3f")
		.to_string()
}

/// The console's level for a `tracing` level.
fn level_of(level: tracing::Level) -> Level {
	if level == tracing::Level::ERROR {
		Level::Error
	} else if level == tracing::Level::WARN {
		Level::Warn
	} else if level == tracing::Level::INFO {
		Level::Info
	} else {
		Level::Debug
	}
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Eval(code) => {
			let code = code.trim_end();
			if code.trim().is_empty() {
				return;
			}
			let mut echo = log_entry(Level::Info, "", code.to_owned());
			echo.kind = Kind::Input;
			state.push(model, echo);
			state.eval(cx, model, code);
		},
		#[cfg(feature = "console-luau")]
		Request::Store(node) => {
			if !cx.doc().contains(node) {
				return;
			}
			let Some(repl) = state.repl(model) else {
				return;
			};
			match repl.store(cx, node) {
				Ok((name, value)) => {
					let mut echo = log_entry(Level::Info, "", name);
					echo.kind = Kind::Input;
					state.push(model, echo);
					state.output(model, vec![Out::Result(vec![value])]);
				},
				Err(why) => state.output(model, vec![Out::Error { message: why, trace: Vec::new() }]),
			}
		},
		#[cfg(feature = "console-luau")]
		Request::Complete(input) => {
			let Some(repl) = state.repl(model) else {
				return;
			};
			model.completion = repl.complete(cx, &input);
		},
		#[cfg(feature = "console-luau")]
		Request::Expand(id) => {
			if let Some(repl) = state.repl(model) {
				let props = repl.expand(cx, id);
				model.props.insert(id, props);
			}
		},
		#[cfg(not(feature = "console-luau"))]
		Request::Store(_) | Request::Complete(_) | Request::Expand(_) => state.unavailable(model),
		Request::Clear => state.clear(model),
		Request::Preserve(on) => model.preserve = on,
	}
	cx.bump(&mut model.version);
}

/// Brings `model` up to date: the lines other domains logged and the app's
/// new log records.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let before = (state.next, model.entries.back().map(|e| e.count));
	for log in std::mem::take(&mut cx.core.logs) {
		state.push(model, log_entry(log.level, &log.source, log.text));
	}
	if aiden_trace::ring::last() > state.seen {
		for record in aiden_trace::ring::recent(state.seen) {
			state.seen = record.seq;
			let level = level_of(record.level);
			if state.quiet && matches!(level, Level::Info | Level::Debug) {
				continue;
			}
			let mut text = record.message;
			for (name, value) in &record.fields {
				text.push_str(if text.is_empty() { "" } else { " " });
				text.push_str(name);
				text.push('=');
				text.push_str(value);
			}
			let mut entry = log_entry(level, &record.target, text);
			entry.time = clock(record.at);
			state.push(model, entry);
		}
	}
	#[cfg(feature = "console-luau")]
	state.prune(model);
	if (state.next, model.entries.back().map(|e| e.count)) != before {
		cx.bump(&mut model.version);
	}
	cx.again(POLL[usize::from(cx.view.console_shows())]);
}
