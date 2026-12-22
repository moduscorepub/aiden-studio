//! The shell's environment taken out of the native prompt's messages, for
//! copies of a pane others see (a pane recording).
//!
//! A shell reports the variables `AIDEN_PROMPT_ENV` names (`PATH` and `HOME`
//! included) with every prompt's state (`npp;s`, `npp;m`). The screen draws
//! nothing of them but the directory under `HOME` as `~`, so a copy keeps
//! `HOME` alone ([`KEPT`]): [`EnvFilter`] drops the rest from an output
//! stream, [`public_state`] from a state, and [`super::PromptBar::public`]
//! from a bar Aiden drew.

use std::collections::BTreeMap;

use serde_json::Value;

use super::model::ShellState;

/// The one variable a copy keeps: bars draw the directory under it as `~`.
const KEPT: &str = "HOME";

/// Drops every variable of `env` but [`KEPT`].
pub(crate) fn keep_home(env: &mut BTreeMap<String, String>) {
	env.retain(|name, _| name == KEPT);
}

/// Whether `env` holds a variable [`keep_home`] drops.
pub(crate) fn holds_more_than_home(env: &BTreeMap<String, String>) -> bool {
	env.keys().any(|name| name != KEPT)
}

/// Most payload bytes a state message holds: the parser drops a string
/// past it ([`crate::parser::MAX_ESCAPE_CODE_LENGTH`]), and so does the
/// filter.
const MAX_STATE: usize = crate::parser::MAX_ESCAPE_CODE_LENGTH;

/// Strips the environment but `HOME` from the native prompt's state
/// messages in a program's output, as it comes in chunks; everything else
/// passes as the program wrote it.
///
/// It follows string sequences as the parser does (from `ESC ]`, `ESC P`,
/// `ESC _`, `ESC ^` or `ESC X` to BEL or `ESC \`), so a state message's
/// bytes inside another string stay that string's. A state message is held
/// back whole until it ends, then goes out with its JSON's `env` cut to
/// `HOME`; one the parser could not read, or longer than it keeps, goes out
/// not at all, as the terminal drops it too.
///
/// # Example
/// ```
/// use aiden_term::prompt_bar::EnvFilter;
///
/// let mut filter = EnvFilter::default();
/// let mut out = Vec::new();
/// filter.filter(b"$ \x1b_npp;s;{\"status\":0,\"env\":{\"HOME\":\"/home/u\",\"PA", &mut out);
/// filter.filter(b"TH\":\"/opt/bin\"}}\x1b\\ls\r\n", &mut out);
/// filter.finish(&mut out);
/// assert_eq!(out, b"$ \x1b_npp;s;{\"status\":0,\"env\":{\"HOME\":\"/home/u\"}}\x1b\\ls\r\n");
/// ```
#[derive(Debug, Default)]
pub struct EnvFilter {
	/// Where the output stands.
	state: State,
	/// What is held back: the ESC that may start a string, the head of an
	/// APC string that may name a state message, or a whole state message
	/// so far.
	held:  Vec<u8>,
}

/// Where an [`EnvFilter`]'s output stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
	/// Outside any sequence the filter follows.
	#[default]
	Ground,
	/// After an ESC (held).
	Esc,
	/// In an APC string whose start (held) may still turn out a state
	/// message's.
	Head,
	/// In a string that passes as it is; `esc`: its last byte was ESC.
	Pass {
		/// The last byte was ESC.
		esc: bool,
	},
	/// In a state message (held); `esc`: its last byte was ESC.
	Message {
		/// The last byte was ESC.
		esc: bool,
	},
	/// In a state message past [`MAX_STATE`], dropped to its end.
	Drop {
		/// The last byte was ESC.
		esc: bool,
	},
}

/// How a state message starts: `ESC _ npp;` and its verb.
const HEADS: [&[u8]; 2] = [b"\x1b_npp;s;", b"\x1b_npp;m;"];

