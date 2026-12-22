use super::*;
use crate::testutil::{Rng, naive_lines};

/// Checks every query of `rope` against `model`.
fn check(rope: &Rope, model: &str, rng: &mut Rng) {
	rope.check();
	assert_eq!(rope.len(), model.len());
	assert_eq!(*rope, *model, "text differs");
	let lines = naive_lines(model);
	let sum = rope.summary();
	assert_eq!(sum.chars, model.chars().count());
	assert_eq!(sum.utf16, model.encode_utf16().count());
	assert_eq!(rope.len_lines(), lines.len());
	let widths: Vec<u32> = lines
		.iter()
		.map(|&(s, e, _)| model[s..e].chars().count() as u32)
		.collect();
	assert_eq!(sum.first_line, widths[0]);
	assert_eq!(sum.last_line, *widths.last().unwrap());
	let max = *widths.iter().max().unwrap();
	let row = widths.iter().position(|&w| w == max).unwrap() as u32;
	assert_eq!(rope.longest_line(), (row, max));

	let samples = 24.min(lines.len());
	for k in 0..samples {
		let i = if k < 3 {
			k.min(lines.len() - 1)
		} else {
			rng.below(lines.len())
		};
		let (start, end, term) = lines[i];
		assert_eq!(rope.line_to_byte(i), start, "line_to_byte({i})");
		assert_eq!(rope.line_range(i), start..end, "line_range({i})");
		assert_eq!(rope.line(i), &model[start..end], "line({i})");
		assert_eq!(rope.line_end_len(i), term, "line_end_len({i})");
	}
	let from = rng.below(lines.len());
	let walked: Vec<(usize, String)> = rope
		.lines_at(from)
		.map(|(at, s)| (at, s.into_owned()))
		.collect();
	let expected: Vec<(usize, String)> = lines[from..]
		.iter()
		.map(|&(s, e, _)| (s, model[s..e].to_owned()))
		.collect();
	assert_eq!(walked, expected, "lines_at({from})");
	assert_eq!(rope.line_to_byte(lines.len()), model.len());
	assert_eq!(rope.line(lines.len()), "");

	for _ in 0..24 {
		let at = rng.boundary(model);
		let raw = rng.below(model.len() + 1);
		let line = lines.partition_point(|&(s, ..)| s <= raw) - 1;
		// A position between `\r` and `\n` is still on the line the pair ends.
		assert_eq!(rope.byte_to_line(raw), line, "byte_to_line({raw})");
		let p = rope.byte_to_point(raw);
		assert_eq!(p, Point::new(line as u32, (raw - lines[line].0) as u32), "byte_to_point({raw})");
		let line_at = rope.byte_to_line(at);
		let p = rope.byte_to_point(at);
		let clamped = at.min(lines[line_at].1);
		assert_eq!(rope.point_to_byte(p), clamped, "point_to_byte round trip at {at}");
		let chars = model[..at].chars().count();
		assert_eq!(rope.byte_to_char(at), chars);
		assert_eq!(rope.char_to_byte(chars), at);
		let units = model[..at].encode_utf16().count();
		assert_eq!(rope.byte_to_utf16(at), units);
		assert_eq!(rope.utf16_to_byte(units), at);
		assert!(rope.is_char_boundary(at));
		assert_eq!(rope.is_char_boundary(raw), model.is_char_boundary(raw));
		if raw < model.len() {
			assert_eq!(rope.byte(raw), model.as_bytes()[raw]);
		}
		let r = rng.range(model);
		assert_eq!(rope.text(r.clone()), &model[r.clone()]);
		assert_eq!(rope.chunks_in(r.clone()).collect::<String>(), &model[r.clone()]);
		let mut back: Vec<&str> = rope.chunks_in(r.clone()).rev().collect();
		back.reverse();
		assert_eq!(back.concat(), &model[r.clone()]);
		let slice = rope.slice(r.clone());
		slice.check();
		assert_eq!(slice, model[r]);
		assert!(rope.chars_at(at).take(5).eq(model[at..].chars().take(5)));
		assert!(
			rope
				.chars_before(at)
				.take(5)
				.eq(model[..at].chars().rev().take(5))
		);
	}
	assert_eq!(rope.chunks().collect::<String>(), model);
	assert_eq!(
		rope
			.chunks()
			.rev()
			.collect::<Vec<_>>()
			.into_iter()
			.rev()
			.collect::<String>(),
		model
	);
}

