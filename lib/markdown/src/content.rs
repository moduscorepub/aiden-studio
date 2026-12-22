//! Leaf text as source slices: the pieces a leaf block's text is made of
//! (line remainders after container prefixes and the newlines between them),
//! the offset map that lets inline nodes borrow from the source even when
//! the joined text had to be allocated, and (for mapped parses) the
//! [`Origin`] of every byte of the joined text in the source.

use std::{borrow::Cow, ops::Range};

use crate::map::{Marks, Pair, Run, RunKind};

/// Byte offset of `part` inside `src`, when `part` points into `src`.
pub fn offset_in(src: &str, part: &str) -> Option<usize> {
	src.substr_range(part).map(|range| range.start)
}

/// A leaf's text: `text` is the pieces joined, borrowed from the source when
/// the pieces are adjacent there.
#[derive(Clone, Debug)]
pub struct Content<'a> {
	/// The joined text.
	text: Cow<'a, str>,
	/// For owned text: each piece with its offset in `text`.
	map:  Vec<(usize, &'a str)>,
}

impl<'a> Content<'a> {
	/// Joins `parts` (slices of `src`, or static filler such as `"\n"`).
	pub fn new(src: &'a str, parts: &[&'a str]) -> Self {
		let parts: Vec<&'a str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
		match parts.as_slice() {
			[] => return Self { text: Cow::Borrowed(""), map: Vec::new() },
			[one] => return Self { text: Cow::Borrowed(one), map: Vec::new() },
			_ => {},
		}
		let adjacent = parts.array_windows().all(|&[p, q]| {
			matches!(
				(offset_in(src, p), offset_in(src, q)),
				(Some(a), Some(b)) if a + p.len() == b
			)
		});
		if adjacent && let (Some(first), Some(last)) = (parts.first(), parts.last()) {
			let start = offset_in(src, first);
			let end = offset_in(src, last).map(|at| at + last.len());
			if let (Some(start), Some(end)) = (start, end) {
				return Self { text: Cow::Borrowed(&src[start..end]), map: Vec::new() };
			}
		}
		let mut text = String::with_capacity(parts.iter().map(|p| p.len()).sum());
		let mut map = Vec::with_capacity(parts.len());
		for part in parts {
			map.push((text.len(), part));
			text.push_str(part);
		}
		Self { text: Cow::Owned(text), map }
	}

	/// The enclosing source interval of this leaf's pieces, excluding
	/// static padding. Used to defer inline preparation outside a window.
	pub(crate) fn source_range(&self, src: &str) -> Option<Range<usize>> {
		if let Cow::Borrowed(text) = &self.text {
			return offset_in(src, text).map(|start| start..start + text.len());
		}
		let mut start = usize::MAX;
		let mut end = 0;
		for (_, piece) in &self.map {
			if let Some(at) = offset_in(src, piece) {
				start = start.min(at);
				end = end.max(at + piece.len());
			}
		}
		(start != usize::MAX).then_some(start..end)
	}

	/// The joined text.
	pub fn as_str(&self) -> &str {
		&self.text
	}

	/// `range` of the text as a source slice, when it lies inside one piece.
	pub fn slice(&self, range: Range<usize>) -> Option<&'a str> {
		if let Cow::Borrowed(text) = self.text {
			return text.get(range);
		}
		let i = self
			.map
			.partition_point(|&(at, _)| at <= range.start)
			.checked_sub(1)?;
		let (at, part) = self.map[i];
		part.get(range.start - at..range.end - at)
	}

	/// `range` of the text, borrowed whenever [`Self::slice`] can borrow it.
	pub fn cow(&self, range: Range<usize>) -> Cow<'a, str> {
		match self.slice(range.clone()) {
			Some(s) => Cow::Borrowed(s),
			None => Cow::Owned(self.text[range].to_owned()),
		}
	}

	/// The text, consuming `self`.
	pub fn into_cow(self) -> Cow<'a, str> {
		self.text
	}
}

/// One line of a leaf block.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
	/// Spaces standing in for the unconsumed columns of a tab that a
	/// container prefix partly consumed.
	pub pad:  &'static str,
	/// The line after its container prefixes, without its line ending.
	pub text: &'a str,
	/// The line ending as a `"\n"` (a slice of the source when it has one).
	pub nl:   &'a str,
}

