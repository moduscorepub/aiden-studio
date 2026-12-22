//! Bytes ↔ text: binary sniffing, encoding detection, streaming decode,
//! line-ending and indentation detection, and streaming encode.
//!
//! Detection is deliberately simple and honest: a BOM picks UTF-8 /
//! UTF-16LE / UTF-16BE; otherwise text that is valid UTF-8 is UTF-8;
//! anything else is Windows-1252 (which maps every byte, so it never fails).
//! No statistical guessing.
//!
//! Text keeps its line endings exactly: the rope holds `\r\n` and lone `\r`
//! as found, so saving never normalizes. [`Meta`] records what was found
//! (encoding, BOM, dominant ending, final newline) and [`encode`] writes the
//! same encoding and BOM back, so `encode(decode(x)) == x` byte for byte
//! whenever the decode was not lossy.
//!
//! The [`Decoder`] is streaming: the hub feeds 1 MiB blocks and forwards
//! each block's text before the file is read to the end. Auto-detected UTF-8
//! is validated incrementally and returned without copying; if an invalid
//! sequence turns up later, [`Decoder::feed`] reports [`Restart`] and the
//! caller starts over with Windows-1252.

use std::borrow::Cow;

pub use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

use crate::{
	lines,
	rope::{Builder, Chunks, Rope},
};

/// Lines of indentation looked at by [`Indent::detect`].
pub const INDENT_SAMPLE: usize = 1000;
/// Lines [`Indent::detect`] reads at most looking for them (a log with no
/// indented line would otherwise be read whole, on the UI thread).
pub const INDENT_LINES: usize = 100_000;

/// A line-ending style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Eol {
	/// `\n` (also the style of a file without line breaks).
	#[default]
	Lf,
	/// `\r\n`.
	CrLf,
	/// A lone `\r`.
	Cr,
	/// More than one style.
	Mixed,
}

impl Eol {
	/// The terminator (`\n` for [`Eol::Mixed`], which has no single one).
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Lf | Self::Mixed => "\n",
			Self::CrLf => "\r\n",
			Self::Cr => "\r",
		}
	}

	/// The stable English label. For display, use [`Self::localized_label`].
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Lf => "LF",
			Self::CrLf => "CRLF",
			Self::Cr => "CR",
			Self::Mixed => "Mixed",
		}
	}

	/// The status-bar label in the active locale.
	#[must_use]
	pub fn localized_label(self) -> Cow<'static, str> {
		match self {
			Self::Mixed => aiden_i18n::tr!("encoding.mixed"),
			_ => Cow::Borrowed(self.label()),
		}
	}
}

/// Counts of each line ending, fed text in pieces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EolCounts {
	/// `\n` endings.
	pub lf:   usize,
	/// `\r\n` endings.
	pub crlf: usize,
	/// Lone `\r` endings.
	pub cr:   usize,
	/// The last piece ended with `\r` (it may pair with a `\n` next).
	open_cr:  bool,
}

impl EolCounts {
	/// Counts the endings of a whole text.
	#[must_use]
	pub fn of(rope: &Rope) -> Self {
		let mut counts = Self::default();
		for chunk in rope.chunks() {
			counts.feed(chunk);
		}
		counts
	}

	/// Counts the endings in the next piece of text.
	pub fn feed(&mut self, s: &str) {
		let mut b = s.as_bytes();
		if b.is_empty() {
			return;
		}
		if std::mem::take(&mut self.open_cr) {
			if b[0] == b'\n' {
				self.crlf += 1;
				b = &b[1..];
			} else {
				self.cr += 1;
			}
		}
		for brk in lines::breaks(b) {
			match brk.len() {
				2 => self.crlf += 1,
				_ if b[brk.start] == b'\n' => self.lf += 1,
				_ if brk.end == b.len() => self.open_cr = true,
				_ => self.cr += 1,
			}
		}
	}