/// One random edit applied to both.
fn random_edit(rope: &mut Rope, model: &mut String, rng: &mut Rng) {
	match rng.below(10) {
		0..=3 => {
			let at = rng.boundary(model);
			let n = if rng.one_in(10) {
				rng.below(6000)
			} else {
				rng.below(4) + 1
			};
			let text = rng.text(n);
			rope.insert(at, &text);
			model.insert_str(at, &text);
		},
		4..=5 => {
			let r = rng.range(model);
			rope.remove(r.clone());
			model.replace_range(r, "");
		},
		6..=7 => {
			let r = rng.range(model);
			let text = rng.text_below(40);
			rope.replace(r.clone(), &text);
			model.replace_range(r, &text);
		},
		8 => {
			let at = rng.boundary(model);
			let tail = rope.split_off(at);
			tail.check();
			rope.check();
			assert_eq!(tail, model[at..]);
			rope.append(tail);
		},
		_ => {
			let mut b = ChangeSet::builder(model.len());
			let mut at = 0;
			while at < model.len() && !rng.one_in(6) {
				let start = model.ceil_char_boundary(at + rng.below(3000));
				if start > model.len() {
					break;
				}
				let end = model.ceil_char_boundary((start + rng.below(8)).min(model.len()));
				let text = rng.text_below(5);
				b.replace(start..end, text);
				at = end + 1;
			}
			let cs = b.finish();
			rope.apply(&cs);
			cs.apply_to_string(model);
		},
	}
}

#[test]
fn rope_matches_string_under_random_edits() {
	for seed in 0..12 {
		let mut rng = Rng::new(seed);
		let mut model = rng.text_below(80_000);
		let mut rope = Rope::from(model.as_str());
		check(&rope, &model, &mut rng);
		for step in 0..250 {
			random_edit(&mut rope, &mut model, &mut rng);
			if step % 10 == 0 || model.len() < 5000 {
				check(&rope, &model, &mut rng);
			}
		}
		check(&rope, &model, &mut rng);
	}
}

#[test]
fn deep_trees_split_and_join_at_every_height() {
	let mut rng = Rng::new(77);
	let mut model = rng.text(3_000_000);
	let mut rope = Rope::from(model.as_str());
	assert!(rope.stats().height >= 3);
	for step in 0..120 {
		match rng.below(4) {
			0 => {
				// Cut a large span out.
				let a = rng.boundary(&model);
				let b = model.ceil_char_boundary((a + rng.below(1_000_000)).min(model.len()));
				rope.remove(a..b);
				model.replace_range(a..b, "");
			},
			1 => {
				// Paste a large block.
				let at = rng.boundary(&model);
				let n = rng.below(700_000);
				let text = rng.text(n);
				rope.insert(at, &text);
				model.insert_str(at, &text);
			},
			2 => {
				// Move a slice to another place through split/append.
				let r = rng.range(&model);
				let piece = rope.slice(r.clone());
				piece.check();
				let mut tail = rope.split_off(r.start);
				let rest = tail.split_off(r.len());
				rope.append(rest);
				rope.append(piece);
				let moved = model[r.clone()].to_owned();
				model.replace_range(r, "");
				model.push_str(&moved);
			},
			_ => random_edit(&mut rope, &mut model, &mut rng),
		}
		if step % 15 == 0 {
			check(&rope, &model, &mut rng);
		}
	}
	check(&rope, &model, &mut rng);
	assert!(rope.stats().fill() > 0.9, "fill {}", rope.stats().fill());
}