/// Joins `lines` with their newlines (none after the last).
pub fn join<'a>(src: &'a str, lines: &[Line<'a>]) -> Content<'a> {
	let mut parts = Vec::with_capacity(lines.len() * 3);
	for (i, line) in lines.iter().enumerate() {
		parts.push(line.pad);
		parts.push(line.text);
		if i + 1 < lines.len() {
			parts.push(line.nl);
		}
	}
	Content::new(src, &parts)
}

/// A run in a leaf's joined-text coordinates, before [`Origin::emit`] maps
/// it to the source.
pub type TextRun = (Range<usize>, RunKind);

/// A leaf's runs in joined-text coordinates, as the inline machine emits
/// them.
#[derive(Clone, Debug, Default)]
pub struct TextRuns {
	/// Runs, sorted and disjoint.
	pub runs:  Vec<TextRun>,
	/// Delimiter pairs as indices into `runs` (both markers).
	pub pairs: Vec<(usize, usize, Marks)>,
}

impl TextRuns {
	/// Appends a run; returns its index.
	pub fn push(&mut self, range: Range<usize>, kind: RunKind) -> usize {
		self.runs.push((range, kind));
		self.runs.len() - 1
	}
}

/// One piece of a leaf's joined text and where it comes from.
#[derive(Clone, Copy, Debug)]
struct Seg {
	/// Offset in the joined text.
	text:    usize,
	/// Length in the joined text.
	len:     usize,
	/// Source offset.
	src:     usize,
	/// Source length: `len`, except for a tab's padding (one tab byte
	/// standing for `len` spaces).
	src_len: usize,
}

impl Seg {
	/// Whether the piece is a tab's padding.
	const fn is_pad(&self) -> bool {
		self.src_len != self.len
	}
}

/// Where each byte of a leaf's joined text (as [`join`] or [`Content::new`]
/// makes it) comes from in the source.
#[derive(Clone, Debug, Default)]
pub struct Origin {
	/// Pieces in text order.
	segs: Vec<Seg>,
}

impl Origin {
	/// The origin of what [`join`] makes of `lines`.
	pub fn of_lines(src: &str, lines: &[Line<'_>]) -> Self {
		let mut o = Self { segs: Vec::with_capacity(lines.len() * 2) };
		let mut text = 0;
		for (i, line) in lines.iter().enumerate() {
			let at = offset_in(src, line.text).expect("leaf lines are source slices");
			if !line.pad.is_empty() {
				// The pad stands for the tab just before the line's text.
				o.push(&mut text, line.pad.len(), at - 1, 1);
			}
			o.push(&mut text, line.text.len(), at, line.text.len());
			if i + 1 < lines.len() && !line.nl.is_empty() {
				// A lone `\r` ending is a static `"\n"`: it sits at the text end.
				let nl = offset_in(src, line.nl).unwrap_or(at + line.text.len());
				o.push(&mut text, 1, nl, 1);
			}
		}
		o
	}

	/// The origin of what [`Content::new`] makes of `pieces` (source slices).
	pub fn of_pieces(src: &str, pieces: &[&str]) -> Self {
		let mut o = Self { segs: Vec::with_capacity(pieces.len()) };
		let mut text = 0;
		for piece in pieces {
			let at = offset_in(src, piece).expect("cell pieces are source slices");
			o.push(&mut text, piece.len(), at, piece.len());
		}
		o
	}

	/// Appends a piece (skipping empty ones, as [`Content::new`] does).
	fn push(&mut self, text: &mut usize, len: usize, src: usize, src_len: usize) {
		if len > 0 {
			self.segs.push(Seg { text: *text, len, src, src_len });
			*text += len;
		}
	}

	/// The piece holding text offset `at`.
	fn seg(&self, at: usize) -> &Seg {
		let i = self.segs.partition_point(|s| s.text <= at);
		&self.segs[i.saturating_sub(1)]
	}

	/// The source offset of the text byte at `at`.
	fn start(&self, at: usize) -> usize {
		let seg = self.seg(at);
		if seg.is_pad() {
			seg.src
		} else {
			seg.src + (at - seg.text)
		}
	}

	/// The source offset just past the text byte before `end`.
	fn end(&self, end: usize) -> usize {
		let seg = self.seg(end - 1);
		if seg.is_pad() {
			seg.src + seg.src_len
		} else {
			seg.src + (end - seg.text)
		}
	}

	/// Maps `runs` (sorted, disjoint, in text coordinates) to the source
	/// through `tiler`. Markers, hard breaks and atoms become one run over
	/// their whole source extent; text runs split where the source has bytes
	/// the text skips (container prefixes, a dropped `\` of `\|`), which
	/// become markers, and a tab's padding becomes a [`RunKind::Pad`]. The
	/// pairs map to the markers' runs.
	pub fn emit(&self, runs: &TextRuns, tiler: &mut Tiler<'_>) {
		let mut index = Vec::new();
		if !runs.pairs.is_empty() {
			index.resize(runs.runs.len(), u32::MAX);
		}
		for (k, (range, kind)) in runs.runs.iter().enumerate() {
			if range.is_empty() {
				continue;
			}
			match kind {
				RunKind::Marker | RunKind::Break | RunKind::Atom(_) => {
					tiler.push(self.start(range.start)..self.end(range.end), *kind);
					if let Some(slot) = index.get_mut(k) {
						*slot = tiler.last();
					}
				},
				_ => {
					let first = self.segs.partition_point(|s| s.text + s.len <= range.start);
					for seg in &self.segs[first..] {
						if seg.text >= range.end {
							break;
						}
						if seg.is_pad() {
							let n = u8::try_from(seg.len).expect("a tab pads at most 3 columns");
							tiler.push(seg.src..seg.src + seg.src_len, RunKind::Pad(n));
							continue;
						}
						let lo = range.start.max(seg.text);
						let hi = range.end.min(seg.text + seg.len);
						tiler.push(seg.src + (lo - seg.text)..seg.src + (hi - seg.text), *kind);
					}
				},
			}
		}
		for &(open, close, mark) in &runs.pairs {
			let (open, close) = (index[open], index[close]);
			if open != u32::MAX && close != u32::MAX {
				tiler.pairs.push(Pair { open, close, mark });
			}
		}
	}
}

/// Appends runs that tile a leaf's span: the source between two pushed runs
/// (and before the first, after the last) becomes a marker of its own.
pub struct Tiler<'r> {
	/// The map's runs.
	runs:  &'r mut Vec<Run>,
	/// The map's pairs.
	pairs: &'r mut Vec<Pair>,
	/// Source offset tiled so far.
	at:    usize,
}

impl<'r> Tiler<'r> {
	/// Tiles from `start` on, appending to `runs` and `pairs`.
	pub const fn new(runs: &'r mut Vec<Run>, pairs: &'r mut Vec<Pair>, start: usize) -> Self {
		Self { runs, pairs, at: start }
	}

	/// Appends a run over `range` (at or after the tiled prefix).
	pub fn push(&mut self, range: Range<usize>, kind: RunKind) {
		debug_assert!(range.start >= self.at, "runs arrive in source order");
		self.finish(range.start);
		if !range.is_empty() {
			self.runs.push(Run { src: to_u32(&range), kind });
			self.at = range.end;
		}
	}

	/// Index of the last run appended.
	fn last(&self) -> u32 {
		u32::try_from(self.runs.len() - 1).expect("run count fits u32")
	}

	/// Tiles up to `end` with a marker (the leaf span's end, or the next
	/// run's start).
	pub fn finish(&mut self, end: usize) {
		if end > self.at {
			self
				.runs
				.push(Run { src: to_u32(&(self.at..end)), kind: RunKind::Marker });
			self.at = end;
		}
	}
}

/// A source range as map offsets.
pub fn to_u32(range: &Range<usize>) -> Range<u32> {
	let cast = |v: usize| u32::try_from(v).expect("mapped sources are under 4 GiB");
	cast(range.start)..cast(range.end)
}

/// Drops the first `n` bytes of the text [`join`] makes of `lines`.
pub fn advance(lines: &mut Vec<Line<'_>>, mut n: usize) {
	let mut whole = 0;
	for line in lines.iter_mut() {
		let len = line.pad.len() + line.text.len() + line.nl.len();
		if n >= len {
			n -= len;
			whole += 1;
			continue;
		}
		let pad = n.min(line.pad.len());
		line.pad = &line.pad[pad..];
		line.text = &line.text[(n - pad).min(line.text.len())..];
		break;
	}
	lines.drain(..whole);
}
