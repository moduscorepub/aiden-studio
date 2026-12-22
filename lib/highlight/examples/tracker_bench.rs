//! Measures `highlight::Tracker` against its budgets: `lex_now` on a
//! 192-char Rust line in a 100-column view (and, for reference, with every
//! column shown), full-file throughput and checkpoint memory on a
//! generated 1M-line Rust file, and speculative colors after a jump to the
//! end of a fresh file.
//!
//! `cargo run -p aiden-highlight --release --example tracker_bench`

use std::{
	alloc::{GlobalAlloc, Layout, System},
	sync::{
		Arc,
		atomic::{AtomicIsize, Ordering},
	},
	thread::sleep,
	time::{Duration, Instant},
};

use aiden_highlight::{Exact, Grammar, Lines, Tracker};

/// The system allocator, counting live bytes.
struct Counting;

/// Bytes currently allocated.
static LIVE: AtomicIsize = AtomicIsize::new(0);

#[expect(clippy::cast_possible_wrap, reason = "allocation sizes fit isize")]
// SAFETY: forwards to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
		// SAFETY: the caller's contract.
		unsafe { System.alloc(layout) }
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
		// SAFETY: the caller's contract.
		unsafe { System.dealloc(ptr, layout) }
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
		LIVE.fetch_add(new as isize - layout.size() as isize, Ordering::Relaxed);
		// SAFETY: the caller's contract.
		unsafe { System.realloc(ptr, layout, new) }
	}
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// A text over owned lines.
struct Text(Vec<String>);

impl Lines for Text {
	fn len(&self) -> usize {
		self.0.len()
	}

	fn line(&self, i: usize, out: &mut String) {
		out.clear();
		out.push_str(&self.0[i]);
	}
}

/// A generated Rust file of `n` lines.
fn rust(n: usize) -> Vec<String> {
	let mut lines = Vec::with_capacity(n);
	let mut k = 0;
	while lines.len() < n {
		for l in [
			format!("/// Doc for item {k}."),
			format!("pub fn item_{k}(x: u32, s: &str) -> Option<String> {{"),
			format!("\tlet name = \"value {k} with \\\"quotes\\\"\";"),
			String::from("\t// a line comment"),
			format!("\tif x > {k} {{ return None; }}"),
			String::from("\tlet v: Vec<u8> = s.bytes().map(|b| b.wrapping_add(1)).collect();"),
			String::from("\t/* block"),
			String::from("\t   comment */"),
			String::from("\tSome(format!(\"{name}: {}\", v.len()))"),
			String::from("}"),
			String::new(),
		] {
			if lines.len() < n {
				lines.push(l);
			}
		}
		k += 1;
	}
	lines
}

/// A tracker over `lines` with the Rust grammar.
fn tracker(lines: Vec<String>) -> Tracker {
	Tracker::start(Grammar::Name(String::from("rust")), Arc::new(Text(lines)), || {})
}

/// Polls until `done` holds.
fn until(t: &mut Tracker, rows: std::ops::Range<usize>, done: impl Fn(&Tracker) -> bool) {
	loop {
		t.sync();
		t.want(rows.clone(), None);
		if done(t) {
			return;
		}
		sleep(Duration::from_micros(200));
	}
}

fn main() {
	// Warm the grammar (its first resolution builds every grammar).
	let mut warm = tracker(rust(100));
	until(&mut warm, 0..50, |t| t.progress().0 == 100);
	drop(warm);

	// `lex_now` on a 192-char line.
	let mut lines = rust(1000);
	let at = 500;
	lines[at] = format!(
		"\tlet total: Vec<u64> = items.iter().filter(|it| it.enabled && it.weight > 0x10).map(|it| \
		 it.weight * 3 + offset(\"{}\", 42)).collect::<Vec<_>>(); // sum",
		"k".repeat(44)
	);
	let line = lines[at].clone();
	let mut t = tracker(lines);
	until(&mut t, 480..540, |t| {
		t.progress().0 == 1000 && (480..540).all(|l| matches!(t.spans(l), Some((_, Exact::Exact))))
	});
	// Start states arrive with the exact re-lex of the viewport.
	while !t.lex_now(at, &line) {
		until(&mut t, 480..540, |_| true);
	}
	// Wrapped (every column shown), then in a 100-column view.
	for (cols, budget) in [(None, ""), (Some(100), " (budget 150 µs)")] {
		t.want(480..540, cols);
		let mut times: Vec<f64> = (0..2000)
			.map(|_| {
				let t0 = Instant::now();
				assert!(t.lex_now(at, &line));
				t0.elapsed().as_secs_f64() * 1e6
			})
			.collect();
		times.sort_by(f64::total_cmp);
		println!(
			"lex_now, {}-char Rust line, {}: p50 {:.1} µs, p99 {:.1} µs{budget}",
			line.chars().count(),
			cols.map_or_else(|| String::from("all columns shown"), |c| format!("{c} columns shown")),
			times[times.len() / 2],
			times[times.len() * 99 / 100]
		);
	}
	drop(t);

	// Full-file throughput and memory.
	let n = 1_000_000;
	let lines = rust(n);
	let before = LIVE.load(Ordering::Relaxed);
	let t0 = Instant::now();
	let mut t = tracker(lines);
	until(&mut t, 0..60, |t| t.progress().0 == n);
	let secs = t0.elapsed().as_secs_f64();
	sleep(Duration::from_millis(50));
	t.sync();
	// The text was allocated before `before`: the delta is the tracker's.
	let tracker_bytes = LIVE.load(Ordering::Relaxed) - before;
	println!(
		"full pass, {n} lines: {secs:.2} s, {:.0} lines/s (budget ≤ 15 s)",
		f64::from(u32::try_from(n).unwrap_or(0)) / secs
	);
	println!(
		"tracker memory at rest (checkpoints + viewport caches), {n} lines: {:.2} MB (budget ≤ 8 MB)",
		f64::from(i32::try_from(tracker_bytes).unwrap_or(i32::MAX)) / 1e6
	);
	drop(t);

	// Jump to the end of a fresh file.
	let lines = rust(n);
	let rows = n - 60..n;
	let t0 = Instant::now();
	let mut t = tracker(lines);
	until(&mut t, rows.clone(), |t| rows.clone().all(|l| t.spans(l).is_some()));
	println!(
		"jump to end of a fresh {n}-line file: speculative colors in {:.1} ms (budget 50 ms)",
		t0.elapsed().as_secs_f64() * 1e3
	);
}