	/// Counts with a trailing `\r` settled as lone.
	#[must_use]
	pub fn settled(mut self) -> Self {
		if std::mem::take(&mut self.open_cr) {
			self.cr += 1;
		}
		self
	}

	/// The style: the one kind found, [`Eol::Mixed`] for several,
	/// [`Eol::Lf`] for none.
	#[must_use]
	pub fn eol(&self) -> Eol {
		let s = self.settled();
		match (s.lf > 0, s.crlf > 0, s.cr > 0) {
			(_, false, false) => Eol::Lf,
			(false, true, false) => Eol::CrLf,
			(false, false, true) => Eol::Cr,
			_ => Eol::Mixed,
		}
	}

	/// The most common ending (never [`Eol::Mixed`]; ties prefer LF, then
	/// CRLF): what Enter inserts.
	#[must_use]
	pub fn dominant(&self) -> Eol {
		let s = self.settled();
		if s.lf >= s.crlf && s.lf >= s.cr {
			Eol::Lf
		} else if s.crlf >= s.cr {
			Eol::CrLf
		} else {
			Eol::Cr
		}
	}
}

/// How a text file is stored: what [`encode`] needs to write it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Meta {
	/// The encoding.
	pub encoding:      &'static Encoding,
	/// Whether the file starts with a byte-order mark.
	pub bom:           bool,
	/// Line-ending style found.
	pub eol:           Eol,
	/// The dominant ending (never [`Eol::Mixed`]): what Enter inserts.
	pub newline:       Eol,
	/// Whether the text ended with a line break.
	pub final_newline: bool,
}

impl Default for Meta {
	/// A new file: UTF-8, no BOM, LF, final newline.
	fn default() -> Self {
		Self {
			encoding:      UTF_8,
			bom:           false,
			eol:           Eol::Lf,
			newline:       Eol::Lf,
			final_newline: true,
		}
	}
}

impl Meta {
	/// What Enter inserts.
	#[must_use]
	pub const fn newline_str(&self) -> &'static str {
		self.newline.as_str()
	}
}

/// The BOM of `encoding`, if it has one.
fn bom_of(encoding: &'static Encoding) -> Option<&'static [u8]> {
	if std::ptr::eq(encoding, UTF_8) {
		Some(b"\xef\xbb\xbf")
	} else if std::ptr::eq(encoding, UTF_16LE) {
		Some(b"\xff\xfe")
	} else if std::ptr::eq(encoding, UTF_16BE) {
		Some(b"\xfe\xff")
	} else {
		None
	}
}

/// The encoding whose BOM starts `head`, and the BOM's length.
fn sniff_bom(head: &[u8]) -> Option<(&'static Encoding, usize)> {
	[UTF_8, UTF_16LE, UTF_16BE].into_iter().find_map(|enc| {
		let bom = bom_of(enc)?;
		head.starts_with(bom).then_some((enc, bom.len()))
	})
}

/// The UTF-8 assumption failed mid-file: start over with
/// `Decoder::with_encoding(WINDOWS_1252)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Restart;

impl std::fmt::Display for Restart {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&aiden_i18n::tr!(
			"encoding.restart",
			assumed = "UTF-8",
			fallback = "Windows-1252",
		))
	}
}

impl std::error::Error for Restart {}

/// Where decoding stands.
enum Mode {
	/// Waiting for the first bytes to look for a BOM.
	Sniff,
	/// Auto-detected UTF-8, validated in place; invalid input restarts.
	Utf8,
	/// Any encoding through `encoding_rs`, replacing invalid input.
	Coder(encoding_rs::Decoder),
	/// Restart was reported.
	Failed,
}

