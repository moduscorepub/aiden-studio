//! The window's notification-area (tray) icon: `Shell_NotifyIconW` with
//! `NOTIFYICON_VERSION_4` callbacks ([`WM_TRAY`]), an icon from the
//! [`Tray`]'s [`Image`](crate::Image) (template images white on a dark
//! taskbar, black on a light one; drawn at the small-icon size of the
//! taskbar's DPI) or the window class's (the app's) icon, and the tooltip.
//! The icon follows the taskbar: tinted and sized again when its theme or
//! DPI changes, added again when Explorer restarts.
//! The notification area shows no text next to icons: [`Tray::title`] is not
//! shown.

use std::{mem, ptr};

use aiden_color::{PremulRgba, Rgb8};
use windows_sys::{
	Win32::{
		Foundation::HWND,
		UI::{
			HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi},
			Shell::{
				NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
				NIM_SETVERSION, NOTIFY_ICON_MESSAGE, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
				Shell_NotifyIconW,
			},
			WindowsAndMessaging::{
				DestroyIcon, FindWindowW, GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, HICON,
				SM_CXSMICON,
			},
		},
	},
	core::w,
};

use super::{
	icon::icon_from_pixels,
	menu::resample,
	window::{WM_TRAY, personalize},
};
use crate::{Menu, Tray};

/// The icon's id among this window's notification icons (there is one).
const ID: u32 = 1;

/// A shown tray icon; dropping it removes the icon.
pub struct TrayIcon {
	/// The window receiving [`WM_TRAY`].
	hwnd:  HWND,
	/// What it shows.
	tray:  Tray,
	/// The icon handle: created from `tray.icon` (owned) or the class icon.
	icon:  HICON,
	/// `icon` was created here and must be destroyed.
	owned: bool,
	/// The taskbar was light when a template icon was tinted.
	light: bool,
	/// The side in pixels an icon from `tray.icon` is drawn at.
	side:  i32,
}

impl TrayIcon {
	/// Adds `tray` to the notification area for `hwnd`.
	pub fn new(hwnd: HWND, tray: &Tray) -> Self {
		let mut icon = Self {
			hwnd,
			tray: tray.clone(),
			icon: ptr::null_mut(),
			owned: false,
			light: light_taskbar(),
			side: icon_side(),
		};
		icon.load_icon();
		icon.add();
		icon
	}

	/// Shows `tray` instead (the icon is rebuilt only when its image changed).
	pub fn set(&mut self, tray: &Tray) {
		let rebuild = self.tray.icon != tray.icon;
		self.tray = tray.clone();
		if rebuild {
			self.load_icon();
		}
		self.update();
	}

	/// The taskbar broadcast `TaskbarCreated`: Explorer restarted and its
	/// new taskbar lacks the icon, or the DPI of the taskbar's display
	/// changed. Shows the icon as the taskbar is now, adding it if it is
	/// gone.
	pub fn taskbar_created(&mut self) {
		self.restyle();
		self.update();
	}

	/// Re-tints a template icon when the taskbar theme flipped and draws the
	/// icon again when the taskbar's DPI changed its size.
	pub fn look_changed(&mut self) {
		if self.restyle() {
			self.update();
		}
	}

	/// Rebuilds an icon from `tray.icon` that was drawn for another size, or
	/// (a template one) for the other taskbar theme; whether it did.
	fn restyle(&mut self) -> bool {
		let (light, side) = (light_taskbar(), icon_side());
		let stale = self
			.tray
			.icon
			.as_ref()
			.is_some_and(|image| side != self.side || (image.template && light != self.light));
		self.light = light;
		self.side = side;
		if stale {
			self.load_icon();
		}
		stale
	}

	/// Adds the icon and asks for version-4 callbacks.
	fn add(&self) {
		if self.notify(NIM_ADD) {
			if !self.notify(NIM_SETVERSION) {
				tracing::debug!("cannot set the tray icon version");
			}
		} else {
			tracing::warn!("cannot add the tray icon");
		}
	}

	/// The icon's menu.
	pub const fn menu(&self) -> Option<&Menu> {
		self.tray.menu.as_ref()
	}

	/// Pushes the current icon and tooltip (adding the icon if it is gone).
	fn update(&self) {
		if !self.notify(NIM_MODIFY) {
			self.add();
		}
	}

