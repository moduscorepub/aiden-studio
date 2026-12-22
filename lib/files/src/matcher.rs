//! Fuzzy, path-aware matching of a filter query against relative paths.
//!
//! A query is split at spaces into terms; a path matches when every term's
//! chars appear in order in it (terms in any order, fzf's behavior),
//! compared case-insensitively (an ASCII fast path, Unicode simple case
//! folding otherwise). The best alignment of each term is found by a
//! Smith-Waterman style pass over the window a greedy scan leaves open:
//! hits in the name (the last component) weigh most, then hits at segment
//! starts (after `/`, `_`, `-`, `.`, a space), camelCase humps and
//! consecutive runs, and gaps between hits cost a little. Equal scores
//! prefer shorter paths.
//!
//! The matcher owns its scratch buffers, so scoring allocates nothing once
//! they have grown to the longest path seen. Paths are raw bytes: UTF-8 is
//! decoded (invalid bytes match nothing) only when a path isn't ASCII.

use memchr::{memchr, memchr2, memrchr, memrchr2};

/// Every matched char.
const MATCH: i32 = 16;
/// The first char of a gap between two hits.
const GAP_START: i32 = -3;
/// Each further char of a gap.
const GAP_EXTEND: i32 = -1;
/// A hit at the path's start or right after `/`.
const BONUS_SLASH: i32 = 10;
/// A hit after `_`, `-`, `.`, a space or another non-word char, or on one.
const BONUS_BOUNDARY: i32 = 8;
/// A hit on a camelCase hump (`fooBar`'s `B`) or a letter-to-digit step.
const BONUS_CAMEL: i32 = 7;
/// The least bonus a hit continuing a consecutive run earns.
const BONUS_CONSECUTIVE: i32 = 4;
/// A hit inside the path's name (its last component).
const BONUS_NAME: i32 = 12;
/// The first query char's position bonus counts this many times.
const FIRST_MULTIPLIER: i32 = 2;
/// Scores are scaled by this so the path length can break ties below it.
const LENGTH_SCALE: i32 = 256;
/// "No alignment ends here"; far enough from `i32::MIN` that adding
/// penalties along a row never wraps.
const NONE: i32 = i32::MIN / 4;
/// A path unit that is not a char (an invalid UTF-8 byte): matches nothing.
const INVALID: u32 = u32::MAX;

/// How a char relates to its neighbors for the position bonuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Class {
	/// `/`.
	Slash,
	/// `_`, `-`, `.`, whitespace.
	Delim,
	/// A lowercase letter.
	Lower,
	/// An uppercase letter.
	Upper,
	/// A digit.
	Digit,
	/// A letter without case.
	Letter,
	/// Anything else (punctuation, invalid bytes).
	Other,
}

/// Every [`Class`], by discriminant.
const CLASSES: [Class; 7] = [
	Class::Slash,
	Class::Delim,
	Class::Lower,
	Class::Upper,
	Class::Digit,
	Class::Letter,
	Class::Other,
];

/// [`Class::ascii`] of every byte.
static BYTE_CLASS: [Class; 256] = {
	let mut t = [Class::Other; 256];
	let mut b = 0;
	while b < 256 {
		t[b] = Class::ascii(b as u8);
		b += 1;
	}
	t
};

/// [`Class::bonus`] by `[prev][cur]` discriminant.
static BONUS: [[i32; 7]; 7] = {
	let mut t = [[0; 7]; 7];
	let mut p = 0;
	while p < 7 {
		let mut c = 0;
		while c < 7 {
			t[p][c] = CLASSES[c].bonus(CLASSES[p]);
			c += 1;
		}
		p += 1;
	}
	t
};

impl Class {
	/// The class of an ASCII byte.
	const fn ascii(b: u8) -> Self {
		match b {
			b'/' => Self::Slash,
			b'_' | b'-' | b'.' | b' ' | b'\t' => Self::Delim,
			b'a'..=b'z' => Self::Lower,
			b'A'..=b'Z' => Self::Upper,
			b'0'..=b'9' => Self::Digit,
			_ => Self::Other,
		}
	}

