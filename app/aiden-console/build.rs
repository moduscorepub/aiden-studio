//! On Windows targets, embeds `aiden.manifest` in `aiden.com` as its
//! application manifest (resource 1 of type `RT_MANIFEST`). The manifest
//! sets the `detached` console allocation policy (Windows 11 24H2 and
//! later): started outside a console (Explorer's address bar, Run, a
//! shortcut) the launcher gets no console window, while one typed in a
//! console still runs in it. Older Windows ignore it. `rc.exe` compiles the
//! resource on Windows, `llvm-rc` when cross-compiling (cargo-xwin sets it
//! up); without a resource compiler the launcher builds without it and
//! Cargo prints a warning.

use std::env;

use embed_resource::CompilationResult;

fn main() {
	println!("cargo::rerun-if-changed=aiden.manifest");
	println!("cargo::rerun-if-changed=aiden-console.rc");
	if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
		return;
	}
	match embed_resource::compile_for("aiden-console.rc", ["aiden-console"], embed_resource::NONE) {
		CompilationResult::Ok => {},
		result => println!("cargo::warning=aiden.com is built without its manifest ({result})"),
	}
}
