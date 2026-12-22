//! EGL on the host's display server, for WPE WebKit's GPU path:
//! WPEBackend-fdo needs an EGL display importing `linux-dmabuf` to offer
//! the web process GPU buffers, and a GPU frame the compositor cannot
//! import (Wayland), every GPU frame (X11, where child windows take only
//! pixels), or a still of one, is read back through a GLES context of its
//! own (surfaceless, made current only for the read, the previous context
//! restored).
//!
//! On Wayland the display is on the host's own `wl_display`. On X11 it is
//! on the host's `xcb_connection_t` (`EGL_EXT_platform_xcb`: the X server's
//! GPU through DRI3), else, where that one imports no GPU buffers (no DRI3:
//! Xvfb, a remote server, or EGL without the XCB platform), Mesa's
//! surfaceless platform on a render node (`EGL_MESA_platform_surfaceless`).
//! Neither imports GPU buffers on a software-only system, and WPE WebKit
//! then draws into shared memory. WPE Platform (WPE WebKit 2.54 and later)
//! also takes the display's GPU ([`drm_nodes`]) to allocate the buffers on.

use std::{
	cell::OnceCell,
	ffi::{CStr, CString, c_char, c_void},
};

use super::engine::{Display, Dmabuf};
use crate::{
	WebViewSnapshot,
	dl::{Library, api},
};

/// `EGLint`.
type Int = i32;

api! {
	/// The EGL functions used.
	struct Egl {
		fn eglGetProcAddress(*const c_char) -> *mut c_void;
		fn eglInitialize(*mut c_void, *mut Int, *mut Int) -> u32;
		fn eglTerminate(*mut c_void) -> u32;
		fn eglQueryString(*mut c_void, Int) -> *const c_char;
		fn eglBindAPI(u32) -> u32;
		fn eglCreateContext(*mut c_void, *mut c_void, *mut c_void, *const Int) -> *mut c_void;
		fn eglMakeCurrent(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> u32;
		fn eglGetCurrentContext() -> *mut c_void;
		fn eglGetCurrentDisplay() -> *mut c_void;
		fn eglGetCurrentSurface(Int) -> *mut c_void;
		fn eglGetError() -> Int;
	}
}

api! {
	/// The GLES functions used.
	struct Gl {
		fn glGenTextures(i32, *mut u32);
		fn glDeleteTextures(i32, *const u32);
		fn glBindTexture(u32, u32);
		fn glGenFramebuffers(i32, *mut u32);
		fn glDeleteFramebuffers(i32, *const u32);
		fn glBindFramebuffer(u32, u32);
		fn glFramebufferTexture2D(u32, u32, u32, u32, i32);
		fn glCheckFramebufferStatus(u32) -> u32;
		fn glReadPixels(i32, i32, i32, i32, u32, u32, *mut c_void);
		fn glPixelStorei(u32, i32);
	}
}

/// `eglGetPlatformDisplayEXT`.
type GetPlatformDisplay = unsafe extern "C" fn(u32, *mut c_void, *const Int) -> *mut c_void;
/// `eglCreateImageKHR`.
type CreateImage =
	unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const Int) -> *mut c_void;
/// `eglDestroyImageKHR`.
type DestroyImage = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
/// `glEGLImageTargetTexture2DOES`.
type ImageTarget = unsafe extern "C" fn(u32, *mut c_void);
/// `eglQueryDisplayAttribEXT`.
type QueryDisplayAttrib = unsafe extern "C" fn(*mut c_void, Int, *mut isize) -> u32;
/// `eglQueryDeviceStringEXT`.
type QueryDeviceString = unsafe extern "C" fn(*mut c_void, Int) -> *const c_char;

