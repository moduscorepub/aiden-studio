//! WGL: OpenGL on Windows. The display is the ICD `opengl32.dll` loads for
//! the desktop's adapter; contexts come from `WGL_ARB_create_context` on a
//! pixel format `WGL_ARB_pixel_format` chooses, and are made current on a
//! message-only window of the device's thread when no window is drawn to.
//!
//! Windows' own OpenGL 1.1 software renderer (what a machine without a GPU
//! driver, or with only the Basic Display Adapter, offers) has neither
//! extension: no adapter is listed there, and Direct3D 11 (WARP) draws.
//!
//! A window's GL frames reach the screen through its redirection surface,
//! which DWM composites opaque: WGL cannot present premultiplied alpha the
//! way the Direct3D 11 backend's composition swapchain does, and a window
//! made without a redirection surface (`WS_EX_NOREDIRECTIONBITMAP`, how the
//! Windows host makes translucent windows) shows nothing GL draws, so a
//! surface over one is refused ([`Display::window_config`]).

use std::{
	ffi::{CStr, c_char, c_void},
	sync::{Arc, LazyLock},
};

use windows::{
	Win32::{
		Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WPARAM},
		Graphics::{
			Gdi::{GetDC, HDC, ReleaseDC},
			OpenGL::{
				ChoosePixelFormat, DescribePixelFormat, GetPixelFormat, HGLRC, PFD_DOUBLEBUFFER,
				PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA,
				PIXELFORMATDESCRIPTOR, SetPixelFormat, SwapBuffers, wglCreateContext, wglDeleteContext,
				wglGetProcAddress, wglMakeCurrent,
			},
		},
		System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
		UI::WindowsAndMessaging::{
			CS_OWNDC, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW,
			HWND_MESSAGE, RegisterClassExW, WINDOW_EX_STYLE, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
			WS_POPUP,
		},
	},
	core::{PCSTR, PCWSTR, w},
};

use super::super::types::{Error, InstanceDesc};

/// `WGL_DRAW_TO_WINDOW_ARB`.
const DRAW_TO_WINDOW: i32 = 0x2001;
/// `WGL_ACCELERATION_ARB`.
const ACCELERATION: i32 = 0x2003;
/// `WGL_SUPPORT_OPENGL_ARB`.
const SUPPORT_OPENGL: i32 = 0x2010;
/// `WGL_DOUBLE_BUFFER_ARB`.
const DOUBLE_BUFFER: i32 = 0x2011;
/// `WGL_PIXEL_TYPE_ARB`.
const PIXEL_TYPE: i32 = 0x2013;
/// `WGL_RED_BITS_ARB`.
const RED_BITS: i32 = 0x2015;
/// `WGL_GREEN_BITS_ARB`.
const GREEN_BITS: i32 = 0x2017;
/// `WGL_BLUE_BITS_ARB`.
const BLUE_BITS: i32 = 0x2019;
/// `WGL_ALPHA_BITS_ARB`.
const ALPHA_BITS: i32 = 0x201b;
/// `WGL_DEPTH_BITS_ARB`.
const DEPTH_BITS: i32 = 0x2022;
/// `WGL_STENCIL_BITS_ARB`.
const AIDEN_BITS: i32 = 0x2023;
/// `WGL_FULL_ACCELERATION_ARB`.
const FULL_ACCELERATION: i32 = 0x2027;
/// `WGL_TYPE_RGBA_ARB`.
const TYPE_RGBA: i32 = 0x202b;
/// `WGL_CONTEXT_MAJOR_VERSION_ARB`.
const MAJOR_VERSION: i32 = 0x2091;
/// `WGL_CONTEXT_MINOR_VERSION_ARB`.
const MINOR_VERSION: i32 = 0x2092;
/// `WGL_CONTEXT_FLAGS_ARB`.
const CONTEXT_FLAGS: i32 = 0x2094;
/// `WGL_CONTEXT_PROFILE_MASK_ARB`.
const PROFILE_MASK: i32 = 0x9126;
/// `WGL_CONTEXT_CORE_PROFILE_BIT_ARB`.
const CORE_PROFILE: i32 = 0x1;
/// `WGL_CONTEXT_ES2_PROFILE_BIT_EXT` (any OpenGL ES version).
const ES_PROFILE: i32 = 0x4;
/// `WGL_CONTEXT_DEBUG_BIT_ARB`.
const DEBUG_BIT: i32 = 0x1;
/// `WGL_CONTEXT_ROBUST_ACCESS_BIT_ARB`.
const ROBUST_BIT: i32 = 0x4;
/// `WGL_CONTEXT_RESET_NOTIFICATION_STRATEGY_ARB`.
const RESET_STRATEGY: i32 = 0x8256;
/// `WGL_LOSE_CONTEXT_ON_RESET_ARB`.
const LOSE_CONTEXT_ON_RESET: i32 = 0x8252;

