//! Deterministic randomness and naive reference models for the tests.

use std::ops::Range;

use crate::change::ChangeSet;

/// A random change set against `s`: ascending edits on char boundaries.
pub fn random_changes(s: &str, rng: &mut Rng) -> ChangeSet {
	let mut b = ChangeSet::builder(s.len());
	let mut at = 0;
	loop {
		let start = s.ceil_char_boundary(at + rng.below(12));
		if start > s.len() || rng.one_in(5) {
			break;
		}
		let end = s.ceil_char_boundary((start + rng.below(6)).min(s.len()));
		let text = if rng.one_in(3) {
			String::new()
		} else {
			rng.text_below(4)
		};
		b.replace(start..end, text);
		at = end + rng.below(2);
	}
	b.finish()
}

/// `SplitMix64`: small, fast, reproducible.
pub struct Rng(u64);

impl Rng {
	/// Seeded generator.
	pub const fn new(seed: u64) -> Self {
		Self(seed)
	}

	/// Next 64 random bits.
	pub const fn next_u64(&mut self) -> u64 {
		self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
		z ^ (z >> 31)
	}

	/// Uniform in `0..n` (`n > 0`).
	pub const fn below(&mut self, n: usize) -> usize {
		(self.next_u64() % n as u64) as usize
	}

	/// True with probability `1/n`.
	pub const fn one_in(&mut self, n: usize) -> bool {
		self.below(n) == 0
	}

	/// A random char boundary of `s`.
	pub fn boundary(&mut self, s: &str) -> usize {
		s.floor_char_boundary(self.below(s.len() + 1))
	}

	/// A random char-boundary range of `s`, mostly short.
	pub fn range(&mut self, s: &str) -> Range<usize> {
		let a = self.boundary(s);
		let len = if self.one_in(8) {
			self.below(s.len() + 1)
		} else {
			self.below(64)
		};
		a..s.ceil_char_boundary((a + len).min(s.len()))
	}

	/// Random text shorter than about `n` bytes.
	pub fn text_below(&mut self, n: usize) -> String {
		let len = self.below(n);
		self.text(len)
	}

	/// Random text of about `len` bytes, heavy in line breaks (`\r`, `\n`,
	/// `\r\n`) and multi-byte chars so they land on leaf seams.
	pub fn text(&mut self, len: usize) -> String {
		const PIECES: [&str; 12] =
			["a", "b", " ", "\n", "\r", "\r\n", "é", "中", "😀", "xyz", "\t", "e\u{301}"];
		let mut s = String::with_capacity(len + 4);
		while s.len() < len {
			if self.one_in(3) {
				s.push_str(PIECES[self.below(PIECES.len())]);
			} else {
				s.push(char::from(b'a' + self.below(26) as u8));
			}
		}
		s
	}
}

/// Line starts and terminator lengths of `s`, computed char by char.
pub fn naive_lines(s: &str) -> Vec<(usize, usize, usize)> {
	let b = s.as_bytes();
	let mut out = Vec::new();
	let mut start = 0;
	let mut i = 0;
	while i < b.len() {
		let term = match b[i] {
			b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
			b'\r' | b'\n' => 1,
			_ => 0,
		};
		if term > 0 {
			out.push((start, i, term));
			i += term;
			start = i;
		} else {
			i += 1;
		}
	}
	out.push((start, b.len(), 0));
	out
}