/// `EGL_PLATFORM_WAYLAND_KHR`.
const PLATFORM_WAYLAND: u32 = 0x31d8;
/// `EGL_PLATFORM_XCB_EXT`.
const PLATFORM_XCB: u32 = 0x31dc;
/// `EGL_PLATFORM_XCB_SCREEN_EXT`.
const PLATFORM_XCB_SCREEN: Int = 0x31de;
/// `EGL_PLATFORM_SURFACELESS_MESA`.
const PLATFORM_SURFACELESS: u32 = 0x31dd;
/// `EGL_EXTENSIONS`.
const EXTENSIONS: Int = 0x3055;
/// `EGL_DEVICE_EXT`.
const DEVICE: Int = 0x322c;
/// `EGL_DRM_DEVICE_FILE_EXT`.
const DRM_DEVICE_FILE: Int = 0x3233;
/// `EGL_DRM_RENDER_NODE_FILE_EXT`.
const DRM_RENDER_NODE_FILE: Int = 0x3377;
/// `EGL_OPENGL_ES_API`.
const OPENGL_ES_API: u32 = 0x30a0;
/// `EGL_CONTEXT_CLIENT_VERSION`.
const CONTEXT_CLIENT_VERSION: Int = 0x3098;
/// `EGL_NONE`.
const NONE: Int = 0x3038;
/// `EGL_DRAW` / `EGL_READ`.
const DRAW: Int = 0x3059;
/// `EGL_READ`.
const READ: Int = 0x305a;
/// `EGL_LINUX_DMA_BUF_EXT`.
const LINUX_DMA_BUF: u32 = 0x3270;
/// `EGL_WIDTH`, `EGL_HEIGHT`, `EGL_LINUX_DRM_FOURCC_EXT`.
const WIDTH: Int = 0x3057;
/// `EGL_HEIGHT`.
const HEIGHT: Int = 0x3056;
/// `EGL_LINUX_DRM_FOURCC_EXT`.
const FOURCC: Int = 0x3271;
/// Per plane: `EGL_DMA_BUF_PLANEn_FD_EXT`, `_OFFSET_EXT`, `_PITCH_EXT`,
/// `_MODIFIER_LO_EXT`, `_MODIFIER_HI_EXT`.
const PLANES: [[Int; 5]; 4] = [
	[0x3272, 0x3273, 0x3274, 0x3443, 0x3444],
	[0x3275, 0x3276, 0x3277, 0x3445, 0x3446],
	[0x3278, 0x3279, 0x327a, 0x3447, 0x3448],
	[0x3440, 0x3441, 0x3442, 0x3449, 0x344a],
];
/// `DRM_FORMAT_MOD_INVALID`: no explicit modifier.
const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
/// GL enums.
const TEXTURE_2D: u32 = 0x0de1;
/// `GL_FRAMEBUFFER`.
const FRAMEBUFFER: u32 = 0x8d40;
/// `GL_COLOR_ATTACHMENT0`.
const COLOR_ATTACHMENT0: u32 = 0x8ce0;
/// `GL_FRAMEBUFFER_COMPLETE`.
const FRAMEBUFFER_COMPLETE: u32 = 0x8cd5;
/// `GL_RGBA`.
const RGBA: u32 = 0x1908;
/// `GL_UNSIGNED_BYTE`.
const UNSIGNED_BYTE: u32 = 0x1401;
/// `GL_PACK_ALIGNMENT`.
const PACK_ALIGNMENT: u32 = 0x0d05;

/// EGL on the host's display server.
struct State {
	/// EGL.
	egl:     Egl,
	/// The display.
	display: *mut c_void,
	/// Reading back: the context, GLES and the image functions (made on
	/// first use; `None` when they fail).
	reader:  OnceCell<Option<Reader>>,
}

/// What reading a GPU buffer back needs.
struct Reader {
	/// GLES.
	gl:      Gl,
	/// The context.
	context: *mut c_void,
	/// `eglCreateImageKHR`.
	create:  CreateImage,
	/// `eglDestroyImageKHR`.
	destroy: DestroyImage,
	/// `glEGLImageTargetTexture2DOES`.
	target:  ImageTarget,
}

