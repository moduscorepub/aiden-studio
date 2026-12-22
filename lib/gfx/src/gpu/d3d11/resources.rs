//! Textures, buffers, samplers and the bindings of a group.

use std::{
	ops::Range,
	sync::{Arc, atomic::AtomicU32},
};

use parking_lot::Mutex;
use windows::{
	Win32::Graphics::{
		Direct3D::{
			D3D_SRV_DIMENSION_BUFFEREX, D3D_SRV_DIMENSION_TEXTURE2D, D3D_SRV_DIMENSION_TEXTURE2DARRAY,
			D3D_SRV_DIMENSION_TEXTURE2DMS, WKPDID_D3DDebugObjectName,
		},
		Direct3D11::{
			D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_DEPTH_AIDEN, D3D11_BIND_INDEX_BUFFER,
			D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BOX,
			D3D11_BUFFER_DESC, D3D11_BUFFEREX_SRV, D3D11_BUFFEREX_SRV_FLAG_RAW,
			D3D11_COMPARISON_NEVER, D3D11_DEPTH_AIDEN_VIEW_DESC, D3D11_DEPTH_AIDEN_VIEW_DESC_0,
			D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_DSV_DIMENSION_TEXTURE2DMS, D3D11_FILTER,
			D3D11_FILTER_ANISOTROPIC, D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS, D3D11_SAMPLER_DESC,
			D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0,
			D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_ARRAY_SRV, D3D11_TEX2D_DSV, D3D11_TEX2D_SRV,
			D3D11_TEX2DMS_DSV, D3D11_TEX2DMS_SRV, D3D11_TEXTURE_ADDRESS_CLAMP,
			D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE, D3D11_TEXTURE_ADDRESS_WRAP,
			D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Buffer, ID3D11DepthStencilView,
			ID3D11DeviceChild, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
			ID3D11Texture2D,
		},
		Dxgi::Common::{
			DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R8_UNORM,
			DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_TYPELESS,
			DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
		},
	},
	core::Interface,
};

use super::{Direct3D11, device::Shared, hlsl::Class, pipeline::Layout, stream::Upload};
use crate::gpu::types::{
	Address, Bind, BufferDesc, BufferUses, EntryKind, Error, Filter, Format, SamplerDesc, Source,
	TextureDesc, UNIFORM_ALIGN, Uses,
};

/// Uniform bytes kept on the CPU: buffers retain them for writes, and
/// bindings use them on drivers without constant buffer offsetting.
pub(super) type Shadow = Arc<Mutex<Vec<u8>>>;

/// Most bytes a shader reads of one constant buffer binding.
pub(super) const MAX_WINDOW: u64 = 65536;

/// Names `object` for GPU debuggers, in debug builds.
pub(super) fn label<T: Interface>(object: &T, label: &str) {
	if !cfg!(debug_assertions) || label.is_empty() {
		return;
	}
	let Ok(child) = object.cast::<ID3D11DeviceChild>() else {
		return;
	};
	// SAFETY: the runtime copies `label.len()` bytes from the label.
	let _ = unsafe {
		child.SetPrivateData(
			&WKPDID_D3DDebugObjectName,
			label.len() as u32,
			Some(label.as_ptr().cast()),
		)
	};
}

/// The texel format of `format`.
pub(super) const fn dxgi_format(format: Format) -> DXGI_FORMAT {
	match format {
		Format::Rgba8 => DXGI_FORMAT_R8G8B8A8_UNORM,
		Format::Bgra8 => DXGI_FORMAT_B8G8R8A8_UNORM,
		Format::R8 => DXGI_FORMAT_R8_UNORM,
		Format::Rgba32F => DXGI_FORMAT_R32G32B32A32_FLOAT,
		Format::Depth32F => DXGI_FORMAT_D32_FLOAT,
	}
}

/// A texture and the views it is used through. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Texture(pub(super) Arc<TextureInner>);

