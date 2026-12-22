//! Shaders, layouts and pipelines: WGSL through naga's HLSL writer
//! ([`hlsl`](super::hlsl)) and FXC ([`fxc`](super::fxc)), and the fixed
//! function state of a draw. A pipeline's vertex and pixel stages compile at
//! once, and a batch ([`prefetch`]) compiles every stage it needs before
//! building any of its pipelines.

use std::sync::{Arc, OnceLock};

use naga::{Module, ShaderStage, back::hlsl::Options};
use parking_lot::Mutex;
use aiden_hash::HashMap;
use aiden_thread::Qos;
use windows::{
	Win32::Graphics::{
		Direct3D::{
			D3D_PRIMITIVE_TOPOLOGY, D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
			D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
		},
		Direct3D11::{
			D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_DEST_ALPHA, D3D11_BLEND_DEST_COLOR,
			D3D11_BLEND_INV_DEST_ALPHA, D3D11_BLEND_INV_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA,
			D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA,
			D3D11_BLEND_ZERO, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_ALWAYS,
			D3D11_COMPARISON_LESS, D3D11_CULL_BACK, D3D11_CULL_FRONT, D3D11_CULL_MODE,
			D3D11_CULL_NONE, D3D11_DEPTH_AIDEN_DESC, D3D11_DEPTH_STENCILOP_DESC,
			D3D11_DEPTH_WRITE_MASK_ALL, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID,
			D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA, D3D11_INPUT_PER_VERTEX_DATA,
			D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_AIDEN_OP_KEEP,
			ID3D11BlendState, ID3D11ClassLinkage, ID3D11DepthStencilState, ID3D11InputLayout,
			ID3D11PixelShader, ID3D11RasterizerState, ID3D11VertexShader,
		},
		Dxgi::Common::{
			DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_UINT,
			DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32_SINT, DXGI_FORMAT_R32G32B32_FLOAT,
			DXGI_FORMAT_R32G32B32A32_FLOAT,
		},
	},
	core::s,
};

use super::{
	Direct3D11,
	device::Shared,
	fxc,
	hlsl::{self, Class, Hlsl, Registers},
	resources::label,
};
use crate::gpu::{
	shader::Wgsl,
	types::{
		Blend, Compare, Cull, Entry, EntryKind, Error, Factor, LayoutDesc, MAX_VERTEX_BUFFERS,
		PipelineDesc, Step, Topology, VertexFormat,
	},
};

/// The vertex slot of the buffer of 0, 1, 2, … read per vertex
/// (`vertex_index`); the next slot reads it per instance
/// (`instance_index`). Both follow the renderer's own slots.
pub(super) const IOTA_SLOT: u32 = MAX_VERTEX_BUFFERS as u32;

/// A WGSL module, translated as pipelines use it. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Shader(pub(super) Arc<ShaderInner>);

/// Cache key for a translated fragment stage.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FragmentKey {
	layout:    u64,
	entry:     String,
	constants: Vec<(String, u64)>,
}

/// Cache key for a translated vertex stage (which depends on the fragment
/// interface it feeds).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct VertexKey {
	layout:    u64,
	vertex:    String,
	fragment:  String,
	constants: Vec<(String, u64)>,
}

/// A stage translated to HLSL, and its DXBC once FXC's output is in, so
/// later pipelines of it skip FXC's cache.
#[derive(Debug)]
struct Stage {
	hlsl: Hlsl,
	/// The DXBC, set by the first compile that succeeds.
	code: OnceLock<Arc<[u8]>>,
}

impl Stage {
	/// A stage of `hlsl`, not compiled yet.
	const fn new(hlsl: Hlsl) -> Self {
		Self { hlsl, code: OnceLock::new() }
	}

	/// The DXBC of this `kind` of stage, from FXC (or its caches) on the
	/// first call that succeeds.
	fn code(&self, kind: ShaderStage) -> Result<Arc<[u8]>, String> {
		if let Some(code) = self.code.get() {
			return Ok(Arc::clone(code));
		}
		let code = fxc::bytecode(&self.hlsl, hlsl::profile(kind))?;
		Ok(Arc::clone(self.code.get_or_init(|| code)))
	}
}

