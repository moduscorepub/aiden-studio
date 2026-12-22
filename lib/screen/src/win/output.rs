//! The desktop's outputs: DXGI enumeration, what people call each one, its
//! scale.

use windows::{
	Win32::{
		Devices::Display::{
			DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
			DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
			DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
			QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
		},
		Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
		Graphics::{
			Dxgi::{
				DXGI_ERROR_NOT_FOUND, DXGI_OUTPUT_DESC, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput,
			},
			Gdi::{GetMonitorInfoW, MONITORINFO},
		},
		UI::{
			HiDpi::{
				DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
				MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
			},
			WindowsAndMessaging::MONITORINFOF_PRIMARY,
		},
	},
	core::Result,
};

use super::pure::Area;
use crate::Display;

/// One output attached to the desktop and the adapter that drives it.
pub struct Output {
	/// The adapter (duplication needs a device on it).
	pub adapter: IDXGIAdapter1,
	/// The output.
	pub dxgi:    IDXGIOutput,
	/// What it is and where on the desktop.
	pub desc:    DXGI_OUTPUT_DESC,
}

impl Output {
	/// Its GDI device name (`\\.\DISPLAY1`): [`Display::id`].
	pub fn id(&self) -> String {
		wide(&self.desc.DeviceName)
	}

	/// Its rectangle of the virtual desktop, in desktop px (as the desktop
	/// shows it: rotated outputs are already turned).
	pub const fn area(&self) -> Area {
		let r = self.desc.DesktopCoordinates;
		Area { left: r.left, top: r.top, width: r.right - r.left, height: r.bottom - r.top }
	}

	/// Whether it is the main display.
	fn primary(&self) -> bool {
		let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		// SAFETY: `info` is a MONITORINFO with `cbSize` set, as the call
		// requires; an output's monitor handle that went stale only fails the
		// call.
		if unsafe { GetMonitorInfoW(self.desc.Monitor, &mut info) }.as_bool() {
			info.dwFlags & MONITORINFOF_PRIMARY != 0
		} else {
			// The primary display is the one at the desktop's origin.
			let area = self.area();
			area.left == 0 && area.top == 0
		}
	}

