//! Font file bytes between DirectWrite and the face registry: [`FileRef`]
//! and [`Mapped`], an installed font file and its bytes as DirectWrite's
//! own loader maps them (shared with shaping, never copied), and
//! [`Memory`], the loader DirectWrite reads registered faces' bytes through
//! while their [`Registration`] lives.

use std::{
	ffi::c_void,
	ptr, slice,
	sync::{
		LazyLock,
		atomic::{AtomicU64, Ordering},
	},
};

use parking_lot::Mutex;
use aiden_hash::HashMap;
use windows::Win32::{
	Foundation::{E_INVALIDARG, E_NOTIMPL},
	Graphics::DirectWrite::{
		IDWriteFontFile, IDWriteFontFileLoader, IDWriteFontFileLoader_Impl, IDWriteFontFileStream,
		IDWriteFontFileStream_Impl,
	},
};
use windows_core::{IUnknown, Interface, implement};

use crate::fonts::FaceData;

/// A font file as DirectWrite references it: its loader and its reference
/// key with that loader, which together identify the file (the system's
/// local loader's keys hold the path and the last write time).
pub struct FileRef {
	/// The loader that reads the file.
	loader: IDWriteFontFileLoader,
	/// The file's reference key.
	key:    Box<[u8]>,
}

impl FileRef {
	/// The loader and key of `file`.
	pub fn of(file: &IDWriteFontFile) -> windows_core::Result<Self> {
		let (mut key, mut size) = (ptr::null_mut(), 0);
		// SAFETY: both out pointers are live locals; the key stays valid while
		// `file` does and is copied before this returns.
		let key = unsafe {
			file.GetReferenceKey(&raw mut key, &raw mut size)?;
			slice::from_raw_parts(key.cast::<u8>(), size as usize)
		};
		// SAFETY: plain getter on a live file.
		let loader = unsafe { file.GetLoader()? };
		Ok(Self { loader, key: key.into() })
	}

	/// What identifies the file: its loader's COM identity and the key.
	pub fn id(&self) -> (usize, Box<[u8]>) {
		let loader = self
			.loader
			.cast::<IUnknown>()
			.map_or_default(|unknown| unknown.as_raw() as usize);
		(loader, self.key.clone())
	}

	/// The whole file as its loader maps it; fails when the loader cannot
	/// open or read it.
	pub fn map(&self) -> windows_core::Result<Mapped> {
		// SAFETY: the key is the one the loader gave the file, with its size.
		let stream = unsafe {
			self
				.loader
				.CreateStreamFromKey(self.key.as_ptr().cast(), self.key.len() as u32)?
		};
		// SAFETY: plain getter on a live stream.
		let len = usize::try_from(unsafe { stream.GetFileSize()? }).map_err(|_| E_INVALIDARG)?;
		if len == 0 {
			return Err(E_INVALIDARG.into());
		}
		let (mut start, mut context) = (ptr::null_mut(), ptr::null_mut());
		// SAFETY: both out pointers are live locals; the fragment spans the
		// file, `len` bytes.
		unsafe { stream.ReadFileFragment(&raw mut start, 0, len as u64, &raw mut context)? };
		Ok(Mapped { stream, context, bytes: start.cast_const().cast(), len })
	}
}

/// An installed font file's bytes as its DirectWrite loader maps them (the
/// system's loader maps local files read-only), released with the mapping.
pub struct Mapped {
	/// The stream the bytes belong to.
	stream:  IDWriteFontFileStream,
	/// The fragment's release context.
	context: *mut c_void,
	/// Start of the file.
	bytes:   *const u8,
	/// File size, non-zero.
	len:     usize,
}

// SAFETY: the mapped bytes are immutable until the fragment is released on
// drop, and the stream is a DirectWrite object, free-threaded like the rest
// (see [`super::Com`]).
unsafe impl Send for Mapped {}
// SAFETY: see the `Send` impl; shared access only reads the bytes.
unsafe impl Sync for Mapped {}

impl AsRef<[u8]> for Mapped {
	fn as_ref(&self) -> &[u8] {
		// SAFETY: the fragment spans `len` bytes from `bytes` until it is
		// released on drop.
		unsafe { slice::from_raw_parts(self.bytes, self.len) }
	}
}

impl Drop for Mapped {
	fn drop(&mut self) {
		// SAFETY: the context `ReadFileFragment` returned, released once.
		unsafe { self.stream.ReleaseFileFragment(self.context) };
	}
}

/// Bytes of registered faces DirectWrite may read, by registration key.
static REGISTERED: LazyLock<Mutex<HashMap<u64, FaceData>>> =
	LazyLock::new(|| Mutex::new(HashMap::default()));

/// The next registration key.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A registered face's bytes, readable through [`Memory`] under
/// [`Self::key`] until dropped. DirectWrite keeps the streams it opened, and
/// with them the bytes, past that.
pub struct Registration(u64);

impl Registration {
	/// Registers `data`.
	pub fn new(data: FaceData) -> Self {
		let key = NEXT.fetch_add(1, Ordering::Relaxed);
		REGISTERED.lock().insert(key, data);
		Self(key)
	}

	/// The font file reference key [`Memory`] reads the bytes under.
	pub const fn key(&self) -> &u64 {
		&self.0
	}
}

impl Drop for Registration {
	fn drop(&mut self) {
		REGISTERED.lock().remove(&self.0);
	}
}

/// The font file loader of registered faces' bytes: a reference key is a
/// [`Registration::key`].
#[implement(IDWriteFontFileLoader)]
pub struct Memory;

impl IDWriteFontFileLoader_Impl for Memory_Impl {
	fn CreateStreamFromKey(
		&self,
		key: *const c_void,
		size: u32,
	) -> windows_core::Result<IDWriteFontFileStream> {
		if key.is_null() || size as usize != size_of::<u64>() {
			return Err(E_INVALIDARG.into());
		}
		// SAFETY: DirectWrite passes the key the file was created with, `size`
		// bytes; it carries no alignment.
		let key = unsafe { key.cast::<u64>().read_unaligned() };
		let data = REGISTERED.lock().get(&key).cloned().ok_or(E_INVALIDARG)?;
		Ok(Stream(data).into())
	}
}

/// A registered face's bytes as a DirectWrite stream, held while DirectWrite
/// reads them.
#[implement(IDWriteFontFileStream)]
struct Stream(FaceData);

impl IDWriteFontFileStream_Impl for Stream_Impl {
	fn ReadFileFragment(
		&self,
		start: *mut *mut c_void,
		offset: u64,
		size: u64,
		context: *mut *mut c_void,
	) -> windows_core::Result<()> {
		let bytes: &[u8] = &self.0;
		let fragment = usize::try_from(offset)
			.ok()
			.zip(usize::try_from(size).ok())
			.and_then(|(offset, size)| bytes.get(offset..offset.checked_add(size)?))
			.ok_or(E_INVALIDARG)?;
		if start.is_null() || context.is_null() {
			return Err(E_INVALIDARG.into());
		}
		// SAFETY: DirectWrite passes writable out pointers (checked non-null);
		// the bytes live as long as this stream.
		unsafe {
			start.write(fragment.as_ptr().cast_mut().cast());
			context.write(ptr::null_mut());
		}
		Ok(())
	}

	fn ReleaseFileFragment(&self, _context: *mut c_void) {}

	fn GetFileSize(&self) -> windows_core::Result<u64> {
		Ok(self.0.len() as u64)
	}

	fn GetLastWriteTime(&self) -> windows_core::Result<u64> {
		Err(E_NOTIMPL.into())
	}
}