/// Streaming decoder: feed blocks, get text per block.
pub struct Decoder {
	/// State.
	mode:     Mode,
	/// The encoding asked for (`None`: detect).
	fixed:    Option<&'static Encoding>,
	/// The encoding in use.
	encoding: &'static Encoding,
	/// A BOM was found.
	bom:      bool,
	/// Replacement characters were produced.
	lossy:    bool,
	/// Bytes held back: the BOM window, or an incomplete UTF-8 sequence.
	held:     ([u8; 4], usize),
	/// Output buffer for decoded or joined text.
	out:      String,
	/// Line endings so far.
	eol:      EolCounts,
	/// The text so far ends with a line break.
	ends_nl:  bool,
}

impl Default for Decoder {
	fn default() -> Self {
		Self::new()
	}
}

impl Decoder {
	/// A decoder detecting the encoding (BOM, else UTF-8, else
	/// [`Restart`]).
	#[must_use]
	pub fn new() -> Self {
		Self {
			mode:     Mode::Sniff,
			fixed:    None,
			encoding: UTF_8,
			bom:      false,
			lossy:    false,
			held:     ([0; 4], 0),
			out:      String::new(),
			eol:      EolCounts::default(),
			ends_nl:  false,
		}
	}

	/// A decoder for `encoding` (its own BOM is still recognized and
	/// skipped; invalid input becomes U+FFFD and marks the text lossy).
	#[must_use]
	pub fn with_encoding(encoding: &'static Encoding) -> Self {
		Self { fixed: Some(encoding), encoding, ..Self::new() }
	}

