//! Change sets: sorted, non-overlapping replacements against a base text,
//! with inversion, composition, position mapping and OT transformation.
//!
//! A [`ChangeSet`] is canonical: edits are sorted, strictly separated (two
//! edits that touch are merged into one) and never no-ops, so equal effects
//! compare equal. Texts are `Arc<str>`: cloning a change set, sending it to
//! the hub and storing it in history share the inserted text, a deletion's
//! empty text is one process-wide `Arc`, and single-caret typing allocates
//! exactly one `Arc<str>` (the typed text; the edit list is inline).
//!
//! Composition and transformation walk both change sets as operation streams
//! (retain / insert / delete, inserts before deletes at one position, as in
//! ot.js) so the transform has the TP1 property:
//! `b ∘ a.transform(b, Left) == a ∘ b.transform(a, Right)`.

use std::{
	fmt,
	ops::Range,
	sync::{Arc, LazyLock},
};

use smallvec::SmallVec;

use crate::{rope::Rope, selection::Selections};

/// The shared empty text used by deletions (no allocation per edit).
#[must_use]
pub fn empty_text() -> Arc<str> {
	static EMPTY: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));
	EMPTY.clone()
}

/// One replacement: `range` of the base text becomes `text`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Edit {
	/// Replaced byte range of the base text.
	pub range: Range<usize>,
	/// Inserted text.
	pub text:  Arc<str>,
}

/// Which way a position at an edit boundary goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bias {
	/// Stay before text inserted at the position.
	Before,
	/// Move after text inserted at the position.
	After,
}

/// Which of two concurrent inserts at one position goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
	/// This change's insert goes first.
	Left,
	/// The other change's insert goes first.
	Right,
}

impl Side {
	/// The other side.
	#[must_use]
	pub const fn flip(self) -> Self {
		match self {
			Self::Left => Self::Right,
			Self::Right => Self::Left,
		}
	}
}

/// Why a change set is not valid for a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeError {
	/// An edit ends past the base text.
	OutOfBounds {
		/// The edit.
		range:    Range<usize>,
		/// The base length.
		base_len: usize,
	},
	/// Edits are not sorted or overlap.
	Unordered {
		/// The first misplaced edit.
		range: Range<usize>,
	},
	/// An edit end is not a char boundary of the text.
	NotCharBoundary {
		/// The offending offset.
		at: usize,
	},
	/// The change set was made against a text of another length.
	BaseLen {
		/// The change set's base length.
		expected: usize,
		/// The text's length.
		actual:   usize,
	},
}

impl fmt::Display for ChangeError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		use aiden_i18n::tr;

		let message = match self {
			Self::OutOfBounds { range, base_len } => {
				tr!("change.out_of_bounds", range = format!("{range:?}"), base_len = *base_len)
			},
			Self::Unordered { range } => tr!("change.unordered", range = format!("{range:?}")),
			Self::NotCharBoundary { at } => tr!("change.char_boundary", at = *at),
			Self::BaseLen { expected, actual } => {
				tr!("change.base_len", expected = *expected, actual = *actual)
			},
		};
		f.write_str(&message)
	}
}

impl std::error::Error for ChangeError {}

/// Sorted, non-overlapping edits against a base text of `base_len` bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChangeSet {
	/// Length of the text the edits apply to.
	base_len: usize,
	/// Length after applying.
	new_len:  usize,
	/// The edits, canonical.
	edits:    SmallVec<[Edit; 1]>,
}

impl ChangeSet {
	/// The identity change on a text of `base_len` bytes.
	#[must_use]
	pub fn new(base_len: usize) -> Self {
		Self { base_len, new_len: base_len, edits: SmallVec::new() }
	}

	/// A builder of ascending edits against `base_len` bytes.
	#[must_use]
	pub fn builder(base_len: usize) -> ChangeBuilder {
		ChangeBuilder { set: Self::new(base_len) }
	}

	/// One replacement.
	///
	/// # Panics
	///
	/// When `range` is not inside `0..=base_len`.
	#[must_use]
	pub fn replace<T>(base_len: usize, range: Range<usize>, text: T) -> Self
	where
		T: AsRef<str> + Into<Arc<str>>,
	{
		let mut b = Self::builder(base_len);
		b.replace(range, text);
		b.finish()
	}

