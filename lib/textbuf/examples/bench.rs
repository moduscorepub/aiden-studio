//! Throughput and memory of the text buffer on a generated 100 MB, 1M-line
//! corpus.
//!
//! `cargo run -p aiden-textbuf --release --example bench`

use std::{
	alloc::{GlobalAlloc, Layout, System},
	hint::black_box,
	sync::atomic::{AtomicBool, AtomicUsize, Ordering},
	time::Instant,
};

use aiden_textbuf::{
	Builder,
	encoding::{self, Meta},
	search::{Matcher, Query},
};

/// Counts live heap bytes.
struct Counting;

/// Live bytes requested from the system allocator.
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to `System`, only counting sizes.
unsafe impl GlobalAlloc for Counting {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		LIVE.fetch_add(layout.size(), Ordering::Relaxed);
		// SAFETY: same contract as the caller's.
		unsafe { System.alloc(layout) }
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
		// SAFETY: same contract as the caller's.
		unsafe { System.dealloc(ptr, layout) }
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		LIVE.fetch_add(new_size, Ordering::Relaxed);
		LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
		// SAFETY: same contract as the caller's.
		unsafe { System.realloc(ptr, layout, new_size) }
	}
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// ~100 MB of code-like lines, ~100 bytes each, some non-ASCII.
fn corpus() -> String {
	const WORDS: [&str; 12] = [
		"value", "compute", "let", "buffer", "index", "résumé", "match", "self", "offset", "naïve",
		"len", "data",
	];
	let mut s = String::with_capacity(101 << 20);
	let mut seed = 0x9e37_79b9_u64;
	let mut i = 0usize;
	while s.len() < 100_000_000 {
		seed ^= seed << 13;
		seed ^= seed >> 7;
		seed ^= seed << 17;
		let w = |k: u64| WORDS[((seed >> k) % WORDS.len() as u64) as usize];
		let indent = "    ".repeat((seed % 4) as usize);
		use std::fmt::Write as _;
		let _ = writeln!(
			s,
			"{indent}let {}_{i} = {}({}, {}_{}); // {} {} {}",
			w(3),
			w(9),
			w(15),
			w(21),
			i % 97,
			w(27),
			w(33),
			w(39)
		);
		i += 1;
	}
	s
}

/// Median of `runs` timings of `f`, in milliseconds.
fn time_ms(runs: usize, mut f: impl FnMut()) -> f64 {
	let mut t: Vec<f64> = (0..runs)
		.map(|_| {
			let start = Instant::now();
			f();
			start.elapsed().as_secs_f64() * 1e3
		})
		.collect();
	t.sort_by(f64::total_cmp);
	t[runs / 2]
}