	/// Pixels per point: the monitor's effective DPI over 96.
	fn scale(&self) -> f32 {
		let (mut x, mut y) = (0, 0);
		// SAFETY: both out pointers are valid u32s; a stale monitor handle
		// only fails the call.
		match unsafe { GetDpiForMonitor(self.desc.Monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
			Ok(()) if x > 0 => x as f32 / 96.0,
			_ => 1.0,
		}
	}
}

/// The outputs attached to the desktop, each once, in DXGI's order.
///
/// # Errors
///
/// When enumeration fails for another reason than running out of adapters
/// or outputs.
pub fn outputs(factory: &IDXGIFactory1) -> Result<Vec<Output>> {
	let mut found: Vec<Output> = Vec::new();
	for a in 0.. {
		// SAFETY: plain COM call on a live factory.
		let adapter = match unsafe { factory.EnumAdapters1(a) } {
			Ok(adapter) => adapter,
			Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
			Err(e) => return Err(e),
		};
		for o in 0.. {
			// SAFETY: plain COM call on a live adapter.
			let output = match unsafe { adapter.EnumOutputs(o) } {
				Ok(output) => output,
				Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
				Err(e) => return Err(e),
			};
			// SAFETY: plain COM call on a live output.
			let desc = unsafe { output.GetDesc() }?;
			let output = Output { adapter: adapter.clone(), dxgi: output, desc };
			// Hybrid graphics can list an output under more than one adapter:
			// the first (the one that scans it out) wins.
			if desc.AttachedToDesktop.as_bool() && !found.iter().any(|f| f.id() == output.id()) {
				found.push(output);
			}
		}
	}
	Ok(found)
}

/// The attached output named `id` (a [`Display::id`]).
///
/// # Errors
///
/// As [`outputs`].
pub fn find(factory: &IDXGIFactory1, id: &str) -> Result<Option<Output>> {
	Ok(outputs(factory)?.into_iter().find(|o| o.id() == id))
}

/// The displays `factory` sees, the primary one first.
///
/// # Errors
///
/// As [`outputs`].
pub fn displays(factory: &IDXGIFactory1) -> Result<Vec<Display>> {
	let names = friendly_names();
	let mut displays: Vec<Display> = outputs(factory)?
		.iter()
		.map(|o| {
			let id = o.id();
			let area = o.area();
			Display {
				name: names
					.iter()
					.find(|(gdi, _)| *gdi == id)
					.map_or_else(|| id.clone(), |(_, name)| name.clone()),
				id,
				width: area.width.max(0) as u32,
				height: area.height.max(0) as u32,
				scale: o.scale(),
				primary: o.primary(),
			}
		})
		.collect();
	displays.sort_by_key(|d| !d.primary);
	Ok(displays)
}

/// The monitors' friendly names (from their EDID) by the GDI device name
/// of the source showing them; empty when the display configuration cannot
/// be read. A source mirrored to several monitors takes the first named.
fn friendly_names() -> Vec<(String, String)> {
	let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
	let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
	let mut read = false;
	// The configuration can change between sizing and reading: try again.
	for _ in 0..3 {
		let (mut path_count, mut mode_count) = (0, 0);
		// SAFETY: both out pointers are valid u32s.
		let sized = unsafe {
			GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
		};
		if sized != ERROR_SUCCESS {
			return Vec::new();
		}
		paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
		modes.resize(mode_count as usize, DISPLAYCONFIG_MODE_INFO::default());
		// SAFETY: the arrays hold the counts passed with them; the call writes
		// at most that many elements and the counts it wrote.
		let result = unsafe {
			QueryDisplayConfig(
				QDC_ONLY_ACTIVE_PATHS,
				&mut path_count,
				paths.as_mut_ptr(),
				&mut mode_count,
				modes.as_mut_ptr(),
				None,
			)
		};
		if result == ERROR_SUCCESS {
			paths.truncate(path_count as usize);
			read = true;
			break;
		}
		if result != ERROR_INSUFFICIENT_BUFFER {
			return Vec::new();
		}
	}
	if !read {
		return Vec::new();
	}
	let mut names: Vec<(String, String)> = Vec::new();
	for path in &paths {
		let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
		source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
		source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
		source.header.adapterId = path.sourceInfo.adapterId;
		source.header.id = path.sourceInfo.id;
		let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
		target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
		target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
		target.header.adapterId = path.targetInfo.adapterId;
		target.header.id = path.targetInfo.id;
		// SAFETY: each header starts the packet whose type and full size it
		// states, as the call requires; it fills the rest of that packet.
		let ok = unsafe {
			DisplayConfigGetDeviceInfo(&mut source.header) == 0
				&& DisplayConfigGetDeviceInfo(&mut target.header) == 0
		};
		if !ok {
			continue;
		}
		let gdi = wide(&source.viewGdiDeviceName);
		let name = wide(&target.monitorFriendlyDeviceName);
		if !name.is_empty() && !names.iter().any(|(g, _)| *g == gdi) {
			names.push((gdi, name));
		}
	}
	names
}

/// A NUL-terminated UTF-16 array as a string.
fn wide(chars: &[u16]) -> String {
	let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
	String::from_utf16_lossy(&chars[..end])
}

/// The calling thread is per-monitor (v2) DPI aware while this lives, so
/// monitor DPIs, system metrics and coordinates are physical pixels; the
/// thread's previous awareness comes back on drop. Does nothing on Windows
/// before 10 1703, which lacks per-monitor v2.
pub struct DpiAware(DPI_AWARENESS_CONTEXT);

impl DpiAware {
	/// Makes the calling thread per-monitor aware.
	pub fn enter() -> Self {
		// SAFETY: sets the calling thread's awareness only; an unknown context
		// fails with NULL, which `drop` leaves alone.
		Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
	}
}

impl Drop for DpiAware {
	fn drop(&mut self) {
		if !self.0.0.is_null() {
			// SAFETY: restores the context the same thread had before `enter`.
			unsafe { SetThreadDpiAwarenessContext(self.0) };
		}
	}
}