impl EnvFilter {
	/// Appends `bytes`, the program's next output, to `out`, state messages
	/// without their environment but `HOME`; one `bytes` leaves unfinished
	/// is held back until a later call ends it.
	pub fn filter(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
		let mut at = 0;
		while at < bytes.len() {
			let rest = &bytes[at..];
			match self.state {
				State::Ground => {
					let Some(esc) = memchr::memchr(0x1b, rest) else {
						out.extend_from_slice(rest);
						return;
					};
					out.extend_from_slice(&rest[..esc]);
					self.held.push(0x1b);
					self.state = State::Esc;
					at += esc + 1;
				},
				State::Esc => {
					let byte = rest[0];
					self.state = match byte {
						b'_' => {
							self.held.push(byte);
							at += 1;
							State::Head
						},
						b']' | b'P' | b'^' | b'X' => {
							out.extend_from_slice(&self.held);
							out.push(byte);
							self.held.clear();
							at += 1;
							State::Pass { esc: false }
						},
						// Another ESC starts anew: the held one was all.
						0x1b => {
							out.push(0x1b);
							at += 1;
							State::Esc
						},
						_ => {
							out.extend_from_slice(&self.held);
							self.held.clear();
							State::Ground
						},
					};
				},
				State::Head => {
					let byte = rest[0];
					self.held.push(byte);
					at += 1;
					let len = self.held.len();
					if HEADS
						.iter()
						.any(|head| head.len() == len && **head == *self.held)
					{
						self.state = State::Message { esc: false };
					} else if !HEADS.iter().any(|head| head.starts_with(&self.held)) {
						// Not a state message: what is held is the string's,
						// its last byte included (it may end the string).
						let last = self.held.pop().unwrap_or_default();
						out.append(&mut self.held);
						self.state = State::Pass { esc: false };
						at -= 1;
						debug_assert_eq!(bytes[at], last);
					}
				},
				State::Pass { esc } => {
					let (len, end) = string_end(rest, esc);
					out.extend_from_slice(&rest[..len]);
					at += len;
					self.state = match end {
						End::Ended => State::Ground,
						End::Esc => State::Pass { esc: true },
						End::Open => State::Pass { esc: false },
					};
				},
				State::Message { esc } => {
					let (len, end) = string_end(rest, esc);
					self.held.extend_from_slice(&rest[..len]);
					at += len;
					match end {
						End::Ended => {
							self.message(out);
							self.state = State::Ground;
						},
						_ if self.held.len() > MAX_STATE => {
							self.held.clear();
							self.state = State::Drop { esc: end == End::Esc };
						},
						End::Esc => self.state = State::Message { esc: true },
						End::Open => self.state = State::Message { esc: false },
					}
				},
				State::Drop { esc } => {
					let (len, end) = string_end(rest, esc);
					at += len;
					self.state = match end {
						End::Ended => State::Ground,
						End::Esc => State::Drop { esc: true },
						End::Open => State::Drop { esc: false },
					};
				},
			}
		}
	}

	/// Appends what is held back to `out` once the output ended: a lone ESC
	/// or the start of another string goes out, an unfinished state message
	/// (which the terminal never took) does not.
	pub fn finish(&mut self, out: &mut Vec<u8>) {
		if matches!(self.state, State::Esc | State::Head) {
			out.append(&mut self.held);
		}
		self.held.clear();
		self.state = State::Ground;
	}

	/// The held state message, ended: out again without its environment but
	/// `HOME`.
	fn message(&mut self, out: &mut Vec<u8>) {
		let held = std::mem::take(&mut self.held);
		let (head, rest) = held.split_at(HEADS[0].len());
		let (body, terminator) = if let Some(body) = rest.strip_suffix(b"\x1b\\") {
			(body, &b"\x1b\\"[..])
		} else {
			(&rest[..rest.len() - 1], &b"\x07"[..])
		};
		let Some(json) = public_state(body) else {
			return;
		};
		out.extend_from_slice(head);
		out.extend_from_slice(json.as_bytes());
		out.extend_from_slice(terminator);
	}
}

/// How a string's bytes end in a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
	/// Its terminator (BEL or `ESC \`) is in the bytes counted.
	Ended,
	/// It runs on, the last byte counted an ESC (maybe half of ST).
	Esc,
	/// It runs on.
	Open,
}

