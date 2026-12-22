//! Precompiles the grammar set: bat's curated set (`two-face`, syntect's
//! defaults among its 220 grammars) plus every vendored
//! `src/syntaxes/*.sublime-syntax`, linked once here and dumped to
//! `$OUT_DIR/syntaxes.packdump`. At run time the set then loads as fast as
//! syntect's own defaults dump (each grammar's contexts decompress on its
//! first use) instead of parsing YAML and relinking every grammar on the
//! first highlight. A vendored grammar that fails to load fails the build.
//! wasm32 instead loads two-face's pack validated for fancy-regex.
//!
//! bat's grammars keep their places: they are already linked to each other
//! by index, so their embeds stay bat's. The vendored ones come after them
//! and win every lookup by name or extension they share with one of bat's,
//! and their own scope includes (the vendored Markdown's fenced Rust is the
//! vendored Rust).

use std::{env, fs, path::PathBuf};

use syntect::parsing::SyntaxDefinition;
// Listed only for their features ("One build" in the workspace manifest).
use {crc32fast as _, phf as _, phf_shared as _, serde as _, serde_json as _, simd_adler32 as _};

fn main() {
	aiden_cfg::emit();
	let dir = PathBuf::from("src/syntaxes");
	println!("cargo::rerun-if-changed={}", dir.display());
	if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
		return;
	}
	let mut files: Vec<PathBuf> = fs::read_dir(&dir)
		.expect("the vendored syntaxes")
		.map(|entry| entry.expect("a directory entry").path())
		.filter(|path| path.extension().is_some_and(|ext| ext == "sublime-syntax"))
		.collect();
	// A stable order keeps the dump reproducible.
	files.sort();
	let mut builder = two_face::syntax::extra_newlines().into_builder();
	for path in &files {
		println!("cargo::rerun-if-changed={}", path.display());
		let src = fs::read_to_string(path).expect("a readable syntax");
		let def = SyntaxDefinition::load_from_str(&src, true, None)
			.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
		builder.add(def);
	}
	let set = builder.build();
	let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("syntaxes.packdump");
	syntect::dumps::dump_to_uncompressed_file(&set, &out).expect("writing the grammar dump");
}