/// A translated fragment stage, with naga's module of it whose interface
/// the vertex stage's translation reads.
#[derive(Debug)]
struct Fragment {
	module: Module,
	stage:  Stage,
}

/// Normalizes pipeline override constants for deterministic cache keys.
fn normalize_constants(constants: &[(&str, f64)]) -> Vec<(String, u64)> {
	constants
		.iter()
		.map(|&(name, value)| {
			let bits = if value == 0.0 {
				0.0_f64.to_bits()
			} else {
				value.to_bits()
			};
			(name.to_owned(), bits)
		})
		.collect()
}

/// What a [`Shader`] holds.
#[derive(Debug)]
pub(super) struct ShaderInner {
	pub label: String,
	pub wgsl:  Wgsl,
	/// Single-flight cache of translated fragment stages.
	fragments: Mutex<HashMap<FragmentKey, fxc::Flight<Arc<Fragment>>>>,
	/// Single-flight cache of translated vertex stages.
	vertices:  Mutex<HashMap<VertexKey, fxc::Flight<Arc<Stage>>>>,
}

impl ShaderInner {
	/// Translates a fragment stage once per `(layout_hash, entry, constants)`
	/// across concurrent pipeline builds.
	fn fragment_stage(
		&self,
		layout_hash: u64,
		options: &Options,
		entry: &str,
		constants: &[(&str, f64)],
		norm_constants: &[(String, u64)],
	) -> Result<Arc<Fragment>, Error> {
		let key = FragmentKey {
			layout:    layout_hash,
			entry:     entry.to_owned(),
			constants: norm_constants.to_vec(),
		};
		fxc::single_flight(&self.fragments, key, || {
			let (module, info) = self
				.wgsl
				.stage(ShaderStage::Fragment, entry, constants)
				.map_err(|e| e.to_string())?;
			let ps = hlsl::translate(&module, &info, ShaderStage::Fragment, entry, None, options)
				.map_err(|e| format!("shader {} `{entry}`: {e}", self.label))?;
			Ok(Arc::new(Fragment { module: module.into_owned(), stage: Stage::new(ps) }))
		})
		.map_err(Error::Gpu)
	}

	/// Translates a vertex stage once per
	/// `(layout_hash, vertex, fragment, constants)` across concurrent pipeline
	/// builds.
	fn vertex_stage(
		&self,
		layout_hash: u64,
		options: &Options,
		vertex: &str,
		fragment_entry: &str,
		fragment_module: &Module,
		norm_constants: &[(String, u64)],
	) -> Result<Arc<Stage>, Error> {
		let key = VertexKey {
			layout:    layout_hash,
			vertex:    vertex.to_owned(),
			fragment:  fragment_entry.to_owned(),
			constants: norm_constants.to_vec(),
		};
		fxc::single_flight(&self.vertices, key, || {
			let (module, info) = self
				.wgsl
				.stage(ShaderStage::Vertex, vertex, &[])
				.map_err(|e| e.to_string())?;
			let hlsl = hlsl::translate(
				&module,
				&info,
				ShaderStage::Vertex,
				vertex,
				Some((fragment_module, fragment_entry)),
				options,
			)
			.map_err(|e| format!("shader {} `{vertex}`: {e}", self.label))?;
			Ok(Arc::new(Stage::new(hlsl)))
		})
		.map_err(Error::Gpu)
	}
}

/// A module of `source`, parsed and validated.
pub(super) fn shader(label: &str, source: &str) -> Result<Shader, Error> {
	let wgsl = Wgsl::parse(label, source)?;
	Ok(Shader(Arc::new(ShaderInner {
		label: label.to_owned(),
		wgsl,
		fragments: Mutex::new(HashMap::default()),
		vertices: Mutex::new(HashMap::default()),
	})))
}

/// The bindings of pipelines: their registers. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Layout(pub(super) Arc<LayoutInner>);

/// What a [`Layout`] holds.
#[derive(Debug)]
pub(super) struct LayoutInner {
	pub registers: Registers,
	/// Stable fingerprint of `registers.entries` for stage translation caching.
	pub hash:      u64,
	/// naga's options for its pipelines' stages.
	pub options:   Options,
	/// Each group's entries.
	pub groups:    Vec<Vec<Entry>>,
}

