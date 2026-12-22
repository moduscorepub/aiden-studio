//! WGSL to HLSL for Direct3D 11: naga's HLSL writer with the options
//! wgpu-hal used (`Restrict` bounds checks, bounded loops), Direct3D 11's
//! register files, and the two rewrites shader model 5.0 needs.
//!
//! It depends on naga and std alone, so the translation test
//! (`tests/hlsl.rs`) runs it on any host.
//!
//! # Registers
//!
//! Each stage has its own constant buffer (`b`), resource (`t`) and sampler
//! (`s`) registers, and shader model 5.0 has no register spaces. A layout
//! gives each entry the next free register of its [`Class`], group after
//! group ([`Registers`]): an entry's register is its group's base register
//! of the class plus its index among the group's entries of the class, so
//! the bindings of a group bind to an equal group of any layout at that
//! layout's base registers. Both stages use the same numbers.
//!
//! # Rewrites
//!
//! - **Samplers.** naga 30 always reads samplers out of a Direct3D 12 sampler
//!   heap through a per-group index buffer. [`bind_samplers`] turns each such
//!   sampler into a sampler in a register of its own.
//! - **`vertex_index` and `instance_index`.** `SV_VertexID` and `SV_InstanceID`
//!   start at 0 whatever the draw's first vertex and instance, where WGSL's
//!   count from them. [`translate`] turns those builtins into vertex inputs
//!   (`LOC<n>` semantics) that the backend feeds from a buffer holding 0, 1, 2,
//!   … at its own vertex slots: the input assembler reads element `first + i`
//!   of it, which is the WGSL value, and that costs a draw nothing.

use naga::{
	Binding, BuiltIn, Module, ResourceBinding, ShaderStage, Type, TypeInner,
	back::hlsl::{
		BindTarget, FragmentEntryPoint, Options, PipelineOptions, SamplerIndexBufferKey, ShaderModel,
		Writer,
	},
	valid::ModuleInfo,
};

/// A register file of a shader stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
	/// Constant buffers (`b`): uniform blocks.
	Constant = 0,
	/// Shader resource views (`t`): textures and storage arrays.
	Resource = 1,
	/// Samplers (`s`).
	Sampler  = 2,
}

/// Registers of each [`Class`] a stage has (`D3D11_COMMONSHADER_*`).
pub const REGISTERS: [u32; 3] = [14, 128, 16];

/// The registers of a layout's bindings ([module docs](self)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registers {
	/// Per group: its first register of each [`Class`].
	pub bases:   Vec<[u32; 3]>,
	/// Per group, per entry in order: its binding, class and register.
	pub entries: Vec<Vec<(u32, Class, u32)>>,
}

impl Registers {
	/// The registers of `groups`: per group, each entry's WGSL binding and
	/// class, in the entries' order.
	///
	/// # Errors
	/// A message when the bindings need more registers of a class than a
	/// stage has.
	pub fn new(groups: &[Vec<(u32, Class)>]) -> Result<Self, String> {
		let mut next = [0_u32; 3];
		let mut bases = Vec::with_capacity(groups.len());
		let mut entries = Vec::with_capacity(groups.len());
		for group in groups {
			bases.push(next);
			let mut registers = Vec::with_capacity(group.len());
			for &(binding, class) in group {
				let register = next[class as usize];
				if register >= REGISTERS[class as usize] {
					return Err(format!(
						"{class:?} binding {binding} needs register {register}, past the {} a stage has",
						REGISTERS[class as usize]
					));
				}
				next[class as usize] += 1;
				registers.push((binding, class, register));
			}
			entries.push(registers);
		}
		Ok(Self { bases, entries })
	}