/// What a [`Texture`] holds.
#[derive(Debug)]
pub(super) struct TextureInner {
	pub raw:      ID3D11Texture2D,
	/// Its color attachment view.
	pub rtv:      Option<ID3D11RenderTargetView>,
	/// Its depth attachment view.
	pub dsv:      Option<ID3D11DepthStencilView>,
	/// All of it, sampled.
	pub srv:      Option<ID3D11ShaderResourceView>,
	/// The format resolves and readback use.
	pub format:   DXGI_FORMAT,
	/// Bytes of a texel.
	pub texel:    u32,
	/// Width and height of mip 0.
	pub size:     [u32; 2],
	pub mips:     u32,
	/// Texel bytes a pending write pins, including every mip and layer.
	pub retained: u64,
}

impl Texture {
	/// The subresource of `mip` of layer `layer`.
	pub(super) fn subresource(&self, mip: u32, layer: u32) -> u32 {
		mip + layer * self.0.mips
	}

	/// A swapchain's back buffer, rendered into through `rtv`.
	pub(super) fn back_buffer(
		raw: ID3D11Texture2D,
		rtv: ID3D11RenderTargetView,
		format: Format,
		size: [u32; 2],
	) -> Self {
		Self(Arc::new(TextureInner {
			raw,
			rtv: Some(rtv),
			dsv: None,
			srv: None,
			format: dxgi_format(format),
			texel: format.texel_bytes(),
			size,
			mips: 1,
			retained: u64::from(size[0]) * u64::from(size[1]) * u64::from(format.texel_bytes()),
		}))
	}
}

/// A texture of `desc`.
pub(super) fn texture(shared: &Shared, desc: &TextureDesc<'_>) -> Result<Texture, Error> {
	shared.live()?;
	let what = || format!("texture {}", desc.label);
	let depth = desc.format.is_depth();
	let sampled = desc.uses.contains(Uses::SAMPLED);
	let target = desc.uses.contains(Uses::TARGET);
	let typed = dxgi_format(desc.format);
	let mut bind = 0;
	if target {
		let flag = if depth {
			D3D11_BIND_DEPTH_AIDEN
		} else {
			D3D11_BIND_RENDER_TARGET
		};
		bind |= flag.0 as u32;
	}
	if sampled {
		bind |= D3D11_BIND_SHADER_RESOURCE.0 as u32;
	}
	let layers = desc.layers.unwrap_or(1);
	let multisampled = desc.samples > 1;
	let raw_desc = D3D11_TEXTURE2D_DESC {
		Width:          desc.size[0],
		Height:         desc.size[1],
		MipLevels:      desc.mips,
		ArraySize:      layers,
		// A sampled depth texture is typeless, viewed as depth and as float.
		Format:         if depth && sampled {
			DXGI_FORMAT_R32_TYPELESS
		} else {
			typed
		},
		SampleDesc:     DXGI_SAMPLE_DESC { Count: desc.samples, Quality: 0 },
		Usage:          D3D11_USAGE_DEFAULT,
		BindFlags:      bind,
		CPUAccessFlags: 0,
		MiscFlags:      0,
	};
	let mut raw = None;
	// SAFETY: a complete description and a valid out slot; no initial data.
	let result = unsafe {
		shared
			.device
			.CreateTexture2D(&raw_desc, None, Some(&mut raw))
	};
	let raw = shared.made(&what(), result, raw)?;
	label(&raw, desc.label);
	let rtv = if target && !depth {
		let mut rtv = None;
		// SAFETY: a render target texture; the default view covers mip 0.
		let result = unsafe {
			shared
				.device
				.CreateRenderTargetView(&raw, None, Some(&mut rtv))
		};
		Some(shared.made(&what(), result, rtv)?)
	} else {
		None
	};
	let dsv = if target && depth {
		let view = D3D11_DEPTH_AIDEN_VIEW_DESC {
			Format:        DXGI_FORMAT_D32_FLOAT,
			ViewDimension: if multisampled {
				D3D11_DSV_DIMENSION_TEXTURE2DMS
			} else {
				D3D11_DSV_DIMENSION_TEXTURE2D
			},
			Flags:         0,
			Anonymous:     if multisampled {
				D3D11_DEPTH_AIDEN_VIEW_DESC_0 { Texture2DMS: D3D11_TEX2DMS_DSV::default() }
			} else {
				D3D11_DEPTH_AIDEN_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 } }
			},
		};
		let mut dsv = None;
		// SAFETY: a depth texture and a view of its mip 0.
		let result = unsafe {
			shared
				.device
				.CreateDepthStencilView(&raw, Some(&view), Some(&mut dsv))
		};
		Some(shared.made(&what(), result, dsv)?)
	} else {
		None
	};
	let srv = if sampled {
		let format = if depth { DXGI_FORMAT_R32_FLOAT } else { typed };
		let view = sampled_view(format, desc.layers, desc.mips, multisampled);
		let mut srv = None;
		// SAFETY: a sampled texture and a view of all of it.
		let result = unsafe {
			shared
				.device
				.CreateShaderResourceView(&raw, Some(&view), Some(&mut srv))
		};
		Some(shared.made(&what(), result, srv)?)
	} else {
		None
	};
	let texels: u64 = (0..desc.mips)
		.map(|mip| {
			let [width, height] = desc.size.map(|side| u64::from((side >> mip).max(1)));
			width * height
		})
		.sum();
	Ok(Texture(Arc::new(TextureInner {
		raw,
		rtv,
		dsv,
		srv,
		format: if depth { DXGI_FORMAT_R32_FLOAT } else { typed },
		texel: desc.format.texel_bytes(),
		size: desc.size,
		mips: desc.mips,
		retained: texels
			* u64::from(layers)
			* u64::from(desc.samples)
			* u64::from(desc.format.texel_bytes()),
	})))
}