/// `wglGetExtensionsStringARB`.
type ExtensionsString = unsafe extern "system" fn(HDC) -> *const c_char;
/// `wglChoosePixelFormatARB`.
type ChoosePixelFormatArb =
	unsafe extern "system" fn(HDC, *const i32, *const f32, u32, *mut i32, *mut u32) -> i32;
/// `wglCreateContextAttribsARB`.
type CreateContextAttribs = unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC;
/// `wglSwapIntervalEXT`.
type SwapInterval = unsafe extern "system" fn(i32) -> i32;

/// The window class of the message-only windows contexts are current on
/// without a window to draw to.
const CLASS: PCWSTR = w!("aiden-gfx OpenGL");

/// The windows a display draws to: Windows has one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
	/// Win32 windows (`HWND`s).
	Win32,
}

/// The adapter `opengl32.dll` drives, a pixel format and the context
/// attributes that made a context the renderer runs on.
pub struct Display {
	opengl32:       HMODULE,
	/// The pixel format of every window drawn to (and of the hidden ones).
	format:         i32,
	descriptor:     PIXELFORMATDESCRIPTOR,
	create_context: CreateContextAttribs,
	swap_interval:  Option<SwapInterval>,
	/// The attributes of a context the renderer runs on, 0-terminated.
	attributes:     Vec<i32>,
	/// The windows it draws to.
	pub platform:   Platform,
	/// Contexts report through `KHR_debug`.
	pub debug:      bool,
}

// SAFETY: `opengl32.dll` stays loaded for the process (the module handle is
// never freed) and its entry points are callable from any thread; the
// descriptor is plain data.
unsafe impl Send for Display {}
// SAFETY: as for `Send`; nothing is mutated after `open`.
unsafe impl Sync for Display {}

impl std::fmt::Debug for Display {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Display")
			.field("format", &self.format)
			.field("swap_interval", &self.swap_interval.is_some())
			.field("debug", &self.debug)
			.finish_non_exhaustive()
	}
}

/// A message-only window of the calling thread and its device context:
/// what a context is current on without a window to draw to. Message-only
/// windows get no broadcasts, so the device's thread, which pumps no
/// messages, holds up no sender.
struct Hidden {
	hwnd: HWND,
	hdc:  HDC,
}

impl Hidden {
	/// A hidden window of the calling thread.
	fn new() -> Result<Self, String> {
		let instance = register()?;
		// SAFETY: the class is registered; a message-only window takes no
		// other parameters.
		let hwnd = unsafe {
			CreateWindowExW(
				WINDOW_EX_STYLE::default(),
				CLASS,
				w!(""),
				WS_POPUP,
				0,
				0,
				1,
				1,
				Some(HWND_MESSAGE),
				None,
				Some(instance),
				None,
			)
		}
		.map_err(|e| format!("CreateWindowExW: {e}"))?;
		// SAFETY: `hwnd` is the window just made; its class owns its DC.
		let hdc = unsafe { GetDC(Some(hwnd)) };
		if hdc.is_invalid() {
			// SAFETY: made above on this thread, used by nothing.
			let _ = unsafe { DestroyWindow(hwnd) };
			return Err("GetDC failed".to_owned());
		}
		Ok(Self { hwnd, hdc })
	}

