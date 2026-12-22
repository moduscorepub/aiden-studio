//! Generates the sharing protocol's messages from `proto/screen.proto` into
//! `OUT_DIR` (`src/pb.rs` includes them): protox compiles the schema in pure
//! Rust, so no `protoc` is needed.

/// The protocol schema.
const PROTO: &str = "proto/screen.proto";

fn main() {
	aiden_cfg::emit();
	println!("cargo::rerun-if-changed={PROTO}");
	let descriptors = protox::compile([PROTO], ["proto"])
		.unwrap_or_else(|error| panic!("the screen protocol schema does not compile:\n{error:?}"));
	prost_build::Config::new()
		.compile_fds(descriptors)
		.expect("writing the screen protocol's messages");
}