	/// One insertion.
	///
	/// # Panics
	///
	/// When `at > base_len`.
	#[must_use]
	pub fn insert<T>(base_len: usize, at: usize, text: T) -> Self
	where
		T: AsRef<str> + Into<Arc<str>>,
	{
		Self::replace(base_len, at..at, text)
	}

	/// One deletion.
	///
	/// # Panics
	///
	/// When `range` is not inside `0..=base_len`.
	#[must_use]
	pub fn delete(base_len: usize, range: Range<usize>) -> Self {
		Self::replace(base_len, range, empty_text())
	}

	/// A change set from untrusted edits (the wire): they must be sorted,
	/// non-overlapping and in bounds; touching ones merge and no-ops drop.
	///
	/// # Errors
	///
	/// [`ChangeError::OutOfBounds`] or [`ChangeError::Unordered`].
	pub fn from_edits(
		base_len: usize,
		edits: impl IntoIterator<Item = (Range<usize>, Arc<str>)>,
	) -> Result<Self, ChangeError> {
		let mut b = Self::builder(base_len);
		let mut end = 0;
		for (range, text) in edits {
			if range.start > range.end || range.end > base_len {
				return Err(ChangeError::OutOfBounds { range, base_len });
			}
			if range.start < end {
				return Err(ChangeError::Unordered { range });
			}
			end = range.end;
			b.replace(range, text);
		}
		Ok(b.finish())
	}

	/// Checks that this change set applies to `text`: the lengths match and
	/// every edit end is a char boundary.
	///
	/// # Errors
	///
	/// [`ChangeError::BaseLen`] or [`ChangeError::NotCharBoundary`].
	pub fn check(&self, text: &Rope) -> Result<(), ChangeError> {
		if self.base_len != text.len() {
			return Err(ChangeError::BaseLen { expected: self.base_len, actual: text.len() });
		}
		for e in &self.edits {
			for at in [e.range.start, e.range.end] {
				if !text.is_char_boundary(at) {
					return Err(ChangeError::NotCharBoundary { at });
				}
			}
		}
		Ok(())
	}

	/// Length of the text this applies to.
	#[must_use]
	pub const fn base_len(&self) -> usize {
		self.base_len
	}

	/// Length of the text after applying.
	#[must_use]
	pub const fn new_len(&self) -> usize {
		self.new_len
	}

	/// The edits, sorted and separated.
	#[must_use]
	pub fn edits(&self) -> &[Edit] {
		&self.edits
	}