fn main() {
	let text = corpus();
	let mb = text.len() as f64 / 1e6;
	println!("corpus: {mb:.1} MB, {} lines", text.lines().count());

	// Build, streamed in 1 MiB chunks as the hub sends them.
	let build = || {
		let mut b = Builder::new();
		let mut at = 0;
		while at < text.len() {
			let end = text.floor_char_boundary((at + (1 << 20)).min(text.len()));
			b.push(&text[at..end]);
			at = end;
		}
		b.finish()
	};
	let ms = time_ms(5, || drop(black_box(build())));
	println!("build (1 MiB chunks):        {ms:8.1} ms  ({:.2} GB/s)", mb / ms);

	let before = LIVE.load(Ordering::Relaxed);
	let rope = build();
	let live = LIVE.load(Ordering::Relaxed) - before;
	let stats = rope.stats();
	println!(
		"memory: {:.4}× text (requested heap {:.1} MB; node allocations {:.4}×), leaf fill {:.1}%, \
		 {} leaves, {} branches, height {}",
		live as f64 / text.len() as f64,
		live as f64 / 1e6,
		stats.overhead(),
		stats.fill() * 100.0,
		stats.leaves,
		stats.branches,
		stats.height,
	);

	// Line lookups.
	let lines = rope.len_lines();
	let n = 1_000_000;
	let start = Instant::now();
	let mut acc = 0usize;
	let mut k = 12345usize;
	for _ in 0..n {
		k = (k * 1_103_515_245 + 12345) % lines;
		acc = acc.wrapping_add(rope.line_to_byte(black_box(k)));
	}
	black_box(acc);
	println!(
		"line_to_byte:                {:8.1} ns",
		start.elapsed().as_secs_f64() * 1e9 / n as f64
	);
	let start = Instant::now();
	for _ in 0..n {
		k = (k * 1_103_515_245 + 12345) % lines;
		acc = acc.wrapping_add(rope.line(black_box(k)).len());
	}
	black_box(acc);
	println!(
		"line(i) (borrowed):          {:8.1} ns",
		start.elapsed().as_secs_f64() * 1e9 / n as f64
	);
	let start = Instant::now();
	for _ in 0..n {
		k = (k * 1_103_515_245 + 12345) % rope.len();
		acc = acc.wrapping_add(rope.byte_to_point(black_box(k)).line as usize);
	}
	black_box(acc);
	println!(
		"byte_to_point:               {:8.1} ns",
		start.elapsed().as_secs_f64() * 1e9 / n as f64
	);

	// Typing in the middle: alone, and with a snapshot held (path copies).
	let mut typed = rope.clone();
	let mid = typed.floor_char(typed.len() / 2);
	drop(typed.snapshot());
	typed.insert(mid, "x"); // makes the path unique
	let n = 100_000;
	let start = Instant::now();
	for i in 0..n {
		typed.insert(mid + i, "x");
	}
	println!(
		"insert 1 char, middle:       {:8.3} µs",
		start.elapsed().as_secs_f64() * 1e6 / n as f64
	);
	let n = 10_000;
	let start = Instant::now();
	for i in 0..n {
		let snap = typed.snapshot();
		typed.insert(mid + i, "y");
		black_box(&snap);
	}
	println!(
		"insert 1 char, snapshot held:{:8.3} µs",
		start.elapsed().as_secs_f64() * 1e6 / n as f64
	);
	let start = Instant::now();
	for _ in 0..n {
		typed.remove(mid..mid + 1);
	}
	println!(
		"delete 1 char, middle:       {:8.3} µs",
		start.elapsed().as_secs_f64() * 1e6 / n as f64
	);
	drop(typed);

	// Search.
	let cancel = AtomicBool::new(false);
	for (label, q) in [
		("literal", Query { pattern: "compute(".into(), case: true, ..Query::default() }),
		("literal, ignore case", Query { pattern: "Compute(".into(), ..Query::default() }),
		("literal, whole word", Query {
			pattern: "len".into(),
			case: true,
			word: true,
			..Query::default()
		}),
		("regex", Query {
			pattern: r"let \w+_\d+ = ".into(),
			case: true,
			regex: true,
			..Query::default()
		}),
	] {
		let m = Matcher::new(&q).expect("valid query");
		let first = time_ms(5, || {
			black_box(m.find_all(&rope, 1000, &cancel, |b| {
				black_box(b);
			}));
		});
		let mut count = 0;
		let all = time_ms(3, || {
			count = m
				.find_all(&rope, usize::MAX, &cancel, |b| {
					black_box(b);
				})
				.count;
		});
		println!("search {label:22} first 1,000: {first:7.2} ms   all {count:>9}: {all:8.1} ms");
	}
	let rare = Matcher::new(&Query {
		pattern: "résumé naïve résumé".into(),
		case: true,
		..Query::default()
	})
	.expect("valid");
	let ms = time_ms(3, || {
		black_box(rare.find_all(&rope, usize::MAX, &cancel, |_| {}));
	});
	println!("search literal, rare:        {ms:8.1} ms");

	// Decode (hub load) and encode (save).
	let ms = time_ms(3, || drop(black_box(encoding::decode(text.as_bytes()))));
	println!("decode UTF-8:                {ms:8.1} ms");
	let meta = Meta::default();
	let ms = time_ms(3, || {
		let n: usize = encoding::encode(&rope, &meta).map(|c| c.len()).sum();
		black_box(n);
	});
	println!("encode UTF-8 (stream):       {ms:8.1} ms");
	let meta16 = Meta { encoding: encoding::UTF_16LE, bom: true, ..Meta::default() };
	let ms = time_ms(3, || {
		let n: usize = encoding::encode(&rope, &meta16).map(|c| c.len()).sum();
		black_box(n);
	});
	println!("encode UTF-16LE (stream):    {ms:8.1} ms");
}
