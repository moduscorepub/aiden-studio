//! Program → terminal output through a `ConPTY`: the legacy console's black
//! background arrives as the default background.
//!
//! A console's colors start out as its legacy attributes, whose default
//! background is color index 0, black. Programs that read them and write
//! VT turn that default into an explicit `SGR 40`, and a `ConPTY` hands it on
//! as such, both one passing the program's VT through verbatim (Windows
//! Terminal's) and one re-rendering the screen (conhost since
//! microsoft/terminal#6506, before which it rendered a black background as
//! the default one). Windows PowerShell 5.1 ships such a program:
//! `PSReadLine` 2.0.0 draws the command line in `Console.ForegroundColor`
//! and `Console.BackgroundColor` (`ESC [37m ESC [40m`, `ForceRender` in
//! `Render.cs`) and blanks the cells Backspace and Delete emptied with spaces
//! in those colors (`ReallyRender`), so everything it drew, the erased
//! cells included, carried an opaque black over a translucent window
//! (`PSReadLine` 2.0.3 writes `SGR 39;49` instead,
//! `PowerShell/PSReadLine#1626`). Colors set through the console API already
//! take the legacy default background as the default one
//! (microsoft/terminal#6698); this reader does the same for an `SGR 40`
//! written as VT, turning it into `SGR 49`. Every other byte passes
//! unchanged and in order: other SGR parameters (an extended color's
//! arguments included, read as the screen reads them: `screen/sgr.rs`), SGR
//! forms with a private marker or intermediates, and other sequences.

use std::io::{self, Read};

/// Escape.
const ESC: u8 = 0x1b;
/// The longest unfinished escape sequence held back for the next read; a
/// longer one is handed out as it is.
const MAX_HELD: usize = 256;

/// A `ConPTY`'s output reader turning each `SGR 40` into `SGR 49` (see the
/// module docs), in place: the rewrite keeps every length.
///
/// An escape sequence still unfinished at the end of a read is held back
/// until the rest arrives (or the output ends), so one split across reads
/// is rewritten as if it came whole.
pub(super) struct BlackAsDefault<R> {
	/// The pseudoconsole's output.
	inner: R,
	/// The unfinished escape sequence that ended the last read.
	held:  Vec<u8>,
}

impl<R: Read> BlackAsDefault<R> {
	/// Wraps a `ConPTY`'s output reader.
	pub(super) const fn new(inner: R) -> Self {
		Self { inner, held: Vec::new() }
	}
}

impl<R: Read> Read for BlackAsDefault<R> {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		loop {
			let held = self.held.len();
			if buf.len() <= held {
				// No room to complete it: it goes out as it is.
				let n = buf.len();
				buf.copy_from_slice(&self.held[..n]);
				self.held.drain(..n);
				return Ok(n);
			}
			buf[..held].copy_from_slice(&self.held);
			self.held.clear();
			let read = match self.inner.read(&mut buf[held..]) {
				Ok(read) => read,
				Err(e) => {
					self.held.extend_from_slice(&buf[..held]);
					return Err(e);
				},
			};
			if read == 0 {
				// The output ended: what was held goes out as it is.
				return Ok(held);
			}
			let len = held + read;
			let done = rewrite(&mut buf[..len]);
			self.held.extend_from_slice(&buf[done..len]);
			if done > 0 {
				return Ok(done);
			}
		}
	}
}

/// Rewrites every complete SGR sequence (`ESC [ … m`) in `bytes` with
/// [`black_to_default`]; returns how many leading bytes are final: all but
/// an unfinished escape sequence at the end no longer than [`MAX_HELD`].
fn rewrite(bytes: &mut [u8]) -> usize {
	let mut at = 0;
	while let Some(found) = bytes[at..].iter().position(|&b| b == ESC) {
		let esc = at + found;
		match bytes.get(esc + 1) {
			None => return final_len(bytes.len(), esc),
			Some(b'[') => {},
			Some(_) => {
				at = esc + 1;
				continue;
			},
		}
		let params = esc + 2;
		// Parameter and intermediate bytes run up to the final byte; anything
		// else ends the scan of this sequence (an `ESC` starts the next).
		let Some(end) = bytes[params..]
			.iter()
			.position(|b| !(0x20..=0x3f).contains(b))
			.map(|n| params + n)
		else {
			return final_len(bytes.len(), esc);
		};
		if bytes[end] == b'm' {
			black_to_default(&mut bytes[params..end]);
		}
		at = end;
	}
	bytes.len()
}

