//! The browser's shared highlighting queue. Each turn does at most one
//! line (or one stream reset), then yields to the next active highlighter.

use std::{
	cell::{Cell, RefCell},
	collections::VecDeque,
	time::Duration,
};

#[cfg(not(test))]
use wasm_bindgen::{JsCast, closure::Closure};
use web_time::Instant;

const MAX_WORK: Duration = Duration::from_millis(3);
const MAX_TURNS: usize = 128;
const LINE_BYTES: usize = 4096;

type Work = Box<dyn FnMut() -> bool>;

thread_local! {
	static QUEUE: RefCell<VecDeque<Work>> = const { RefCell::new(VecDeque::new()) };
	static ARMED: Cell<bool> = const { Cell::new(false) };
	static FOREGROUND: Cell<bool> = const { Cell::new(false) };
	#[cfg(not(test))]
	static FRAME: Closure<dyn FnMut()> = Closure::new(run_frame);
}

/// The UTF-8 prefix to lex; unusually long lines stay plain past it.
pub fn line_prefix(line: &str) -> &str {
	&line[..line.floor_char_boundary(LINE_BYTES)]
}

/// Queues a turn; `step` returns true while it can make further progress.
pub fn schedule(step: impl FnMut() -> bool + 'static) {
	QUEUE.with_borrow_mut(|q| q.push_back(Box::new(step)));
	arm();
}

/// Lets one short, already-initialized editor line catch up on input.
/// Further immediate work waits for the regular shared frame budget.
pub fn claim_now() -> bool {
	if FOREGROUND.replace(true) {
		return false;
	}
	arm();
	true
}

fn arm() {
	#[cfg(not(test))]
	if !ARMED.replace(true) {
		let window = web_sys::window().expect("highlighting runs in a browser window");
		FRAME.with(|f| {
			window
				.request_animation_frame(f.as_ref().unchecked_ref())
				.expect("request highlight animation frame");
		});
	}
}

#[cfg(test)]
pub fn drain() {
	// Node has no animation frame API. Drive the same bounded slices.
	for _ in 0..512 {
		if QUEUE.with_borrow(VecDeque::is_empty) {
			return;
		}
		run_frame();
	}
	panic!("highlight queue did not become idle");
}

fn run_frame() {
	FOREGROUND.set(false);
	let start = Instant::now();
	for _ in 0..MAX_TURNS {
		let Some(mut step) = QUEUE.with_borrow_mut(VecDeque::pop_front) else {
			break;
		};
		if step() {
			QUEUE.with_borrow_mut(|q| q.push_back(step));
		}
		// Check after each line: its grammar may have needed to compile
		// lazy regexes. Never start another line once the budget is spent.
		if start.elapsed() >= MAX_WORK {
			break;
		}
	}
	ARMED.set(false);
	if QUEUE.with_borrow(|q| !q.is_empty()) {
		arm();
	}
}
