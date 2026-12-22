//! Textures, samplers, buffers and the bindings that group them.

use std::{ops::Range, ptr::NonNull, sync::Arc};

use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_metal::{
	MTLBuffer, MTLDevice, MTLOrigin, MTLRegion, MTLResource, MTLSamplerAddressMode,
	MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerMipFilter, MTLSamplerState, MTLSize,
	MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};

use super::{
	Metal, Obj,
	device::{Quiet, Shared, texel},
	stream::Current,
};
use crate::gpu::types::{
	Address, Bind, BufferDesc, Error, Filter, Format, SamplerDesc, Source, TextureDesc,
	TextureWrite, Uses,
};

/// A texture, which is also its own view. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Texture {
	raw:          Obj<ProtocolObject<dyn MTLTexture>>,
	format:       Format,
	/// Width and height of mip 0, layers and mips: what copies and writes
	/// are checked against.
	size:         [u32; 2],
	layers:       u32,
	mips:         u32,
	/// The device whose writes land in place (shared storage), if any.
	owner:        Option<Arc<Quiet>>,
	/// Shared storage the CPU can read directly with `getBytes:` once the
	/// GPU finished rendering into it (backdrop sense rows on Apple GPUs).
	cpu_readable: bool,
}

impl Texture {
	/// A texture of a drawable: one layer, one mip.
	pub(super) fn from_raw(raw: Obj<ProtocolObject<dyn MTLTexture>>, format: Format) -> Self {
		let size = [raw.width() as u32, raw.height() as u32];
		Self { raw, format, size, layers: 1, mips: 1, owner: None, cpu_readable: false }
	}

	/// Whether the `size` texels from `at` of mip `mip` lie inside it, in
	/// layers `layers`.
	pub(super) fn holds(&self, at: [u32; 2], size: [u32; 2], layers: Range<u32>, mip: u32) -> bool {
		let fits = |axis: usize| {
			let extent = (self.size[axis] >> mip.min(31)).max(1);
			at[axis]
				.checked_add(size[axis])
				.is_some_and(|end| end <= extent)
		};
		mip < self.mips && layers.end <= self.layers && fits(0) && fits(1)
	}

	/// The Metal texture.
	pub(super) fn raw(&self) -> &ProtocolObject<dyn MTLTexture> {
		&self.raw
	}

	/// Whether the CPU can write `to` of it ([`Self::replace`]) under
	/// `quiet`: shared storage of that device (another device's writes and
	/// GPU work it cannot see), and a row narrower than Metal's stride limit.
	pub(super) fn replaces(&self, to: &TextureWrite, quiet: &Arc<Quiet>) -> bool {
		to.size[0] < MAX_REPLACE_STRIDE && self.owner.as_ref().is_some_and(|o| Arc::ptr_eq(o, quiet))
	}

	/// Writes `texels`, rows `to.stride` bytes apart, into `to` with the
	/// CPU: a `to` it [`Self::replaces`] and no GPU work uses meanwhile,
	/// inside it, `texels` holding every row up to the last texel of the last
	/// (the front end checked both).
	pub(super) fn replace(&self, to: &TextureWrite, texels: &[u8]) {
		let [width, height] = to.size;
		let texel = self.format.texel_bytes() as usize;
		let row = width as usize * texel;
		let stride = to.stride as usize;
		let replace = |y: u32, rows: u32, bytes: &[u8], bytes_per_row: usize| {
			let region = MTLRegion {
				origin: MTLOrigin { x: to.at[0] as usize, y: (to.at[1] + y) as usize, z: 0 },
				size:   MTLSize { width: width as usize, height: rows as usize, depth: 1 },
			};
			// SAFETY: the region lies inside mip `to.mip` of layer `to.layer`
			// (the front end checked), `bytes` holds `rows` rows of
			// `bytes_per_row` bytes, at least a row and a multiple of the
			// texel size under Metal's limit, and the texture is shared,
			// unused by the GPU meanwhile.
			unsafe {
				self
					.raw
					.replaceRegion_mipmapLevel_slice_withBytes_bytesPerRow_bytesPerImage(
						region,
						to.mip as usize,
						to.layer as usize,
						NonNull::from(bytes).cast(),
						bytes_per_row,
						0,
					);
			}
		};
		let whole = whole_rows(stride, texel, texels.len(), height);
		if whole > 0 {
			replace(0, whole, &texels[..whole as usize * stride], stride);
		}
		for y in whole..height {
			let start = y as usize * stride;
			replace(y, 1, &texels[start..start + row], row);
		}
	}