thread_local! {
	/// EGL, once opened on the host's display server (main thread).
	static STATE: OnceCell<Option<State>> = const { OnceCell::new() };
}

/// An EGL display on the host's display server (see the module) that
/// imports GPU buffers with modifiers (what WPEBackend-fdo needs to offer
/// them), or `None`.
pub fn display(display: Display) -> Option<*mut c_void> {
	STATE.with(|cell| {
		cell
			.get_or_init(|| open(display))
			.as_ref()
			.map(|s| s.display)
	})
}

/// The DRM device files of a GPU.
pub struct DrmNodes {
	/// Its primary node (`/dev/dri/cardN`).
	pub primary: Option<CString>,
	/// Its render node (`/dev/dri/renderDN`).
	pub render:  Option<CString>,
}

/// The DRM nodes of the GPU behind [`display`]'s EGL display, as
/// `EGL_EXT_device_drm` and `EGL_EXT_device_drm_render_node` report them;
/// `None` without that display, without `EGL_EXT_device_query`, or for a
/// device with neither node (software rendering).
pub fn drm_nodes(display: Display) -> Option<DrmNodes> {
	STATE.with(|cell| {
		let state = cell.get_or_init(|| open(display)).as_ref()?;
		let egl = &state.egl;
		let proc = |name: &CStr| {
			// SAFETY: a NUL-terminated name.
			let f = unsafe { (egl.eglGetProcAddress)(name.as_ptr()) };
			(!f.is_null()).then_some(f)
		};
		let (Some(query_display), Some(query_device)) =
			(proc(c"eglQueryDisplayAttribEXT"), proc(c"eglQueryDeviceStringEXT"))
		else {
			tracing::debug!("EGL cannot name its device (no EGL_EXT_device_query)");
			return None;
		};
		// SAFETY: functions `eglGetProcAddress` returned for these names.
		let (query_display, query_device) = unsafe {
			(
				std::mem::transmute::<*mut c_void, QueryDisplayAttrib>(query_display),
				std::mem::transmute::<*mut c_void, QueryDeviceString>(query_device),
			)
		};
		let mut device: isize = 0;
		// SAFETY: an initialized display and an `EGLAttrib` to fill.
		if unsafe { query_display(state.display, DEVICE, &mut device) } == 0 || device == 0 {
			tracing::debug!("EGL has no device for its display");
			return None;
		}
		let device = device as *mut c_void;
		let node = |name: Int| {
			// SAFETY: the display's device; the string, when there is one,
			// is NUL-terminated and copied before the next EGL call.
			let file = unsafe { query_device(device, name) };
			// SAFETY: as above, not null.
			(!file.is_null()).then(|| unsafe { CStr::from_ptr(file) }.to_owned())
		};
		let render = node(DRM_RENDER_NODE_FILE);
		let primary = node(DRM_DEVICE_FILE).or_else(|| render.as_deref().and_then(primary_of));
		let nodes = DrmNodes { primary, render };
		tracing::debug!(primary = ?nodes.primary, render = ?nodes.render, "EGL device nodes");
		(nodes.primary.is_some() || nodes.render.is_some()).then_some(nodes)
	})
}

/// The primary node of the GPU whose render node is `render`
/// (`/dev/dri/renderD128` → `/dev/dri/card0`), from sysfs.
fn primary_of(render: &CStr) -> Option<CString> {
	let name = std::path::Path::new(render.to_str().ok()?).file_name()?;
	let dir = std::path::Path::new("/sys/class/drm")
		.join(name)
		.join("device/drm");
	std::fs::read_dir(dir)
		.ok()?
		.filter_map(Result::ok)
		.map(|entry| entry.file_name())
		.find(|card| {
			card
				.to_str()
				.and_then(|c| c.strip_prefix("card"))
				.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
		})
		.and_then(|card| CString::new(format!("/dev/dri/{}", card.display())).ok())
}

