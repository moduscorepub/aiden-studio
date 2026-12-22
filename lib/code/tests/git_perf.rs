//! Git diff latency on a 10 000-line file (the inline diff):
//! the cold diff ([`git::compare`]: both sides hashed and diffed, no state
//! kept) and the re-diff after a keystroke, end to end through
//! [`git::Changes`] (incremental: the edited line rehashed, the hunks
//! around it re-diffed in a window and spliced in, word marks for the
//! changed modified hunks), from the debounced start to the hunks landing.
//! A benchmark, not a check:
//! `cargo test --release -p aiden-code --test git_perf -- --ignored
//! --nocapture`.

use aiden_code::{
	Document, FileMeta, Kind,
	git::{self, Bases, Changes},
};
use aiden_textbuf::{ChangeSet, EditKind, Rope, Selections, Transaction, encoding};
use aiden_thread::Wake;
use web_time::Instant;

/// Lines in the file.
const LINES: usize = 10_000;
/// Samples per measurement.
const RUNS: usize = 200;

/// `n` lines of Rust-like code.
fn corpus(n: usize) -> String {
	use std::fmt::Write as _;
	let mut s = String::with_capacity(n * 60);
	for i in 0..n {
		let _ = match i % 4 {
			0 => writeln!(s, "fn item_{i}(x: u32, s: &str) -> Option<String> {{"),
			1 => writeln!(s, "    let value = compute({i}, \"label {}\") + x; // note", i % 97),
			2 => writeln!(s, "    if value > {} {{ return Some(s.to_owned()); }}", i % 1000),
			_ => writeln!(s, "    None }}"),
		};
	}
	s
}

/// `base` with 40 scattered changes: every 250th line modified, and near
/// each a line added or two deleted.
fn edited(base: &str) -> String {
	let mut out = String::with_capacity(base.len() + 4096);
	let mut skip = 0;
	for (i, line) in base.lines().enumerate() {
		if skip > 0 {
			skip -= 1;
			continue;
		}
		match i % 250 {
			0 => out.push_str(&line.replace("item", "task")),
			100 if i % 500 == 100 => {
				out.push_str(line);
				out.push_str("\n    trace(value);");
			},
			100 => skip = 1,
			_ => out.push_str(line),
		}
		out.push('\n');
	}
	out
}

/// p50 and p95 of `samples` (ms).
fn percentiles(samples: &mut [f64]) -> (f64, f64) {
	samples.sort_by(f64::total_cmp);
	let at = |p: f64| samples[((samples.len() - 1) as f64 * p).round() as usize];
	(at(0.5), at(0.95))
}

#[test]
#[ignore = "a benchmark: run with --release -- --ignored --nocapture"]
fn diff_latency_on_ten_thousand_lines() {
	let base_text = corpus(LINES);
	let text = edited(&base_text);
	let base = Rope::from(base_text.as_str());
	let rope = Rope::from(text.as_str());
	let bases = Bases { index: Some(base.clone()), head: Some(base), stage: false };

	// Cold: everything hashed and diffed from scratch.
	let (_, hunks) = git::compare(&bases, &rope);
	assert!(hunks.len() >= 40, "{} hunks", hunks.len());
	let mut cold: Vec<f64> = (0..RUNS)
		.map(|_| {
			let t = Instant::now();
			let (baseline, hunks) = git::compare(&bases, &rope);
			std::hint::black_box((baseline, hunks));
			t.elapsed().as_secs_f64() * 1e3
		})
		.collect();

	// Warm: a keystroke in the middle, re-diffed incrementally.
	let waker: Wake = Wake::Noop;
	let meta =
		FileMeta::new("bench.rs", Kind::Code, rope.len() as u64, encoding::Meta::default(), false);
	let mut doc = Document::new(rope, meta, &waker);
	let mut changes = Changes::default();
	changes.set_bases(Some(bases));
	let mut now = 0.0;
	let land = |changes: &mut Changes, doc: &Document, now: f64| loop {
		if changes.pull(doc, now).landed {
			return;
		}
		std::hint::spin_loop();
	};
	land(&mut changes, &doc, now);
	let mut warm = Vec::with_capacity(RUNS);
	for i in 0..RUNS {
		let at = doc.text.line_to_byte(LINES / 2 + i % 50) + 4;
		let tx = Transaction {
			changes: ChangeSet::replace(doc.text.len(), at..at, "x"),
			before:  Selections::caret(at),
			after:   Selections::caret(at + 1),
			kind:    EditKind::Insert,
			at_ms:   now,
		};
		doc.apply(&tx);
		// The edit starts the debounce; the diff starts once it is due.
		let due = changes.pull(&doc, now).wake_at.expect("a debounced diff");
		now = due;
		let t = Instant::now();
		land(&mut changes, &doc, now);
		warm.push(t.elapsed().as_secs_f64() * 1e3);
		assert!(changes.settled(&doc));
	}
	let (c50, c95) = percentiles(&mut cold);
	let (w50, w95) = percentiles(&mut warm);
	println!("git diff, {LINES} lines, {} hunks: cold p50 {c50:.3} ms p95 {c95:.3} ms", hunks.len());
	println!(
		"git diff, {LINES} lines: keystroke re-diff (end to end) p50 {w50:.3} ms p95 {w95:.3} ms"
	);
}
