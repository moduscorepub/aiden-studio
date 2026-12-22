//! The model shaders translate to GLSL as aiden-gfx's OpenGL backend
//! compiles them (GLSL ES 3.10 and 3.20, desktop GLSL 4.30), as gfx's own
//! shaders do (`aiden-gfx`'s `gles` test, whose translation helper this
//! includes).

use naga::front::wgsl;

/// The backend's translation and the translations of a module.
#[path = "../../gfx/tests/support/glsl.rs"]
mod glsl;

#[test]
fn every_entry_point_translates_to_glsl() {
	let modules = [
		("model", include_str!("../src/shaders/model.wgsl")),
		("background", include_str!("../src/shaders/background.wgsl")),
	];
	let mut failures = Vec::new();
	for (name, src) in modules {
		let module =
			wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
		// Model passes multisample through the same pipelines.
		failures.extend(glsl::translate_all(name, false, &module));
		failures.extend(glsl::translate_all(name, true, &module));
	}
	assert!(failures.is_empty(), "{failures:#?}");
}
