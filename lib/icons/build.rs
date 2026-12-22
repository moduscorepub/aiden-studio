//! Generates the [`Icon`] set from `svg/*.svg` (`aiden-icons-build`) and
//! names that directory to the build scripts of crates depending on this one
//! (`DEP_AIDEN_ICONS_SVG`, which `aiden_icons_build::extend` reads), so
//! an app's set finds it wherever the two crates sit.

use std::{env, path::Path};

fn main() {
	aiden_icons_build::generate(&[Path::new("svg")], "Icon", "file");
	let dir = env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
	println!("cargo::metadata=svg={}", Path::new(&dir).join("svg").display());
}