	/// The encoding in use (UTF-8 until the first block says otherwise).
	#[must_use]
	pub const fn encoding(&self) -> &'static Encoding {
		self.encoding
	}

	/// Whether a BOM was found.
	#[must_use]
	pub const fn bom(&self) -> bool {
		self.bom
	}

	/// Whether invalid input was replaced (saving would not round-trip).
	#[must_use]
	pub const fn lossy(&self) -> bool {
		self.lossy
	}

	/// Decodes the next block; `last` marks the end of the file. The text
	/// borrows the block when it is valid UTF-8 as is.
	///
	/// # Errors
	///
	/// [`Restart`] when auto-detected UTF-8 turns out invalid; the decoder
	/// is then spent.
	///
	/// # Panics
	///
	/// When fed after [`Restart`].
	pub fn feed<'a>(&'a mut self, block: &'a [u8], last: bool) -> Result<&'a str, Restart> {
		self.out.clear();
		let mut block = block;
		if matches!(self.mode, Mode::Sniff) {
			let (buf, n) = &mut self.held;
			let take = (3 - *n).min(block.len());
			buf[*n..*n + take].copy_from_slice(&block[..take]);
			*n += take;
			block = &block[take..];
			if *n < 3 && !last {
				return Ok("");
			}
			self.start();
		}
		let text = match &mut self.mode {
			Mode::Utf8 => self.feed_utf8(block, last)?,
			Mode::Coder(_) => {
				self.feed_coder(block, last);
				None
			},
			Mode::Sniff => unreachable!("started"),
			Mode::Failed => panic!("Decoder fed after Restart"),
		};
		let text = match text {
			Some(range) => {
				// SAFETY: `feed_utf8` validated `block[range]` as UTF-8.
				unsafe { std::str::from_utf8_unchecked(&block[range]) }
			},
			None => self.out.as_str(),
		};
		self.eol.feed(text);
		if let Some(&b) = text.as_bytes().last() {
			self.ends_nl = lines::is_break_byte(b);
		}
		Ok(text)
	}

	/// Picks the mode from the held first bytes (BOM or not).
	fn start(&mut self) {
		let (buf, n) = self.held;
		let head = &buf[..n];
		let bom = match self.fixed {
			Some(enc) => bom_of(enc)
				.filter(|b| head.starts_with(b))
				.map(|b| (enc, b.len())),
			None => sniff_bom(head),
		};
		let skip = bom.map_or_default(|(_, len)| len);
		self.bom = bom.is_some();
		self.encoding = bom.map_or_else(|| self.fixed.unwrap_or(UTF_8), |(enc, _)| enc);
		// The held bytes after the BOM are the text's first bytes.
		let rest = n - skip;
		self.held.0.copy_within(skip..n, 0);
		self.held.1 = rest;
		self.mode = if self.fixed.is_none() && !self.bom {
			Mode::Utf8
		} else {
			let mut dec = self.encoding.new_decoder_without_bom_handling();
			let first = self.held.0;
			self.held.1 = 0;
			let mut out = String::new();
			decode_into(&mut dec, &first[..rest], &mut out, false, &mut self.lossy);
			self.out = out;
			Mode::Coder(dec)
		};
	}

	/// Validates a block of auto-detected UTF-8. Returns the block range
	/// that is the whole output (zero-copy), or `None` when the output was
	/// assembled in `out`.
	fn feed_utf8(
		&mut self,
		mut block: &[u8],
		last: bool,
	) -> Result<Option<std::ops::Range<usize>>, Restart> {
		let base = block.as_ptr().addr();
		let held = self.held.1;
		if held > 0 {
			// Join the held bytes with the block's leading continuation bytes.
			let k = block.len().min(3);
			let mut joined = [0u8; 8];
			joined[..held].copy_from_slice(&self.held.0[..held]);
			joined[held..held + k].copy_from_slice(&block[..k]);
			let mut end = held;
			while end < held + k && joined[end] & 0xc0 == 0x80 {
				end += 1;
			}
			match std::str::from_utf8(&joined[..end]) {
				Ok(s) => {
					self.out.push_str(s);
					self.held.1 = 0;
					block = &block[end - held..];
				},
				Err(e) if e.error_len().is_none() && end == held + block.len() && !last => {
					let valid = e.valid_up_to();
					// SAFETY: `valid_up_to` bytes are valid UTF-8.
					self
						.out
						.push_str(unsafe { std::str::from_utf8_unchecked(&joined[..valid]) });
					self.held.0[..end - valid].copy_from_slice(&joined[valid..end]);
					self.held.1 = end - valid;
					return Ok(None);
				},
				Err(_) => return self.fail(),
			}
		}
		let valid = match std::str::from_utf8(block) {
			Ok(_) => block.len(),
			Err(e) if e.error_len().is_none() && !last => {
				let at = e.valid_up_to();
				let tail = &block[at..];
				self.held.0[..tail.len()].copy_from_slice(tail);
				self.held.1 = tail.len();
				at
			},
			Err(_) => return self.fail(),
		};
		let start = block.as_ptr().addr() - base;
		if self.out.is_empty() {
			return Ok(Some(start..start + valid));
		}
		// SAFETY: validated just above.
		self
			.out
			.push_str(unsafe { std::str::from_utf8_unchecked(&block[..valid]) });
		Ok(None)
	}

	/// Marks the decoder spent.
	const fn fail<T>(&mut self) -> Result<T, Restart> {
		self.mode = Mode::Failed;
		Err(Restart)
	}

	/// Decodes a block through `encoding_rs` into `out`.
	fn feed_coder(&mut self, block: &[u8], last: bool) {
		let Mode::Coder(dec) = &mut self.mode else {
			unreachable!("coder mode")
		};
		decode_into(dec, block, &mut self.out, last, &mut self.lossy);
	}

	/// The file's [`Meta`] after the last block.
	#[must_use]
	pub fn finish(self) -> Meta {
		Meta {
			encoding:      self.encoding,
			bom:           self.bom,
			eol:           self.eol.eol(),
			newline:       self.eol.dominant(),
			final_newline: self.ends_nl,
		}
	}
}

/// Appends `src` decoded by `dec` to `out`.
fn decode_into(
	dec: &mut encoding_rs::Decoder,
	mut src: &[u8],
	out: &mut String,
	last: bool,
	lossy: &mut bool,
) {
	loop {
		let need = dec
			.max_utf8_buffer_length(src.len())
			.unwrap_or(src.len() * 3 + 16);
		out.reserve(need);
		let (result, read, replaced) = dec.decode_to_string(src, out, last);
		*lossy |= replaced;
		src = &src[read..];
		if result == encoding_rs::CoderResult::InputEmpty {
			return;
		}
	}
}