	/// The class of any char.
	fn of(c: char) -> Self {
		if c.is_ascii() {
			Self::ascii(c as u8)
		} else if c.is_lowercase() {
			Self::Lower
		} else if c.is_uppercase() {
			Self::Upper
		} else if c.is_numeric() {
			Self::Digit
		} else if c.is_alphabetic() {
			Self::Letter
		} else if c.is_whitespace() {
			Self::Delim
		} else {
			Self::Other
		}
	}

	/// The bonus for a hit on a char of class `self` following one of class
	/// `prev` (the path's start counts as following `/`).
	const fn bonus(self, prev: Self) -> i32 {
		match (prev, self) {
			(Self::Slash, _) => BONUS_SLASH,
			(_, Self::Slash | Self::Delim | Self::Other) => BONUS_BOUNDARY,
			(Self::Delim | Self::Other, _) => BONUS_BOUNDARY,
			(Self::Lower, Self::Upper) | (Self::Lower | Self::Upper | Self::Letter, Self::Digit) => {
				BONUS_CAMEL
			},
			_ => 0,
		}
	}
}

/// `c` under Unicode simple case folding, as a comparison unit.
///
/// Lowercasing that yields one char agrees with simple folding except for
/// the chars that are already lowercase yet fold elsewhere, listed here;
/// chars whose lowercase takes several chars have no simple folding.
fn fold(c: char) -> u32 {
	if c.is_ascii() {
		return u32::from(c.to_ascii_lowercase());
	}
	let mut lower = c.to_lowercase();
	let c = match (lower.next(), lower.next()) {
		(Some(l), None) => l,
		_ => c,
	};
	u32::from(match c {
		'ſ' => 's',
		'ς' => 'σ',
		'ϐ' => 'β',
		'ϑ' => 'θ',
		'ϕ' => 'φ',
		'ϖ' => 'π',
		'ϰ' => 'κ',
		'ϱ' => 'ρ',
		'ϵ' => 'ε',
		'\u{345}' | '\u{1fbe}' => 'ι',
		'\u{1c80}' => 'в',
		'\u{1c81}' => 'д',
		'\u{1c82}' => 'о',
		'\u{1c83}' => 'с',
		'\u{1c84}' | '\u{1c85}' => 'т',
		'\u{1c86}' => 'ъ',
		'\u{1c87}' => 'ѣ',
		'\u{1c88}' => 'ꙋ',
		'\u{1e9b}' => 'ṡ',
		'\u{1fd3}' => '\u{390}',
		'\u{1fe3}' => '\u{3b0}',
		'\u{fb05}' => '\u{fb06}',
		c => c,
	})
}

/// A path as a sequence of comparison units.
trait View {
	/// Number of units.
	fn len(&self) -> usize;
	/// Folded unit `j`.
	fn unit(&self, j: usize) -> u32;
	/// Position bonus of a hit on unit `j`.
	fn bonus(&self, j: usize) -> i32;
	/// The first unit of the name (the last component).
	fn name_start(&self) -> usize;
	/// Byte offset of unit `j` in the path.
	fn offset(&self, j: usize) -> u32;
	/// The first `j` in `from..to` whose unit is `u`.
	fn find(&self, u: u32, from: usize, to: usize) -> Option<usize>;
	/// The last `j` in `from..to` whose unit is `u`.
	fn rfind(&self, u: u32, from: usize, to: usize) -> Option<usize>;
}

/// An ASCII path: units are its bytes, lowercased on the fly.
struct Ascii<'a> {
	/// The path.
	path: &'a [u8],
	/// Where its name starts.
	name: usize,
}

impl<'a> Ascii<'a> {
	/// Views `path`, which must be ASCII.
	fn new(path: &'a [u8]) -> Self {
		Self { path, name: memrchr(b'/', path).map_or_default(|i| i + 1) }
	}
}

