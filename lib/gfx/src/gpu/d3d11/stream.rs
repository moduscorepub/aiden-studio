//! Per-frame data ([`Stream`]): a write fills memory of the stream's own and
//! touches no context, so the threads planning a frame never wait for the
//! immediate context, which a replay, a fence signal or a present can hold
//! for as long as the driver waits for the GPU. The first replay that binds a
//! stream after a write uploads it ([`Upload::flush`]): by `Map(WRITE_DISCARD)`
//! for uniforms and on WARP for raw storage where the driver accepts it,
//! else with `UpdateSubresource` into a default buffer. Without constant
//! buffer offsetting, uniforms live in a shadow used at bind time.

use std::sync::Arc;

use parking_lot::Mutex;
use windows::Win32::{
	Foundation::E_INVALIDARG,
	Graphics::{
		Direct3D11::{
			D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_WRITE_DISCARD,
			D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, ID3D11Buffer,
			ID3D11Device1, ID3D11DeviceContext1,
		},
		Dxgi::DXGI_ERROR_UNSUPPORTED,
	},
};

use super::{
	device::Shared,
	resources::{Shadow, buffer_flags, buffer_region, buffer_width, label, raw_view_desc},
};
use crate::gpu::{
	backend,
	types::{BufferUses, Error},
};

/// A buffer rewritten whole before the frames that read it.
#[derive(Debug)]
pub struct Stream {
	backing: Backing,
	size:    u64,
	shared:  Arc<Shared>,
}

#[derive(Debug)]
enum Backing {
	Buffer(Arc<Upload>),
	Shadow(Shadow),
}

impl Stream {
	/// The resources a binding retains independently of this stream.
	pub(super) fn parts(&self) -> (Option<ID3D11Buffer>, Option<Shadow>, Option<Arc<Upload>>) {
		match &self.backing {
			Backing::Buffer(upload) => (Some(upload.raw.clone()), None, Some(Arc::clone(upload))),
			Backing::Shadow(shadow) => (None, Some(Arc::clone(shadow)), None),
		}
	}
}

/// A stream's buffer and what its last write left for it, which the
/// bindings of the stream share.
#[derive(Debug)]
pub(super) struct Upload {
	raw:    ID3D11Buffer,
	/// A dynamic buffer, renamed by each upload's discard map; else a
	/// default buffer that `UpdateSubresource` writes.
	mapped: bool,
	staged: Mutex<Staged>,
}

/// The bytes of a stream's last write.
#[derive(Debug, Default)]
struct Staged {
	bytes: Vec<u8>,
	/// Whole 4-byte words still to upload, in bytes; zero after success.
	len:   usize,
}

impl Staged {
	/// A failed discard map leaves the entire write for the next bind,
	/// even if the caller reuses the stream without writing again.
	fn flush(
		&mut self,
		upload: impl FnOnce(&[u8]) -> windows::core::Result<()>,
	) -> windows::core::Result<()> {
		if self.len != 0 {
			upload(&self.bytes[..self.len])?;
			self.len = 0;
		}
		Ok(())
	}
}

impl Upload {
	/// Replaces the contents with what `fill` writes into the first `len`
	/// bytes, for the next replay that binds the stream. Raw views address
	/// 4-byte words: the caller need not fill the rest of its last word,
	/// whose bytes are undefined.
	fn stage(&self, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<(), Error> {
		let end = len.next_multiple_of(4);
		// Uncontended: by the stream's contract, no replay binds it while
		// it is written (every recorder that bound it before was submitted).
		let mut staged = self.staged.lock();
		let Staged { bytes, .. } = &mut *staged;
		if end > bytes.len() {
			bytes.try_reserve(end - bytes.len()).map_err(|_| {
				Error::OutOfMemory(aiden_i18n::tr!(
					"error.stream_upload_bytes",
					end = end.to_string()
				))
			})?;
			bytes.resize(end, 0);
		}
		fill(&mut bytes[..len]);
		staged.len = end;
		Ok(())
	}

	/// Uploads what the last write left, unless a replay did since: draws
	/// replayed before read what the buffer held then. The caller holds the
	/// immediate-context lock, replaying a bind of the stream.
	pub(super) fn flush(&self, context: &ID3D11DeviceContext1) -> windows::core::Result<()> {
		self
			.staged
			.lock()
			.flush(|bytes| self.upload(context, bytes))
	}

	fn upload(&self, context: &ID3D11DeviceContext1, bytes: &[u8]) -> windows::core::Result<()> {
		if self.mapped {
			let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
			// SAFETY: a dynamic buffer mapped for writing; the discard renames
			// it so draws replayed before keep their contents.
			unsafe { context.Map(&self.raw, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)) }?;
			// SAFETY: the mapping holds the whole buffer, at least `bytes`
			// (a write is at most the stream's size, within its width), and
			// is released right after the copy.
			unsafe {
				std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast::<u8>(), bytes.len());
				context.Unmap(&self.raw, 0);
			}
		} else {
			let region = buffer_region(0, bytes.len() as u32);
			// SAFETY: `bytes` holds the whole region, which fits the default
			// buffer. The context copies it before returning and orders the
			// update with draws.
			unsafe {
				context.UpdateSubresource(
					&self.raw,
					0,
					Some(&raw const region),
					bytes.as_ptr().cast(),
					0,
					0,
				);
			}
		}
		Ok(())
	}
}