/// Opens EGL on `display`'s server.
fn open(display: Display) -> Option<State> {
	let Some(lib) = Library::open(&[c"libEGL.so.1", c"libEGL.so"]) else {
		tracing::warn!("libEGL is not installed, GPU frames are not available");
		return None;
	};
	let egl = match Egl::load(lib) {
		Ok(egl) => egl,
		Err(e) => {
			tracing::warn!(error = %e, "libEGL lacks functions, GPU frames are not available");
			return None;
		},
	};
	let proc = |name: &CStr| {
		// SAFETY: a NUL-terminated name.
		let f = unsafe { (egl.eglGetProcAddress)(name.as_ptr()) };
		(!f.is_null()).then_some(f)
	};
	let Some(get_display) = proc(c"eglGetPlatformDisplayEXT") else {
		tracing::warn!("EGL has no eglGetPlatformDisplayEXT, GPU frames are not available");
		return None;
	};
	// SAFETY: the function `eglGetProcAddress` returned for this name.
	let get_display: GetPlatformDisplay = unsafe { std::mem::transmute(get_display) };
	let opened = match display {
		Display::Wayland(wl_display) => {
			// SAFETY: a live `wl_display`; no attributes.
			let display = unsafe { get_display(PLATFORM_WAYLAND, wl_display, std::ptr::null()) };
			importing(&egl, display, "Wayland")
		},
		Display::X11 { connection, screen } => {
			// SAFETY: `EGL_NO_DISPLAY` queries the client extensions; the
			// string, when there is one, is NUL-terminated.
			let client = unsafe {
				let list = (egl.eglQueryString)(std::ptr::null_mut(), EXTENSIONS);
				if list.is_null() {
					String::new()
				} else {
					CStr::from_ptr(list).to_string_lossy().into_owned()
				}
			};
			let has = |name: &str| client.split(' ').any(|e| e == name);
			let xcb = || {
				let attributes = [PLATFORM_XCB_SCREEN, screen, NONE];
				// SAFETY: the host's live `xcb_connection_t` (EGL makes its own
				// requests on it, as the GPU's presentation does); attributes
				// end with `EGL_NONE`.
				let display = unsafe { get_display(PLATFORM_XCB, connection, attributes.as_ptr()) };
				importing(&egl, display, "X11")
			};
			let surfaceless = || {
				// SAFETY: the surfaceless platform takes `EGL_DEFAULT_DISPLAY`;
				// no attributes.
				let display =
					unsafe { get_display(PLATFORM_SURFACELESS, std::ptr::null_mut(), std::ptr::null()) };
				importing(&egl, display, "surfaceless")
			};
			has("EGL_EXT_platform_xcb").then(xcb).flatten().or_else(|| {
				has("EGL_MESA_platform_surfaceless")
					.then(surfaceless)
					.flatten()
			})
		},
	};
	let display = opened?;
	Some(State { egl, display, reader: OnceCell::new() })
}