impl View for Ascii<'_> {
	fn len(&self) -> usize {
		self.path.len()
	}

	fn unit(&self, j: usize) -> u32 {
		u32::from(self.path[j].to_ascii_lowercase())
	}

	fn bonus(&self, j: usize) -> i32 {
		let prev = if j == 0 {
			Class::Slash
		} else {
			BYTE_CLASS[self.path[j - 1] as usize]
		};
		BONUS[prev as usize][BYTE_CLASS[self.path[j] as usize] as usize]
	}

	fn name_start(&self) -> usize {
		self.name
	}

	fn offset(&self, j: usize) -> u32 {
		j as u32
	}

	fn find(&self, u: u32, from: usize, to: usize) -> Option<usize> {
		let hay = &self.path[from..to];
		let b = u8::try_from(u).ok()?;
		let at = if b.is_ascii_lowercase() {
			memchr2(b, b - 32, hay)
		} else {
			memchr(b, hay)
		};
		at.map(|i| from + i)
	}

	fn rfind(&self, u: u32, from: usize, to: usize) -> Option<usize> {
		let hay = &self.path[from..to];
		let b = u8::try_from(u).ok()?;
		let at = if b.is_ascii_lowercase() {
			memrchr2(b, b - 32, hay)
		} else {
			memrchr(b, hay)
		};
		at.map(|i| from + i)
	}
}

/// A non-ASCII path decoded into the matcher's scratch.
#[derive(Clone, Debug, Default)]
struct Decoded {
	/// Folded units (chars, or [`INVALID`] per invalid byte).
	units:   Vec<u32>,
	/// Each unit's class.
	classes: Vec<Class>,
	/// Each unit's byte offset.
	offsets: Vec<u32>,
	/// Where the name starts.
	name:    usize,
}

impl Decoded {
	/// Decodes `path` (lossily: each invalid byte is its own unit).
	fn load(&mut self, path: &[u8]) {
		self.units.clear();
		self.classes.clear();
		self.offsets.clear();
		self.name = 0;
		let mut base = 0;
		for chunk in path.utf8_chunks() {
			for (i, c) in chunk.valid().char_indices() {
				self.units.push(fold(c));
				self.classes.push(Class::of(c));
				self.offsets.push((base + i) as u32);
				if c == '/' {
					self.name = self.units.len();
				}
			}
			base += chunk.valid().len();
			for i in 0..chunk.invalid().len() {
				self.units.push(INVALID);
				self.classes.push(Class::Other);
				self.offsets.push((base + i) as u32);
			}
			base += chunk.invalid().len();
		}
	}
}

impl View for Decoded {
	fn len(&self) -> usize {
		self.units.len()
	}

	fn unit(&self, j: usize) -> u32 {
		self.units[j]
	}

	fn bonus(&self, j: usize) -> i32 {
		let prev = if j == 0 {
			Class::Slash
		} else {
			self.classes[j - 1]
		};
		self.classes[j].bonus(prev)
	}

	fn name_start(&self) -> usize {
		self.name
	}

	fn offset(&self, j: usize) -> u32 {
		self.offsets[j]
	}

	fn find(&self, u: u32, from: usize, to: usize) -> Option<usize> {
		self.units[from..to]
			.iter()
			.position(|&x| x == u)
			.map(|i| from + i)
	}

	fn rfind(&self, u: u32, from: usize, to: usize) -> Option<usize> {
		self.units[from..to]
			.iter()
			.rposition(|&x| x == u)
			.map(|i| from + i)
	}
}

/// Dynamic-programming scratch, reused across paths.
#[derive(Clone, Debug, Default)]
struct Dp {
	/// Greedy leftmost position of each query unit.
	first:   Vec<usize>,
	/// Greedy rightmost position of each query unit.
	last:    Vec<usize>,
	/// The window's folded units.
	units:   Vec<u32>,
	/// The window's position bonuses (without the name bonus).
	bonus:   Vec<i32>,
	/// Best score of an alignment ending with the previous query unit here.
	prev_m:  Vec<i32>,
	/// The run bonus in effect there (the bonus of the run's first hit).
	prev_c:  Vec<i32>,
	/// The row being filled.
	cur_m:   Vec<i32>,
	/// The row being filled's run bonuses.
	cur_c:   Vec<i32>,
	/// Every row's scores, for tracing positions.
	all_m:   Vec<i32>,
	/// Whether each cell's best came from a consecutive hit.
	all_run: Vec<bool>,
	/// Positions of the traced term, per query unit.
	trace:   Vec<usize>,
}