	/// Replaces the icon handle with one built from `tray.icon`, or the
	/// window class's small icon (the app's icon, see
	/// [`icon`](super::icon)), else its large one.
	fn load_icon(&mut self) {
		self.release_icon();
		if let Some(icon) = self
			.tray
			.icon
			.as_ref()
			.and_then(|image| icon(image, self.light, self.side))
		{
			self.icon = icon;
			self.owned = true;
		} else {
			// SAFETY: plain class queries; class icons are shared, not owned.
			self.icon = unsafe {
				match GetClassLongPtrW(self.hwnd, GCLP_HICONSM) {
					0 => GetClassLongPtrW(self.hwnd, GCLP_HICON),
					small => small,
				}
			} as HICON;
			self.owned = false;
		}
	}

	/// Destroys an owned icon handle.
	fn release_icon(&mut self) {
		if self.owned && !self.icon.is_null() {
			// SAFETY: the icon was created by `CreateIconIndirect` here.
			unsafe { DestroyIcon(self.icon) };
		}
		self.icon = ptr::null_mut();
		self.owned = false;
	}

	/// Sends `message` about this icon; whether it succeeded.
	fn notify(&self, message: NOTIFY_ICON_MESSAGE) -> bool {
		// SAFETY: `NOTIFYICONDATAW` is plain data; all-zero is valid.
		let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
		data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
		data.hWnd = self.hwnd;
		data.uID = ID;
		data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
		data.uCallbackMessage = WM_TRAY;
		data.hIcon = self.icon;
		data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
		let tip = self.tray.tooltip.as_deref().unwrap_or_default();
		let len = tip_len(tip, data.szTip.len() - 1);
		for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(len)) {
			*slot = unit;
		}
		// SAFETY: `data` is sized and names this window's icon.
		unsafe { Shell_NotifyIconW(message, &data) != 0 }
	}
}

impl Drop for TrayIcon {
	fn drop(&mut self) {
		self.notify(NIM_DELETE);
		self.release_icon();
	}
}

/// UTF-16 units of `text` that fit in `max` without splitting a surrogate
/// pair.
fn tip_len(text: &str, max: usize) -> usize {
	let mut len = 0;
	for ch in text.chars() {
		if len + ch.len_utf16() > max {
			break;
		}
		len += ch.len_utf16();
	}
	len
}

/// Whether the taskbar uses the light theme
/// (`HKCU\…\Themes\Personalize\SystemUsesLightTheme` is 1; dark before
/// Windows 10 1903, which lacks the value).
fn light_taskbar() -> bool {
	personalize(w!("SystemUsesLightTheme")) == Some(1)
}

/// The side in pixels of a notification-area icon: the small-icon size at
/// the DPI of the taskbar holding the notification area (`Shell_TrayWnd`),
/// or at the system DPI while there is none (Explorer is not running).
/// `GetSystemMetrics` would answer for the DPI the process started at.
fn icon_side() -> i32 {
	// SAFETY: a window lookup by class name and plain DPI queries;
	// `GetDpiForWindow` answers 0 for a null or destroyed window.
	let dpi = unsafe {
		match GetDpiForWindow(FindWindowW(w!("Shell_TrayWnd"), ptr::null())) {
			0 => GetDpiForSystem(),
			dpi => dpi,
		}
	};
	// SAFETY: plain system metric query.
	unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(1)
}

/// A `side` px square icon of `image`, fitted and centered; template
/// images white on a dark taskbar, black on a light one.
fn icon(image: &crate::Image, light: bool, side: i32) -> Option<HICON> {
	let fit = f64::from(side) / f64::from(image.width.max(image.height).max(1));
	let width = ((f64::from(image.width) * fit).round() as i32).clamp(1, side);
	let height = ((f64::from(image.height) * fit).round() as i32).clamp(1, side);
	let rect = ((side - width) / 2, (side - height) / 2, width, height);
	let tint = if light { Rgb8::BLACK } else { Rgb8::WHITE };
	let straight = |color: PremulRgba| color.unpremultiply().to_rgba8();
	let pixels = resample(image, side, side, rect, tint, straight)?;
	icon_from_pixels(side, &pixels)
}