	/// Whether this changes nothing.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.edits.is_empty()
	}

	/// Bytes of inserted text (history accounting).
	#[must_use]
	pub fn text_bytes(&self) -> usize {
		self.edits.iter().map(|e| e.text.len()).sum()
	}

	/// Applies to `rope` (see [`Rope::apply`]).
	///
	/// # Panics
	///
	/// When `rope.len() != base_len()` or an edit end is not a char boundary.
	pub fn apply(&self, rope: &mut Rope) {
		rope.apply(self);
	}

	/// Applies to a `String`.
	///
	/// # Panics
	///
	/// When `s.len() != base_len()` or an edit end is not a char boundary.
	pub fn apply_to_string(&self, s: &mut String) {
		assert_eq!(s.len(), self.base_len, "change set made against another text");
		for e in self.edits.iter().rev() {
			s.replace_range(e.range.clone(), &e.text);
		}
	}

	/// The change that undoes this one, given the text it applies to.
	///
	/// # Panics
	///
	/// When `base.len() != base_len()`.
	#[must_use]
	pub fn invert(&self, base: &Rope) -> Self {
		assert_eq!(base.len(), self.base_len, "change set made against another text");
		let mut edits = SmallVec::with_capacity(self.edits.len());
		let mut delta = 0isize;
		for e in &self.edits {
			let start = e.range.start.wrapping_add_signed(delta);
			let text = if e.range.is_empty() {
				empty_text()
			} else {
				Arc::from(&*base.text(e.range.clone()))
			};
			delta += e.text.len() as isize - e.range.len() as isize;
			edits.push(Edit { range: start..start + e.text.len(), text });
		}
		Self { base_len: self.new_len, new_len: self.base_len, edits }
	}

	/// This change followed by `next` (made against this one's result) as
	/// one change against this one's base.
	///
	/// # Panics
	///
	/// When `next.base_len() != self.new_len()`.
	#[must_use]
	pub fn compose(&self, next: &Self) -> Self {
		assert_eq!(next.base_len, self.new_len, "compose: lengths differ");
		if self.is_empty() {
			return Self { base_len: self.base_len, ..next.clone() };
		}
		if next.is_empty() {
			return self.clone();
		}
		let (a, b) = (ops(self), ops(next));
		let (mut ia, mut ib) = (a.into_iter(), b.into_iter());
		let (mut ra, mut rb) = (ia.next(), ib.next());
		let mut out = Out::new();
		loop {
			match (ra, rb) {
				(None, None) => break,
				(Some(Op::Delete(n)), _) => {
					out.delete(n);
					ra = ia.next();
				},
				(_, Some(Op::Insert(t, from, to))) => {
					out.insert(t, from..to);
					rb = ib.next();
				},
				(Some(x), Some(y)) => {
					let k = x.len().min(y.len());
					match (x, y) {
						(Op::Retain(_), Op::Retain(_)) => out.retain(k),
						(Op::Retain(_), Op::Delete(_)) => out.delete(k),
						(Op::Insert(t, from, _), Op::Retain(_)) => out.insert(t, from..from + k),
						_ => {},
					}
					ra = x.advance(k).or_else(|| ia.next());
					rb = y.advance(k).or_else(|| ib.next());
				},
				_ => unreachable!("compose: operation streams of different lengths"),
			}
		}
		let out = out.finish(self.base_len);
		debug_assert_eq!(out.new_len, next.new_len);
		out
	}

	/// This change rebased over `other` (concurrent, same base): the result
	/// applies after `other`. `side` orders inserts at one position; use
	/// opposite sides for the two directions (TP1).
	///
	/// # Panics
	///
	/// When the base lengths differ.
	#[must_use]
	pub fn transform(&self, other: &Self, side: Side) -> Self {
		assert_eq!(self.base_len, other.base_len, "transform: base lengths differ");
		if other.is_empty() {
			return self.clone();
		}
		if self.is_empty() {
			return Self::new(other.new_len);
		}
		let (a, b) = (ops(self), ops(other));
		let (mut ia, mut ib) = (a.into_iter(), b.into_iter());
		let (mut ra, mut rb) = (ia.next(), ib.next());
		let mut out = Out::new();
		loop {
			match (ra, rb) {
				(None, None) => break,
				(Some(Op::Insert(t, from, to)), y)
					if side == Side::Left || !matches!(y, Some(Op::Insert(..))) =>
				{
					out.insert(t, from..to);
					ra = ia.next();
				},
				(_, Some(Op::Insert(_, from, to))) => {
					out.retain(to - from);
					rb = ib.next();
				},
				(Some(x), Some(y)) => {
					let k = x.len().min(y.len());
					match (x, y) {
						(Op::Retain(_), Op::Retain(_)) => out.retain(k),
						(Op::Delete(_), Op::Retain(_)) => out.delete(k),
						_ => {},
					}
					ra = x.advance(k).or_else(|| ia.next());
					rb = y.advance(k).or_else(|| ib.next());
				},
				_ => unreachable!("transform: operation streams of different lengths"),
			}
		}
		out.finish(other.new_len)
	}

	/// Where base position `pos` ends up. Inside a replaced range it goes to
	/// the replacement's start ([`Bias::Before`]) or end ([`Bias::After`]);
	/// at an insertion point the bias picks the side; the end of a deleted
	/// range maps after its replacement.
	#[must_use]
	pub fn map(&self, pos: usize, bias: Bias) -> usize {
		let i = self.edits.partition_point(|e| e.range.end < pos);
		let delta: isize = self.edits[..i]
			.iter()
			.map(|e| e.text.len() as isize - e.range.len() as isize)
			.sum();
		map_at(self.edits.get(i), delta, pos, bias)
	}

	/// A mapper for ascending positions, O(edits + positions) overall.
	#[must_use]
	pub fn mapper(&self) -> Mapper<'_> {
		Mapper { edits: &self.edits, i: 0, delta: 0 }
	}
}

/// Maps `pos` given the first edit ending at or after it and the size change
/// of the edits before.
fn map_at(edit: Option<&Edit>, delta: isize, pos: usize, bias: Bias) -> usize {
	if let Some(e) = edit
		&& pos >= e.range.start
	{
		let start = e.range.start.wrapping_add_signed(delta);
		if pos == e.range.end && e.range.start < pos {
			return start + e.text.len();
		}
		return match bias {
			Bias::Before => start,
			Bias::After => start + e.text.len(),
		};
	}
	pos.wrapping_add_signed(delta)
}