impl Dp {
	/// Best score of `q` (non-empty) in `v`, or `None` when it doesn't
	/// match; with `TRACE`, the byte offsets of the best alignment's hits are
	/// appended to `out`.
	fn term<V: View, const TRACE: bool>(
		&mut self,
		v: &V,
		q: &[u32],
		out: &mut Vec<u32>,
	) -> Option<i32> {
		let n = v.len();
		let m = q.len();
		self.first.clear();
		let mut from = 0;
		for &u in q {
			let j = v.find(u, from, n)?;
			self.first.push(j);
			from = j + 1;
		}
		self.last.clear();
		self.last.resize(m, 0);
		let mut to = n;
		for i in (0..m).rev() {
			let j = v.rfind(q[i], self.first[i], to).unwrap_or(self.first[i]);
			self.last[i] = j;
			to = j;
		}
		let name = v.name_start();
		if m == 1 {
			let (mut best, mut at) = (NONE, 0);
			let mut j = self.first[0];
			loop {
				let s = MATCH + FIRST_MULTIPLIER * v.bonus(j) + if j >= name { BONUS_NAME } else { 0 };
				if s > best {
					best = s;
					at = j;
				}
				match v.find(q[0], j + 1, self.last[0] + 1) {
					Some(k) => j = k,
					None => break,
				}
			}
			if TRACE {
				out.push(v.offset(at));
			}
			return Some(best);
		}

		let lo = self.first[0];
		let hi = self.last[m - 1] + 1;
		let w = hi - lo;
		// Window positions at or past this are in the name.
		let name = name.saturating_sub(lo);
		self.units.clear();
		self.bonus.clear();
		for j in lo..hi {
			self.units.push(v.unit(j));
			self.bonus.push(v.bonus(j));
		}
		// Only `prev_m` is read before being written: row 0 below, and each
		// later row writes every cell the next one reads (`cur_m` from its
		// predecessor's first possible hit on); run bonuses are only read
		// where a score is.
		self.prev_m.clear();
		self.prev_m.resize(w, NONE);
		for row in [&mut self.cur_m, &mut self.prev_c, &mut self.cur_c] {
			if row.len() < w {
				row.resize(w, NONE);
			}
		}
		if TRACE {
			self.all_m.clear();
			self.all_m.resize(m * w, NONE);
			self.all_run.clear();
			self.all_run.resize(m * w, false);
		}

		let end0 = self.last[0] - lo;
		for t in 0..=end0 {
			if self.units[t] == q[0] {
				let b = self.bonus[t];
				self.prev_m[t] = MATCH + FIRST_MULTIPLIER * b + name_bonus(t >= name);
				self.prev_c[t] = b;
			}
		}
		if TRACE {
			self.all_m[..w].copy_from_slice(&self.prev_m);
		}
		for (i, &qi) in q.iter().enumerate().skip(1) {
			let (start, end) = (self.first[i] - lo, self.last[i] - lo);
			// The previous row has no score before its first possible hit.
			let from = self.first[i - 1] - lo;
			let mut gap = NONE;
			for t in from..=end {
				if t >= from + 2 {
					gap = (gap + GAP_EXTEND).max(self.prev_m[t - 2] + GAP_START);
				}
				if t < start || self.units[t] != qi {
					self.cur_m[t] = NONE;
					continue;
				}
				let b = self.bonus[t];
				let nm = name_bonus(t >= name);
				let (mut s, mut c, mut run) = (gap + MATCH + b + nm, b, false);
				let before = self.prev_m[t - 1];
				if before > NONE / 2 {
					let first = self.prev_c[t - 1];
					let cs = before + MATCH + first.max(b).max(BONUS_CONSECUTIVE) + nm;
					if cs >= s {
						s = cs;
						c = if b >= BONUS_BOUNDARY && b > first {
							b
						} else {
							first
						};
						run = true;
					}
				}
				self.cur_m[t] = s;
				self.cur_c[t] = c;
				if TRACE {
					self.all_m[i * w + t] = s;
					self.all_run[i * w + t] = run;
				}
			}
			self.cur_m[end + 1..w].fill(NONE);
			std::mem::swap(&mut self.prev_m, &mut self.cur_m);
			std::mem::swap(&mut self.prev_c, &mut self.cur_c);
		}

		let (mut best, mut at) = (NONE, 0);
		let from = self.first[m - 1] - lo;
		for (t, &s) in self.prev_m[..w].iter().enumerate().skip(from) {
			if s > best {
				best = s;
				at = t;
			}
		}
		if best <= NONE / 2 {
			return None;
		}
		if TRACE {
			self.trace.clear();
			self.trace.resize(m, 0);
			let mut t = at;
			for i in (0..m).rev() {
				self.trace[i] = t;
				if i == 0 {
					break;
				}
				if self.all_run[i * w + t] {
					t -= 1;
				} else {
					let row = &self.all_m[(i - 1) * w..i * w];
					let (mut from_best, mut k_best) = (NONE, 0);
					for (k, &score) in row.iter().enumerate().take(t.saturating_sub(1)) {
						let s = score + GAP_START + (t - k - 2) as i32 * GAP_EXTEND;
						if s >= from_best {
							from_best = s;
							k_best = k;
						}
					}
					t = k_best;
				}
			}
			out.extend(self.trace.iter().map(|&t| v.offset(lo + t)));
		}
		Some(best)
	}
}

