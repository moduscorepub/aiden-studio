//! The grid's mark groups under an omp theme keep the three hues they have
//! without one (`termview.css`): `--tv-m2` the theme's accent, `--tv-m3` its
//! live color, so groups 2 and 3 never read as one.

use aiden_ui::{Document, sheet};
use aiden::themes::Themes;

#[test]
fn themed_mark_groups_take_the_accent_and_the_live_color() {
	let mut ui = Document::new();
	aiden_kit::install(&mut ui, &[&aiden_theme_rbc::GEIST, &aiden_theme_rbc::PRODUCT]);
	aiden_kit::add_sheets(&mut ui, &[aiden_termview::SHEET, sheet!("../styles/themes.css")]);
	let root = ui.root();
	ui.add_class(root, "tn-themed");
	for theme in &Themes::builtin() {
		for (name, value) in theme.variant.tokens() {
			ui.style(root)
				.var(name, aiden_ui::color::Rgba::from(value));
		}
		ui.update(0.0);
		let style = &ui.node(root).style().computed;
		let rgb = |name: &str| {
			let [r, g, b, _] = style
				.var_color(name)
				.unwrap_or_else(|| panic!("{}: {name}", theme.name))
				.0;
			[r, g, b]
		};
		let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
		assert!(near(rgb("--tv-m2"), rgb("--accent")), "{}: mark 2 is the accent", theme.name);
		assert!(near(rgb("--tv-m3"), rgb("--live")), "{}: mark 3 is the live color", theme.name);
	}
}