/// Maps non-decreasing positions through a change set in one sweep.
pub struct Mapper<'a> {
	/// The edits.
	edits: &'a [Edit],
	/// First edit not wholly before the last position.
	i:     usize,
	/// Size change of the edits before `i`.
	delta: isize,
}

impl Mapper<'_> {
	/// Maps `pos` (not below the previous call's) like [`ChangeSet::map`].
	pub fn map(&mut self, pos: usize, bias: Bias) -> usize {
		while let Some(e) = self.edits.get(self.i)
			&& e.range.end < pos
		{
			self.delta += e.text.len() as isize - e.range.len() as isize;
			self.i += 1;
		}
		map_at(self.edits.get(self.i), self.delta, pos, bias)
	}
}

/// Builds a [`ChangeSet`] from ascending edits.
#[derive(Clone, Debug)]
pub struct ChangeBuilder {
	/// The set so far.
	set: ChangeSet,
}

impl ChangeBuilder {
	/// Adds a replacement at or after the previous one's end (touching edits
	/// merge; no-ops are dropped).
	///
	/// # Panics
	///
	/// When `range` starts before the previous edit's end or ends past the
	/// base text.
	pub fn replace<T>(&mut self, range: Range<usize>, text: T) -> &mut Self
	where
		T: AsRef<str> + Into<Arc<str>>,
	{
		let set = &mut self.set;
		assert!(range.start <= range.end, "edit {range:?} is reversed");
		assert!(range.end <= set.base_len, "edit {range:?} out of bounds ({} bytes)", set.base_len);
		let prev_end = set.edits.last().map_or_default(|e| e.range.end);
		assert!(range.start >= prev_end, "edits must be ascending and disjoint");
		let s = text.as_ref();
		if range.is_empty() && s.is_empty() {
			return self;
		}
		set.new_len = set.new_len + s.len() - range.len();
		if let Some(last) = set.edits.last_mut()
			&& last.range.end == range.start
		{
			let mut joined = String::with_capacity(last.text.len() + s.len());
			joined.push_str(&last.text);
			joined.push_str(s);
			last.text = Arc::from(joined);
			last.range.end = range.end;
			return self;
		}
		let text = if s.is_empty() {
			empty_text()
		} else {
			text.into()
		};
		set.edits.push(Edit { range, text });
		self
	}

	/// Adds an insertion.
	///
	/// # Panics
	///
	/// As [`ChangeBuilder::replace`].
	pub fn insert<T>(&mut self, at: usize, text: T) -> &mut Self
	where
		T: AsRef<str> + Into<Arc<str>>,
	{
		self.replace(at..at, text)
	}

	/// Adds a deletion.
	///
	/// # Panics
	///
	/// As [`ChangeBuilder::replace`].
	pub fn delete(&mut self, range: Range<usize>) -> &mut Self {
		self.replace(range, empty_text())
	}

	/// The change set.
	#[must_use]
	pub fn finish(&mut self) -> ChangeSet {
		let base_len = self.set.base_len;
		std::mem::replace(&mut self.set, ChangeSet::new(base_len))
	}
}

/// One operation of a change set's stream.
#[derive(Clone, Copy, Debug)]
enum Op<'a> {
	/// Keep `n` bytes.
	Retain(usize),
	/// Remove `n` bytes.
	Delete(usize),
	/// Insert `text[from..to]`.
	Insert(&'a Arc<str>, usize, usize),
}

impl Op<'_> {
	/// Bytes of the base (retain, delete) or of the insert.
	fn len(&self) -> usize {
		match self {
			Self::Retain(n) | Self::Delete(n) => *n,
			Self::Insert(_, from, to) => to - from,
		}
	}

	/// The rest after consuming `k` bytes (`None` when used up).
	fn advance(self, k: usize) -> Option<Self> {
		let rest = match self {
			Self::Retain(n) => Self::Retain(n - k),
			Self::Delete(n) => Self::Delete(n - k),
			Self::Insert(t, from, to) => Self::Insert(t, from + k, to),
		};
		(rest.len() > 0).then_some(rest)
	}
}