/// [`BONUS_NAME`] for a hit in the name, else 0.
const fn name_bonus(in_name: bool) -> i32 {
	if in_name { BONUS_NAME } else { 0 }
}

/// A parsed filter query and the scratch to score paths against it.
///
/// Scores are comparable across paths for one query: higher is better.
#[derive(Clone, Debug, Default)]
pub struct PathMatcher {
	/// The query as given.
	query:   String,
	/// Every term's folded units, back to back.
	units:   Vec<u32>,
	/// Each term's range in `units`.
	terms:   Vec<(u32, u32)>,
	/// Whether every folded query unit is ASCII (an ASCII path can match).
	ascii:   bool,
	/// Alignment scratch.
	dp:      Dp,
	/// A non-ASCII path, decoded.
	decoded: Decoded,
}

impl PathMatcher {
	/// A matcher for `query`.
	pub fn new(query: &str) -> Self {
		let mut m = Self::default();
		m.set_query(query);
		m
	}

	/// Replaces the query, keeping the scratch buffers.
	pub fn set_query(&mut self, query: &str) {
		self.query.clear();
		self.query.push_str(query);
		self.units.clear();
		self.terms.clear();
		for term in query.split(char::is_whitespace).filter(|t| !t.is_empty()) {
			let start = self.units.len() as u32;
			self.units.extend(term.chars().map(fold));
			self.terms.push((start, self.units.len() as u32));
		}
		self.ascii = self.units.iter().all(|&u| u < 0x80);
	}

	/// The query as given.
	pub fn query(&self) -> &str {
		&self.query
	}

	/// Whether the query has no terms (it matches nothing).
	pub const fn is_empty(&self) -> bool {
		self.terms.is_empty()
	}

	/// The score of `path` (a relative, `/`-separated path), or `None` when
	/// some term doesn't match it.
	pub fn score(&mut self, path: &[u8]) -> Option<i32> {
		self.run::<false>(path, &mut Vec::new())
	}

	/// Like [`score`](Self::score), and replaces `out` with the byte offsets
	/// in `path` where each highlighted char starts (ascending, unique; the
	/// union of every term's best alignment). `out` is left empty on no match.
	pub fn positions(&mut self, path: &[u8], out: &mut Vec<u32>) -> Option<i32> {
		out.clear();
		let score = self.run::<true>(path, out);
		if score.is_none() {
			out.clear();
		}
		out.sort_unstable();
		out.dedup();
		score
	}