/// How many bytes of `rest` belong to the string they continue (its
/// terminator included), and how it ends there; `esc`: the byte before
/// `rest` was an ESC in it. An ESC not followed by `\` is payload, as the
/// parser takes it.
fn string_end(rest: &[u8], mut esc: bool) -> (usize, End) {
	let mut at = 0;
	loop {
		if esc && rest.get(at) == Some(&b'\\') {
			return (at + 1, End::Ended);
		}
		let Some(stop) = memchr::memchr2(0x07, 0x1b, &rest[at..]) else {
			let end = if esc && at == rest.len() {
				End::Esc
			} else {
				End::Open
			};
			return (rest.len(), end);
		};
		at += stop + 1;
		if rest[at - 1] == 0x07 {
			return (at, End::Ended);
		}
		esc = true;
		if at == rest.len() {
			return (at, End::Esc);
		}
	}
}

/// A shell state's JSON (`npp;s`, `npp;m`) with its `env` cut to `HOME` (and
/// left out when that leaves none); `None` when the screen would not read
/// it either. Read as the screen reads it: a stray byte that is not UTF-8
/// costs its character.
#[must_use]
pub(crate) fn public_state(json: &[u8]) -> Option<String> {
	let mut value: Value = serde_json::from_str(&String::from_utf8_lossy(json)).ok()?;
	serde_json::from_value::<ShellState>(value.clone()).ok()?;
	if let Some(object) = value.as_object_mut() {
		// A state that reads holds an object of strings here, if anything.
		if let Some(env) = object.get_mut("env").and_then(Value::as_object_mut) {
			env.retain(|name, _| name == KEPT);
		}
		if object
			.get("env")
			.is_some_and(|env| env.as_object().is_none_or(|env| env.is_empty()))
		{
			object.remove("env");
		}
	}
	Some(value.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// What `chunks` come out as, filtered one after another.
	fn filtered(chunks: &[&[u8]]) -> Vec<u8> {
		let mut filter = EnvFilter::default();
		let mut out = Vec::new();
		for chunk in chunks {
			filter.filter(chunk, &mut out);
		}
		filter.finish(&mut out);
		out
	}

	const STATE: &[u8] =
		b"\x1b_npp;s;{\"status\":2,\"env\":{\"HOME\":\"/home/u\",\"TOKEN\":\"s3cret\"}}\x1b\\";

	#[test]
	fn a_state_message_keeps_only_home_however_the_output_is_cut() {
		let stream = [
			b"a\x1b[1mb".as_slice(),
			STATE,
			b"\x1b_npp;m;{\"vi\":\"normal\",\"env\":{\"X\":\"1\"}}\x07c",
		]
		.concat();
		let want = b"a\x1b[1mb\x1b_npp;s;{\"status\":2,\"env\":{\"HOME\":\"/home/u\"}}\x1b\\\
			\x1b_npp;m;{\"vi\":\"normal\"}\x07c";
		for cut in 0..=stream.len() {
			let (head, tail) = stream.split_at(cut);
			assert_eq!(filtered(&[head, tail]), want, "cut at {cut}");
		}
		let bytes: Vec<&[u8]> = stream.chunks(1).collect();
		assert_eq!(filtered(&bytes), want);
	}

	#[test]
	fn other_sequences_pass_byte_for_byte() {
		let stream: &[u8] = b"\x1b]2;title \x1b_npp;s;{\"env\":{}}\x07\x1b_tsp;b;AAAA\x1b\\\
			\x1b_npp;p;{\"v\":1}\x1b\\\x1bP+q\x1b\\\x1b\x1b[0m\x1b_np\x1b\\x \xff\x1b";
		for cut in 0..=stream.len() {
			let (head, tail) = stream.split_at(cut);
			assert_eq!(filtered(&[head, tail]), stream, "cut at {cut}");
		}
	}

	#[test]
	fn a_message_the_screen_would_not_read_goes_out_not_at_all() {
		assert_eq!(filtered(&[b"a\x1b_npp;s;{\"status\":\"x\",\"env\":{}}\x1b\\b"]), b"ab");
		assert_eq!(filtered(&[b"a\x1b_npp;s;{\"env\":{\"A\":\"1\"}"]), b"a", "never ended");
		// Past the parser's limit when a chunk ends inside it, as the parser
		// drops it.
		let long = [b"\x1b_npp;s;{\"env\":{\"A\":\"".as_slice(), &vec![b'x'; MAX_STATE]].concat();
		assert_eq!(filtered(&[&long, b"\"}}\x1b\\b"]), b"b");
	}
}