/// The operation stream of `cs`: per edit a retain of the gap, the insert,
/// then the delete; a final retain of the tail.
fn ops(cs: &ChangeSet) -> SmallVec<[Op<'_>; 4]> {
	let mut out = SmallVec::with_capacity(cs.edits.len() * 3 + 1);
	let mut at = 0;
	for e in &cs.edits {
		if e.range.start > at {
			out.push(Op::Retain(e.range.start - at));
		}
		if !e.text.is_empty() {
			out.push(Op::Insert(&e.text, 0, e.text.len()));
		}
		if !e.range.is_empty() {
			out.push(Op::Delete(e.range.len()));
		}
		at = e.range.end;
	}
	if cs.base_len > at {
		out.push(Op::Retain(cs.base_len - at));
	}
	out
}

/// An edit being gathered: start, deleted bytes, inserted text pieces.
type Gathering<'a> = (usize, usize, SmallVec<[(&'a Arc<str>, Range<usize>); 2]>);

/// Collects an operation stream back into canonical edits.
struct Out<'a> {
	/// Position in the result's base.
	pos:   usize,
	/// Finished edits.
	edits: SmallVec<[Edit; 1]>,
	/// The edit being gathered.
	cur:   Option<Gathering<'a>>,
}

impl<'a> Out<'a> {
	/// Empty.
	fn new() -> Self {
		Self { pos: 0, edits: SmallVec::new(), cur: None }
	}

	/// Keeps `n` bytes.
	fn retain(&mut self, n: usize) {
		if n > 0 {
			self.flush();
			self.pos += n;
		}
	}

	/// Removes `n` bytes.
	fn delete(&mut self, n: usize) {
		let pos = self.pos;
		self.cur.get_or_insert_with(|| (pos, 0, SmallVec::new())).1 += n;
		self.pos += n;
	}

	/// Inserts a piece of `text`.
	fn insert(&mut self, text: &'a Arc<str>, range: Range<usize>) {
		let pos = self.pos;
		self
			.cur
			.get_or_insert_with(|| (pos, 0, SmallVec::new()))
			.2
			.push((text, range));
	}

	/// Ends the edit being gathered.
	fn flush(&mut self) {
		let Some((start, del, pieces)) = self.cur.take() else {
			return;
		};
		let text = match pieces.as_slice() {
			[] => empty_text(),
			[(t, r)] if r.len() == t.len() => Arc::clone(t),
			_ => {
				let mut s = String::with_capacity(pieces.iter().map(|(_, r)| r.len()).sum());
				for (t, r) in &pieces {
					s.push_str(&t[r.clone()]);
				}
				Arc::from(s)
			},
		};
		if del > 0 || !text.is_empty() {
			self.edits.push(Edit { range: start..start + del, text });
		}
	}

	/// The change set against `base_len` bytes.
	fn finish(mut self, base_len: usize) -> ChangeSet {
		self.flush();
		let new_len = self
			.edits
			.iter()
			.fold(base_len, |n, e| n + e.text.len() - e.range.len());
		ChangeSet { base_len, new_len, edits: self.edits }
	}
}

/// How an edit was made; decides undo grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditKind {
	/// Typing (coalesces into a run).
	Insert,
	/// Deleting with ⌫/⌦ (coalesces into a run).
	Delete,
	/// Paste or drop.
	Paste,
	/// Find/replace, indent, move lines, comment toggles, conversions.
	Replace,
	/// Applied by [`History::undo`](crate::history::History::undo); never
	/// pushed back into history.
	Undo,
	/// Applied by [`History::redo`](crate::history::History::redo); never
	/// pushed back into history.
	Redo,
	/// A reload from disk made into an edit (undoable).
	Reload {
		/// Identity of the disk contents loaded (hash).
		disk: u64,
	},
	/// Anything else (its own undo group).
	Other,
}

impl EditKind {
	/// Whether consecutive edits of this kind join one undo group.
	#[must_use]
	pub const fn coalesces(self) -> bool {
		matches!(self, Self::Insert | Self::Delete)
	}
}

/// A change with the selections around it, as history and views see it.
#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
	/// The change.
	pub changes: ChangeSet,
	/// Selections before (in the base text).
	pub before:  Selections,
	/// Selections after (in the result).
	pub after:   Selections,
	/// How it was made.
	pub kind:    EditKind,
	/// When, in milliseconds on the app clock.
	pub at_ms:   f64,
}

#[cfg(test)]
mod tests;
