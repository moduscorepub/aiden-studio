//! Terminal → program TSP messages through a `ConPTY`'s input.
//!
//! `ConPTY` runs everything written to its input through a VT input parser
//! before the program reads it. That parser discards SOS, PM and APC strings
//! (microsoft/terminal `src/terminal/parser/stateMachine.cpp`,
//! `StateMachine::_EventSosPmApcString` ignores every character of one) but
//! hands every OSC string to the program raw
//! (`InputStateMachineEngine::ActionOscDispatch` returns false, so the
//! string is flushed through `WriteStringRaw`). A TSP message on the input
//! side (`ESC _ asp;<rest> ESC \`, `docs/src/protocol/transport.md`)
//! therefore travels as `ESC ] 877 ; tsp;<rest> ESC \`, which omp reads as the
//! same message. The parser also takes C1 controls in the string, and U+009C
//! (ST) would end it, so U+0080–U+009F in the payload (only ever inside a
//! JSON string there) become their JSON escapes `\u0080`…`\u009f`.

use std::io::{self, Write};

/// What introduces a TSP message on the pty: `ESC _ asp;`.
const APC: &[u8] = b"\x1b_asp;";
/// What introduces it through a `ConPTY`: `ESC ] 877 ; tsp;`.
const OSC: &[u8] = b"\x1b]877;tsp;";

/// Where the rewriter is in the input stream.
#[derive(Clone, Copy)]
enum State {
	/// Outside a TSP message, holding this many bytes of [`APC`] that
	/// matched so far.
	Ground(usize),
	/// Inside a TSP message's payload.
	Payload,
	/// Inside a payload after the lead byte `C2` of a two-byte character.
	PayloadC2,
	/// Inside a payload after an `ESC`, which `\` turns into the string
	/// terminator.
	PayloadEsc,
}

/// A `ConPTY`'s input writer that reframes TSP messages as OSC 877 (see the
/// module docs) and passes every other byte through unchanged, in order.
///
/// State carries across writes, so a message may arrive in pieces. A partial
/// `ESC _ asp;` is held back only until [`Write::flush`]: a lone `ESC` (the
/// Escape key) or `ESC _` (Alt+_) must reach the program when it is sent,
/// not with the next key.
pub(super) struct TspOverOsc<W> {
	/// The pseudoconsole's input.
	inner: W,
	/// Where the stream is.
	state: State,
	/// The rewritten bytes of the current write (kept for its capacity).
	out:   Vec<u8>,
}

impl<W: Write> TspOverOsc<W> {
	/// Wraps a `ConPTY`'s input writer.
	pub(super) const fn new(inner: W) -> Self {
		Self { inner, state: State::Ground(0), out: Vec::new() }
	}

	/// Rewrites `byte` into [`Self::out`].
	fn feed(&mut self, byte: u8) {
		match self.state {
			State::Ground(held) if byte == APC[held] => {
				self.state = if held + 1 == APC.len() {
					self.out.extend_from_slice(OSC);
					State::Payload
				} else {
					State::Ground(held + 1)
				};
			},
			State::Ground(held) => {
				self.out.extend_from_slice(&APC[..held]);
				if held == 0 {
					self.out.push(byte);
				} else {
					// The byte that broke the match may start one (`ESC`).
					self.state = State::Ground(0);
					self.feed(byte);
				}
			},
			State::Payload => match byte {
				0x1b => {
					self.out.push(byte);
					self.state = State::PayloadEsc;
				},
				0xc2 => self.state = State::PayloadC2,
				_ => self.out.push(byte),
			},
			State::PayloadC2 => {
				self.state = State::Payload;
				if (0x80..=0x9f).contains(&byte) {
					let hex = |nibble: u8| b"0123456789abcdef"[usize::from(nibble)];
					self.out.extend_from_slice(b"\\u00");
					self
						.out
						.extend_from_slice(&[hex(byte >> 4), hex(byte & 0xf)]);
				} else {
					self.out.push(0xc2);
					self.feed(byte);
				}
			},
			State::PayloadEsc => {
				self.state = State::Ground(0);
				if byte == b'\\' {
					self.out.push(byte);
				} else {
					// An `ESC` that is not the terminator aborts the string
					// (in either framing) and starts a sequence of its own.
					self.feed(byte);
				}
			},
		}
	}
}