	/// Each entry of group `group`'s class and index among the group's
	/// entries of that class, in the entries' order: where it binds,
	/// relative to the group's base registers.
	pub fn locals(&self, group: usize) -> impl Iterator<Item = (Class, u32)> + '_ {
		let bases = self.bases.get(group).copied().unwrap_or_default();
		self
			.entries
			.get(group)
			.into_iter()
			.flatten()
			.map(move |&(_, class, register)| (class, register - bases[class as usize]))
	}

	/// naga's HLSL options for pipelines of this layout: shader model 5.0
	/// (FXC's `vs_5_0` and `ps_5_0`), every binding at its register,
	/// out-of-range indices clamped (uniform arrays too) and loops bounded.
	pub fn options(&self) -> Options {
		let mut options = Options {
			shader_model: ShaderModel::V5_0,
			fake_missing_bindings: false,
			restrict_indexing: true,
			force_loop_bounding: true,
			zero_initialize_workgroup_memory: false,
			..Options::default()
		};
		for (group, entries) in self.entries.iter().enumerate() {
			let group = group as u32;
			for &(binding, class, register) in entries {
				options
					.binding_map
					.insert(ResourceBinding { group, binding }, BindTarget {
						space: 0,
						register,
						binding_array_size: None,
						dynamic_storage_buffer_offsets_index: None,
						restrict_indexing: class == Class::Constant,
					});
				if class == Class::Sampler {
					// Declared by naga, then dropped by `bind_samplers`.
					options
						.sampler_buffer_binding_map
						.insert(SamplerIndexBufferKey { group }, BindTarget::default());
				}
			}
		}
		options
	}
}

/// One stage as FXC compiles it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hlsl {
	/// The HLSL source.
	pub source:         String,
	/// The entry point's name in it.
	pub entry:          String,
	/// The vertex input location carrying `vertex_index`, if the stage
	/// reads it.
	pub vertex_index:   Option<u32>,
	/// The vertex input location carrying `instance_index`, if the stage
	/// reads it.
	pub instance_index: Option<u32>,
}

/// The FXC profile of `stage`.
pub const fn profile(stage: ShaderStage) -> &'static str {
	match stage {
		ShaderStage::Vertex => "vs_5_0",
		_ => "ps_5_0",
	}
}

/// The HLSL of entry point `entry` of `stage` in `module` (a module of that
/// one stage, [`Wgsl::stage`](crate::gpu::shader::Wgsl::stage)), written
/// with `options` ([`Registers::options`]). A vertex stage also takes the
/// fragment stage it feeds, whose inputs decide which of its outputs stay:
/// Direct3D links the two by signature.
///
/// # Errors
/// naga's message when it cannot write the stage, or one of the rewrites
/// fails.
pub fn translate(
	module: &Module,
	info: &ModuleInfo,
	stage: ShaderStage,
	entry: &str,
	fragment: Option<(&Module, &str)>,
	options: &Options,
) -> Result<Hlsl, String> {
	let fragment = match fragment {
		Some((module, name)) => Some(
			FragmentEntryPoint::new(module, name)
				.ok_or_else(|| format!("no fragment entry point `{name}`"))?,
		),
		None => None,
	};
	let mut indexed;
	let (module, inputs) = if stage == ShaderStage::Vertex {
		indexed = module.clone();
		let inputs = index_inputs(&mut indexed, entry)?;
		(&indexed, inputs)
	} else {
		(module, Inputs::default())
	};
	let pipeline = PipelineOptions { entry_point: Some((stage, entry.to_owned())) };
	let mut source = String::new();
	let mut writer = Writer::new(&mut source, options, &pipeline);
	let reflection = writer
		.write(module, info, fragment.as_ref())
		.map_err(|e| format!("HLSL of `{entry}`: {e}"))?;
	let name = reflection
		.entry_point_names
		.into_iter()
		.next()
		.ok_or_else(|| format!("HLSL of `{entry}`: no entry point written"))?
		.map_err(|e| format!("HLSL of `{entry}`: {e}"))?;
	Ok(Hlsl {
		source:         bind_samplers(&source)?,
		entry:          name,
		vertex_index:   inputs.vertex,
		instance_index: inputs.instance,
	})
}

/// Where a vertex stage's index builtins went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Inputs {
	vertex:   Option<u32>,
	instance: Option<u32>,
}