#[test]
fn typing_grows_and_shrinks_through_every_seam() {
	let mut rng = Rng::new(99);
	let mut rope = Rope::new();
	let mut model = String::new();
	for i in 0..40_000 {
		if rng.one_in(4) && !model.is_empty() {
			let at = rng.boundary(&model);
			let from = model.floor_char_boundary(at.saturating_sub(1));
			rope.remove(from..at);
			model.replace_range(from..at, "");
		} else {
			let at = if rng.one_in(3) {
				rng.boundary(&model)
			} else {
				model.len()
			};
			let c = ["a", "\r", "\n", "é", "😀"][rng.below(5)];
			rope.insert(at, c);
			model.insert_str(at, c);
		}
		if i % 2000 == 0 {
			check(&rope, &model, &mut rng);
		}
	}
	check(&rope, &model, &mut rng);
	assert!(rope.stats().fill() > 0.5, "fill {}", rope.stats().fill());
}

#[test]
fn crlf_at_every_leaf_cut_stays_whole() {
	for offset in 0..6 {
		let mut model = "x".repeat(LEAF_CAP - offset);
		for _ in 0..40 {
			model.push_str("\r\n");
			model.push_str(&"y".repeat(LEAF_CAP - 3 + offset));
		}
		let rope = Rope::from(model.as_str());
		check(&rope, &model, &mut Rng::new(offset as u64));
		// Streamed with seams inside every pair.
		let mut b = Builder::new();
		let mut at = 0;
		while at < model.len() {
			let end = match model[at..].find('\r') {
				Some(i) => at + i + 1,
				None => model.len(),
			};
			b.push(&model[at..end]);
			at = end;
		}
		let streamed = b.finish();
		check(&streamed, &model, &mut Rng::new(7));
	}
}

#[test]
fn deleting_between_cr_and_lf_joins_the_pair() {
	let mut model = "a".repeat(LEAF_CAP - 1);
	model.push('\r');
	model.push_str(&"b".repeat(5));
	model.push('\n');
	model.push_str(&"c".repeat(LEAF_CAP));
	let mut rope = Rope::from(model.as_str());
	let r = LEAF_CAP..LEAF_CAP + 5;
	rope.remove(r.clone());
	model.replace_range(r, "");
	check(&rope, &model, &mut Rng::new(1));
	assert_eq!(rope.len_lines(), 2);
	// Inserting `\n` right after a leaf-final `\r` joins it too.
	let mut model = "a".repeat(LEAF_CAP - 1);
	model.push('\r');
	model.push_str(&"d".repeat(LEAF_CAP));
	let mut rope = Rope::from(model.as_str());
	rope.insert(LEAF_CAP, "\n");
	model.insert(LEAF_CAP, '\n');
	check(&rope, &model, &mut Rng::new(2));
}

#[test]
fn snapshots_do_not_see_later_edits() {
	let text = Rng::new(5).text(50_000);
	let mut rope = Rope::from(text.as_str());
	let snap = rope.snapshot();
	rope.insert(25_000, "new");
	rope.remove(0..10);
	assert_eq!(snap, *text);
	snap.check();
	assert_eq!(rope.len(), text.len() - 10 + 3);
}

#[test]
fn builder_fills_leaves_and_balances_the_tail() {
	let text = Rng::new(3).text(1_000_000);
	let mut b = Builder::new();
	let mut at = 0;
	while at < text.len() {
		let end = text.floor_char_boundary((at + 65_521).min(text.len()));
		let end = if end == at {
			text.ceil_char_boundary(at + 1)
		} else {
			end
		};
		b.push(&text[at..end]);
		at = end;
	}
	assert_eq!(b.len(), text.len());
	let rope = b.finish();
	check(&rope, &text, &mut Rng::new(4));
	let stats = rope.stats();
	assert!(stats.fill() > 0.99, "fill {}", stats.fill());
	assert!(stats.overhead() < 1.05, "overhead {}", stats.overhead());
	assert!(Rope::from("").is_empty());
	Rope::from("").check();
}

#[test]
fn line_is_borrowed_inside_a_leaf() {
	let text = "one\ntwo\r\nthree\rfour".repeat(500);
	let rope = Rope::from(text.as_str());
	let borrowed = (0..rope.len_lines())
		.filter(|&i| matches!(rope.line(i), Cow::Borrowed(_)))
		.count();
	assert!(borrowed * 100 >= rope.len_lines() * 99, "{borrowed} of {}", rope.len_lines());
}