	/// Whether the CPU can read texels straight out of shared storage without
	/// staging a blit command buffer ([`Self::read_direct`]).
	pub(super) const fn cpu_readable(&self) -> bool {
		self.cpu_readable
	}

	/// Reads `width`×`height` texels from (`x`, `y`) of mip 0 directly from
	/// shared storage after GPU work writing it has completed.
	pub(super) fn read_direct(&self, [x, y, width, height]: [u32; 4]) -> Vec<u8> {
		let row = width as usize * self.format.texel_bytes() as usize;
		let mut texels = vec![0u8; row * height as usize];
		let region = MTLRegion {
			origin: MTLOrigin { x: x as usize, y: y as usize, z: 0 },
			size:   MTLSize { width: width as usize, height: height as usize, depth: 1 },
		};
		// SAFETY: `self` has shared storage, GPU writes completed before this
		// call, `region` lies inside mip 0 (caller checked `holds`), and
		// `texels` holds `height` rows of `row` bytes.
		unsafe {
			self.raw.getBytes_bytesPerRow_fromRegion_mipmapLevel(
				NonNull::from(texels.as_mut_slice()).cast(),
				row,
				region,
				0,
			);
		}
		texels
	}

	/// Its texel format.
	pub(super) const fn format(&self) -> Format {
		self.format
	}

	/// Its address, which tells textures apart while they live.
	pub(super) fn addr(&self) -> usize {
		self.raw.addr()
	}
}

/// Texels a row stride of `replaceRegion` stays under (Apple: "less than
/// 32767 × pixel size").
const MAX_REPLACE_STRIDE: u32 = 32767;

/// How many of `height` rows `stride` bytes apart in `len` bytes of
/// `texel`-byte texels one `replaceRegion` writes, the rest going one at a
/// time. Metal takes strides of whole texels under its limit and may read
/// the last row's whole stride: the rows that many bytes cover, when the
/// stride is one it takes; none otherwise.
const fn whole_rows(stride: usize, texel: usize, len: usize, height: u32) -> u32 {
	if !stride.is_multiple_of(texel) || stride / texel >= MAX_REPLACE_STRIDE as usize {
		return 0;
	}
	let covered = len / stride;
	if covered < height as usize {
		covered as u32
	} else {
		height
	}
}

/// A sampler. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Sampler(Retained<ProtocolObject<dyn MTLSamplerState>>);

impl Sampler {
	/// The Metal sampler.
	pub(super) fn raw(&self) -> &ProtocolObject<dyn MTLSamplerState> {
		&self.0
	}
}

/// A buffer whose contents stay until written. Cloning shares it.
#[derive(Clone, Debug)]
pub struct Buffer {
	raw:   Obj<ProtocolObject<dyn MTLBuffer>>,
	/// The device whose writes land in place (shared storage), if any.
	owner: Option<Arc<Quiet>>,
}

impl Buffer {
	/// The Metal buffer.
	pub(super) fn raw(&self) -> &ProtocolObject<dyn MTLBuffer> {
		&self.raw
	}

	/// Whether the CPU can write it in place under `quiet`: shared storage
	/// of that device, whose writes and GPU work `quiet` counts.
	pub(super) fn in_place(&self, quiet: &Arc<Quiet>) -> bool {
		self.owner.as_ref().is_some_and(|o| Arc::ptr_eq(o, quiet))
	}
}