	/// A hidden window whose pixel format is `format`.
	fn with_format(format: i32, descriptor: &PIXELFORMATDESCRIPTOR) -> Result<Self, String> {
		let hidden = Self::new()?;
		// SAFETY: the window's DC has no pixel format yet.
		unsafe { SetPixelFormat(hidden.hdc, format, descriptor) }
			.map_err(|e| format!("SetPixelFormat: {e}"))?;
		Ok(hidden)
	}
}

impl Drop for Hidden {
	fn drop(&mut self) {
		// SAFETY: the window and its DC were made on this thread (a
		// `Hidden` never leaves the thread that made it: the device's
		// thread or the one probing adapters) and nothing uses them now.
		unsafe {
			ReleaseDC(Some(self.hwnd), self.hdc);
			let _ = DestroyWindow(self.hwnd);
		}
	}
}

/// The hidden windows' class, registered as the first is made: the
/// module's instance (as an address).
static CLASS_OF: LazyLock<Result<usize, String>> = LazyLock::new(|| {
	// SAFETY: the module of this code, which stays loaded.
	let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|e| e.to_string())?;
	let class = WNDCLASSEXW {
		cbSize: size_of::<WNDCLASSEXW>() as u32,
		style: CS_OWNDC,
		lpfnWndProc: Some(window_proc),
		hInstance: module.into(),
		lpszClassName: CLASS,
		..WNDCLASSEXW::default()
	};
	// SAFETY: `class` is complete and its name static.
	let atom = unsafe { RegisterClassExW(&raw const class) };
	if atom == 0 {
		return Err(format!("RegisterClassExW: {}", windows::core::Error::from_thread()));
	}
	Ok(module.0 as usize)
});

/// The module's instance, the hidden windows' class registered.
fn register() -> Result<HINSTANCE, String> {
	CLASS_OF
		.clone()
		.map(|module| HINSTANCE(module as *mut c_void))
}

