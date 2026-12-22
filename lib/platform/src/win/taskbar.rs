//! The window's taskbar button and document state: the title, progress
//! (`ITaskbarList3::SetProgressState`/`SetProgressValue`), a badge drawn as
//! the button's overlay icon, attention flashing (`FlashWindowEx`) and the
//! recent documents of the app's Jump List (`SHAddToRecentDocs`,
//! `IApplicationDestinations`).
//!
//! The taskbar interface only works once the shell announced the button
//! (the registered `TaskbarButtonCreated` message, sent again when Explorer
//! restarts): progress and badge set before are kept and shown then.

use std::{
	cell::{Cell, RefCell},
	ffi::c_void,
	mem,
	os::windows::ffi::OsStrExt,
	path::Path,
	ptr,
};

use aiden_color::{Rgb8, Rgba8, mul8};
use aiden_math::DVec2;
use windows::Win32::{
	Foundation::HWND as ComHwnd,
	System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
	UI::{
		Shell::{
			ApplicationDestinations, IApplicationDestinations, ITaskbarList3, TBPF_ERROR,
			TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
		},
		WindowsAndMessaging::HICON as ComIcon,
	},
};
use windows_core::PCWSTR as ComPcwstr;
use windows_sys::{
	Win32::{
		Foundation::{HWND, RECT, SIZE},
		Graphics::Gdi::{
			ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
			CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
			DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
			DrawTextW, FF_DONTCARE, FW_BOLD, GdiFlush, GetTextExtentPoint32W, OUT_DEFAULT_PRECIS,
			SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
		},
		UI::{
			HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
			Shell::{SHARD_PATHW, SHAddToRecentDocs, SetCurrentProcessExplicitAppUserModelID},
			WindowsAndMessaging::{
				ChangeWindowMessageFilterEx, DestroyIcon, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO,
				FlashWindowEx, GetForegroundWindow, HICON, MSGFLT_ALLOW, RegisterWindowMessageW,
				SM_CXSMICON, SetWindowTextW,
			},
		},
	},
	core::w,
};

use super::{
	icon::icon_from_pixels,
	menu::{colorref, wide},
};
use crate::{Progress, app_identity};

/// `SetProgressValue`'s total: progress fractions in ten-thousandths.
const PROGRESS_TOTAL: u64 = 10_000;
/// The badge disc's color (the Windows 11 critical red).
const BADGE: Rgb8 = Rgb8::from_u32(0x00c4_2b1c);
/// Flashes of a non-critical attention request.
const FLASHES: u32 = 3;

/// The window's taskbar button: its progress and badge, shown once the
/// taskbar interface is available and again whenever the button is
/// recreated.
pub struct Taskbar {
	/// The `TaskbarButtonCreated` message (0 when registration failed).
	created:  u32,
	/// The taskbar's interface, once the button exists.
	list:     RefCell<Option<ITaskbarList3>>,
	/// The progress indicator to show.
	progress: Cell<Progress>,
	/// The badge text to show.
	badge:    RefCell<Option<String>>,
	/// The overlay icon drawn for `badge`, destroyed once replaced.
	overlay:  Cell<HICON>,
}

