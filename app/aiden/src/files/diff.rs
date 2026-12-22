//! Line diffs between two versions of a text, as one [`ChangeSet`].
//!
//! It is how the hub reloads a clean buffer from disk *as an edit*
//! (carets, selections and the scroll anchor map through it, and it is
//! undoable), and how a window whose hub lost its buffer turns the fresh
//! text and its own into a conflict.
//!
//! The common prefix and suffix are found by walking both ropes' leaves
//! (from the front, then from the back) without copying them, and trimmed
//! to whole lines. Only the lines between are copied and diffed, with
//! `aiden_diff`'s Myers diff bounded by [`MAX_EDIT`] line insertions and
//! deletions and [`MAX_LINES`] lines; past either bound the middle becomes
//! one replacement, which is exact but maps carets inside it to its edges.

use std::{ops::Range, sync::Arc};

use aiden_diff::{intern, line_tokens, myers_diff_bounded};
use aiden_textbuf::{ChangeSet, Rope};

/// Most inserted plus deleted lines the diff looks for.
const MAX_EDIT: usize = 1000;

/// Most lines (both sides) the middle may have to be diffed line by line.
const MAX_LINES: usize = 100_000;

/// The change that turns `old` into `new`, line by line.
pub fn line_changes(old: &Rope, new: &Rope) -> ChangeSet {
	let _span =
		tracing::trace_span!("file_diff", old_bytes = old.len(), bytes = new.len()).entered();
	let (old_len, new_len) = (old.len(), new.len());
	let head = prefix(old, new);
	let tail = suffix(old, new, old_len.min(new_len) - head);
	let mut builder = ChangeSet::builder(old_len);
	let (old_mid, new_mid) = (head..old_len - tail, head..new_len - tail);
	if old_mid.is_empty() && new_mid.is_empty() {
		return builder.finish();
	}
	let (old_text, new_text) = (text(old, old_mid.clone()), text(new, new_mid));
	let (old_lines, new_lines) = (line_tokens(&old_text), line_tokens(&new_text));
	let runs = (old_lines.len() + new_lines.len() <= MAX_LINES)
		.then(|| {
			let (old_ids, new_ids) = intern(&old_lines, &new_lines);
			myers_diff_bounded(&old_ids, &new_ids, MAX_EDIT)
		})
		.flatten();
	let Some(runs) = runs else {
		builder.replace(old_mid, Arc::<str>::from(new_text));
		return builder.finish();
	};
	let (mut old_at, mut old_line, mut new_line) = (head, 0, 0);
	let mut pending: Option<(Range<usize>, String)> = None;
	for run in runs {
		let count = run.count as usize;
		if run.added {
			let (_, text) = pending.get_or_insert_with(|| (old_at..old_at, String::new()));
			for line in &new_lines[new_line..new_line + count] {
				text.push_str(line);
			}
			new_line += count;
			continue;
		}
		let len: usize = old_lines[old_line..old_line + count]
			.iter()
			.map(|l| l.len())
			.sum();
		old_line += count;
		if run.removed {
			let (range, _) = pending.get_or_insert_with(|| (old_at..old_at, String::new()));
			range.end += len;
		} else {
			if let Some((range, text)) = pending.take() {
				builder.replace(range, Arc::<str>::from(text));
			}
			new_line += count;
		}
		old_at += len;
	}
	if let Some((range, text)) = pending {
		builder.replace(range, Arc::<str>::from(text));
	}
	builder.finish()
}

/// `rope`'s text in `range`.
fn text(rope: &Rope, range: Range<usize>) -> String {
	let mut text = String::with_capacity(range.len());
	for chunk in rope.chunks_in(range) {
		text.push_str(chunk);
	}
	text
}

/// How much `old` and `new` share at the start, cut back to the end of the
/// last whole line in it.
fn prefix(old: &Rope, new: &Rope) -> usize {
	let (mut a, mut b) = (old.chunks().map(str::as_bytes), new.chunks().map(str::as_bytes));
	let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
	let (mut at, mut line) = (0, 0);
	loop {
		if x.is_empty() {
			let Some(next) = a.next() else { return line };
			x = next;
			continue;
		}
		if y.is_empty() {
			let Some(next) = b.next() else { return line };
			y = next;
			continue;
		}
		let n = x.len().min(y.len());
		let same = if x[..n] == y[..n] {
			n
		} else {
			x.iter().zip(y).position(|(p, q)| p != q).unwrap_or(n)
		};
		if let Some(i) = x[..same].iter().rposition(|&c| c == b'\n') {
			line = at + i + 1;
		}
		at += same;
		if same < n {
			return line;
		}
		(x, y) = (&x[n..], &y[n..]);
	}
}