/// The hidden windows' procedure: the default one.
unsafe extern "system" fn window_proc(
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> LRESULT {
	// SAFETY: forwarded as Windows called it.
	unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// What a legacy context on a throwaway window tells of the ICD.
struct Bootstrap {
	extensions: String,
	choose:     Option<ChoosePixelFormatArb>,
	create:     Option<CreateContextAttribs>,
	interval:   Option<SwapInterval>,
	/// The legacy pixel format, where `choose` is missing.
	format:     i32,
	descriptor: PIXELFORMATDESCRIPTOR,
}

impl Display {
	/// The display of the desktop's adapter with what the renderer needs:
	/// desktop OpenGL 4.3 core where offered (unless `es`), else OpenGL ES
	/// 3.1 (`WGL_EXT_create_context_es2_profile`); with a context made
	/// current on the calling thread to read what it runs on.
	pub fn open(desc: InstanceDesc, es: bool) -> Result<(Arc<Self>, Current), String> {
		// SAFETY: the system's OpenGL loader; its initializers have no
		// preconditions.
		let opengl32 = unsafe { LoadLibraryW(w!("opengl32.dll")) }
			.map_err(|e| format!("no opengl32.dll: {e}"))?;
		let boot = bootstrap(opengl32)?;
		let create = boot.create.ok_or(
			"WGL_ARB_create_context is missing (Windows' OpenGL 1.1 software renderer has none)",
		)?;
		let has = |name: &str| boot.extensions.split_whitespace().any(|ext| ext == name);
		let (format, descriptor) = match boot.choose {
			Some(choose) => choose_format(choose)?,
			None => (boot.format, boot.descriptor),
		};
		let hidden = Hidden::with_format(format, &descriptor)?;
		let mut tried = Vec::new();
		for attributes in candidates(es, desc.validate, &has) {
			// SAFETY: `hidden`'s DC has the pixel format, and the attributes
			// are 0-terminated.
			let context = unsafe { create(hidden.hdc, HGLRC::default(), attributes.as_ptr()) };
			if context.is_invalid() {
				tried.push(format!("{attributes:x?}: {}", windows::core::Error::from_thread()));
				continue;
			}
			let display = Arc::new(Self {
				opengl32,
				format,
				descriptor,
				create_context: create,
				swap_interval: boot.interval,
				attributes,
				platform: Platform::Win32,
				debug: desc.validate,
			});
			let current = Current::on(Arc::clone(&display), hidden, context)?;
			return Ok((display, current));
		}
		Err(format!("no OpenGL 4.3 or OpenGL ES 3.1 context ({})", tried.join("; ")))
	}

	/// The address of GL function `name`: from the ICD, else from
	/// `opengl32.dll` (OpenGL 1.1's functions, which WGL does not hand
	/// out); null where there is none.
	pub fn proc_address(&self, name: &CStr) -> *const c_void {
		proc_address(self.opengl32, name)
	}

	/// How surfaces of `window` are made.
	///
	/// # Errors
	/// [`Error::CreateSurface`] for a window without a redirection surface
	/// (`WS_EX_NOREDIRECTIONBITMAP`): GL would draw nowhere.
	///
	/// # Safety
	/// `window` is a live window.
	pub unsafe fn window_config(&self, window: Window) -> Result<WindowConfig, Error> {
		let Window::Hwnd { hwnd } = window;
		// SAFETY: the caller's contract.
		let style = unsafe { GetWindowLongPtrW(HWND(hwnd as *mut c_void), GWL_EXSTYLE) };
		if style as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
			return Err(Error::CreateSurface(
				"OpenGL cannot draw to a window without a redirection surface (a translucent window): \
				 Direct3D 11 presents there"
					.to_owned(),
			));
		}
		Ok(WindowConfig {
			translucent: false,
			alpha:       false,
			intervals:   if self.swap_interval.is_some() {
				(0, 1)
			} else {
				(1, 1)
			},
		})
	}

	/// A surface drawing to `window` (sized by its client area).
	///
	/// # Safety
	/// `window` is a live window.
	pub unsafe fn window_surface(
		&self,
		window: Window,
		_: &WindowConfig,
		_: [u32; 2],
	) -> Result<WindowSurface, Error> {
		let Window::Hwnd { hwnd } = window;
		let hwnd = HWND(hwnd as *mut c_void);
		// SAFETY: the caller's contract.
		let hdc = unsafe { GetDC(Some(hwnd)) };
		if hdc.is_invalid() {
			return Err(Error::CreateSurface(aiden_i18n::tr!("error.getdc_failed").into_owned()));
		}
		let surface = WindowSurface { hwnd, hdc };
		// A window's pixel format is set once and kept: one set before (by
		// an earlier surface) is ours.
		// SAFETY: `hdc` is the window's.
		if unsafe { GetPixelFormat(hdc) } == 0 {
			// SAFETY: as above; the descriptor describes `format`.
			unsafe { SetPixelFormat(hdc, self.format, &self.descriptor) }.map_err(|e| {
				Error::CreateSurface(aiden_i18n::tr!("error.setpixelformat", e = e.to_string()))
			})?;
		}
		Ok(surface)
	}

	/// Nothing: a window's surface follows its client area.
	#[expect(clippy::unused_self, reason = "EGL's Wayland windows are resized")]
	pub const fn resize(&self, _: &WindowSurface, _: [u32; 2]) {}

	/// Lets go of a window surface's DC.
	#[expect(clippy::unused_self, reason = "EGL destroys its surfaces through the display")]
	pub fn destroy_surface(&self, surface: WindowSurface) {
		drop(surface);
	}
}

/// The context attributes to try, best first: desktop OpenGL 4.3 core
/// (unless `es`), then OpenGL ES 3.1, each robust (buffer reads stay in
/// their buffers, a GPU reset loses the context, which tells) where the
/// ICD offers it, then not.
fn candidates(es: bool, debug: bool, has: &dyn Fn(&str) -> bool) -> Vec<Vec<i32>> {
	let robust = has("WGL_ARB_create_context_robustness");
	let mut apis = Vec::with_capacity(2);
	if !es && has("WGL_ARB_create_context_profile") {
		apis.push([MAJOR_VERSION, 4, MINOR_VERSION, 3, PROFILE_MASK, CORE_PROFILE]);
	}
	if has("WGL_EXT_create_context_es2_profile") || has("WGL_EXT_create_context_es_profile") {
		apis.push([MAJOR_VERSION, 3, MINOR_VERSION, 1, PROFILE_MASK, ES_PROFILE]);
	}
	let debug = if debug { DEBUG_BIT } else { 0 };
	let mut out = Vec::with_capacity(apis.len() * 2);
	for api in apis {
		for robust in [robust, false] {
			let mut attributes = api.to_vec();
			if robust {
				attributes.extend([
					CONTEXT_FLAGS,
					debug | ROBUST_BIT,
					RESET_STRATEGY,
					LOSE_CONTEXT_ON_RESET,
				]);
			} else if debug != 0 {
				attributes.extend([CONTEXT_FLAGS, debug]);
			}
			attributes.push(0);
			if !out.contains(&attributes) {
				out.push(attributes);
			}
		}
	}
	out
}

/// Makes a legacy context on a throwaway window to read the ICD's
/// extensions and WGL entry points.
fn bootstrap(opengl32: HMODULE) -> Result<Bootstrap, String> {
	let window = Hidden::new()?;
	let descriptor = PIXELFORMATDESCRIPTOR {
		nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
		nVersion: 1,
		dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
		iPixelType: PFD_TYPE_RGBA,
		cColorBits: 32,
		cAlphaBits: 8,
		iLayerType: PFD_MAIN_PLANE.0 as u8,
		..PIXELFORMATDESCRIPTOR::default()
	};
	// SAFETY: `window`'s DC is live; the descriptor is complete.
	let format = unsafe { ChoosePixelFormat(window.hdc, &raw const descriptor) };
	if format == 0 {
		return Err(format!("ChoosePixelFormat: {}", windows::core::Error::from_thread()));
	}
	let mut chosen = PIXELFORMATDESCRIPTOR::default();
	// SAFETY: as above; `chosen` holds a descriptor.
	unsafe {
		DescribePixelFormat(
			window.hdc,
			format,
			size_of::<PIXELFORMATDESCRIPTOR>() as u32,
			Some(&raw mut chosen),
		);
		SetPixelFormat(window.hdc, format, &raw const chosen)
			.map_err(|e| format!("SetPixelFormat: {e}"))?;
	}
	// SAFETY: the window has a pixel format.
	let legacy =
		unsafe { wglCreateContext(window.hdc) }.map_err(|e| format!("wglCreateContext: {e}"))?;
	// SAFETY: a context of the window's DC, current on this thread only for
	// the lookups below, then deleted.
	unsafe {
		if let Err(e) = wglMakeCurrent(window.hdc, legacy) {
			let _ = wglDeleteContext(legacy);
			return Err(format!("wglMakeCurrent: {e}"));
		}
		let address = |name: &CStr| proc_address(opengl32, name);
		let extensions_string = address(c"wglGetExtensionsStringARB");
		let extensions = if extensions_string.is_null() {
			String::new()
		} else {
			let get = std::mem::transmute::<*const c_void, ExtensionsString>(extensions_string);
			let raw = get(window.hdc);
			if raw.is_null() {
				String::new()
			} else {
				CStr::from_ptr(raw).to_string_lossy().into_owned()
			}
		};
		let has = |name: &str| extensions.split_whitespace().any(|ext| ext == name);
		let function = |name: &CStr, offered: bool| {
			let f = address(name);
			(offered && !f.is_null()).then_some(f)
		};
		let boot = Bootstrap {
			choose: function(c"wglChoosePixelFormatARB", has("WGL_ARB_pixel_format"))
				.map(|f| std::mem::transmute::<*const c_void, ChoosePixelFormatArb>(f)),
			create: function(c"wglCreateContextAttribsARB", has("WGL_ARB_create_context"))
				.map(|f| std::mem::transmute::<*const c_void, CreateContextAttribs>(f)),
			interval: function(c"wglSwapIntervalEXT", has("WGL_EXT_swap_control"))
				.map(|f| std::mem::transmute::<*const c_void, SwapInterval>(f)),
			format,
			descriptor: chosen,
			extensions: String::new(),
		};
		let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
		let _ = wglDeleteContext(legacy);
		Ok(Bootstrap { extensions, ..boot })
	}
}

/// The accelerated, double-buffered RGBA8 window format `choose`
/// (`wglChoosePixelFormatARB`) picks, without depth or aiden (passes
/// render into textures of their own), and its descriptor.
fn choose_format(choose: ChoosePixelFormatArb) -> Result<(i32, PIXELFORMATDESCRIPTOR), String> {
	let window = Hidden::new()?;
	let attributes = [
		DRAW_TO_WINDOW,
		1,
		SUPPORT_OPENGL,
		1,
		DOUBLE_BUFFER,
		1,
		ACCELERATION,
		FULL_ACCELERATION,
		PIXEL_TYPE,
		TYPE_RGBA,
		RED_BITS,
		8,
		GREEN_BITS,
		8,
		BLUE_BITS,
		8,
		ALPHA_BITS,
		8,
		DEPTH_BITS,
		0,
		AIDEN_BITS,
		0,
		0,
	];
	let (mut format, mut count) = (0, 0);
	// SAFETY: the attribute list is 0-terminated and the outputs hold one
	// format.
	let ok = unsafe {
		choose(window.hdc, attributes.as_ptr(), std::ptr::null(), 1, &raw mut format, &raw mut count)
	};
	if ok == 0 || count == 0 {
		return Err("no accelerated RGBA8 pixel format".to_owned());
	}
	let mut descriptor = PIXELFORMATDESCRIPTOR::default();
	// SAFETY: `descriptor` holds a descriptor of `format`.
	unsafe {
		DescribePixelFormat(
			window.hdc,
			format,
			size_of::<PIXELFORMATDESCRIPTOR>() as u32,
			Some(&raw mut descriptor),
		);
	}
	Ok((format, descriptor))
}

/// The address of GL or WGL function `name`: from `wglGetProcAddress` (the
/// current context's ICD), else exported by `opengl32` (OpenGL 1.1); null
/// where neither has it.
fn proc_address(opengl32: HMODULE, name: &CStr) -> *const c_void {
	let name = PCSTR(name.as_ptr().cast());
	// SAFETY: a 0-terminated name; WGL answers for the current context.
	let address = unsafe { wglGetProcAddress(name) }.map_or(0, |f| f as usize);
	// `wglGetProcAddress` answers 1, 2, 3 or -1 instead of null on some
	// ICDs.
	if !matches!(address, 0..=3 | usize::MAX) {
		return address as *const c_void;
	}
	// SAFETY: a 0-terminated name of the loaded module.
	unsafe { GetProcAddress(opengl32, name) }.map_or(std::ptr::null(), |f| f as *const c_void)
}

/// A context made current on the calling thread (on a hidden window of
/// its own when it draws to none), deleted as it drops.
pub struct Current {
	display: Arc<Display>,
	raw:     HGLRC,
	hidden:  Hidden,
	/// The DC of the window it draws to.
	window:  Option<HDC>,
}

impl Current {
	/// A context of `display`'s attributes, made current on the calling
	/// thread.
	pub fn create(display: Arc<Display>) -> Result<Self, String> {
		let hidden = Hidden::with_format(display.format, &display.descriptor)?;
		// SAFETY: `hidden`'s DC has the display's pixel format and the
		// attributes are 0-terminated.
		let raw = unsafe {
			(display.create_context)(hidden.hdc, HGLRC::default(), display.attributes.as_ptr())
		};
		if raw.is_invalid() {
			return Err(format!(
				"wglCreateContextAttribsARB: {}",
				windows::core::Error::from_thread()
			));
		}
		Self::on(display, hidden, raw)
	}

	/// Makes `raw` current on `hidden`.
	fn on(display: Arc<Display>, hidden: Hidden, raw: HGLRC) -> Result<Self, String> {
		let current = Self { display, raw, hidden, window: None };
		// SAFETY: the context and the DC are live and share a pixel format.
		unsafe { wglMakeCurrent(current.hidden.hdc, raw) }
			.map_err(|e| format!("wglMakeCurrent: {e}"))?;
		Ok(current)
	}

	/// The display it is current on.
	pub const fn display(&self) -> &Arc<Display> {
		&self.display
	}

	/// Makes it current with no window to draw to.
	pub fn offscreen(&mut self) -> Result<(), String> {
		self.window = None;
		// SAFETY: as in `on`.
		unsafe { wglMakeCurrent(self.hidden.hdc, self.raw) }
			.map_err(|e| format!("wglMakeCurrent: {e}"))
	}

	/// Whether it draws to `surface`.
	pub fn drawing_to(&self, surface: &WindowSurface) -> bool {
		self.window == Some(surface.hdc)
	}

	/// Makes it draw to `surface`, unless it does. A failure leaves it
	/// current without a window.
	pub fn draw_to(&mut self, surface: &WindowSurface) -> Result<(), String> {
		if self.drawing_to(surface) {
			return Ok(());
		}
		// SAFETY: the window's DC has the display's pixel format.
		match unsafe { wglMakeCurrent(surface.hdc, self.raw) } {
			Ok(()) => {
				self.window = Some(surface.hdc);
				Ok(())
			},
			Err(e) => {
				let _ = self.offscreen();
				Err(format!("wglMakeCurrent: {e}"))
			},
		}
	}

	/// Sets the swap interval of the window it draws to.
	pub fn swap_interval(&self, interval: i32) -> Result<(), String> {
		let Some(set) = self.display.swap_interval else {
			return Err("WGL_EXT_swap_control is missing".to_owned());
		};
		// SAFETY: the context is current on this thread.
		if unsafe { set(interval) } == 0 {
			return Err(format!("wglSwapIntervalEXT: {}", windows::core::Error::from_thread()));
		}
		Ok(())
	}

	/// The current window surface's actual back-buffer size: WGL has no
	/// surface size query, so callers fall back to the configured frame size.
	#[expect(clippy::unused_self, reason = "matches EGL Current")]
	pub const fn surface_size(&self, _surface: &WindowSurface) -> Option<[u32; 2]> {
		None
	}

	/// WGL does not report swapchain back-buffer age.
	#[expect(clippy::unused_self, reason = "matches EGL Current")]
	pub const fn buffer_age(&self, _surface: &WindowSurface) -> Option<u32> {
		None
	}

	/// Shows what was drawn into `surface`'s back buffer.
	#[expect(clippy::unused_self, reason = "EGL swaps through its display")]
	pub fn swap(&self, surface: &WindowSurface, _damage: Option<&[[i32; 4]]>) -> Result<(), String> {
		// SAFETY: the window's DC, which the context draws to.
		unsafe { SwapBuffers(surface.hdc) }.map_err(|e| format!("SwapBuffers: {e}"))
	}
}

impl Drop for Current {
	fn drop(&mut self) {
		// SAFETY: the context is current on this thread (if at all) and
		// nothing uses it any more.
		unsafe {
			let _ = wglMakeCurrent(HDC::default(), HGLRC::default());
			let _ = wglDeleteContext(self.raw);
		}
	}
}

/// A window a surface presents to.
#[derive(Clone, Copy, Debug)]
pub enum Window {
	/// A Win32 window (its `HWND`).
	Hwnd {
		/// The `HWND`.
		hwnd: isize,
	},
}

/// How a window's surfaces are made.
#[derive(Clone, Copy, Debug)]
pub struct WindowConfig {
	/// The window system composites its alpha: never with WGL.
	pub translucent: bool,
	/// It has alpha an opaque surface must keep at 1: DWM ignores a
	/// redirected window's alpha.
	pub alpha:       bool,
	/// The least and most swap intervals it allows.
	pub intervals:   (i32, i32),
}

/// A window's device context, which the context draws to.
#[derive(Debug)]
pub struct WindowSurface {
	hwnd: HWND,
	hdc:  HDC,
}

// SAFETY: a window's DC is usable from any thread; the device's thread is
// the only one that uses it.
unsafe impl Send for WindowSurface {}

impl Drop for WindowSurface {
	fn drop(&mut self) {
		// SAFETY: the DC `GetDC` gave for the window, used by nothing now.
		unsafe { ReleaseDC(Some(self.hwnd), self.hdc) };
	}
}