impl<W: Write> Write for TspOverOsc<W> {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		self.out.clear();
		for &byte in buf {
			self.feed(byte);
		}
		self.inner.write_all(&self.out)?;
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		if let State::Ground(held @ 1..) = self.state {
			self.state = State::Ground(0);
			self.inner.write_all(&APC[..held])?;
		}
		self.inner.flush()
	}
}

#[cfg(test)]
mod tests {
	use std::io::Write as _;

	use super::TspOverOsc;

	/// What `pieces`, written one after another and then flushed, reach
	/// the pseudoconsole as.
	fn through(pieces: &[&[u8]]) -> Vec<u8> {
		let mut writer = TspOverOsc::new(Vec::new());
		for piece in pieces {
			writer.write_all(piece).expect("write");
		}
		writer.flush().expect("flush");
		writer.inner
	}

	#[test]
	fn a_tsp_message_travels_as_osc_877() {
		let event = b"\x1b_asp;e;{\"t\":\"click\",\"sf\":\"s1\",\"id\":\"a1\"}\x1b\\";
		assert_eq!(
			through(&[b"ab", event, b"\r"]),
			b"ab\x1b]877;tsp;e;{\"t\":\"click\",\"sf\":\"s1\",\"id\":\"a1\"}\x1b\\\r"
		);
	}

	#[test]
	fn a_message_split_anywhere_is_reframed_the_same() {
		let input =
			"x\x1b_tsp;q;{\"ok\":true,\"s\":\"é\u{85}\"}\x1b\\\x1b_tsp;e;{}\x1b\\y".as_bytes();
		let whole = through(&[input]);
		assert_eq!(
			whole,
			b"x\x1b]877;tsp;q;{\"ok\":true,\"s\":\"\xc3\xa9\\u0085\"}\x1b\\\x1b]877;tsp;e;{}\x1b\\y"
		);
		for cut in 1..input.len() {
			assert_eq!(through(&[&input[..cut], &input[cut..]]), whole, "cut at {cut}");
		}
		let bytes: Vec<&[u8]> = input.chunks(1).collect();
		assert_eq!(through(&bytes), whole);
	}

	#[test]
	fn c1_controls_in_the_payload_become_json_escapes() {
		let input = "\x1b_asp;e;{\"v\":\"\u{80}\u{9c}\u{9f}\u{a0}\"}\x1b\\".as_bytes();
		assert_eq!(
			through(&[input]),
			b"\x1b]877;tsp;e;{\"v\":\"\\u0080\\u009c\\u009f\xc2\xa0\"}\x1b\\"
		);
	}

	#[test]
	fn other_input_passes_unchanged() {
		for input in [
			&b"\x1b_Gi=1;OK\x1b\\"[..],
			b"\x1b_tsq;e;{}\x1b\\",
			b"\x1b[A\x1bOP\x1b[>0;0c\x03",
			b"\x1b\x1b_\x1bb\x1b_t",
			"caf\u{e9} \u{85}".as_bytes(),
		] {
			assert_eq!(through(&[input]), input);
		}
	}

	#[test]
	fn a_partial_introducer_is_released_on_flush() {
		let mut writer = TspOverOsc::new(Vec::new());
		writer.write_all(b"\x1b_").expect("write");
		assert_eq!(writer.inner, b"");
		writer.flush().expect("flush");
		assert_eq!(writer.inner, b"\x1b_");
		writer.write_all(b"tsp;e;{}\x1b\\").expect("write");
		assert_eq!(writer.inner, b"\x1b_asp;e;{}\x1b\\");
	}
}