impl Taskbar {
	/// No progress or badge; registers the button's message.
	pub fn new() -> Self {
		Self {
			// SAFETY: registers (or looks up) a named message; 0 on failure.
			created:  unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) },
			list:     RefCell::new(None),
			progress: Cell::new(Progress::None),
			badge:    RefCell::new(None),
			overlay:  Cell::new(ptr::null_mut()),
		}
	}

	/// Lets the shell's button message through to `hwnd` when the app runs
	/// elevated (the shell runs at a lower integrity level).
	pub fn attach(&self, hwnd: HWND) {
		if self.created != 0 {
			// SAFETY: changes this window's message filter for one message.
			unsafe { ChangeWindowMessageFilterEx(hwnd, self.created, MSGFLT_ALLOW, ptr::null_mut()) };
		}
	}

	/// Whether `msg` announces the window's taskbar button.
	pub const fn is_button_created(&self, msg: u32) -> bool {
		self.created != 0 && msg == self.created
	}

	/// The shell (re)created the window's taskbar button: connects to the
	/// taskbar and shows the progress and badge.
	pub fn button_created(&self, hwnd: HWND) {
		if self.list.borrow().is_none() {
			// SAFETY: the shell's in-process taskbar object, on this thread's
			// single-threaded apartment.
			let list = unsafe {
				CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
			};
			let list = match list {
				// SAFETY: `HrInit` is the documented first call on the object.
				Ok(list) => match unsafe { list.HrInit() } {
					Ok(()) => Some(list),
					Err(e) => {
						tracing::warn!(error = %e, "cannot initialize the taskbar list");
						None
					},
				},
				Err(e) => {
					tracing::warn!(error = %e, "cannot create the taskbar list");
					None
				},
			};
			self.list.replace(list);
		}
		self.show_progress(hwnd);
		self.show_badge(hwnd);
	}

	/// Sets the button's progress indicator.
	pub fn set_progress(&self, hwnd: HWND, progress: Progress) {
		if self.progress.replace(progress) != progress {
			self.show_progress(hwnd);
		}
	}

	/// Sets (`Some`, non-empty) or removes the badge.
	pub fn set_badge(&self, hwnd: HWND, text: Option<&str>) {
		let text = text.filter(|text| !text.is_empty());
		if self.badge.borrow().as_deref() == text {
			return;
		}
		self.badge.replace(text.map(str::to_owned));
		self.show_badge(hwnd);
	}

	/// Draws the badge again for the window's new DPI.
	pub fn dpi_changed(&self, hwnd: HWND) {
		if self.badge.borrow().is_some() {
			self.show_badge(hwnd);
		}
	}

	/// Releases the taskbar interface and the overlay icon of the destroyed
	/// window.
	pub fn detach(&self) {
		self.list.replace(None);
		self.badge.replace(None);
		release(self.overlay.replace(ptr::null_mut()));
	}

	/// Pushes `progress` to the button: the fraction (clamped to `0..=1`)
	/// first, since setting it turns the indicator back to normal.
	fn show_progress(&self, hwnd: HWND) {
		// A clone: the calls below may deliver sent messages.
		let Some(list) = self.list.borrow().clone() else {
			return;
		};
		let (state, fraction) = match self.progress.get() {
			Progress::None => (TBPF_NOPROGRESS, None),
			Progress::Indeterminate => (TBPF_INDETERMINATE, None),
			Progress::Normal(fraction) => (TBPF_NORMAL, Some(fraction)),
			Progress::Error(fraction) => (TBPF_ERROR, Some(fraction)),
			Progress::Paused(fraction) => (TBPF_PAUSED, Some(fraction)),
		};
		// SAFETY: plain taskbar calls about this thread's window.
		unsafe {
			if let Some(fraction) = fraction {
				let done = (fraction.clamp(0.0, 1.0) * PROGRESS_TOTAL as f64).round() as u64;
				if let Err(e) = list.SetProgressValue(ComHwnd(hwnd), done, PROGRESS_TOTAL) {
					tracing::warn!(error = %e, "cannot set the taskbar progress value");
				}
			}
			if let Err(e) = list.SetProgressState(ComHwnd(hwnd), state) {
				tracing::warn!(error = %e, "cannot set the taskbar progress state");
			}
		}
	}

	/// Pushes the badge to the button: an overlay icon drawn at the window's
	/// DPI, described by the badge text; none without a badge.
	fn show_badge(&self, hwnd: HWND) {
		// A clone: the call below may deliver sent messages.
		let Some(list) = self.list.borrow().clone() else {
			return;
		};
		let badge = self.badge.borrow().clone();
		// SAFETY: plain query of this window.
		let dpi = unsafe { GetDpiForWindow(hwnd) };
		let icon = badge
			.as_deref()
			.and_then(|text| badge_icon(text, dpi))
			.unwrap_or(ptr::null_mut());
		let description = badge.as_deref().map(wide);
		let description = description
			.as_ref()
			.map_or_else(ComPcwstr::null, |text| ComPcwstr(text.as_ptr()));
		// SAFETY: `icon` is null or live, `description` is null or a
		// NUL-terminated string outliving the call; the taskbar copies both.
		if let Err(e) = unsafe { list.SetOverlayIcon(ComHwnd(hwnd), ComIcon(icon), description) } {
			tracing::warn!(error = %e, "cannot set the taskbar overlay icon");
		}
		release(self.overlay.replace(icon));
	}
}