/// One resource of a group's bindings.
#[derive(Clone, Debug)]
pub(super) enum Bound {
	/// `size` bytes of a buffer from `offset`.
	Buffer { buffer: Buffer, offset: u64, size: u64 },
	/// `size` bytes from `offset` of the buffer a stream holds when bound.
	Stream { stream: Arc<Current>, offset: u64, size: u64 },
	/// A texture.
	Texture(Texture),
	/// A sampler.
	Sampler(Sampler),
}

impl Bound {
	/// The bytes a buffer binding spans: what a runtime-sized array in it
	/// counts its elements from.
	pub(super) const fn size(&self) -> u64 {
		match self {
			Self::Buffer { size, .. } | Self::Stream { size, .. } => *size,
			Self::Texture(_) | Self::Sampler(_) => 0,
		}
	}
}

/// The resources of one group, in its entries' order. Cloning shares them.
#[derive(Clone, Debug)]
pub struct Bindings(Arc<[Bound]>);

impl Bindings {
	/// The resources `binds` names.
	pub(super) fn new(binds: &[Bind<'_, Metal>]) -> Self {
		Self(
			binds
				.iter()
				.map(|bind| match bind {
					// A runtime-sized array counts its elements from the bound
					// size: never more than the buffer holds.
					Bind::Buffer { source: Source::Buffer(buffer), offset, size } => {
						let (offset, size) = within(buffer.raw().length() as u64, *offset, *size);
						Bound::Buffer { buffer: (*buffer).clone(), offset, size }
					},
					Bind::Buffer { source: Source::Stream(stream), offset, size } => {
						let (offset, size) = within(stream.size(), *offset, *size);
						Bound::Stream { stream: Arc::clone(stream.current()), offset, size }
					},
					Bind::Texture(texture) => Bound::Texture((*texture).clone()),
					Bind::Sampler(sampler) => Bound::Sampler((*sampler).clone()),
				})
				.collect(),
		)
	}

	/// Its resources, in the entries' order.
	pub(super) fn entries(&self) -> &[Bound] {
		&self.0
	}
}

/// `offset` and `size` limited to a buffer of `len` bytes.
const fn within(len: u64, offset: u64, size: u64) -> (u64, u64) {
	let offset = if offset < len { offset } else { len };
	let room = len - offset;
	(offset, if size < room { size } else { room })
}

/// A texture as `desc` describes it: private memory, or none for a
/// transient attachment where the GPU renders in tile memory.
pub(super) fn texture(shared: &Shared, desc: &TextureDesc<'_>) -> Result<Texture, Error> {
	let [width, height] = desc.size;
	let raw_desc = MTLTextureDescriptor::new();
	raw_desc.setTextureType(match (desc.layers, desc.samples > 1) {
		(Some(_), _) => MTLTextureType::Type2DArray,
		(None, true) => MTLTextureType::Type2DMultisample,
		(None, false) => MTLTextureType::Type2D,
	});
	raw_desc.setPixelFormat(texel(desc.format));
	// SAFETY: the front keeps sizes, layers, mips and samples within the
	// device's caps and above zero.
	unsafe {
		raw_desc.setWidth(width as usize);
		raw_desc.setHeight(height as usize);
		raw_desc.setArrayLength(desc.layers.unwrap_or(1) as usize);
		raw_desc.setMipmapLevelCount(desc.mips as usize);
		raw_desc.setSampleCount(desc.samples as usize);
	}
	let mut usage = MTLTextureUsage::Unknown;
	if desc.uses.contains(Uses::TARGET) {
		usage |= MTLTextureUsage::RenderTarget;
	}
	if desc.uses.contains(Uses::SAMPLED) {
		usage |= MTLTextureUsage::ShaderRead;
	}
	raw_desc.setUsage(usage);
	let memoryless = desc.uses.contains(Uses::TRANSIENT) && shared.memoryless;
	// Written by the CPU between frames (`Quiet::write`). Only a texture
	// never rendered into: a private target keeps the GPU's lossless
	// compression.
	let in_place = !memoryless
		&& shared.cpu_textures
		&& desc.uses.contains(Uses::COPY_DST)
		&& !desc.uses.contains(Uses::TARGET)
		&& desc.samples == 1
		&& !desc.format.is_depth();
	// Readback-only render targets (backdrop sense rows: `TARGET | COPY_SRC`,
	// never sampled or uploaded) stay tiny and never benefit from private
	// compression; on unified-memory Apple GPUs, shared storage lets
	// `read_texture` read them directly after the frame completes without
	// submitting a separate blit command buffer to the GPU.
	let cpu_readable = !memoryless
		&& shared.cpu_textures
		&& desc.uses == (Uses::TARGET | Uses::COPY_SRC)
		&& desc.samples == 1
		&& !desc.format.is_depth();
	raw_desc.setStorageMode(if memoryless {
		MTLStorageMode::Memoryless
	} else if in_place || cpu_readable {
		MTLStorageMode::Shared
	} else {
		MTLStorageMode::Private
	});
	let raw = shared
		.raw
		.newTextureWithDescriptor(&raw_desc)
		.ok_or_else(|| {
			Error::OutOfMemory(aiden_i18n::tr!(
				"error.texture_x",
				detail = desc.label.to_string(),
				width = width.to_string(),
				height = height.to_string(),
				detail_4 = format!("{:?}", desc.format)
			))
		})?;
	if let Some(label) = super::label(desc.label) {
		raw.setLabel(Some(&label));
	}
	Ok(Texture {
		raw: Obj(raw),
		format: desc.format,
		size: desc.size,
		layers: desc.layers.unwrap_or(1),
		mips: desc.mips,
		owner: in_place.then(|| Arc::clone(&shared.quiet)),
		cpu_readable,
	})
}

/// A sampled texture of `size` [`Format::Bgra8`] texels that are
/// `surface`'s, which it reads in place: Metal writes nothing to it here.
/// The surface's storage on Apple GPUs, which share memory with the CPU;
/// managed (synchronized by the system) on the others.
#[cfg(target_os = "macos")]
pub(super) fn iosurface_texture(
	shared: &Shared,
	label: &str,
	surface: &objc2_io_surface::IOSurfaceRef,
	size: [u32; 2],
) -> Result<Texture, Error> {
	let [width, height] = size;
	let bytes = surface.bytes_per_element();
	if bytes != 4 {
		return Err(Error::Gpu(aiden_i18n::tr!(
			"error.texture_an_iosurface_of_byte_texels",
			label = label.to_string(),
			bytes = bytes.to_string()
		)));
	}
	let raw_desc = MTLTextureDescriptor::new();
	raw_desc.setTextureType(MTLTextureType::Type2D);
	raw_desc.setPixelFormat(texel(Format::Bgra8));
	// SAFETY: the front keeps the size within the device's caps and above
	// zero.
	unsafe {
		raw_desc.setWidth(width as usize);
		raw_desc.setHeight(height as usize);
	}
	raw_desc.setUsage(MTLTextureUsage::ShaderRead);
	raw_desc.setStorageMode(if shared.memoryless {
		MTLStorageMode::Shared
	} else {
		MTLStorageMode::Managed
	});
	let raw = shared
		.raw
		.newTextureWithDescriptor_iosurface_plane(&raw_desc, surface, 0)
		.ok_or_else(|| {
			Error::Gpu(aiden_i18n::tr!(
				"error.texture_metal_made_none_of_a_x_iosurface",
				label = label.to_string(),
				width = width.to_string(),
				height = height.to_string()
			))
		})?;
	if let Some(label) = super::label(label) {
		raw.setLabel(Some(&label));
	}
	Ok(Texture {
		raw: Obj(raw),
		format: Format::Bgra8,
		size,
		layers: 1,
		mips: 1,
		owner: None,
		cpu_readable: false,
	})
}

/// A sampler as `desc` describes it.
pub(super) fn sampler(shared: &Shared, desc: &SamplerDesc<'_>) -> Result<Sampler, Error> {
	let address = |address| match address {
		Address::Clamp => MTLSamplerAddressMode::ClampToEdge,
		Address::Repeat => MTLSamplerAddressMode::Repeat,
		Address::Mirror => MTLSamplerAddressMode::MirrorRepeat,
	};
	let filter = match desc.filter {
		Filter::Nearest => MTLSamplerMinMagFilter::Nearest,
		Filter::Linear => MTLSamplerMinMagFilter::Linear,
	};
	let raw_desc = MTLSamplerDescriptor::new();
	raw_desc.setSAddressMode(address(desc.address[0]));
	raw_desc.setTAddressMode(address(desc.address[1]));
	raw_desc.setMinFilter(filter);
	raw_desc.setMagFilter(filter);
	raw_desc.setMipFilter(match desc.mips {
		Filter::Nearest => MTLSamplerMipFilter::Nearest,
		Filter::Linear => MTLSamplerMipFilter::Linear,
	});
	raw_desc.setMaxAnisotropy(desc.anisotropy.max(1) as usize);
	if let Some(label) = super::label(desc.label) {
		raw_desc.setLabel(Some(&label));
	}
	shared
		.raw
		.newSamplerStateWithDescriptor(&raw_desc)
		.map(Sampler)
		.ok_or_else(|| {
			Error::Gpu(aiden_i18n::tr!("error.sampler_metal_made_none", detail = desc.label))
		})
}

/// A buffer as `desc` describes it, holding `contents` or zeros (Metal
/// zeroes new buffers), filled as it is made: nothing can have read it
/// yet.
pub(super) fn buffer(
	shared: &Shared,
	desc: &BufferDesc<'_>,
	contents: Option<&[u8]>,
) -> Result<Buffer, Error> {
	let options = shared.buffer_storage();
	let len = desc.size as usize;
	let made = match contents {
		Some(contents) if contents.len() != len => {
			return Err(Error::Gpu(format!(
				"buffer {}: {} bytes of contents for {len} bytes",
				desc.label,
				contents.len()
			)));
		},
		// SAFETY: `contents` is `len` bytes long (checked above), which Metal
		// copies.
		Some(contents) => unsafe {
			shared.raw.newBufferWithBytes_length_options(
				std::ptr::NonNull::from(contents).cast(),
				len,
				options,
			)
		},
		None => shared.raw.newBufferWithLength_options(len, options),
	};
	let raw = made.ok_or_else(|| {
		Error::OutOfMemory(aiden_i18n::tr!("error.buffer_bytes", detail = desc.label, len = len))
	})?;
	if let Some(label) = super::label(desc.label) {
		raw.setLabel(Some(&label));
	}
	// Shared storage where memory is unified (`Shared::buffer_storage`).
	let owner = shared.unified.then(|| Arc::clone(&shared.quiet));
	Ok(Buffer { raw: Obj(raw), owner })
}

#[cfg(test)]
mod tests {
	use super::whole_rows;

	#[test]
	fn rows_go_at_once_only_at_whole_texel_strides_under_metals_limit() {
		// Four RGBA rows 16 bytes apart, the last cut short at its last texel.
		assert_eq!(whole_rows(16, 4, 3 * 16 + 12, 4), 3);
		assert_eq!(whole_rows(16, 4, 4 * 16, 4), 4);
		assert_eq!(whole_rows(14, 4, 3 * 14 + 12, 4), 0, "not whole texels");
		// R8 rows: under 32767 texels apart, else one at a time.
		assert_eq!(whole_rows(32_766, 1, 3 * 32_766, 3), 3);
		assert_eq!(whole_rows(32_767, 1, 3 * 32_767, 3), 0);
		assert_eq!(whole_rows(65_536 * 4, 4, 3 * 65_536 * 4, 3), 0);
	}
}
