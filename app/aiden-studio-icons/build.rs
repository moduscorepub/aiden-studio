//! Generates Aiden's [`Icon`] from aiden-icons' glyphs and `svg/*.svg`
//! (`aiden-icons-build`).

use std::path::Path;

fn main() {
	aiden_icons_build::extend(&[Path::new("svg")], "Icon");
}