/// Turns the `vertex_index` and `instance_index` inputs of vertex entry
/// point `entry` into `u32` inputs at the locations after its last one
/// ([module docs](self)), as arguments or as members of an argument's
/// struct.
fn index_inputs(module: &mut Module, entry: &str) -> Result<Inputs, String> {
	let Module { types, entry_points, .. } = module;
	let Some(point) = entry_points
		.iter_mut()
		.find(|point| point.stage == ShaderStage::Vertex && point.name == entry)
	else {
		return Err(format!("no vertex entry point `{entry}`"));
	};
	let arguments = &mut point.function.arguments;
	// The first location no input takes.
	let mut next = 0;
	for argument in &*arguments {
		let members: Vec<Option<&Binding>> = match &types[argument.ty].inner {
			TypeInner::Struct { members, .. } if argument.binding.is_none() => members
				.iter()
				.map(|member| member.binding.as_ref())
				.collect(),
			_ => vec![argument.binding.as_ref()],
		};
		for binding in members.into_iter().flatten() {
			if let Binding::Location { location, .. } = binding {
				next = next.max(location + 1);
			}
		}
	}
	let mut inputs = Inputs::default();
	let mut place = |binding: &mut Option<Binding>| {
		let slot = match binding {
			Some(Binding::BuiltIn(BuiltIn::VertexIndex)) => &mut inputs.vertex,
			Some(Binding::BuiltIn(BuiltIn::InstanceIndex)) => &mut inputs.instance,
			_ => return,
		};
		let location = *slot.get_or_insert_with(|| {
			next += 1;
			next - 1
		});
		*binding = Some(Binding::Location {
			location,
			interpolation: None,
			sampling: None,
			blend_src: None,
			per_primitive: false,
		});
	};
	for argument in &mut *arguments {
		if argument.binding.is_some() {
			place(&mut argument.binding);
			continue;
		}
		let Type { name, inner: TypeInner::Struct { members, span } } = &types[argument.ty] else {
			continue;
		};
		let mut members = members.clone();
		let before = members.clone();
		for member in &mut members {
			place(&mut member.binding);
		}
		if members == before {
			continue;
		}
		let rewritten =
			Type { name: name.clone(), inner: TypeInner::Struct { members, span: *span } };
		if types.get(&rewritten).is_some() {
			return Err(format!("`{entry}`: its input struct exists with locations already"));
		}
		types.replace(argument.ty, rewritten);
	}
	Ok(inputs)
}

/// The heap naga reads each sampler type from.
const HEAPS: [(&str, &str); 2] =
	[("SamplerState", "nagaSamplerHeap"), ("SamplerComparisonState", "nagaComparisonSamplerHeap")];

/// The HLSL naga wrote with samplers in registers of their own: naga 30
/// declares both Direct3D 12 sampler heaps and an index buffer per group,
/// and initializes each sampler from them,
///
/// ```hlsl
/// SamplerState nagaSamplerHeap[2048]: register(s0, space0);
/// SamplerComparisonState nagaComparisonSamplerHeap[2048]: register(s0, space1);
/// StructuredBuffer<uint> nagaGroup1SamplerIndexArray : register(t0, space0);
/// static const SamplerState s = nagaSamplerHeap[nagaGroup1SamplerIndexArray[4]];
/// ```
///
/// where the index (4) is the sampler's register ([`Registers::options`]).
/// The heaps and index buffers go, and the sampler becomes
/// `SamplerState s : register(s4);`.
///
/// # Errors
/// A message when a heap or index buffer is still used afterwards (binding
/// arrays of samplers index them in expressions).
pub fn bind_samplers(source: &str) -> Result<String, String> {
	const INDEX_BUFFER: &str = "StructuredBuffer<uint> ";
	let mut out = String::with_capacity(source.len());
	let mut index_buffers = Vec::new();
	'lines: for line in source.split_inclusive('\n') {
		let text = line.trim_end();
		if let Some((name, _)) = text
			.strip_prefix(INDEX_BUFFER)
			.and_then(|rest| rest.split_once(" : register("))
			&& name.contains("SamplerIndexArray")
		{
			index_buffers.push(name);
			continue;
		}
		for (ty, heap) in HEAPS {
			if text
				.strip_prefix(ty)
				.and_then(|rest| rest.strip_prefix(' '))
				.and_then(|rest| rest.strip_prefix(heap))
				.is_some_and(|rest| rest.starts_with('['))
			{
				continue 'lines;
			}
		}
		if let Some(global) = text.strip_prefix("static const ") {
			for (ty, heap) in HEAPS {
				let Some((name, read)) = global
					.strip_prefix(ty)
					.and_then(|rest| rest.strip_prefix(' '))
					.and_then(|rest| rest.split_once(" = "))
				else {
					continue;
				};
				let Some(register) = read
					.strip_prefix(heap)
					.and_then(|rest| rest.strip_prefix('['))
					.and_then(|rest| rest.strip_suffix("]];"))
					.and_then(|rest| rest.rsplit_once('['))
					.map(|(_, register)| register)
					.filter(|register| {
						!register.is_empty() && register.bytes().all(|byte| byte.is_ascii_digit())
					})
				else {
					continue;
				};
				out.push_str(ty);
				out.push(' ');
				out.push_str(name);
				out.push_str(" : register(s");
				out.push_str(register);
				out.push_str(");\n");
				continue 'lines;
			}
		}
		out.push_str(line);
	}
	let leftover = HEAPS
		.iter()
		.map(|&(_, heap)| heap)
		.chain(index_buffers)
		.find(|name| out.contains(name));
	match leftover {
		Some(name) => Err(format!("HLSL: {name} is used beyond sampler declarations")),
		None => Ok(out),
	}
}

