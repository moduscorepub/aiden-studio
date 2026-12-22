//! Throughput hooks for `examples/bench.rs` (feature `bench`), the Aiden side
//! of `tools/aiden/vt-bench.ts`'s comparison with Ghostty's `ghostty-bench`.
//!
//! [`Stream`] does what a pane does with pty output, minus the pty and the
//! drawing: [`Screen::feed`] plus the drains
//! [`Terminal::pump`](crate::Terminal::pump) and the window perform.
//! [`ParseOnly`] runs the VT parser alone, which splits a [`Stream`] time
//! between parsing and screen updates.

use std::hint::black_box;

use crate::{
	Config, Screen,
	parser::{Chunk, Csi, Handler, Osc, Parser},
};

/// A screen fed and drained the way a live pane is.
pub struct Stream {
	screen: Screen,
}

impl Stream {
	/// A `cols`×`rows` screen with `config`.
	#[must_use]
	pub fn new(cols: u16, rows: u16, config: Config) -> Self {
		Self { screen: Screen::with_config(cols, rows, config) }
	}

	/// Parses `bytes` into the screen, then takes the replies, surface input
	/// and events a pane would send to the program or hand to the window.
	pub fn feed(&mut self, bytes: &[u8]) {
		self.screen.feed(bytes);
		black_box(self.screen.take_replies());
		black_box(self.screen.take_surface_input());
		black_box(self.screen.take_events());
	}

	/// Waits on the scrollback packers, including evicted pages; the benchmark
	/// runs in isolation so its timing covers all work it issued.
	pub fn settle(&self) {
		self.screen.settle_history();
	}

	/// The screen fed so far.
	#[must_use]
	pub const fn screen(&self) -> &Screen {
		&self.screen
	}
}

/// The VT parser with a handler that drops every event: a diagnostic for the
/// parsing share of [`Stream::feed`], not a cross-terminal parser comparison.
#[derive(Default)]
pub struct ParseOnly {
	parser: Parser,
}

impl ParseOnly {
	/// Parses `bytes`, keeping partial sequences for the next call.
	pub fn feed(&mut self, bytes: &[u8]) {
		self.parser.advance(&mut Sink, bytes);
	}
}

/// Discards events, through `black_box` so none is optimized away.
struct Sink;

impl Handler for Sink {
	fn print(&mut self, text: &str) {
		black_box(text);
	}

	fn print_ascii(&mut self, text: &str) {
		black_box(text);
	}

	fn execute(&mut self, byte: u8) {
		black_box(byte);
	}

	fn csi(&mut self, csi: &Csi<'_>) {
		black_box(csi);
	}

	fn esc(&mut self, intermediates: &[u8], final_byte: u8) {
		black_box((intermediates, final_byte));
	}

	fn osc(&mut self, osc: &Osc<'_>) {
		black_box(osc);
	}

	fn dcs(&mut self, data: &[u8]) {
		black_box(data);
	}

	fn apc(&mut self, data: &[u8]) -> Chunk {
		black_box(data);
		Chunk::None
	}

	fn pm(&mut self, data: &[u8]) {
		black_box(data);
	}

	fn sos(&mut self, data: &[u8]) {
		black_box(data);
	}
}