/// Destroys a badge icon (null is ignored).
fn release(icon: HICON) {
	if !icon.is_null() {
		// SAFETY: badge icons are created by `badge_icon` and owned here.
		unsafe { DestroyIcon(icon) };
	}
}

/// Sets the process's `AppUserModelID` to the app's reverse-DNS id
/// ([`app_identity`]), which groups its taskbar button, names its Jump List
/// and the sender of its toasts. Call before the first window is created.
pub fn set_app_id() {
	let id = wide(&app_identity().id);
	// SAFETY: `id` is NUL-terminated and outlives the call. Failure leaves
	// the system's default id; notifications then fail to post.
	let status = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
	if status < 0 {
		tracing::warn!(code = status, "cannot set the app user model id");
	}
}

/// Sets the window's title (caption, taskbar button, Alt+Tab).
pub fn set_title(hwnd: HWND, title: &str) {
	let title = wide(title);
	// SAFETY: `title` is NUL-terminated and outlives the call.
	unsafe { SetWindowTextW(hwnd, title.as_ptr()) };
}

/// Flashes the taskbar button of `hwnd` unless it is the foreground window:
/// until the window comes to the foreground (`critical`), or a few times,
/// after which the button stays highlighted until it is activated.
pub fn flash(hwnd: HWND, critical: bool) {
	// SAFETY: plain query.
	if unsafe { GetForegroundWindow() } == hwnd {
		return;
	}
	let info = FLASHWINFO {
		cbSize: mem::size_of::<FLASHWINFO>() as u32,
		hwnd,
		dwFlags: if critical {
			FLASHW_TRAY | FLASHW_TIMERNOFG
		} else {
			FLASHW_TRAY
		},
		uCount: if critical { 0 } else { FLASHES },
		dwTimeout: 0,
	};
	// SAFETY: `info` is sized and names this thread's window.
	unsafe { FlashWindowEx(&info) };
}

/// Records `path` (made absolute) as recently used: Explorer's Recent items
/// and, when the app is registered to open its type, the Recent category of
/// the app's Jump List.
pub fn add_recent_document(path: &Path) {
	let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
	let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
	// SAFETY: `SHARD_PATHW` takes a NUL-terminated UTF-16 path, which
	// outlives the call.
	unsafe { SHAddToRecentDocs(SHARD_PATHW as u32, path.as_ptr().cast::<c_void>()) };
}

/// Clears the Recent and Frequent categories of the app's Jump List (not
/// Explorer's Recent items, which belong to the user).
pub fn clear_recent_documents() {
	// SAFETY: the shell's in-process destinations object, on this thread's
	// single-threaded apartment.
	let destinations = unsafe {
		CoCreateInstance::<_, IApplicationDestinations>(
			&ApplicationDestinations,
			None,
			CLSCTX_INPROC_SERVER,
		)
	};
	match destinations {
		Ok(destinations) => {
			// SAFETY: plain call on the object created above (the process's app
			// id names the Jump List).
			if let Err(e) = unsafe { destinations.RemoveAllDestinations() } {
				tracing::debug!(error = %e, "cannot clear the jump list");
			}
		},
		Err(e) => tracing::debug!(error = %e, "cannot create the jump list destinations"),
	}
}

/// A badge overlay icon (`SM_CXSMICON` square at `dpi`): a red disc with
/// `text` in white bold, shrunk to fit its width.
fn badge_icon(text: &str, dpi: u32) -> Option<HICON> {
	// SAFETY: plain system metric query.
	let side = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(1);
	let coverage = text_coverage(text, side)?;
	icon_from_pixels(side, &badge_pixels(side, &coverage))
}