/// The register file `kind` binds in.
const fn class(kind: EntryKind) -> Class {
	match kind {
		EntryKind::Uniform { .. } => Class::Constant,
		EntryKind::Storage | EntryKind::Texture { .. } => Class::Resource,
		EntryKind::Sampler => Class::Sampler,
	}
}

/// A layout of `desc`.
pub(super) fn layout(desc: &LayoutDesc<'_>) -> Result<Layout, Error> {
	let groups: Vec<Vec<Entry>> = desc.groups.iter().map(|group| group.to_vec()).collect();
	let classes: Vec<Vec<(u32, Class)>> = groups
		.iter()
		.map(|group| {
			group
				.iter()
				.map(|entry| (entry.binding, class(entry.kind)))
				.collect()
		})
		.collect();
	let registers = Registers::new(&classes)
		.map_err(|e| Error::Gpu(aiden_i18n::tr!("error.layout_2", detail = desc.label, e = e)))?;
	let hash = aiden_hash::hash(&registers.entries);
	let options = registers.options();
	Ok(Layout(Arc::new(LayoutInner { registers, hash, options, groups })))
}

/// A render pipeline. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Pipeline(pub(super) Arc<PipelineInner>);

/// What a [`Pipeline`] holds.
#[derive(Debug)]
pub(super) struct PipelineInner {
	pub vertex:         ID3D11VertexShader,
	pub pixel:          ID3D11PixelShader,
	/// `None` when the vertex stage has no inputs.
	pub input:          Option<ID3D11InputLayout>,
	pub topology:       D3D_PRIMITIVE_TOPOLOGY,
	pub rasterizer:     ID3D11RasterizerState,
	pub blend:          ID3D11BlendState,
	pub depth:          ID3D11DepthStencilState,
	pub layout:         Layout,
	/// Bytes per element of each vertex slot.
	pub strides:        [u32; MAX_VERTEX_BUFFERS],
	/// The vertex stage reads `vertex_index`.
	pub vertex_index:   bool,
	/// The vertex stage reads `instance_index`.
	pub instance_index: bool,
}

/// Both stages of a pipeline, compiled.
struct Stages {
	/// The vertex stage, whose HLSL tells which index inputs it reads.
	vs:      Arc<Stage>,
	/// The vertex stage's DXBC.
	vs_code: Arc<[u8]>,
	/// The pixel stage's DXBC.
	ps_code: Arc<[u8]>,
}

/// A stage's DXBC, or FXC's error, while both stages of a pipeline compile.
type Slot = Option<Result<Arc<[u8]>, String>>;

/// Both stages of `desc`, cached per shader, layout, entry points, and
/// override constants so shared shaders translate and compile once. When
/// neither stage is compiled yet, they compile at once: the vertex stage on
/// the caller, the pixel stage on an idle Interactive thread.
fn stages(desc: &PipelineDesc<'_, Direct3D11>) -> Result<Stages, Error> {
	let shader = &desc.shader.0;
	let layout = &desc.layout.0;
	let norm_constants = normalize_constants(desc.constants);
	let ps = shader.fragment_stage(
		layout.hash,
		&layout.options,
		desc.fragment,
		desc.constants,
		&norm_constants,
	)?;
	let vs = shader.vertex_stage(
		layout.hash,
		&layout.options,
		desc.vertex,
		desc.fragment,
		&ps.module,
		&norm_constants,
	)?;
	let (mut vs_code, mut ps_code): (Slot, Slot) = (None, None);
	let both_cold = vs.code.get().is_none() && ps.stage.code.get().is_none();
	let jobs =
		[(&*vs, ShaderStage::Vertex, &mut vs_code), (&ps.stage, ShaderStage::Fragment, &mut ps_code)];
	let compile = |(stage, kind, slot): (&Stage, ShaderStage, &mut Slot)| {
		*slot = Some(stage.code(kind));
	};
	if both_cold {
		aiden_thread::fan_out(Qos::Interactive, jobs, compile);
	} else {
		jobs.into_iter().for_each(compile);
	}
	let failed =
		|entry: &str, e: String| Error::Gpu(format!("shader {} `{entry}`: {e}", shader.label));
	// The pixel stage's error comes first, as it did when it compiled first.
	let ps_code = ps_code
		.expect("both stages compiled")
		.map_err(|e| failed(desc.fragment, e))?;
	let vs_code = vs_code
		.expect("both stages compiled")
		.map_err(|e| failed(desc.vertex, e))?;
	Ok(Stages { vs, vs_code, ps_code })
}

