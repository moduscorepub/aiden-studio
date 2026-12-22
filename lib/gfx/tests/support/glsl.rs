//! Every entry point of a module translated to GLSL by aiden-gfx's OpenGL
//! backend (`gpu::gl::translate`), in each dialect a context it runs on
//! compiles, with the binding points a layout of the module's resources
//! gives them. Shared by the `gles` tests of aiden-gfx and aiden-model.

/// The backend's translation, as it is.
#[path = "../../src/gpu/gl/translate.rs"]
#[allow(dead_code, reason = "the tests translate; the backend also reads what they produce")]
mod translate;

use naga::{
	AddressSpace, Module, TypeInner,
	back::{glsl::BindingMap, pipeline_constants},
	valid::{Capabilities, ValidationFlags, Validator},
};
use translate::{Class, Dialect, Slots, translate};

/// The GLSL of the contexts the backend runs on: OpenGL ES 3.1 and 3.2,
/// desktop OpenGL 4.3 with and without `ARB_shader_draw_parameters`,
/// desktop OpenGL 4.5.
const DIALECTS: [Dialect; 5] = [
	ES31,
	Dialect { es32: true, ..ES31 },
	Dialect { es: false, ..ES31 },
	Dialect { es: false, draw_parameters: true, ..ES31 },
	Dialect { es: false, glsl450: true, draw_parameters: true, ..ES31 },
];

/// OpenGL ES 3.1's GLSL.
const ES31: Dialect = Dialect {
	es:              true,
	es32:            false,
	glsl450:         false,
	draw_parameters: false,
};

/// The binding points a layout naming `module`'s resources in
/// `@group`/`@binding` order gives them.
fn bindings(module: &Module) -> BindingMap {
	let mut bound: Vec<_> = module
		.global_variables
		.iter()
		.filter_map(|(_, var)| {
			let binding = var.binding?;
			let class = match var.space {
				AddressSpace::Uniform => Class::Uniform,
				AddressSpace::Storage { .. } => Class::Storage,
				AddressSpace::Handle => match module.types[var.ty].inner {
					TypeInner::Sampler { .. } => Class::Sampler,
					_ => Class::Texture,
				},
				_ => return None,
			};
			Some((binding.group, binding.binding, class))
		})
		.collect();
	bound.sort_by_key(|&(group, binding, _)| (group, binding));
	let mut slots = Slots::default();
	for (group, binding, class) in bound {
		slots.add(group, binding, class);
	}
	slots.into_map()
}

/// The failures translating every entry point of `module` (named `name`)
/// in every dialect; `multisampled` modules interpolate per sample, which
/// only dialects with per-sample shading are asked to (the backend offers
/// no multisampling elsewhere).
pub fn translate_all(name: &str, multisampled: bool, module: &Module) -> Vec<String> {
	// Validated as the backend validates (`gpu::shader::Wgsl::parse`).
	let info = Validator::new(ValidationFlags::all(), Capabilities::default())
		.validate(module)
		.unwrap_or_else(|e| panic!("{name}: {e:?}"));
	let bindings = bindings(module);
	let mut failures = Vec::new();
	for dialect in DIALECTS {
		if multisampled && !dialect.per_sample() {
			continue;
		}
		for ep in &module.entry_points {
			// Cut down to the entry point, as the backend's `Wgsl::stage` does.
			let (stage, stage_info) = pipeline_constants::process_overrides(
				module,
				&info,
				Some((ep.stage, &ep.name)),
				&Default::default(),
			)
			.unwrap_or_else(|e| panic!("{name} {}: {e}", ep.name));
			if let Err(e) = translate(&stage, &stage_info, ep.stage, &ep.name, dialect, &bindings) {
				failures.push(format!("{name} (per sample: {multisampled}, {dialect:?}): {e}"));
			}
		}
	}
	failures
}