/// The view of every mip and layer of a texture: an array when it has
/// `layers` (WGSL's `texture_2d_array`, even of one layer).
fn sampled_view(
	format: DXGI_FORMAT,
	layers: Option<u32>,
	mips: u32,
	multisampled: bool,
) -> D3D11_SHADER_RESOURCE_VIEW_DESC {
	let (dimension, anonymous) = match layers {
		Some(layers) => (D3D_SRV_DIMENSION_TEXTURE2DARRAY, D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
			Texture2DArray: D3D11_TEX2D_ARRAY_SRV {
				MostDetailedMip: 0,
				MipLevels:       mips,
				FirstArraySlice: 0,
				ArraySize:       layers,
			},
		}),
		None if multisampled => (D3D_SRV_DIMENSION_TEXTURE2DMS, D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
			Texture2DMS: D3D11_TEX2DMS_SRV::default(),
		}),
		None => (D3D_SRV_DIMENSION_TEXTURE2D, D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
			Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: mips },
		}),
	};
	D3D11_SHADER_RESOURCE_VIEW_DESC {
		Format:        format,
		ViewDimension: dimension,
		Anonymous:     anonymous,
	}
}

/// A buffer whose contents stay until written. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Buffer(pub(super) Arc<BufferInner>);

/// What a [`Buffer`] holds.
#[derive(Debug)]
pub(super) struct BufferInner {
	/// The buffer; `None` for a uniform buffer on a driver without constant
	/// buffer offsetting, which lives in `shadow` alone.
	pub raw:       Option<ID3D11Buffer>,
	/// A uniform buffer's contents.
	pub shadow:    Option<Shadow>,
	/// Its size as made.
	pub size:      u64,
	/// Bytes a pending write pins in the buffer and its shadow.
	pub retained:  u64,
	/// An index buffer's largest index so far: the most any write put in it
	/// (never less, so a bound for every range of it), for the buffer of
	/// 0, 1, 2, … that feeds `vertex_index`.
	pub max_index: Option<AtomicU32>,
}

/// The largest 32-bit index in `bytes`, the strip cut value (`u32::MAX`)
/// aside, which fetches no vertex.
pub(super) fn largest_index(bytes: &[u8]) -> u32 {
	bytes
		.as_chunks::<4>()
		.0
		.iter()
		.map(|index| u32::from_le_bytes(*index))
		.filter(|&index| index != u32::MAX)
		.max()
		.unwrap_or(0)
}