/// A decoded file.
#[derive(Clone, Debug)]
pub struct Decoded {
	/// The text.
	pub rope:  Rope,
	/// How it was stored.
	pub meta:  Meta,
	/// Invalid input was replaced with U+FFFD (saving would not round-trip).
	pub lossy: bool,
}

/// Decodes a whole file, detecting its encoding.
#[must_use]
pub fn decode(bytes: &[u8]) -> Decoded {
	let _decode = tracing::debug_span!("decode", bytes = bytes.len()).entered();
	let mut dec = Decoder::new();
	let mut b = Builder::new();
	if let Ok(text) = dec.feed(bytes, true) {
		b.push(text);
	} else {
		tracing::debug!(encoding = WINDOWS_1252.name(), "not UTF-8; decoding again");
		return decode_as(bytes, WINDOWS_1252);
	}
	tracing::debug!(encoding = dec.encoding().name(), lossy = dec.lossy(), "file decoded");
	let lossy = dec.lossy();
	Decoded { rope: b.finish(), meta: dec.finish(), lossy }
}

/// Decodes a whole file as `encoding` ("Reopen with Encoding").
#[must_use]
pub fn decode_as(bytes: &[u8], encoding: &'static Encoding) -> Decoded {
	let _decode = tracing::debug_span!("decode", bytes = bytes.len()).entered();
	let mut dec = Decoder::with_encoding(encoding);
	let mut b = Builder::new();
	b.push(
		dec.feed(bytes, true)
			.expect("a fixed encoding never restarts"),
	);
	tracing::debug!(encoding = encoding.name(), lossy = dec.lossy(), "file decoded");
	let lossy = dec.lossy();
	Decoded { rope: b.finish(), meta: dec.finish(), lossy }
}

/// How [`Encode`] turns text into bytes.
enum Sink {
	/// UTF-8: leaves as they are.
	Utf8,
	/// UTF-16, big-endian or not.
	Utf16 {
		/// Big-endian.
		be: bool,
	},
	/// Any other encoding.
	Coder(encoding_rs::Encoder),
}

/// Output batch size for converted encodings.
const BATCH: usize = 64 << 10;

/// Streams a text's bytes in a stored encoding, see [`encode`].
pub struct Encode<'a> {
	/// Remaining text.
	chunks:     Chunks<'a>,
	/// BOM still to write.
	bom:        Option<&'static [u8]>,
	/// Conversion.
	sink:       Sink,
	/// The encoder has been flushed.
	done:       bool,
	/// Characters the encoding cannot hold were written as `&#N;`.
	unmappable: bool,
}

impl Encode<'_> {
	/// Whether some characters could not be encoded (written as numeric
	/// character references): check after iterating, warn before saving.
	#[must_use]
	pub const fn unmappable(&self) -> bool {
		self.unmappable
	}
}

/// The bytes of `text` stored as `meta` says (encoding and BOM), streamed:
/// UTF-8 leaves are borrowed, other encodings come in ~64 KiB batches.
#[must_use]
pub fn encode<'a>(text: &'a Rope, meta: &Meta) -> Encode<'a> {
	let enc = meta.encoding;
	let sink = if std::ptr::eq(enc, UTF_8) {
		Sink::Utf8
	} else if std::ptr::eq(enc, UTF_16LE) || std::ptr::eq(enc, UTF_16BE) {
		Sink::Utf16 { be: std::ptr::eq(enc, UTF_16BE) }
	} else {
		Sink::Coder(enc.new_encoder())
	};
	Encode {
		chunks: text.chunks(),
		bom: if meta.bom { bom_of(enc) } else { None },
		sink,
		done: false,
		unmappable: false,
	}
}

impl<'a> Iterator for Encode<'a> {
	type Item = Cow<'a, [u8]>;

