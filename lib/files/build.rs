//! Generates the engine protocol's messages from `proto/files.proto` into
//! `OUT_DIR` (`src/pb.rs` includes them): protox compiles the schema in pure
//! Rust, so no `protoc` is needed, and prost-build writes the Rust with
//! every `bytes` field as a `Vec<u8>` (the domain types own their bytes).

/// The protocol schema.
const PROTO: &str = "proto/files.proto";

fn main() {
	aiden_cfg::emit();
	println!("cargo::rerun-if-changed={PROTO}");
	let descriptors = protox::compile([PROTO], ["proto"])
		.unwrap_or_else(|error| panic!("the files protocol schema does not compile:\n{error:?}"));
	prost_build::Config::new()
		.compile_fds(descriptors)
		.expect("writing the files protocol's messages");
}