/// The bind and misc flags of a buffer bound as `uses`.
pub(super) fn buffer_flags(uses: BufferUses) -> (u32, u32) {
	let mut bind = 0;
	let mut misc = 0;
	for (flag, use_) in [
		(D3D11_BIND_VERTEX_BUFFER, BufferUses::VERTEX),
		(D3D11_BIND_INDEX_BUFFER, BufferUses::INDEX),
		(D3D11_BIND_CONSTANT_BUFFER, BufferUses::UNIFORM),
		(D3D11_BIND_SHADER_RESOURCE, BufferUses::STORAGE),
	] {
		if uses.contains(use_) {
			bind |= flag.0 as u32;
		}
	}
	if uses.contains(BufferUses::STORAGE) {
		misc |= D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32;
	}
	(bind, misc)
}

/// The bytes a buffer of `size` bytes bound as `uses` takes: constant
/// buffers in whole 256-byte windows, the others in 16 bytes (raw views
/// read 4 at a time).
pub(super) fn buffer_width(size: u64, uses: BufferUses) -> Result<u32, Error> {
	let align = if uses == BufferUses::UNIFORM {
		UNIFORM_ALIGN as u32
	} else {
		16
	};
	u32::try_from(size.max(1))
		.ok()
		.and_then(|size| size.checked_next_multiple_of(align))
		.ok_or_else(|| {
			Error::OutOfMemory(aiden_i18n::tr!("error.a_buffer_of_bytes", size = size.to_string()))
		})
}

/// A D3D box addressing the half-open byte range of a buffer.
pub(super) const fn buffer_region(start: u32, end: u32) -> D3D11_BOX {
	D3D11_BOX { left: start, top: 0, front: 0, right: end, bottom: 1, back: 1 }
}

/// The whole constants touched by `written`, including untouched bytes
/// at either end. The shadow is padded to a whole constant.
pub(super) const fn constant_range(written: Range<usize>) -> Range<usize> {
	let start = written.start / 16 * 16;
	let end = written.end.next_multiple_of(16);
	start..end
}

/// A reusable constant buffer for DISCARD uploads. Only the bytes to copy
/// into the real constant buffer need to be defined on each use.
pub(super) fn constant_upload<'a>(
	shared: &Shared,
	cached: &'a mut Option<(ID3D11Buffer, u32)>,
	needed: u32,
) -> Result<&'a ID3D11Buffer, Error> {
	if cached.as_ref().is_none_or(|(_, width)| *width < needed) {
		let width = needed.next_power_of_two().max(UNIFORM_ALIGN as u32);
		let desc = D3D11_BUFFER_DESC {
			ByteWidth:           width,
			Usage:               D3D11_USAGE_DEFAULT,
			BindFlags:           D3D11_BIND_CONSTANT_BUFFER.0 as u32,
			CPUAccessFlags:      0,
			MiscFlags:           0,
			StructureByteStride: 0,
		};
		let mut raw = None;
		// SAFETY: a complete description and a valid out slot. The contents
		// are not used until uploaded.
		let result = unsafe { shared.device.CreateBuffer(&desc, None, Some(&mut raw)) };
		let raw = shared.made("constant buffer upload", result, raw)?;
		*cached = Some((raw, width));
	}
	Ok(&cached.as_ref().expect("constant upload buffer").0)
}

