//! Generates the snapshot messages from `proto/term.proto` into `OUT_DIR`
//! (`src/pb.rs` includes them): protox compiles the schema in pure Rust, so
//! no `protoc` is needed, and prost-build writes the Rust with every `bytes`
//! field as a `Vec<u8>` (snapshots are decoded from a slice and kept).

// Listed only for their features ("One build" in the workspace manifest).
use either as _;
use errno as _;
use foldhash as _;
use getrandom as _;
use hashbrown as _;
use indexmap as _;
use libc as _;
use log as _;
use regex as _;
use tempfile as _;

/// The snapshot schema.
const PROTO: &str = "proto/term.proto";

fn main() {
	aiden_cfg::emit();
	println!("cargo::rerun-if-changed={PROTO}");
	let descriptors = protox::compile([PROTO], ["proto"])
		.unwrap_or_else(|error| panic!("the snapshot schema does not compile:\n{error:?}"));
	prost_build::Config::new()
		.compile_fds(descriptors)
		.expect("writing the snapshot messages");
}