	fn next(&mut self) -> Option<Self::Item> {
		if let Some(bom) = self.bom.take() {
			return Some(Cow::Borrowed(bom));
		}
		match &mut self.sink {
			Sink::Utf8 => self.chunks.next().map(|c| Cow::Borrowed(c.as_bytes())),
			Sink::Utf16 { be } => {
				let be = *be;
				let mut out = Vec::new();
				for chunk in self.chunks.by_ref() {
					out.reserve(chunk.len() * 2);
					for unit in chunk.encode_utf16() {
						out.extend_from_slice(&if be {
							unit.to_be_bytes()
						} else {
							unit.to_le_bytes()
						});
					}
					if out.len() >= BATCH {
						break;
					}
				}
				(!out.is_empty()).then_some(Cow::Owned(out))
			},
			Sink::Coder(enc) => {
				if self.done {
					return None;
				}
				let mut out = Vec::new();
				loop {
					let (chunk, last) = match self.chunks.next() {
						Some(c) => (c, false),
						None => ("", true),
					};
					let mut src = chunk;
					loop {
						let need = enc
							.max_buffer_length_from_utf8_if_no_unmappables(src.len())
							.unwrap_or(src.len() * 4)
							+ 16;
						out.reserve(need);
						let (result, read, replaced) = enc.encode_from_utf8_to_vec(src, &mut out, last);
						self.unmappable |= replaced;
						src = &src[read..];
						if result == encoding_rs::CoderResult::InputEmpty {
							break;
						}
					}
					if last {
						self.done = true;
						break;
					}
					if out.len() >= BATCH {
						break;
					}
				}
				(!out.is_empty()).then_some(Cow::Owned(out))
			},
		}
	}
}

/// An indentation style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Indent {
	/// Tabs.
	Tabs,
	/// Spaces, this many per level.
	Spaces(u8),
}

impl Indent {
	/// Detects the style from the first [`INDENT_SAMPLE`] indented lines
	/// among the first [`INDENT_LINES`]:
	/// tabs if most indented lines start with a tab, else spaces with the
	/// most common increase between consecutive lines' indents (ties prefer
	/// the smaller). `None` when no line is indented.
	#[must_use]
	pub fn detect(text: &Rope) -> Option<Self> {
		let (mut tabs, mut spaces) = (0usize, 0usize);
		let mut deltas = [0usize; 9];
		let mut prev = 0usize;
		for i in 0..text.len_lines().min(INDENT_LINES) {
			if tabs + spaces >= INDENT_SAMPLE {
				break;
			}
			let line = text.line(i);
			let b = line.as_bytes();
			let Some(first) = b.iter().position(|&c| c != b' ' && c != b'\t') else {
				continue; // blank lines say nothing
			};
			if b[0] == b'\t' {
				tabs += 1;
				continue;
			}
			let n = first;
			if n > 0 {
				spaces += 1;
			}
			let delta = n.abs_diff(prev);
			if (1..deltas.len()).contains(&delta) {
				deltas[delta] += 1;
			}
			prev = n;
		}
		if tabs + spaces == 0 {
			return None;
		}
		if tabs > spaces {
			return Some(Self::Tabs);
		}
		let width = (1..deltas.len())
			.rev()
			.max_by_key(|&w| deltas[w])
			.filter(|&w| deltas[w] > 0);
		Some(Self::Spaces(width.unwrap_or(4) as u8))
	}

	/// One level of this indentation.
	#[must_use]
	pub fn unit(self) -> Cow<'static, str> {
		const SPACES: &str = "                ";
		match self {
			Self::Tabs => Cow::Borrowed("\t"),
			Self::Spaces(n) if (n as usize) <= SPACES.len() => Cow::Borrowed(&SPACES[..n as usize]),
			Self::Spaces(n) => Cow::Owned(" ".repeat(n as usize)),
		}
	}
}

#[cfg(test)]
mod tests;