/// How many of `len` bytes are final when an escape sequence starting at
/// `esc` is unfinished: those before it, or all when it is longer than
/// [`MAX_HELD`].
const fn final_len(len: usize, esc: usize) -> usize {
	if len - esc > MAX_HELD { len } else { esc }
}

/// Where [`black_to_default`] is among an extended color's arguments.
#[derive(Clone, Copy)]
enum Args {
	/// Outside one.
	None,
	/// The next group selects its form (`5`: one index, `2`: three channels).
	Selector,
	/// This many arguments are left.
	Left(u8),
}

/// Turns each SGR parameter 40 among `params` (the bytes between `ESC [`
/// and `m`) into 49, skipping the arguments of `;`-separated extended
/// colors (`38`, `48` and `58` followed by `5;n` or `2;r;g;b`) as
/// `screen/sgr.rs` consumes them. Parameters with a private marker or
/// intermediates are not SGR and stay as they are.
fn black_to_default(params: &mut [u8]) {
	if params.first().is_some_and(|b| b"<=>?".contains(b))
		|| params.iter().any(|b| (0x20..=0x2f).contains(b))
	{
		return;
	}
	let mut args = Args::None;
	for group in params.split_mut(|&b| b == b';') {
		let digits = group.iter().position(|&b| b == b':').unwrap_or(group.len());
		let value = number(&group[..digits]);
		let plain = digits == group.len();
		match args {
			Args::Left(n) => {
				args = if n > 1 { Args::Left(n - 1) } else { Args::None };
				continue;
			},
			Args::Selector => {
				args = match value {
					Some(5) => Args::Left(1),
					Some(2) => Args::Left(3),
					_ => Args::None,
				};
				continue;
			},
			Args::None => {},
		}
		match value {
			Some(38 | 48 | 58) if plain => args = Args::Selector,
			// The digits of 40 end in its 0.
			Some(40) => group[digits - 1] = b'9',
			_ => {},
		}
	}
}

/// The value of the decimal `digits` (empty: 0, as the parser reads an
/// omitted parameter); `None` when they hold anything else.
fn number(digits: &[u8]) -> Option<u32> {
	digits.iter().try_fold(0u32, |n, &b| {
		b.is_ascii_digit()
			.then(|| n.saturating_mul(10).saturating_add(u32::from(b - b'0')))
	})
}

#[cfg(test)]
mod tests {
	use std::{collections::VecDeque, io::Read as _};

	use super::{BlackAsDefault, MAX_HELD};
	use crate::{Color, Screen};

	/// A reader handing out its pieces in order, no read crossing from one
	/// into the next.
	struct Pieces(VecDeque<Vec<u8>>);

