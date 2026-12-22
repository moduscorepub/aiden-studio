//! The contract's data in WebGPU's words.
//!
//! Enum strings, usage flags and the few rules the API sets on top: 4-byte
//! write sizes, anisotropy only under linear filtering, timestamps as a lap.

use super::sys::{buffer_usage, stage, texture_usage};
use crate::gpu::types::{
	Address, BufferUses, Compare, Cull, Factor, Filter, Format, Lap, Stages, Step, Topology, Uses,
	VertexFormat,
};

/// What a `queue.writeBuffer` size and every buffer size is a multiple of.
pub const WRITE_ALIGN: u64 = 4;

/// The largest `maxAnisotropy` WebGPU takes.
pub const MAX_ANISOTROPY: u16 = 16;

/// `GPUTextureFormat` of `format`.
pub const fn format(format: Format) -> &'static str {
	match format {
		Format::Rgba8 => "rgba8unorm",
		Format::Bgra8 => "bgra8unorm",
		Format::R8 => "r8unorm",
		Format::Rgba32F => "rgba32float",
		Format::Depth32F => "depth32float",
	}
}

/// The 8-bit canvas format named `name`, as `getPreferredCanvasFormat`
/// answers.
pub fn canvas_format(name: &str) -> Option<Format> {
	match name {
		"rgba8unorm" => Some(Format::Rgba8),
		"bgra8unorm" => Some(Format::Bgra8),
		_ => None,
	}
}

/// `GPUTextureUsage` of `uses`.
pub const fn texture_uses(uses: Uses) -> u32 {
	let mut flags = 0;
	if uses.contains(Uses::TARGET) || uses.contains(Uses::TRANSIENT) {
		flags |= texture_usage::RENDER_ATTACHMENT;
	}
	if uses.contains(Uses::SAMPLED) {
		flags |= texture_usage::TEXTURE_BINDING;
	}
	if uses.contains(Uses::COPY_SRC) {
		flags |= texture_usage::COPY_SRC;
	}
	if uses.contains(Uses::COPY_DST) {
		flags |= texture_usage::COPY_DST;
	}
	flags
}

/// `GPUBufferUsage` of `uses`, plus the copy destination every write
/// lands through.
pub const fn buffer_uses(uses: BufferUses) -> u32 {
	let mut flags = buffer_usage::COPY_DST;
	if uses.contains(BufferUses::VERTEX) {
		flags |= buffer_usage::VERTEX;
	}
	if uses.contains(BufferUses::INDEX) {
		flags |= buffer_usage::INDEX;
	}
	if uses.contains(BufferUses::UNIFORM) {
		flags |= buffer_usage::UNIFORM;
	}
	if uses.contains(BufferUses::STORAGE) {
		flags |= buffer_usage::STORAGE;
	}
	flags
}

/// `GPUShaderStage` flags of `stages`.
pub const fn stages(stages: Stages) -> u32 {
	match stages {
		Stages::Vertex => stage::VERTEX,
		Stages::Fragment => stage::FRAGMENT,
		Stages::Both => stage::VERTEX | stage::FRAGMENT,
	}
}

/// `GPUAddressMode` of `address`.
pub const fn address(address: Address) -> &'static str {
	match address {
		Address::Clamp => "clamp-to-edge",
		Address::Repeat => "repeat",
		Address::Mirror => "mirror-repeat",
	}
}

/// `GPUFilterMode` (and `GPUMipmapFilterMode`) of `filter`.
pub const fn filter(filter: Filter) -> &'static str {
	match filter {
		Filter::Nearest => "nearest",
		Filter::Linear => "linear",
	}
}

/// The `maxAnisotropy` a sampler asking for `wanted` taps gets: WebGPU
/// takes 1 to 16, and more than 1 only when every filter is linear.
pub fn anisotropy(wanted: u16, filter: Filter, mips: Filter) -> u16 {
	if filter == Filter::Linear && mips == Filter::Linear {
		wanted.clamp(1, MAX_ANISOTROPY)
	} else {
		1
	}
}

/// `GPUVertexFormat` of `format`.
pub const fn vertex_format(format: VertexFormat) -> &'static str {
	match format {
		VertexFormat::F32 => "float32",
		VertexFormat::F32x2 => "float32x2",
		VertexFormat::F32x3 => "float32x3",
		VertexFormat::F32x4 => "float32x4",
		VertexFormat::Unorm8x4 => "unorm8x4",
		VertexFormat::U32 => "uint32",
		VertexFormat::I32x2 => "sint32x2",
	}
}

