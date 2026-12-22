//! Small release-mode SVG benchmark. The caller supplies the same fixture
//! path when building this test against an older checkout.

use std::{hint::black_box, time::Instant};

use aiden_svg::{Options, Tree};

fn measure<T>(name: &str, mut work: impl FnMut() -> T) {
	const WARMUP: usize = 3;
	const SAMPLES: usize = 17;
	const BATCH: usize = 4;
	let mut times = [0.0; SAMPLES];
	for i in 0..WARMUP + SAMPLES {
		let start = Instant::now();
		for _ in 0..BATCH {
			black_box(work());
		}
		if i >= WARMUP {
			times[i - WARMUP] = start.elapsed().as_secs_f64() * 1000.0 / BATCH as f64;
		}
	}
	times.sort_by(f64::total_cmp);
	println!(
		"{{\"name\":\"{name}\",\"iters\":{SAMPLES},\"median_ms\":{:.6},\"p90_ms\":{:.6},\"min_ms\":\
		 {:.6}}}",
		times[SAMPLES / 2],
		times[(SAMPLES * 9).div_ceil(10) - 1],
		times[0],
	);
}

#[test]
#[ignore = "release-only microbenchmark, see tools/oracle/native/bench.py"]
fn svg_microbench() {
	let fixture =
		std::env::var_os("AIDEN_SVG_BENCH_SOURCE").expect("set AIDEN_SVG_BENCH_SOURCE");
	let source = std::fs::read_to_string(fixture).unwrap();
	let opts = Options::default();
	measure("svg_parse", || Tree::from_str(black_box(&source), &opts).unwrap());
}
