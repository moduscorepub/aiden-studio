//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, TextStyle, col, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

#[derive(Default)]
struct State;

fn view(_: &State, _: &mut Cx<State>) -> El {
	col()
		.w_full()
		.h_full()
		.padding(32.0)
		.fill(Color::srgb(0xffffff))
		.child(text("Hello").font(TextStyle::new(14.0, 400.0)).color(Color::srgb(0x171717)))
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