/// Compiles both stages of `desc` at once ahead of its build, so a batch's
/// compiles all run before any of its pipelines waits on one. Errors are
/// left for [`pipeline`] to report: a failed compile is not kept, so it
/// compiles again there.
pub(super) fn prefetch(desc: &PipelineDesc<'_, Direct3D11>) {
	let _ = stages(desc);
}

/// The format of a vertex attribute.
const fn vertex_format(format: VertexFormat) -> DXGI_FORMAT {
	match format {
		VertexFormat::F32 => DXGI_FORMAT_R32_FLOAT,
		VertexFormat::F32x2 => DXGI_FORMAT_R32G32_FLOAT,
		VertexFormat::F32x3 => DXGI_FORMAT_R32G32B32_FLOAT,
		VertexFormat::F32x4 => DXGI_FORMAT_R32G32B32A32_FLOAT,
		VertexFormat::Unorm8x4 => DXGI_FORMAT_R8G8B8A8_UNORM,
		VertexFormat::U32 => DXGI_FORMAT_R32_UINT,
		VertexFormat::I32x2 => DXGI_FORMAT_R32G32_SINT,
	}
}

/// The input elements of `desc`'s vertex slots, then the index inputs
/// `vs` reads from the buffer of 0, 1, 2, … ([`IOTA_SLOT`]).
fn input_elements(desc: &PipelineDesc<'_, Direct3D11>, vs: &Hlsl) -> Vec<D3D11_INPUT_ELEMENT_DESC> {
	let element = |location, format, slot, instance: bool, offset| D3D11_INPUT_ELEMENT_DESC {
		// naga's semantic for `@location(n)` vertex inputs: `LOC<n>`.
		SemanticName:         s!("LOC"),
		SemanticIndex:        location,
		Format:               format,
		InputSlot:            slot,
		AlignedByteOffset:    offset,
		InputSlotClass:       if instance {
			D3D11_INPUT_PER_INSTANCE_DATA
		} else {
			D3D11_INPUT_PER_VERTEX_DATA
		},
		InstanceDataStepRate: u32::from(instance),
	};
	let mut elements = Vec::new();
	for (slot, buffer) in desc.buffers.iter().enumerate() {
		for attribute in buffer.attributes {
			elements.push(element(
				attribute.location,
				vertex_format(attribute.format),
				slot as u32,
				buffer.step == Step::Instance,
				attribute.offset,
			));
		}
	}
	if let Some(location) = vs.vertex_index {
		elements.push(element(location, DXGI_FORMAT_R32_UINT, IOTA_SLOT, false, 0));
	}
	if let Some(location) = vs.instance_index {
		elements.push(element(location, DXGI_FORMAT_R32_UINT, IOTA_SLOT + 1, true, 0));
	}
	elements
}

/// The factor of `factor` for the color channels, or for alpha, which
/// Direct3D reads `*_ALPHA` factors for.
const fn factor(factor: Factor, alpha: bool) -> D3D11_BLEND {
	match factor {
		Factor::Zero => D3D11_BLEND_ZERO,
		Factor::One => D3D11_BLEND_ONE,
		Factor::SrcAlpha => D3D11_BLEND_SRC_ALPHA,
		Factor::OneMinusSrcAlpha => D3D11_BLEND_INV_SRC_ALPHA,
		Factor::OneMinusSrc if alpha => D3D11_BLEND_INV_SRC_ALPHA,
		Factor::OneMinusSrc => D3D11_BLEND_INV_SRC_COLOR,
		Factor::Dst if alpha => D3D11_BLEND_DEST_ALPHA,
		Factor::Dst => D3D11_BLEND_DEST_COLOR,
		Factor::OneMinusDst if alpha => D3D11_BLEND_INV_DEST_ALPHA,
		Factor::OneMinusDst => D3D11_BLEND_INV_DEST_COLOR,
		Factor::OneMinusDstAlpha => D3D11_BLEND_INV_DEST_ALPHA,
	}
}