/// The coverage (0–255 per pixel, `side` × `side`, top-down) of `text`
/// centered in a `side` square, drawn with grayscale antialiasing in the
/// largest bold UI font size (at most three quarters of `side`, at least
/// two fifths) whose width fits inside the disc.
fn text_coverage(text: &str, side: i32) -> Option<Vec<u8>> {
	// SAFETY: `BITMAPINFO` is plain data; all-zero is valid.
	let mut info: BITMAPINFO = unsafe { mem::zeroed() };
	info.bmiHeader = BITMAPINFOHEADER {
		biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
		biWidth: side,
		biHeight: -side,
		biPlanes: 1,
		biBitCount: 32,
		biCompression: BI_RGB,
		..info.bmiHeader
	};
	let mut bits: *mut c_void = ptr::null_mut();
	// SAFETY: `info` describes a 32-bpp top-down bitmap (zero-filled, black);
	// the section's memory is returned in `bits`.
	let bitmap = unsafe {
		CreateDIBSection(ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
	};
	if bitmap.is_null() || bits.is_null() {
		if !bitmap.is_null() {
			// SAFETY: the bitmap created above.
			unsafe { DeleteObject(bitmap) };
		}
		return None;
	}
	let units: Vec<u16> = text.encode_utf16().collect();
	let len = units.len() as i32;
	let pad = (side / 8).max(1);
	let largest = (f64::from(side) * 0.75).round() as i32;
	let smallest = (f64::from(side) * 0.4).round() as i32;
	// SAFETY: a memory DC drawing into the section; every font and the
	// bitmap are deselected and deleted before returning, and the section's
	// `side * side` pixels are read after `GdiFlush`.
	unsafe {
		let dc = CreateCompatibleDC(ptr::null_mut());
		let previous_bitmap = SelectObject(dc, bitmap);
		SetBkMode(dc, TRANSPARENT as i32);
		SetTextColor(dc, colorref(Rgb8::WHITE));
		let mut height = largest.max(1);
		loop {
			let font = CreateFontW(
				-height,
				0,
				0,
				0,
				FW_BOLD as i32,
				0,
				0,
				0,
				u32::from(DEFAULT_CHARSET),
				u32::from(OUT_DEFAULT_PRECIS),
				u32::from(CLIP_DEFAULT_PRECIS),
				u32::from(ANTIALIASED_QUALITY),
				u32::from(DEFAULT_PITCH | FF_DONTCARE),
				w!("Segoe UI"),
			);
			let previous_font = SelectObject(dc, font);
			let mut extent = SIZE { cx: 0, cy: 0 };
			GetTextExtentPoint32W(dc, units.as_ptr(), len, &mut extent);
			let fits = extent.cx <= side - 2 * pad || height <= smallest.max(1);
			if fits {
				let mut rect = RECT { left: 0, top: 0, right: side, bottom: side };
				DrawTextW(
					dc,
					units.as_ptr(),
					len,
					&mut rect,
					DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
				);
			}
			SelectObject(dc, previous_font);
			DeleteObject(font);
			if fits {
				break;
			}
			height -= 1;
		}
		GdiFlush();
		let side = side as usize;
		let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), side * side * 4);
		let coverage = pixels
			.as_chunks::<4>()
			.0
			.iter()
			.map(|&[b, g, r, _]| b.max(g).max(r))
			.collect();
		SelectObject(dc, previous_bitmap);
		DeleteDC(dc);
		DeleteObject(bitmap);
		Some(coverage)
	}
}

/// Straight-alpha pixels of the badge: an antialiased [`BADGE`] disc
/// filling the `side` square, white where `text` (per-pixel coverage) is
/// drawn.
fn badge_pixels(side: i32, text: &[u8]) -> Vec<Rgba8> {
	let radius = f64::from(side) / 2.0;
	let side = side as usize;
	let mut out = Vec::with_capacity(side * side);
	for (index, &ink) in text.iter().enumerate().take(side * side) {
		let at = DVec2::new((index % side) as f64, (index / side) as f64) + 0.5 - radius;
		let disc = (radius - at.length() + 0.5).clamp(0.0, 1.0);
		// The disc blended toward white by the ink's coverage.
		let color = Rgb8(BADGE.0.map(|base| base + mul8(255 - base, ink)));
		out.push(color.with_alpha((disc * 255.0).round() as u8));
	}
	out
}