/// `GPUVertexStepMode` of `step`.
pub const fn step(step: Step) -> &'static str {
	match step {
		Step::Vertex => "vertex",
		Step::Instance => "instance",
	}
}

/// `GPUPrimitiveTopology` of `topology`.
pub const fn topology(topology: Topology) -> &'static str {
	match topology {
		Topology::Triangles => "triangle-list",
		Topology::TriangleStrip => "triangle-strip",
		Topology::Lines => "line-list",
	}
}

/// `GPUCullMode` of `cull`.
pub const fn cull(cull: Cull) -> &'static str {
	match cull {
		Cull::None => "none",
		Cull::Front => "front",
		Cull::Back => "back",
	}
}

/// `GPUBlendFactor` of `factor`.
pub const fn factor(factor: Factor) -> &'static str {
	match factor {
		Factor::Zero => "zero",
		Factor::One => "one",
		Factor::SrcAlpha => "src-alpha",
		Factor::OneMinusSrcAlpha => "one-minus-src-alpha",
		Factor::Dst => "dst",
		Factor::OneMinusDst => "one-minus-dst",
		Factor::OneMinusSrc => "one-minus-src",
		Factor::OneMinusDstAlpha => "one-minus-dst-alpha",
	}
}

/// `GPUCompareFunction` of `compare`.
pub const fn compare(compare: Compare) -> &'static str {
	match compare {
		Compare::Less => "less",
		Compare::Always => "always",
	}
}

/// `len` rounded up to [`WRITE_ALIGN`]: what a buffer of `len` bytes is
/// allocated with, and what a write of `len` bytes copies.
pub const fn aligned(len: u64) -> u64 {
	len.next_multiple_of(WRITE_ALIGN)
}

/// PCI vendor id of the vendor `GPUAdapterInfo.vendor` names; 0 when it is
/// unknown or withheld.
pub fn vendor(name: &str) -> u32 {
	match name {
		"nvidia" => 0x10de,
		"amd" | "ati" => 0x1002,
		"intel" => 0x8086,
		"apple" => 0x106b,
		"qualcomm" => 0x5143,
		"arm" => 0x13b5,
		"imagination" | "img-tec" => 0x1010,
		"google" => 0x1ae0,
		"microsoft" => 0x1414,
		"vmware" => 0x15ad,
		"mesa" => 0x10005,
		_ => 0,
	}
}

/// The lap between the resolved timestamps `begin` and `end` (ns; 0: never
/// written).
pub const fn lap(begin: u64, end: u64) -> Lap {
	if begin == 0 || end <= begin {
		Lap::Lost
	} else {
		Lap::Done((end - begin) as f64 / 1e6)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn anisotropy_needs_every_filter_linear_and_stops_at_16() {
		assert_eq!(anisotropy(8, Filter::Linear, Filter::Linear), 8);
		assert_eq!(anisotropy(64, Filter::Linear, Filter::Linear), 16);
		assert_eq!(anisotropy(0, Filter::Linear, Filter::Linear), 1);
		assert_eq!(anisotropy(8, Filter::Linear, Filter::Nearest), 1);
		assert_eq!(anisotropy(8, Filter::Nearest, Filter::Linear), 1);
	}

	#[test]
	fn a_lap_needs_both_stamps_in_order() {
		assert_eq!(lap(1_000_000, 3_500_000), Lap::Done(2.5));
		assert_eq!(lap(0, 3_500_000), Lap::Lost);
		assert_eq!(lap(3_500_000, 0), Lap::Lost);
		assert_eq!(lap(3_500_000, 3_500_000), Lap::Lost);
		assert_eq!(lap(3_500_000, 1_000_000), Lap::Lost);
	}

	#[test]
	fn transient_targets_and_writes_get_their_flags() {
		assert_eq!(texture_uses(Uses::TRANSIENT), texture_usage::RENDER_ATTACHMENT);
		assert_eq!(
			texture_uses(Uses::SAMPLED | Uses::COPY_DST),
			texture_usage::TEXTURE_BINDING | texture_usage::COPY_DST
		);
		assert_eq!(buffer_uses(BufferUses::UNIFORM), buffer_usage::UNIFORM | buffer_usage::COPY_DST);
		assert_eq!(aligned(1), 4);
		assert_eq!(aligned(8), 8);
	}
}