/// The blend state of `blend` (`None`: replace) for the one color target.
fn blend_desc(blend: Option<Blend>, alpha_to_coverage: bool) -> D3D11_BLEND_DESC {
	let mut desc = D3D11_BLEND_DESC {
		AlphaToCoverageEnable:  alpha_to_coverage.into(),
		IndependentBlendEnable: false.into(),
		RenderTarget:           [D3D11_RENDER_TARGET_BLEND_DESC::default(); 8],
	};
	let enable = blend.is_some();
	let blend = blend.unwrap_or(Blend::both([Factor::One, Factor::Zero]));
	desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
		BlendEnable:           enable.into(),
		SrcBlend:              factor(blend.color[0], false),
		DestBlend:             factor(blend.color[1], false),
		BlendOp:               D3D11_BLEND_OP_ADD,
		SrcBlendAlpha:         factor(blend.alpha[0], true),
		DestBlendAlpha:        factor(blend.alpha[1], true),
		BlendOpAlpha:          D3D11_BLEND_OP_ADD,
		RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
	};
	desc
}

/// The culling of `cull`.
const fn cull_mode(cull: Cull) -> D3D11_CULL_MODE {
	match cull {
		Cull::None => D3D11_CULL_NONE,
		Cull::Front => D3D11_CULL_FRONT,
		Cull::Back => D3D11_CULL_BACK,
	}
}

/// The topology of `topology`.
const fn topology(topology: Topology) -> D3D_PRIMITIVE_TOPOLOGY {
	match topology {
		Topology::Triangles => D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
		Topology::TriangleStrip => D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
		Topology::Lines => D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
	}
}

/// The fixed-function states of `desc`: rasterizer (counterclockwise front
/// faces, scissored, depth clipped), blend and depth.
fn states(
	shared: &Shared,
	desc: &PipelineDesc<'_, Direct3D11>,
) -> Result<(ID3D11RasterizerState, ID3D11BlendState, ID3D11DepthStencilState), Error> {
	let what = format!("pipeline {}", desc.label);
	let rasterizer_desc = D3D11_RASTERIZER_DESC {
		FillMode:              D3D11_FILL_SOLID,
		CullMode:              cull_mode(desc.cull),
		FrontCounterClockwise: true.into(),
		DepthBias:             0,
		DepthBiasClamp:        0.0,
		SlopeScaledDepthBias:  0.0,
		DepthClipEnable:       true.into(),
		ScissorEnable:         true.into(),
		MultisampleEnable:     (desc.samples > 1).into(),
		AntialiasedLineEnable: false.into(),
	};
	let keep = D3D11_DEPTH_STENCILOP_DESC {
		AidenFailOp:      D3D11_AIDEN_OP_KEEP,
		AidenDepthFailOp: D3D11_AIDEN_OP_KEEP,
		AidenPassOp:      D3D11_AIDEN_OP_KEEP,
		AidenFunc:        D3D11_COMPARISON_ALWAYS,
	};
	let depth_desc = D3D11_DEPTH_AIDEN_DESC {
		DepthEnable:      desc.depth.is_some().into(),
		DepthWriteMask:   if desc.depth.is_some_and(|depth| depth.write) {
			D3D11_DEPTH_WRITE_MASK_ALL
		} else {
			D3D11_DEPTH_WRITE_MASK_ZERO
		},
		DepthFunc:        match desc.depth {
			Some(depth) if depth.compare == Compare::Less => D3D11_COMPARISON_LESS,
			_ => D3D11_COMPARISON_ALWAYS,
		},
		AidenEnable:    false.into(),
		AidenReadMask:  0xff,
		AidenWriteMask: 0xff,
		FrontFace:        keep,
		BackFace:         keep,
	};
	let blend_desc = blend_desc(desc.blend, desc.alpha_to_coverage);
	let (mut rasterizer, mut blend, mut depth) = (None, None, None);
	// SAFETY: complete descriptions and valid out slots; the runtime hands
	// out one object per distinct description.
	let made = unsafe {
		shared
			.device
			.CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer))
			.and_then(|()| {
				shared
					.device
					.CreateBlendState(&blend_desc, Some(&mut blend))
			})
			.and_then(|()| {
				shared
					.device
					.CreateDepthStencilState(&depth_desc, Some(&mut depth))
			})
	};
	made.map_err(|e| shared.error(&what, &e))?;
	match (rasterizer, blend, depth) {
		(Some(rasterizer), Some(blend), Some(depth)) => Ok((rasterizer, blend, depth)),
		_ => Err(Error::Gpu(aiden_i18n::tr!("error.the_driver_made_no_state", what = what))),
	}
}