/// A buffer of `desc` holding `contents`, else zeros.
pub(super) fn buffer(
	shared: &Shared,
	desc: &BufferDesc<'_>,
	contents: Option<&[u8]>,
) -> Result<Buffer, Error> {
	shared.live()?;
	let width = buffer_width(desc.size, desc.uses)?;
	let mut data = vec![0_u8; width as usize];
	if let Some(contents) = contents {
		let len = contents.len().min(data.len());
		data[..len].copy_from_slice(&contents[..len]);
	}
	let uniform = desc.uses == BufferUses::UNIFORM;
	let raw = if uniform && !shared.offsetting {
		None
	} else {
		let (bind, misc) = buffer_flags(desc.uses);
		let raw_desc = D3D11_BUFFER_DESC {
			ByteWidth:           width,
			Usage:               D3D11_USAGE_DEFAULT,
			BindFlags:           bind,
			CPUAccessFlags:      0,
			MiscFlags:           misc,
			StructureByteStride: 0,
		};
		let init = D3D11_SUBRESOURCE_DATA {
			pSysMem:          data.as_ptr().cast(),
			SysMemPitch:      0,
			SysMemSlicePitch: 0,
		};
		let mut raw = None;
		// SAFETY: `data` holds `width` bytes and outlives the call, which
		// copies them.
		let result = unsafe {
			shared
				.device
				.CreateBuffer(&raw_desc, Some(&init), Some(&mut raw))
		};
		let raw = shared.made(&format!("buffer {}", desc.label), result, raw)?;
		label(&raw, desc.label);
		Some(raw)
	};
	let shadow = uniform.then(|| Arc::new(Mutex::new(data)));
	let max_index = desc
		.uses
		.contains(BufferUses::INDEX)
		.then(|| AtomicU32::new(largest_index(contents.unwrap_or_default())));
	let retained = u64::from(width) * (u64::from(raw.is_some()) + u64::from(shadow.is_some()));
	Ok(Buffer(Arc::new(BufferInner { raw, shadow, size: desc.size, retained, max_index })))
}

/// A sampler. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Sampler(pub(super) Option<ID3D11SamplerState>);

/// The filter of `desc`: anisotropic where it asks for more than one tap
/// and filters linearly, else its point or linear filters
/// (`D3D11_ENCODE_BASIC_FILTER`).
pub(super) const fn filter(desc: &SamplerDesc<'_>) -> D3D11_FILTER {
	let texels = matches!(desc.filter, Filter::Linear) as i32;
	let mips = matches!(desc.mips, Filter::Linear) as i32;
	if desc.anisotropy > 1 && texels == 1 && mips == 1 {
		D3D11_FILTER_ANISOTROPIC
	} else {
		D3D11_FILTER((texels << 4) | (texels << 2) | mips)
	}
}

/// The addressing of `address`.
const fn address(address: Address) -> D3D11_TEXTURE_ADDRESS_MODE {
	match address {
		Address::Clamp => D3D11_TEXTURE_ADDRESS_CLAMP,
		Address::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
		Address::Mirror => D3D11_TEXTURE_ADDRESS_MIRROR,
	}
}

/// A sampler of `desc`.
pub(super) fn sampler(shared: &Shared, desc: &SamplerDesc<'_>) -> Result<Sampler, Error> {
	shared.live()?;
	let raw_desc = D3D11_SAMPLER_DESC {
		Filter:         filter(desc),
		AddressU:       address(desc.address[0]),
		AddressV:       address(desc.address[1]),
		AddressW:       D3D11_TEXTURE_ADDRESS_CLAMP,
		MipLODBias:     0.0,
		MaxAnisotropy:  u32::from(desc.anisotropy.clamp(1, 16)),
		ComparisonFunc: D3D11_COMPARISON_NEVER,
		BorderColor:    [0.0; 4],
		MinLOD:         0.0,
		// WebGPU's default `lodMaxClamp`.
		MaxLOD:         32.0,
	};
	let mut raw = None;
	// SAFETY: a complete description and a valid out slot.
	let result = unsafe { shared.device.CreateSamplerState(&raw_desc, Some(&mut raw)) };
	let raw = shared.made(&format!("sampler {}", desc.label), result, raw)?;
	label(&raw, desc.label);
	Ok(Sampler(Some(raw)))
}

/// A uniform block's window of a buffer or stream.
#[derive(Debug)]
pub(super) struct Window {
	/// The constant buffer, where the driver offsets into constant buffers.
	pub buffer:  Option<ID3D11Buffer>,
	/// The contents, where it does not.
	pub shadow:  Option<Shadow>,
	/// Bytes from the start, before any dynamic offset.
	pub offset:  u64,
	/// Bytes bound: the block's size in whole 256-byte windows.
	pub size:    u64,
	/// Each bind adds an offset of its own.
	pub dynamic: bool,
}