/// `display` (from `eglGetPlatformDisplayEXT` on the `platform` named),
/// initialized, if it imports GPU buffers with modifiers; terminated when
/// it does not.
fn importing(egl: &Egl, display: *mut c_void, platform: &str) -> Option<*mut c_void> {
	if display.is_null() {
		// SAFETY: `eglGetError` takes no arguments.
		let code = unsafe { (egl.eglGetError)() };
		tracing::warn!(code = %format_args!("{code:#x}"), platform, "cannot get an EGL display");
		return None;
	}
	// SAFETY: a display EGL returned.
	if unsafe { (egl.eglInitialize)(display, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
		// SAFETY: as above.
		let code = unsafe { (egl.eglGetError)() };
		tracing::warn!(code = %format_args!("{code:#x}"), platform, "cannot initialize EGL");
		return None;
	}
	// SAFETY: an initialized display; the string is NUL-terminated.
	let extensions = unsafe { CStr::from_ptr((egl.eglQueryString)(display, EXTENSIONS)) }
		.to_string_lossy()
		.into_owned();
	let has = |name: &str| extensions.split(' ').any(|e| e == name);
	if !has("EGL_EXT_image_dma_buf_import") || !has("EGL_EXT_image_dma_buf_import_modifiers") {
		tracing::warn!(platform, "EGL cannot import GPU buffers with modifiers");
		// SAFETY: the display initialized above, unused from here on.
		unsafe { (egl.eglTerminate)(display) };
		return None;
	}
	tracing::debug!(platform, "EGL opened");
	Some(display)
}

/// Makes the read-back context.
fn reader(state: &State) -> Option<Reader> {
	let egl = &state.egl;
	let proc = |name: &CStr| {
		// SAFETY: a NUL-terminated name.
		let f = unsafe { (egl.eglGetProcAddress)(name.as_ptr()) };
		(!f.is_null()).then_some(f)
	};
	let (Some(create), Some(destroy), Some(target)) = (
		proc(c"eglCreateImageKHR"),
		proc(c"eglDestroyImageKHR"),
		proc(c"glEGLImageTargetTexture2DOES"),
	) else {
		tracing::warn!("EGL lacks the image functions, GPU frames cannot be read back");
		return None;
	};
	// SAFETY: functions `eglGetProcAddress` returned for these names.
	let (create, destroy, target) = unsafe {
		(
			std::mem::transmute::<*mut c_void, CreateImage>(create),
			std::mem::transmute::<*mut c_void, DestroyImage>(destroy),
			std::mem::transmute::<*mut c_void, ImageTarget>(target),
		)
	};
	let Some(gles) = Library::open(&[c"libGLESv2.so.2", c"libGLESv2.so"]) else {
		tracing::warn!("libGLESv2 is not installed, GPU frames cannot be read back");
		return None;
	};
	let gl = match Gl::load(gles) {
		Ok(gl) => gl,
		Err(e) => {
			tracing::warn!(error = %e, "libGLESv2 lacks functions, GPU frames cannot be read back");
			return None;
		},
	};
	let attributes = [CONTEXT_CLIENT_VERSION, 2, NONE];
	// SAFETY: an initialized display; no config (`EGL_KHR_no_config_context`,
	// surfaceless), no sharing.
	let context = unsafe {
		(egl.eglBindAPI)(OPENGL_ES_API);
		(egl.eglCreateContext)(
			state.display,
			std::ptr::null_mut(),
			std::ptr::null_mut(),
			attributes.as_ptr(),
		)
	};
	if context.is_null() {
		// SAFETY: `eglGetError` takes no arguments.
		let code = unsafe { (egl.eglGetError)() };
		tracing::error!(code = %format_args!("{code:#x}"), "cannot create the GLES context");
		return None;
	}
	Some(Reader { gl, context, create, destroy, target })
}

/// Logs the first failure to read a GPU frame back (they repeat per frame
/// while the cause lasts).
fn read_failed(egl: &Egl, step: &'static str) {
	static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	if LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	// SAFETY: `eglGetError` takes no arguments.
	let code = unsafe { (egl.eglGetError)() };
	tracing::error!(
		code = %format_args!("{code:#x}"),
		step,
		"cannot read a GPU frame back (further failures are not logged)"
	);
}

/// `frame`'s pixels as premultiplied RGBA, read back on the GPU; `None`
/// without EGL or when the driver cannot import it.
pub fn read_back(frame: &Dmabuf) -> Option<WebViewSnapshot> {
	let _span =
		tracing::trace_span!("egl_read_back", width = frame.width, height = frame.height).entered();
	STATE.with(|cell| {
		let state = cell.get()?.as_ref()?;
		let reader = state.reader.get_or_init(|| reader(state)).as_ref()?;
		read(state, reader, frame)
	})
}

/// Reads `frame` back with `reader`, restoring the current context after.
fn read(state: &State, reader: &Reader, frame: &Dmabuf) -> Option<WebViewSnapshot> {
	let egl = &state.egl;
	let gl = &reader.gl;
	let mut attributes =
		vec![WIDTH, frame.width as Int, HEIGHT, frame.height as Int, FOURCC, frame.format as Int];
	for (plane, names) in frame.planes.iter().zip(PLANES) {
		attributes.extend_from_slice(&[
			names[0],
			plane.fd,
			names[1],
			plane.offset as Int,
			names[2],
			plane.stride as Int,
		]);
		if plane.modifier != MOD_INVALID {
			attributes.extend_from_slice(&[
				names[3],
				plane.modifier as u32 as Int,
				names[4],
				(plane.modifier >> 32) as u32 as Int,
			]);
		}
	}
	attributes.push(NONE);
	let (width, height) = (frame.width as usize, frame.height as usize);
	let mut rgba = vec![0_u8; width.checked_mul(height)?.checked_mul(4)?];
	// SAFETY: EGL and GLES calls on this thread; the previous current
	// context is saved and restored; every object made here is deleted
	// before returning; `rgba` holds `width * height` RGBA pixels.
	unsafe {
		let previous = (
			(egl.eglGetCurrentDisplay)(),
			(egl.eglGetCurrentSurface)(DRAW),
			(egl.eglGetCurrentSurface)(READ),
			(egl.eglGetCurrentContext)(),
		);
		if (egl.eglMakeCurrent)(
			state.display,
			std::ptr::null_mut(),
			std::ptr::null_mut(),
			reader.context,
		) == 0
		{
			read_failed(egl, "make current");
			return None;
		}
		let image = (reader.create)(
			state.display,
			std::ptr::null_mut(),
			LINUX_DMA_BUF,
			std::ptr::null_mut(),
			attributes.as_ptr(),
		);
		let mut ok = !image.is_null();
		if !ok {
			read_failed(egl, "create image");
		}
		if ok {
			let (mut texture, mut framebuffer) = (0, 0);
			(gl.glGenTextures)(1, &mut texture);
			(gl.glBindTexture)(TEXTURE_2D, texture);
			(reader.target)(TEXTURE_2D, image);
			(gl.glGenFramebuffers)(1, &mut framebuffer);
			(gl.glBindFramebuffer)(FRAMEBUFFER, framebuffer);
			(gl.glFramebufferTexture2D)(FRAMEBUFFER, COLOR_ATTACHMENT0, TEXTURE_2D, texture, 0);
			ok = (gl.glCheckFramebufferStatus)(FRAMEBUFFER) == FRAMEBUFFER_COMPLETE;
			if !ok {
				read_failed(egl, "framebuffer incomplete");
			}
			if ok {
				(gl.glPixelStorei)(PACK_ALIGNMENT, 1);
				(gl.glReadPixels)(
					0,
					0,
					width as i32,
					height as i32,
					RGBA,
					UNSIGNED_BYTE,
					rgba.as_mut_ptr().cast(),
				);
			}
			(gl.glBindFramebuffer)(FRAMEBUFFER, 0);
			(gl.glDeleteFramebuffers)(1, &framebuffer);
			(gl.glDeleteTextures)(1, &texture);
			(reader.destroy)(state.display, image);
		}
		if previous.3.is_null() {
			(egl.eglMakeCurrent)(
				state.display,
				std::ptr::null_mut(),
				std::ptr::null_mut(),
				std::ptr::null_mut(),
			);
		} else {
			(egl.eglMakeCurrent)(previous.0, previous.1, previous.2, previous.3);
		}
		if !ok {
			return None;
		}
	}
	// Formats without alpha (`XRGB`, `XBGR`) read back opaque already.
	Some(WebViewSnapshot { width: frame.width, height: frame.height, rgba })
}