/// A pipeline of `desc`, compiled before it returns.
pub(super) fn pipeline(
	shared: &Shared,
	desc: &PipelineDesc<'_, Direct3D11>,
) -> Result<Pipeline, Error> {
	shared.live()?;
	let what = format!("pipeline {}", desc.label);
	let Stages { vs, vs_code, ps_code } = stages(desc)?;
	let (mut vertex, mut pixel, mut input) = (None, None, None);
	// SAFETY: FXC's bytecode for the vertex and pixel stages; no class
	// linkage.
	let made = unsafe {
		shared
			.device
			.CreateVertexShader(&vs_code, None::<&ID3D11ClassLinkage>, Some(&mut vertex))
			.and_then(|()| {
				shared
					.device
					.CreatePixelShader(&ps_code, None::<&ID3D11ClassLinkage>, Some(&mut pixel))
			})
	};
	made.map_err(|e| shared.error(&what, &e))?;
	let (Some(vertex), Some(pixel)) = (vertex, pixel) else {
		return Err(Error::Gpu(aiden_i18n::tr!("error.the_driver_made_no_shader", what = what)));
	};
	let elements = input_elements(desc, &vs.hlsl);
	let input = if elements.is_empty() {
		None
	} else {
		// SAFETY: the elements' semantic names are static strings; the
		// bytecode is the vertex stage's, whose signature they match.
		let result = unsafe {
			shared
				.device
				.CreateInputLayout(&elements, &vs_code, Some(&mut input))
		};
		Some(shared.made(&what, result, input)?)
	};
	let (rasterizer, blend, depth) = states(shared, desc)?;
	label(&vertex, desc.label);
	label(&pixel, desc.label);
	let mut strides = [0; MAX_VERTEX_BUFFERS];
	for (stride, buffer) in strides.iter_mut().zip(desc.buffers) {
		*stride = buffer.stride;
	}
	Ok(Pipeline(Arc::new(PipelineInner {
		vertex,
		pixel,
		input,
		topology: topology(desc.topology),
		rasterizer,
		blend,
		depth,
		layout: desc.layout.clone(),
		strides,
		vertex_index: vs.hlsl.vertex_index.is_some(),
		instance_index: vs.hlsl.instance_index.is_some(),
	})))
}

#[cfg(test)]
mod tests {
	use super::{blend_desc, factor};
	use crate::gpu::types::{Blend, Factor};

	#[test]
	fn destination_factors_read_alpha_for_the_alpha_channel() {
		assert_eq!(factor(Factor::Dst, false).0, 9); // D3D11_BLEND_DEST_COLOR
		assert_eq!(factor(Factor::Dst, true).0, 7); // D3D11_BLEND_DEST_ALPHA
		assert_eq!(factor(Factor::OneMinusDst, true).0, 8); // D3D11_BLEND_INV_DEST_ALPHA
		let over = blend_desc(Some(Blend::OVER), false).RenderTarget[0];
		assert_eq!((over.SrcBlend.0, over.DestBlend.0), (2, 6)); // ONE, INV_SRC_ALPHA
		// No blending replaces: one times the source, zero times the target.
		let replace = blend_desc(None, false).RenderTarget[0];
		assert_eq!((replace.SrcBlend.0, replace.DestBlend.0), (2, 1));
	}
}