/// What one entry of a group binds.
#[derive(Debug)]
pub(super) enum Resource {
	/// A uniform block.
	Constant(Window),
	/// A texture or a storage array.
	View(Option<ID3D11ShaderResourceView>),
	/// A sampler.
	Sampler(Option<ID3D11SamplerState>),
}

/// One entry of [`Bindings`].
#[derive(Debug)]
pub(super) struct Bound {
	/// Its register file.
	pub class:    Class,
	/// Its register past the group's base register of the class.
	pub local:    u32,
	/// The vertex stage reads it.
	pub vertex:   bool,
	/// The fragment stage reads it.
	pub fragment: bool,
	pub resource: Resource,
	/// The stream it reads: binding it uploads the stream's last write.
	pub upload:   Option<Arc<Upload>>,
}

/// The resources of one group, in its entries' order. Cloning shares them.
#[derive(Clone, Debug)]
pub struct Bindings(pub(super) Arc<[Bound]>);

/// The buffer and in-memory contents a buffer binding reads, and the
/// stream it uploads.
fn parts(
	source: &Source<'_, Direct3D11>,
) -> (Option<ID3D11Buffer>, Option<Shadow>, Option<Arc<Upload>>) {
	match source {
		Source::Buffer(buffer) => (buffer.0.raw.clone(), buffer.0.shadow.clone(), None),
		Source::Stream(stream) => stream.parts(),
	}
}

/// The shader-resource descriptor for a raw buffer window.
pub(super) fn raw_view_desc(offset: u64, size: u64) -> D3D11_SHADER_RESOURCE_VIEW_DESC {
	D3D11_SHADER_RESOURCE_VIEW_DESC {
		Format:        DXGI_FORMAT_R32_TYPELESS,
		ViewDimension: D3D_SRV_DIMENSION_BUFFEREX,
		Anonymous:     D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
			BufferEx: D3D11_BUFFEREX_SRV {
				FirstElement: (offset / 4) as u32,
				NumElements:  size.div_ceil(4).max(1) as u32,
				Flags:        D3D11_BUFFEREX_SRV_FLAG_RAW.0 as u32,
			},
		},
	}
}

/// A raw view of `size` bytes of `buffer` from `offset`: a storage array.
fn raw_view(
	shared: &Shared,
	buffer: Option<ID3D11Buffer>,
	offset: u64,
	size: u64,
) -> Result<ID3D11ShaderResourceView, Error> {
	let buffer = buffer.ok_or_else(|| {
		Error::Gpu(aiden_i18n::tr!("error.a_storage_binding_of_a_uniform_buffer").into_owned())
	})?;
	let view = raw_view_desc(offset, size);
	let mut srv = None;
	// SAFETY: a buffer made with raw views allowed, viewed within its bytes
	// (the front keeps bindings inside their buffers, whose widths are whole
	// 16 bytes).
	let result = unsafe {
		shared
			.device
			.CreateShaderResourceView(&buffer, Some(&view), Some(&mut srv))
	};
	shared.made("storage binding", result, srv)
}