fn desc(width: u32, uses: BufferUses, mapped: bool) -> D3D11_BUFFER_DESC {
	let (bind, misc) = buffer_flags(uses);
	D3D11_BUFFER_DESC {
		ByteWidth:           width,
		Usage:               if mapped {
			D3D11_USAGE_DYNAMIC
		} else {
			D3D11_USAGE_DEFAULT
		},
		BindFlags:           bind,
		CPUAccessFlags:      if mapped {
			D3D11_CPU_ACCESS_WRITE.0 as u32
		} else {
			0
		},
		MiscFlags:           misc,
		StructureByteStride: 0,
	}
}

/// Checks WARP's support for creating, viewing and mapping a raw storage
/// buffer. Only called before its immediate context is shared.
pub(super) fn supports_mapped_storage(
	device: &ID3D11Device1,
	context: &ID3D11DeviceContext1,
) -> bool {
	const WIDTH: u32 = 16;
	let desc = desc(WIDTH, BufferUses::STORAGE, true);
	let mut buffer = None;
	// SAFETY: complete description and valid out slot. A runtime that
	// does not allow CPU access with raw views can reject the descriptor.
	if unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }.is_err() {
		return false;
	}
	let Some(raw) = buffer else {
		return false;
	};
	let view = raw_view_desc(0, u64::from(WIDTH));
	let mut srv = None;
	// SAFETY: the view is wholly within the raw buffer and the context
	// belongs to this device. If the map succeeds it is always unmapped.
	unsafe {
		if device
			.CreateShaderResourceView(&raw, Some(&view), Some(&mut srv))
			.is_err()
			|| srv.is_none()
		{
			return false;
		}
		let mut mapping = D3D11_MAPPED_SUBRESOURCE::default();
		if context
			.Map(&raw, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapping))
			.is_err()
		{
			return false;
		}
		context.Unmap(&raw, 0);
		!mapping.pData.is_null()
	}
}

/// A stream of `size` bytes bound as `uses` (uniform blocks or storage
/// arrays).
pub(super) fn stream(
	shared: &Arc<Shared>,
	name: &str,
	size: u64,
	uses: BufferUses,
) -> Result<Stream, Error> {
	shared.live()?;
	let width = buffer_width(size, uses)?;
	let uniform = uses == BufferUses::UNIFORM;
	let backing = if uniform && !shared.offsetting {
		Backing::Shadow(Arc::new(Mutex::new(vec![0; width as usize])))
	} else {
		let mut mapped = uniform || shared.mapped_storage;
		let mut raw = None;
		// SAFETY: complete description and valid out slot; no initial data.
		let create = |mapped, raw: &mut Option<ID3D11Buffer>| unsafe {
			shared
				.device
				.CreateBuffer(&desc(width, uses, mapped), None, Some(raw))
		};
		let result = create(mapped, &mut raw);
		let result = if !uniform
			&& mapped
			&& matches!(&result, Err(error) if matches!(error.code(), E_INVALIDARG | DXGI_ERROR_UNSUPPORTED))
		{
			mapped = false;
			raw = None;
			create(mapped, &mut raw)
		} else {
			result
		};
		let raw = shared.made(&format!("stream {name}"), result, raw)?;
		label(&raw, name);
		Backing::Buffer(Arc::new(Upload { raw, mapped, staged: Mutex::default() }))
	};
	Ok(Stream { backing, size, shared: Arc::clone(shared) })
}

impl backend::Stream for Stream {
	fn write(&mut self, len: u64, fill: impl FnOnce(&mut [u8])) -> Result<(), Error> {
		self.shared.live()?;
		let len = len.min(self.size) as usize;
		match &self.backing {
			Backing::Shadow(shadow) => fill(&mut shadow.lock()[..len]),
			Backing::Buffer(upload) => upload.stage(len, fill)?,
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use windows::{Win32::Foundation::E_OUTOFMEMORY, core::Error};

	use super::Staged;

	#[test]
	fn a_failed_upload_retries_the_written_prefix_once_without_another_write() {
		let mut staged = Staged { bytes: vec![1, 2, 3, 4, 5, 6, 7, 8], len: 4 };
		let error = staged
			.flush(|_| Err(Error::from_hresult(E_OUTOFMEMORY)))
			.unwrap_err();
		assert_eq!(error.code(), E_OUTOFMEMORY);
		let mut uploaded = Vec::new();
		for _ in 0..2 {
			staged
				.flush(|bytes| {
					uploaded.extend_from_slice(bytes);
					Ok(())
				})
				.unwrap();
		}
		assert_eq!(uploaded, [1, 2, 3, 4]);
	}
}
