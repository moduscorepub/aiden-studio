//! Public file thumbnails from the Windows Shell cache and its registered
//! extractors.

use std::{os::windows::ffi::OsStrExt, path::Path};

use aiden_color::{PremulRgba8, Rgba8};
use aiden_image::PremulBitmap;
use windows::{
	Win32::{
		Foundation::RPC_E_CHANGED_MODE,
		Graphics::Gdi::{
			BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
			GetDIBits,
		},
		System::Com::{
			CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
			CoInitializeEx, CoUninitialize,
		},
		UI::Shell::{
			ISharedBitmap, IShellItem, IThumbnailCache, LocalThumbnailCache,
			SHCreateItemFromParsingName, WTS_EXTRACT, WTS_SCALETOREQUESTEDSIZE, WTSAT_ARGB, WTSAT_RGB,
		},
	},
	core::PCWSTR,
};

struct Com;

impl Drop for Com {
	fn drop(&mut self) {
		// SAFETY: balances one successful CoInitializeEx on this worker,
		// including S_FALSE.
		unsafe { CoUninitialize() };
	}
}

pub(super) fn generate(path: &Path, side: u32) -> Option<PremulBitmap> {
	// SAFETY: no reserved pointer; no apartment-owned interfaces escape the
	// call.
	let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
	if hr.is_err() && hr != RPC_E_CHANGED_MODE {
		return None;
	}
	// RPC_E_CHANGED_MODE: the worker already owns an apartment of a different
	// type.
	let _com = if hr.is_ok() { Some(Com) } else { None };
	let absolute;
	let path = if path.is_absolute() {
		path
	} else {
		absolute = std::path::absolute(path).ok()?;
		&absolute
	};
	let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
	// SAFETY: `wide` is a NUL-terminated absolute parsing name; COM is
	// initialized.
	let item: IShellItem =
		unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
	// SAFETY: activate the system cache with no aggregation, in this thread's
	// apartment.
	let cache: IThumbnailCache =
		unsafe { CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) }.ok()?;
	let mut shared = None;
	let side = side.min(super::MAX_SIDE);
	// SAFETY: `item` is live and the optional interface out-parameter is
	// writable. Unlike the general Shell image factory, this API cannot
	// substitute a file icon on failure.
	unsafe {
		cache.GetThumbnail(
			&item,
			side,
			WTS_EXTRACT | WTS_SCALETOREQUESTEDSIZE,
			Some(&mut shared),
			None,
			None,
		)
	}
	.ok()?;
	pixels(&shared?, side)
}

fn pixels(shared: &ISharedBitmap, side: u32) -> Option<PremulBitmap> {
	// SAFETY: `shared` owns the HBITMAP throughout this read; do not select or
	// delete it.
	let (size, format, bitmap) =
		unsafe { (shared.GetSize().ok()?, shared.GetFormat().ok()?, shared.GetSharedBitmap().ok()?) };
	let (width, height) = (u32::try_from(size.cx).ok()?, u32::try_from(size.cy).ok()?);
	if width == 0 || height == 0 || width.max(height) > side {
		return None;
	}
	let alpha = match format {
		WTSAT_ARGB => true,
		WTSAT_RGB => false,
		_ => return None,
	};
	let mut info = BITMAPINFO {
		bmiHeader: BITMAPINFOHEADER {
			biSize: size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: size.cx,
			biHeight: -size.cy, // Request top-down rows, regardless of the native storage order.
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		},
		..Default::default()
	};
	// BI_RGB leaves the fourth byte undefined for RGB sources; initialize the
	// storage.
	let mut pixels = vec![PremulRgba8::default(); (width * height) as usize];
	// SAFETY: a screen-compatible memory DC, released immediately after reading.
	let dc = unsafe { CreateCompatibleDC(None) };
	if dc.is_invalid() {
		return None;
	}
	// SAFETY: the specified 32-bpp rows need exactly `width * 4` bytes each (no
	// padding); `pixels` has capacity for `height` such rows, and `bitmap`
	// remains borrowed from `shared`.
	let rows = unsafe {
		let rows = GetDIBits(
			dc,
			bitmap,
			0,
			height,
			Some(pixels.as_mut_ptr().cast()),
			&mut info,
			DIB_RGB_COLORS,
		);
		let _ = DeleteDC(dc);
		rows
	};
	if rows != size.cy {
		return None;
	}
	for pixel in &mut pixels {
		let [b, g, r, a] = pixel.0;
		*pixel = if alpha {
			Rgba8([r, g, b, a]).premultiply()
		} else {
			PremulRgba8([r, g, b, 255])
		};
	}
	Some(PremulBitmap { width, height, pixels })
}