/// How much `old` and `new` share at the end (at most `limit` bytes), cut
/// back to start at a line start.
fn suffix(old: &Rope, new: &Rope, limit: usize) -> usize {
	let (mut a, mut b) =
		(old.chunks().rev().map(str::as_bytes), new.chunks().rev().map(str::as_bytes));
	let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
	let (mut at, mut line) = (0, 0);
	while at < limit {
		if x.is_empty() {
			let Some(next) = a.next() else { break };
			x = next;
			continue;
		}
		if y.is_empty() {
			let Some(next) = b.next() else { break };
			y = next;
			continue;
		}
		let n = x.len().min(y.len()).min(limit - at);
		let (xs, ys) = (&x[x.len() - n..], &y[y.len() - n..]);
		let same = if xs == ys {
			n
		} else {
			xs.iter()
				.rev()
				.zip(ys.iter().rev())
				.position(|(p, q)| p != q)
				.unwrap_or(n)
		};
		// A line break in the shared part: what follows it is whole lines.
		let shared = &xs[n - same..];
		if let Some(j) = shared.iter().position(|&c| c == b'\n') {
			line = at + shared.len() - 1 - j;
		}
		at += same;
		if same < n {
			break;
		}
		(x, y) = (&x[..x.len() - n], &y[..y.len() - n]);
	}
	line
}

#[cfg(test)]
mod tests {
	use aiden_textbuf::Bias;

	use super::*;

	/// A tiny deterministic generator (xorshift).
	struct Rng(u64);

	impl Rng {
		/// The next number below `n`.
		fn below(&mut self, n: usize) -> usize {
			self.0 ^= self.0 << 13;
			self.0 ^= self.0 >> 7;
			self.0 ^= self.0 << 17;
			(self.0 % n as u64) as usize
		}
	}

	/// Lines drawn from a small vocabulary (so the diff meets repeats),
	/// some multi-byte, some CRLF.
	fn lines(rng: &mut Rng, n: usize) -> Vec<String> {
		const WORDS: [&str; 6] = ["fn main() {", "}", "let x = 1;", "héllo wörld", "", "// ✓ done"];
		(0..n)
			.map(|_| {
				let end = if rng.below(5) == 0 { "\r\n" } else { "\n" };
				format!("{}{end}", WORDS[rng.below(WORDS.len())])
			})
			.collect()
	}

	#[test]
	fn the_change_turns_the_old_text_into_the_new_one() {
		let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
		for round in 0..300 {
			let count = rng.below(60);
			let mut old = lines(&mut rng, count);
			let mut new = old.clone();
			for _ in 0..rng.below(6) {
				match rng.below(3) {
					0 if !new.is_empty() => {
						let at = rng.below(new.len());
						new.remove(at);
					},
					1 => {
						let at = rng.below(new.len() + 1);
						let count = 1 + rng.below(3);
						new.splice(at..at, lines(&mut rng, count));
					},
					_ if !new.is_empty() => {
						let at = rng.below(new.len());
						new[at] = format!("changed {round}\n");
					},
					_ => {},
				}
			}
			// Sometimes the last line has no line break.
			if rng.below(4) == 0
				&& let Some(last) = old.last_mut()
			{
				last.truncate(last.trim_end_matches(['\r', '\n']).len());
			}
			let (old, new) = (old.concat(), new.concat());
			let changes = line_changes(&Rope::from(old.as_str()), &Rope::from(new.as_str()));
			let mut rope = Rope::from(old.as_str());
			changes.apply(&mut rope);
			assert_eq!(rope, new.as_str(), "round {round}");
		}
	}

	#[test]
	fn text_outside_the_changed_lines_keeps_its_place() {
		let old = "a\nb\nkeep me\nc\n".repeat(50);
		let new = old.replacen("b\n", "B, rewritten\nand more\n", 1);
		let changes = line_changes(&Rope::from(old.as_str()), &Rope::from(new.as_str()));
		assert_eq!(changes.edits().len(), 1, "one line replaced: {changes:?}");
		for (at, _) in old.match_indices("keep me") {
			let moved = changes.map(at, Bias::After);
			assert_eq!(&new[moved..moved + 7], "keep me");
		}
	}

	#[test]
	fn identical_texts_need_no_change() {
		let text = Rope::from("same\ntext\n".repeat(1000).as_str());
		assert!(line_changes(&text, &text.snapshot()).is_empty());
	}
}