/// The resources of `layout`'s group `group`, one of `binds` per entry.
pub(super) fn bindings(
	shared: &Shared,
	layout: &Layout,
	group: u32,
	binds: &[Bind<'_, Direct3D11>],
) -> Result<Bindings, Error> {
	shared.live()?;
	let entries = layout.0.groups.get(group as usize).ok_or_else(|| {
		Error::Gpu(aiden_i18n::tr!("error.the_layout_has_no_group", group = group.to_string()))
	})?;
	let mut bound = Vec::with_capacity(binds.len());
	for ((entry, bind), (class, local)) in entries
		.iter()
		.zip(binds)
		.zip(layout.0.registers.locals(group as usize))
	{
		let mut upload = None;
		let resource = match (entry.kind, bind) {
			(EntryKind::Uniform { size: block, dynamic }, Bind::Buffer { source, offset, .. }) => {
				let (buffer, shadow, stream) = parts(source);
				upload = stream;
				Resource::Constant(Window {
					buffer,
					shadow,
					offset: *offset,
					size: block
						.next_multiple_of(UNIFORM_ALIGN)
						.clamp(UNIFORM_ALIGN, MAX_WINDOW),
					dynamic,
				})
			},
			(EntryKind::Storage, Bind::Buffer { source, offset, size }) => {
				let (buffer, _, stream) = parts(source);
				upload = stream;
				Resource::View(Some(raw_view(shared, buffer, *offset, *size)?))
			},
			(EntryKind::Texture { .. }, Bind::Texture(texture)) => {
				Resource::View(texture.0.srv.clone())
			},
			(EntryKind::Sampler, Bind::Sampler(sampler)) => Resource::Sampler(sampler.0.clone()),
			_ => {
				return Err(Error::Gpu(aiden_i18n::tr!(
					"error.group_a_resource_does_not_fit_its_entry",
					group = group.to_string()
				)));
			},
		};
		bound.push(Bound {
			class,
			local,
			vertex: entry.stages.vertex(),
			fragment: entry.stages.fragment(),
			resource,
			upload,
		});
	}
	Ok(Bindings(bound.into()))
}

#[cfg(test)]
mod tests {
	use super::{buffer_width, constant_range, filter, largest_index};
	use crate::gpu::types::{BufferUses, Filter, SamplerDesc};

	#[test]
	fn filters_encode_their_minification_magnification_and_mips() {
		let desc =
			|filter, mips, anisotropy| SamplerDesc { filter, mips, anisotropy, ..Default::default() };
		// D3D11_FILTER_MIN_MAG_MIP_POINT, _MIN_MAG_POINT_MIP_LINEAR,
		// _MIN_MAG_LINEAR_MIP_POINT, _MIN_MAG_MIP_LINEAR, _ANISOTROPIC.
		assert_eq!(filter(&desc(Filter::Nearest, Filter::Nearest, 1)).0, 0x00);
		assert_eq!(filter(&desc(Filter::Nearest, Filter::Linear, 1)).0, 0x01);
		assert_eq!(filter(&desc(Filter::Linear, Filter::Nearest, 1)).0, 0x14);
		assert_eq!(filter(&desc(Filter::Linear, Filter::Linear, 1)).0, 0x15);
		assert_eq!(filter(&desc(Filter::Linear, Filter::Linear, 16)).0, 0x55);
		// Anisotropy needs linear filtering throughout.
		assert_eq!(filter(&desc(Filter::Linear, Filter::Nearest, 16)).0, 0x14);
	}

	#[test]
	fn constant_buffers_take_whole_windows() {
		assert_eq!(buffer_width(1, BufferUses::UNIFORM), Ok(256));
		assert_eq!(buffer_width(257, BufferUses::UNIFORM), Ok(512));
		assert_eq!(buffer_width(20, BufferUses::STORAGE | BufferUses::VERTEX), Ok(32));
		assert!(buffer_width(u64::MAX, BufferUses::VERTEX).is_err());
		assert!(buffer_width(u64::from(u32::MAX), BufferUses::UNIFORM).is_err());
	}

	#[test]
	fn partial_writes_include_neighbors_and_constant_buffer_padding() {
		let mut shadow = [1; 256];
		shadow[12..20].fill(2);
		let range = constant_range(12..20);
		assert_eq!(range, 0..32);
		let mut expected = [1; 32];
		expected[12..20].fill(2);
		assert_eq!(&shadow[range], &expected);

		shadow[240..].fill(0);
		shadow[248..252].fill(3);
		let range = constant_range(248..252);
		assert_eq!(range, 240..256);
		let mut expected = [0; 16];
		expected[8..12].fill(3);
		assert_eq!(&shadow[range], &expected);
	}

	#[test]
	fn the_largest_index_skips_the_strip_cut() {
		let bytes: Vec<u8> = [3_u32, 70_000, u32::MAX, 9]
			.iter()
			.flat_map(|i| i.to_le_bytes())
			.collect();
		assert_eq!(largest_index(&bytes), 70_000);
		assert_eq!(largest_index(&[]), 0);
	}
}