#[cfg(test)]
mod tests {
	use naga::{
		ShaderStage,
		front::wgsl,
		valid::{Capabilities, ValidationFlags, Validator},
	};

	use super::{Class, Registers, bind_samplers, translate};

	#[test]
	fn groups_take_the_next_registers_of_each_class() {
		let registers = Registers::new(&[
			vec![(0, Class::Constant), (1, Class::Resource), (2, Class::Resource)],
			vec![(0, Class::Resource), (1, Class::Sampler), (5, Class::Constant)],
		])
		.unwrap();
		assert_eq!(registers.bases, [[0, 0, 0], [1, 2, 0]]);
		assert_eq!(registers.entries[1], [
			(0, Class::Resource, 2),
			(1, Class::Sampler, 0),
			(5, Class::Constant, 1)
		]);
		// Relative to the group's bases: the same in any layout.
		let locals: Vec<_> = registers.locals(1).collect();
		assert_eq!(locals, [(Class::Resource, 0), (Class::Sampler, 0), (Class::Constant, 0)]);
	}

	#[test]
	fn a_layout_past_a_register_file_is_an_error() {
		let constants: Vec<_> = (0..15).map(|binding| (binding, Class::Constant)).collect();
		assert!(Registers::new(&[constants]).is_err());
		let samplers: Vec<_> = (0..16).map(|binding| (binding, Class::Sampler)).collect();
		assert!(Registers::new(&[samplers]).is_ok());
	}

	#[test]
	fn samplers_leave_the_heap_for_their_registers() {
		let naga = "SamplerState nagaSamplerHeap[2048]: register(s0, space0);
SamplerComparisonState nagaComparisonSamplerHeap[2048]: register(s0, space1);
StructuredBuffer<uint> nagaGroup1SamplerIndexArray : register(t0, space0);
static const SamplerState samp = nagaSamplerHeap[nagaGroup1SamplerIndexArray[4]];
Texture2D<float4> tex : register(t3);
";
		assert_eq!(
			bind_samplers(naga).unwrap(),
			"SamplerState samp : register(s4);\nTexture2D<float4> tex : register(t3);\n"
		);
		let indexed = "SamplerState nagaSamplerHeap[2048]: register(s0, space0);
float4 f(uint i) { return nagaSamplerHeap[i]; }
";
		assert!(bind_samplers(indexed).is_err());
	}

	const SOURCE: &str = "
		struct In { @builtin(instance_index) i: u32, @location(0) p: vec2f }
		@group(0) @binding(0) var<storage, read> data: array<vec4f>;
		@group(0) @binding(1) var tex: texture_2d<f32>;
		@group(0) @binding(2) var samp: sampler;
		@vertex fn vs(@builtin(vertex_index) v: u32, input: In) -> @builtin(position) vec4f {
			return data[input.i] + vec4f(input.p, f32(v), 1.0);
		}
		@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
			return textureSample(tex, samp, p.xy);
		}
	";

	#[test]
	fn index_builtins_become_inputs_after_the_last_location() {
		let module = wgsl::parse_str(SOURCE).unwrap();
		let info = Validator::new(ValidationFlags::all(), Capabilities::default())
			.validate(&module)
			.unwrap();
		let registers =
			Registers::new(&[vec![(0, Class::Resource), (1, Class::Resource), (2, Class::Sampler)]])
				.unwrap();
		let options = registers.options();
		let vs =
			translate(&module, &info, ShaderStage::Vertex, "vs", Some((&module, "fs")), &options)
				.unwrap();
		assert_eq!((vs.vertex_index, vs.instance_index), (Some(1), Some(2)));
		assert!(vs.source.contains(": LOC1") && vs.source.contains(": LOC2"));
		assert!(!vs.source.contains("SV_VertexID") && !vs.source.contains("SV_InstanceID"));
		let fs = translate(&module, &info, ShaderStage::Fragment, "fs", None, &options).unwrap();
		assert!(fs.source.contains("register(s0)") && fs.source.contains("register(t1)"));
		assert!(!fs.source.contains("nagaSamplerHeap"));
		assert_eq!(fs.vertex_index, None);
	}
}