	/// Scores every term against `path`.
	fn run<const TRACE: bool>(&mut self, path: &[u8], out: &mut Vec<u32>) -> Option<i32> {
		if self.terms.is_empty() {
			return None;
		}
		let len;
		let mut total = 0;
		if path.is_ascii() {
			if !self.ascii {
				return None;
			}
			let view = Ascii::new(path);
			len = view.len();
			for &(a, b) in &self.terms {
				total += self
					.dp
					.term::<_, TRACE>(&view, &self.units[a as usize..b as usize], out)?;
			}
		} else {
			self.decoded.load(path);
			len = self.decoded.len();
			for &(a, b) in &self.terms {
				let q = &self.units[a as usize..b as usize];
				total += self.dp.term::<_, TRACE>(&self.decoded, q, out)?;
			}
		}
		Some(total * LENGTH_SCALE - len.min(LENGTH_SCALE as usize - 1) as i32)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn score(q: &str, path: &str) -> Option<i32> {
		PathMatcher::new(q).score(path.as_bytes())
	}

	fn ranked(q: &str, paths: &[&'static str]) -> Vec<&'static str> {
		let mut m = PathMatcher::new(q);
		let mut v: Vec<_> = paths
			.iter()
			.filter_map(|p| m.score(p.as_bytes()).map(|s| (s, *p)))
			.collect();
		v.sort_by_key(|&(s, _)| std::cmp::Reverse(s));
		v.into_iter().map(|(_, p)| p).collect()
	}

	fn positions(q: &str, path: &str) -> Vec<u32> {
		let mut out = Vec::new();
		PathMatcher::new(q).positions(path.as_bytes(), &mut out);
		out
	}

	#[test]
	fn name_hits_rank_before_directory_hits() {
		assert_eq!(
			ranked("carg", &["crates/cargo-foo/x.rs", "Cargo.toml", "crates/aiden/Cargo.toml"]),
			["Cargo.toml", "crates/aiden/Cargo.toml", "crates/cargo-foo/x.rs"]
		);
		assert_eq!(ranked("foo", &["foo/src.rs", "src/foo.rs"]), ["src/foo.rs", "foo/src.rs"]);
	}

	#[test]
	fn segment_starts_and_humps_beat_mid_word_hits() {
		assert_eq!(ranked("bar", &["src/foobar.rs", "src/foo_bar.rs"]), [
			"src/foo_bar.rs",
			"src/foobar.rs"
		]);
		assert_eq!(ranked("fb", &["fobxxx.rs", "fooBar.rs"]), ["fooBar.rs", "fobxxx.rs"]);
		assert_eq!(
			ranked("vfr", &["xvfr/zzz.txt", "view/files/rename.rs"])[0],
			"view/files/rename.rs"
		);
	}

	#[test]
	fn consecutive_hits_beat_scattered_ones() {
		assert_eq!(ranked("model", &["src/m_o_d_e_l.rs", "src/model.rs"]), [
			"src/model.rs",
			"src/m_o_d_e_l.rs"
		]);
	}

	#[test]
	fn shorter_paths_win_ties() {
		assert_eq!(ranked("carg", &["crates/Cargo.toml", "Cargo.toml"]), [
			"Cargo.toml",
			"crates/Cargo.toml"
		]);
	}

	#[test]
	fn chars_must_appear_in_order_case_insensitively() {
		assert!(score("ba", "ab").is_none());
		assert!(score("AB", "xaxb").is_some());
		assert!(score("ab", "XAXB").is_some());
		assert!(score("abc", "ab").is_none());
		assert!(score("", "ab").is_none());
		assert!(score("   ", "ab").is_none());
	}

	#[test]
	fn terms_all_match_in_any_order() {
		assert!(score("rs view", "view/files/rename.rs").is_some());
		assert!(score("view rs", "view/files/rename.rs").is_some());
		assert!(score("zz view", "view/files/rename.rs").is_none());
		assert_eq!(positions("rs view", "view/files/rename.rs"), [0, 1, 2, 3, 18, 19]);
	}

	#[test]
	fn positions_follow_the_best_alignment() {
		assert_eq!(positions("vfr", "view/files/rename.rs"), [0, 5, 11]);
		assert_eq!(positions("carg", "crates/cargo-foo/Cargo.toml"), [17, 18, 19, 20]);
		assert_eq!(positions("c", "abc/cd"), [4]);
		assert!(positions("zz", "abc").is_empty());
	}

	#[test]
	fn unicode_folds_case_and_reports_byte_offsets() {
		assert_eq!(positions("ÉCOLE", "docs/école.md"), [5, 7, 8, 9, 10]);
		assert!(score("σ", "λόγος").is_some(), "final sigma folds to sigma");
		assert!(score("s", "ſ.txt").is_some(), "long s folds to s");
		assert!(score("ö", "foo.txt").is_none());
		// Invalid UTF-8 bytes are units that match nothing.
		let mut m = PathMatcher::new("ab");
		let mut out = Vec::new();
		assert!(m.positions(b"a\xffb", &mut out).is_some());
		assert_eq!(out, [0, 2]);
	}

	#[test]
	fn long_paths_and_queries_score_without_overflow() {
		let path = "a/".repeat(2000) + "needle.rs";
		let q = "a".repeat(40) + "needle";
		assert!(score(&q, &path).is_some());
		assert_eq!(positions("needle", &path), (4000..4006).collect::<Vec<u32>>());
	}
}