	impl std::io::Read for Pieces {
		fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
			let Some(piece) = self.0.front_mut() else {
				return Ok(0);
			};
			let n = piece.len().min(buf.len());
			buf[..n].copy_from_slice(&piece[..n]);
			piece.drain(..n);
			if piece.is_empty() {
				self.0.pop_front();
			}
			Ok(n)
		}
	}

	/// What `pieces`, read one after another to the end into a buffer as
	/// large as the reader thread's, come out as.
	fn through(pieces: &[&[u8]]) -> Vec<u8> {
		let mut reader = BlackAsDefault::new(Pieces(pieces.iter().map(|p| p.to_vec()).collect()));
		let (mut out, mut buf) = (Vec::new(), vec![0; 64 * 1024]);
		loop {
			match reader.read(&mut buf).expect("read") {
				0 => return out,
				n => out.extend_from_slice(&buf[..n]),
			}
		}
	}

	#[test]
	fn psreadline_blanks_erased_cells_in_the_default_background() {
		// PSReadLine 2.0.0 after typing `ab` and Backspace: its colors,
		// `a` in the command color, then a space in its colors over `b`.
		let out = through(&[
			b"PS C:\\> \x1b[37m\x1b[40m\x1b[93mab\x1b[37m\x1b[40m",
			b"\x08\x08\x1b[93ma\x1b[37m\x1b[40m \x08",
		]);
		let mut screen = Screen::new(20, 1);
		screen.feed(&out);
		let runs = screen.runs(0);
		let text: String = runs.iter().map(|r| r.text.as_str()).collect();
		assert_eq!(text, "PS C:\\> a ");
		assert!(runs.iter().all(|r| r.pen.bg == Color::Default));
	}

	#[test]
	fn only_the_black_background_parameter_changes() {
		for (input, output) in [
			(&b"\x1b[40m"[..], &b"\x1b[49m"[..]),
			(b"\x1b[0;40;1m", b"\x1b[0;49;1m"),
			(b"\x1b[;040m", b"\x1b[;049m"),
			(b"\x1b[40:1m", b"\x1b[49:1m"),
			(b"\x1b[38;5;40;40m", b"\x1b[38;5;40;49m"),
			(b"\x1b[48;2;40;40;40;40m", b"\x1b[48;2;40;40;40;49m"),
			(b"\x1b[58;7;40m", b"\x1b[58;7;49m"),
		] {
			assert_eq!(through(&[input]), output, "{}", String::from_utf8_lossy(input));
		}
	}

	#[test]
	fn other_sequences_and_text_pass_unchanged() {
		for input in [
			&b"40 \x1b[40;1H\x1b[40X\x1b[1;40r"[..],
			b"\x1b[38;2;40;40;40m\x1b[48;5;40m\x1b[58:2::40:40:40m\x1b[48:5:40m",
			b"\x1b[140m\x1b[400m\x1b[41m\x1b[100m\x1b[4;0m",
			b"\x1b[>4;40m\x1b[?40m\x1b[40 m",
			b"\x1b]2;40m\x07\x1b(0\x1b\x1b[40",
			"caf\u{e9} 40m".as_bytes(),
		] {
			assert_eq!(through(&[input]), input, "{}", String::from_utf8_lossy(input));
		}
	}

	#[test]
	fn a_sequence_split_anywhere_is_rewritten_the_same() {
		let input = b"x\x1b[37m\x1b[40m \x1b[48;2;1;40;3m\x1b[1;40H\x1b[0;40my";
		let whole = through(&[input]);
		assert_eq!(whole, b"x\x1b[37m\x1b[49m \x1b[48;2;1;40;3m\x1b[1;40H\x1b[0;49my");
		for cut in 1..input.len() {
			assert_eq!(through(&[&input[..cut], &input[cut..]]), whole, "cut at {cut}");
		}
		let bytes: Vec<&[u8]> = input.chunks(1).collect();
		assert_eq!(through(&bytes), whole);
	}

	#[test]
	fn text_before_an_unfinished_sequence_is_not_held() {
		let pieces = [b"ab\x1b[4".to_vec(), b"0m".to_vec()];
		let mut reader = BlackAsDefault::new(Pieces(pieces.into()));
		let mut buf = [0; 64];
		let n = reader.read(&mut buf).expect("read");
		assert_eq!(&buf[..n], b"ab");
		let n = reader.read(&mut buf).expect("read");
		assert_eq!(&buf[..n], b"\x1b[49m");
	}

	#[test]
	fn an_overlong_or_unended_sequence_goes_out_as_it_is() {
		let mut long = b"\x1b[".to_vec();
		long.extend(std::iter::repeat_n(b'1', MAX_HELD));
		let tail = [&b";40m"[..]];
		let out = through(&[&long, tail[0]]);
		assert_eq!(out, [long.as_slice(), b";40m"].concat());
		assert_eq!(through(&[b"a\x1b[4"]), b"a\x1b[4");
	}
}
