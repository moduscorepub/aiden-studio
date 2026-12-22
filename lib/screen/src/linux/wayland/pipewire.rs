//! `PipeWire`, loaded at run time (`libpipewire-0.3.so.0`, never linked, so
//! a host without `PipeWire` still runs Aiden): the portal stream's frames on
//! `PipeWire`'s own thread loop.
//!
//! The stream connects to the portal's node over the remote the portal
//! opened, offers 4-byte BGR and RGB formats ([`pod::enum_format`]), and
//! once the producer settles on one asks for mappable buffers with damage
//! and cursor metadata. Each buffer becomes a [`Frame`] for the sink (RGB
//! orders swapped to BGR first), its damage the frame's dirty rectangles,
//! its cursor metadata the pointer's shape and position.

use std::{
	ffi::{CStr, CString, c_char, c_int, c_void},
	os::fd::{IntoRawFd, OwnedFd},
	ptr, slice,
	sync::{Arc, LazyLock},
};

use super::{Status, pod};
use crate::{Failure, FailureKind, Rect, proto::Cursor, source::Frame};

/// The library loaded.
const LIBRARY: &str = "libpipewire-0.3.so.0";

/// `PW_DIRECTION_INPUT`: the stream consumes.
const DIRECTION_INPUT: c_int = 0;
/// `PW_STREAM_FLAG_AUTOCONNECT`.
const STREAM_AUTOCONNECT: c_int = 1 << 0;
/// `PW_STREAM_FLAG_MAP_BUFFERS`: memfd buffers arrive mapped.
const STREAM_MAP_BUFFERS: c_int = 1 << 2;
/// `PW_STREAM_FLAG_DONT_RECONNECT`: when the portal's node goes, the
/// session manager ends this stream instead of linking it elsewhere.
const STREAM_DONT_RECONNECT: c_int = 1 << 7;
/// `PW_STREAM_STATE_ERROR`.
const STATE_ERROR: c_int = -1;
/// `PW_STREAM_STATE_UNCONNECTED`.
const STATE_UNCONNECTED: c_int = 0;
/// `PW_STREAM_STATE_STREAMING`.
const STATE_STREAMING: c_int = 3;
/// `SPA_CHUNK_FLAG_CORRUPTED`: the buffer holds no valid frame (mutter
/// sends pointer-only updates so).
const CHUNK_CORRUPTED: i32 = 1;

/// `struct spa_hook`: a listener's link in its emitter's list; zeroed
/// until added, never moved after.
#[repr(C)]
struct SpaHook {
	/// `struct spa_list link`.
	link:    [*mut c_void; 2],
	/// `struct spa_callbacks cb`: functions, data.
	cb:      [*mut c_void; 2],
	/// `removed`.
	removed: *mut c_void,
	/// `priv`.
	private: *mut c_void,
}

/// A stream callback this listener leaves out.
type Unused = Option<unsafe extern "C" fn()>;

/// `struct pw_stream_events` as of version 0 (every later field is read
/// only by a listener that declares a later version).
#[repr(C)]
struct StreamEvents {
	/// `PW_VERSION_STREAM_EVENTS` the listener was written against.
	version:       u32,
	/// `destroy`.
	destroy:       Unused,
	/// `state_changed`.
	state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
	/// `control_info`.
	control_info:  Unused,
	/// `io_changed`.
	io_changed:    Unused,
	/// `param_changed`.
	param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const u8)>,
	/// `add_buffer`.
	add_buffer:    Unused,
	/// `remove_buffer`.
	remove_buffer: Unused,
	/// `process`.
	process:       Option<unsafe extern "C" fn(*mut c_void)>,
	/// `drained`.
	drained:       Unused,
}

/// The head of `struct pw_buffer` (only ever read through a pointer
/// libpipewire hands out).
#[repr(C)]
struct PwBuffer {
	/// `struct spa_buffer *buffer`.
	buffer: *mut SpaBuffer,
}

/// `struct spa_buffer`.
#[repr(C)]
struct SpaBuffer {
	/// Metadata count.
	n_metas: u32,
	/// Data plane count.
	n_datas: u32,
	/// `struct spa_meta *`.
	metas:   *mut SpaMeta,
	/// `struct spa_data *`.
	datas:   *mut SpaData,
}

/// `struct spa_meta`.
#[repr(C)]
struct SpaMeta {
	/// `SPA_META_*`.
	kind: u32,
	/// Bytes at `data`.
	size: u32,
	/// The metadata.
	data: *mut c_void,
}

/// `struct spa_data`.
#[repr(C)]
struct SpaData {
	/// `SPA_DATA_*`.
	kind:      u32,
	/// `SPA_DATA_FLAG_*`.
	flags:     u32,
	/// The memory's fd.
	fd:        i64,
	/// Where the mapping starts in the fd.
	mapoffset: u32,
	/// Bytes mapped at `data`.
	maxsize:   u32,
	/// The mapped memory (null for DMA-BUFs).
	data:      *mut c_void,
	/// What the buffer holds.
	chunk:     *mut SpaChunk,
}

/// `struct spa_chunk`.
#[repr(C)]
struct SpaChunk {
	/// Where the frame starts in the data.
	offset: u32,
	/// Its bytes (0: none).
	size:   u32,
	/// Bytes per row.
	stride: i32,
	/// `SPA_CHUNK_FLAG_*`.
	flags:  i32,
}

/// `struct spa_meta_cursor`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SpaMetaCursor {
	/// 0: no pointer information in this buffer.
	id:            u32,
	/// Unused.
	flags:         u32,
	/// The pointer's position in frame px.
	position:      [i32; 2],
	/// The image's point at the pointer.
	hotspot:       [i32; 2],
	/// Where a `struct spa_meta_bitmap` follows (0: the shape did not
	/// change).
	bitmap_offset: u32,
}

/// `struct spa_meta_bitmap`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SpaMetaBitmap {
	/// `SPA_VIDEO_FORMAT_*` (0: no image, the pointer is hidden).
	format: u32,
	/// Width, height.
	size:   [u32; 2],
	/// Bytes per row.
	stride: i32,
	/// Where the pixels start, from this struct.
	offset: u32,
}

/// `struct spa_meta_region`: a damaged rectangle.
#[repr(C)]
#[derive(Clone, Copy)]
struct SpaMetaRegion {
	/// Top left.
	position: [i32; 2],
	/// Width, height (0: the list ends).
	size:     [u32; 2],
}

const _: () = assert!(size_of::<SpaHook>() == 6 * size_of::<usize>());
const _: () = assert!(size_of::<SpaMetaCursor>() == pod::CURSOR_SIZE);
const _: () = assert!(size_of::<SpaMetaBitmap>() == pod::BITMAP_SIZE);
const _: () = assert!(size_of::<SpaMetaRegion>() == pod::REGION_SIZE);

/// The libpipewire functions this backend calls.
pub struct Lib {
	/// `pw_thread_loop_new`.
	thread_loop_new:       unsafe extern "C" fn(*const c_char, *const c_void) -> *mut c_void,
	/// `pw_thread_loop_get_loop`.
	thread_loop_get_loop:  unsafe extern "C" fn(*mut c_void) -> *mut c_void,
	/// `pw_thread_loop_start`.
	thread_loop_start:     unsafe extern "C" fn(*mut c_void) -> c_int,
	/// `pw_thread_loop_stop`.
	thread_loop_stop:      unsafe extern "C" fn(*mut c_void),
	/// `pw_thread_loop_destroy`.
	thread_loop_destroy:   unsafe extern "C" fn(*mut c_void),
	/// `pw_thread_loop_lock`.
	thread_loop_lock:      unsafe extern "C" fn(*mut c_void),
	/// `pw_thread_loop_unlock`.
	thread_loop_unlock:    unsafe extern "C" fn(*mut c_void),
	/// `pw_context_new`.
	context_new:           unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void,
	/// `pw_context_destroy`.
	context_destroy:       unsafe extern "C" fn(*mut c_void),
	/// `pw_context_connect_fd`.
	context_connect_fd: unsafe extern "C" fn(*mut c_void, c_int, *mut c_void, usize) -> *mut c_void,
	/// `pw_core_disconnect`.
	core_disconnect:       unsafe extern "C" fn(*mut c_void) -> c_int,
	/// `pw_properties_new_string`.
	properties_new_string: unsafe extern "C" fn(*const c_char) -> *mut c_void,
	/// `pw_stream_new`.
	stream_new: unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> *mut c_void,
	/// `pw_stream_add_listener`.
	stream_add_listener:
		unsafe extern "C" fn(*mut c_void, *mut SpaHook, *const StreamEvents, *mut c_void),
	/// `pw_stream_connect`.
	stream_connect:
		unsafe extern "C" fn(*mut c_void, c_int, u32, c_int, *const *const u8, u32) -> c_int,
	/// `pw_stream_disconnect`.
	stream_disconnect:     unsafe extern "C" fn(*mut c_void) -> c_int,
	/// `pw_stream_destroy`.
	stream_destroy:        unsafe extern "C" fn(*mut c_void),
	/// `pw_stream_dequeue_buffer`.
	stream_dequeue_buffer: unsafe extern "C" fn(*mut c_void) -> *mut PwBuffer,
	/// `pw_stream_queue_buffer`.
	stream_queue_buffer:   unsafe extern "C" fn(*mut c_void, *mut PwBuffer) -> c_int,
	/// Keeps the library loaded (for good: the process may use `PipeWire`
	/// until it exits).
	_library:              libloading::Library,
}

/// libpipewire, loaded and initialised on first use.
static LIB: LazyLock<Result<Lib, String>> = LazyLock::new(Lib::load);

impl Lib {
	/// libpipewire, loaded and initialised.
	///
	/// # Errors
	///
	/// [`FailureKind::Unsupported`] when the host has no libpipewire 0.3.
	pub fn get() -> Result<&'static Self, Failure> {
		LIB.as_ref().map_err(|e| {
			Failure::new(
				FailureKind::Unsupported,
				aiden_i18n::tr!("pipewire.missing", error = aiden_i18n::Arg::display(&e)),
			)
		})
	}

	/// Loads the library and calls `pw_init`.
	fn load() -> Result<Self, String> {
		// SAFETY: loading libpipewire runs its initialisers, which only set
		// up its own state.
		let library = unsafe { libloading::Library::new(LIBRARY) }.map_err(|e| e.to_string())?;
		let init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) =
			symbol(&library, c"pw_init")?;
		let lib = Self {
			thread_loop_new:       symbol(&library, c"pw_thread_loop_new")?,
			thread_loop_get_loop:  symbol(&library, c"pw_thread_loop_get_loop")?,
			thread_loop_start:     symbol(&library, c"pw_thread_loop_start")?,
			thread_loop_stop:      symbol(&library, c"pw_thread_loop_stop")?,
			thread_loop_destroy:   symbol(&library, c"pw_thread_loop_destroy")?,
			thread_loop_lock:      symbol(&library, c"pw_thread_loop_lock")?,
			thread_loop_unlock:    symbol(&library, c"pw_thread_loop_unlock")?,
			context_new:           symbol(&library, c"pw_context_new")?,
			context_destroy:       symbol(&library, c"pw_context_destroy")?,
			context_connect_fd:    symbol(&library, c"pw_context_connect_fd")?,
			core_disconnect:       symbol(&library, c"pw_core_disconnect")?,
			properties_new_string: symbol(&library, c"pw_properties_new_string")?,
			stream_new:            symbol(&library, c"pw_stream_new")?,
			stream_add_listener:   symbol(&library, c"pw_stream_add_listener")?,
			stream_connect:        symbol(&library, c"pw_stream_connect")?,
			stream_disconnect:     symbol(&library, c"pw_stream_disconnect")?,
			stream_destroy:        symbol(&library, c"pw_stream_destroy")?,
			stream_dequeue_buffer: symbol(&library, c"pw_stream_dequeue_buffer")?,
			stream_queue_buffer:   symbol(&library, c"pw_stream_queue_buffer")?,
			_library:              library,
		};
		// SAFETY: `pw_init` takes no arguments when both are null, and is
		// safe to call more than once.
		unsafe { init(ptr::null_mut(), ptr::null_mut()) };
		Ok(lib)
	}
}

/// The function `name` of `library` as `T`.
fn symbol<T: Copy>(library: &libloading::Library, name: &CStr) -> Result<T, String> {
	// SAFETY: every caller names a libpipewire 0.3 function and asks for it
	// as the function pointer type of its C declaration.
	unsafe { library.get::<T>(name.to_bytes_with_nul()) }
		.map(|symbol| *symbol)
		.map_err(|e| e.to_string())
}

/// The listener's callbacks.
static EVENTS: StreamEvents = StreamEvents {
	version:       0,
	destroy:       None,
	state_changed: Some(on_state_changed),
	control_info:  None,
	io_changed:    None,
	param_changed: Some(on_param_changed),
	add_buffer:    None,
	remove_buffer: None,
	process:       Some(on_process),
	drained:       None,
};

/// A capture stream on its own `PipeWire` thread loop; dropping it stops the
/// thread and frees everything.
pub struct Capture {
	/// The library.
	lib:         &'static Lib,
	/// `struct pw_thread_loop *`.
	thread_loop: *mut c_void,
	/// `struct pw_context *`.
	context:     *mut c_void,
	/// `struct pw_core *`: the portal's remote.
	core:        *mut c_void,
	/// `struct pw_stream *`.
	stream:      *mut c_void,
	/// The listener's state, owned (`Box::into_raw`).
	state:       *mut State,
}

// SAFETY: the handles are used only on the thread that owns the capture
// with the thread loop locked, or once its thread stopped; the loop thread
// alone touches `state` while it runs.
unsafe impl Send for Capture {}

impl Capture {
	/// Streams node `node` of the `PipeWire` remote `fd` (from
	/// `OpenPipeWireRemote`) into `status`'s sink, preferring frames of
	/// `preferred` size.
	pub fn start(
		lib: &'static Lib,
		fd: OwnedFd,
		node: u32,
		preferred: (u32, u32),
		status: Arc<Status>,
	) -> Result<Self, Failure> {
		let _span = tracing::debug_span!("pipewire_start", node).entered();
		let mut capture = Self {
			lib,
			thread_loop: ptr::null_mut(),
			context: ptr::null_mut(),
			core: ptr::null_mut(),
			stream: ptr::null_mut(),
			state: ptr::null_mut(),
		};
		// SAFETY: each handle comes from the call before it and is checked;
		// `Drop` frees whatever was made if a later step fails.
		unsafe {
			capture.thread_loop = (lib.thread_loop_new)(c"aiden-screen".as_ptr(), ptr::null());
			if capture.thread_loop.is_null() {
				return Err(Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!("pipewire.thread_loop"),
				));
			}
			let main_loop = (lib.thread_loop_get_loop)(capture.thread_loop);
			capture.context = (lib.context_new)(main_loop, ptr::null_mut(), 0);
			if capture.context.is_null() {
				return Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.context")));
			}
			if (lib.thread_loop_start)(capture.thread_loop) < 0 {
				return Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.thread")));
			}
			(lib.thread_loop_lock)(capture.thread_loop);
			let connected = capture.connect(fd, node, preferred, status);
			(lib.thread_loop_unlock)(capture.thread_loop);
			connected?;
		}
		Ok(capture)
	}

	/// Connects the remote and the stream.
	///
	/// # Safety
	///
	/// The thread loop is locked and the context made.
	unsafe fn connect(
		&mut self,
		fd: OwnedFd,
		node: u32,
		(width, height): (u32, u32),
		status: Arc<Status>,
	) -> Result<(), Failure> {
		let lib = self.lib;
		let name =
			CString::new(aiden_i18n::tr!("pipewire.stream_name").as_bytes()).map_err(|_| {
				Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.create_stream"))
			})?;
		// SAFETY: the caller holds the loop's lock; every handle passed is
		// one this capture made and checked, and the listener's state stays
		// at its address until `Drop` frees it after destroying the stream.
		unsafe {
			// The core owns the fd from here, closing it when it disconnects.
			self.core = (lib.context_connect_fd)(self.context, fd.into_raw_fd(), ptr::null_mut(), 0);
			if self.core.is_null() {
				return Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.remote")));
			}
			let properties = (lib.properties_new_string)(
				c"media.type=Video media.category=Capture media.role=Screen".as_ptr(),
			);
			self.stream = (lib.stream_new)(self.core, name.as_ptr(), properties);
			if self.stream.is_null() {
				return Err(Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!("pipewire.create_stream"),
				));
			}
			self.state = Box::into_raw(Box::new(State::new(lib, self.stream, status)));
			(lib.stream_add_listener)(
				self.stream,
				&raw mut (*self.state).hook,
				&raw const EVENTS,
				self.state.cast(),
			);
			// Everything up front: buffer and metadata parameters sent once
			// the format is known would renegotiate the buffers, losing the
			// frame a producer sends first (and a still screen sends no
			// other).
			let pods = [
				pod::enum_format(width, height),
				pod::buffers(),
				pod::meta_cursor(),
				pod::meta_damage(),
			];
			let params = pods.each_ref().map(pod::Pod::as_ptr);
			let flags = STREAM_AUTOCONNECT | STREAM_MAP_BUFFERS | STREAM_DONT_RECONNECT;
			let result = (lib.stream_connect)(
				self.stream,
				DIRECTION_INPUT,
				node,
				flags,
				params.as_ptr(),
				params.len() as u32,
			);
			if result < 0 {
				let error = std::io::Error::from_raw_os_error(-result);
				return Err(Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!(
						"pipewire.connect_stream",
						error = aiden_i18n::Arg::display(&error)
					),
				));
			}
		}
		Ok(())
	}
}

impl Drop for Capture {
	fn drop(&mut self) {
		let _span = tracing::debug_span!("pipewire_stop").entered();
		let lib = self.lib;
		// SAFETY: the stream and core go with the loop locked; the loop's
		// thread has stopped before the context, the loop and the
		// listener's state are freed. Null handles were never made.
		unsafe {
			if !self.thread_loop.is_null() {
				(lib.thread_loop_lock)(self.thread_loop);
				if !self.stream.is_null() {
					(lib.stream_disconnect)(self.stream);
					(lib.stream_destroy)(self.stream);
				}
				if !self.core.is_null() {
					(lib.core_disconnect)(self.core);
				}
				(lib.thread_loop_unlock)(self.thread_loop);
				(lib.thread_loop_stop)(self.thread_loop);
			}
			if !self.context.is_null() {
				(lib.context_destroy)(self.context);
			}
			if !self.thread_loop.is_null() {
				(lib.thread_loop_destroy)(self.thread_loop);
			}
			if !self.state.is_null() {
				drop(Box::from_raw(self.state));
			}
		}
	}
}

/// The pixel format negotiated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Negotiated {
	/// Red and blue trade places on the way to the sink (RGB orders).
	swap:   bool,
	/// Frame width in px.
	width:  u32,
	/// Frame height in px.
	height: u32,
}

impl Negotiated {
	/// How frames of `format` reach the sink: `BGRx` and `BGRA` as they are,
	/// `RGBx` and `RGBA` swapped; `None` for anything else.
	const fn of(format: pod::VideoFormat) -> Option<Self> {
		let swap = match format.format {
			pod::VIDEO_BGRX | pod::VIDEO_BGRA => false,
			pod::VIDEO_RGBX | pod::VIDEO_RGBA => true,
			_ => return None,
		};
		if format.width == 0 || format.height == 0 {
			return None;
		}
		Some(Self { swap, width: format.width, height: format.height })
	}
}

/// What the stream's callbacks keep, on the loop's thread.
struct State {
	/// The library.
	lib:       &'static Lib,
	/// The stream.
	stream:    *mut c_void,
	/// The listener's hook.
	hook:      SpaHook,
	/// Where frames go.
	status:    Arc<Status>,
	/// The format negotiated, once it is.
	format:    Option<Negotiated>,
	/// The next frame must be whole (the previous one's damage was lost).
	full:      bool,
	/// The last frame, swapped to BGR (RGB formats only).
	swapped:   Vec<u8>,
	/// The current buffer's damage.
	dirty:     Vec<Rect>,
	/// The pointer shape last sent.
	cursor:    Option<Shape>,
	/// The pointer position last sent.
	cursor_at: Option<[i32; 2]>,
}

impl State {
	/// The state of a new `stream`.
	const fn new(lib: &'static Lib, stream: *mut c_void, status: Arc<Status>) -> Self {
		Self {
			lib,
			stream,
			hook: SpaHook {
				link:    [ptr::null_mut(); 2],
				cb:      [ptr::null_mut(); 2],
				removed: ptr::null_mut(),
				private: ptr::null_mut(),
			},
			status,
			format: None,
			full: true,
			swapped: Vec::new(),
			dirty: Vec::new(),
			cursor: None,
			cursor_at: None,
		}
	}

	/// The producer settled on `format` (`None`: cleared).
	fn format_changed(&mut self, format: Option<pod::VideoFormat>) {
		let Some(format) = format else {
			self.format = None;
			return;
		};
		let Some(negotiated) = Negotiated::of(format) else {
			self
				.status
				.fail(Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.no_format")));
			return;
		};
		tracing::debug!(
			format = format.format,
			width = format.width,
			height = format.height,
			"pipewire format"
		);
		self.format = Some(negotiated);
		self.full = true;
		self.status.set_frame(format.width, format.height);
	}

	/// Hands `buffer` to the sink: the pointer, then the frame.
	///
	/// # Safety
	///
	/// `buffer` is a buffer the stream dequeued, not yet queued back.
	unsafe fn buffer(&mut self, buffer: &SpaBuffer) {
		// SAFETY: as the caller promises, the buffer's metadata and data stay
		// mapped until it is queued back.
		let metas = unsafe { slice_or_empty(buffer.metas, buffer.n_metas) };
		// SAFETY: as above.
		unsafe { self.cursor(metas) };
		let Some(format) = self.format else { return };
		// SAFETY: as above.
		let datas = unsafe { slice_or_empty(buffer.datas, buffer.n_datas) };
		let Some(data) = datas
			.first()
			.filter(|data| !data.data.is_null() && !data.chunk.is_null())
		else {
			// Not mapped (a DMA-BUF): this frame's damage is lost.
			self.full = true;
			return;
		};
		// SAFETY: a mapped data plane's chunk is valid while the buffer is.
		let chunk = unsafe { &*data.chunk };
		if chunk.size == 0 || chunk.flags & CHUNK_CORRUPTED != 0 {
			// A pointer-only update: the picture did not change.
			return;
		}
		let (width, height) = (format.width as usize, format.height as usize);
		let stride = usize::try_from(chunk.stride)
			.ok()
			.filter(|&stride| stride > 0)
			.unwrap_or(width * 4);
		let offset = chunk.offset as usize;
		if stride < width * 4 || offset + stride * height > data.maxsize as usize {
			tracing::trace!(stride, offset, maxsize = data.maxsize, "frame does not fit its buffer");
			self.full = true;
			return;
		}
		// SAFETY: checked above: the frame lies within the `maxsize` bytes
		// mapped at `data`.
		let pixels =
			unsafe { slice::from_raw_parts(data.data.cast::<u8>().add(offset), stride * height) };
		self.dirty.clear();
		if !self.full {
			// SAFETY: as for the metadata above.
			unsafe { damage(metas, format.width, format.height, &mut self.dirty) };
		}
		self.full = false;
		let frame = if format.swap {
			swap_red_blue(pixels, stride, width, height, &self.dirty, &mut self.swapped);
			Frame {
				width:  format.width,
				height: format.height,
				stride: width * 4,
				pixels: &self.swapped,
				dirty:  &self.dirty,
			}
		} else {
			Frame { width: format.width, height: format.height, stride, pixels, dirty: &self.dirty }
		};
		self.status.sink.frame(&frame);
	}

	/// The pointer's shape and position from the cursor metadata in
	/// `metas`, sent when they change.
	///
	/// # Safety
	///
	/// `metas` belong to a dequeued buffer.
	unsafe fn cursor(&mut self, metas: &[SpaMeta]) {
		let Some(meta) = metas
			.iter()
			.find(|meta| meta.kind == pod::META_CURSOR && !meta.data.is_null())
		else {
			return;
		};
		let size = meta.size as usize;
		if size < pod::CURSOR_SIZE {
			return;
		}
		// SAFETY: the metadata holds at least a whole `spa_meta_cursor`.
		let cursor = unsafe { ptr::read_unaligned(meta.data.cast::<SpaMetaCursor>()) };
		if cursor.id == 0 {
			return;
		}
		let offset = cursor.bitmap_offset as usize;
		if offset != 0 && offset + pod::BITMAP_SIZE <= size {
			// SAFETY: the bitmap lies within the metadata's `size` bytes.
			let bytes =
				unsafe { slice::from_raw_parts(meta.data.cast::<u8>().add(offset), size - offset) };
			if let Some(shape) = cursor_shape(bytes, cursor.hotspot)
				&& self.cursor.as_ref() != Some(&shape)
			{
				self.status.sink.cursor(match &shape {
					Shape::Hidden => None,
					Shape::Image(image) => Some(image.clone()),
				});
				self.cursor = Some(shape);
			}
		}
		if self.cursor_at != Some(cursor.position) {
			self.cursor_at = Some(cursor.position);
			self
				.status
				.sink
				.cursor_at(cursor.position[0] as f32, cursor.position[1] as f32);
		}
	}
}

/// `len` items at `items`, or none when it is null.
///
/// # Safety
///
/// A non-null `items` points at `len` valid items that outlive the slice.
const unsafe fn slice_or_empty<'a, T>(items: *const T, len: u32) -> &'a [T] {
	if items.is_null() {
		&[]
	} else {
		// SAFETY: as the caller promises.
		unsafe { slice::from_raw_parts(items, len as usize) }
	}
}

/// The damage metadata in `metas` as rectangles of a `width` × `height`
/// frame, into `dirty` (left empty when there is none: all may have
/// changed).
///
/// # Safety
///
/// `metas` belong to a dequeued buffer.
unsafe fn damage(metas: &[SpaMeta], width: u32, height: u32, dirty: &mut Vec<Rect>) {
	let Some(meta) = metas
		.iter()
		.find(|meta| meta.kind == pod::META_VIDEO_DAMAGE && !meta.data.is_null())
	else {
		return;
	};
	for index in 0..meta.size as usize / pod::REGION_SIZE {
		// SAFETY: `index` regions fit in the metadata's `size` bytes.
		let region = unsafe { ptr::read_unaligned(meta.data.cast::<SpaMetaRegion>().add(index)) };
		if region.size[0] == 0 || region.size[1] == 0 {
			break;
		}
		if let Some(rect) = clip(region, width, height) {
			dirty.push(rect);
		}
	}
}

/// `region` within a `width` × `height` frame; `None` when outside.
fn clip(region: SpaMetaRegion, width: u32, height: u32) -> Option<Rect> {
	let [x, y] = region.position.map(i64::from);
	let [w, h] = region.size.map(i64::from);
	let (left, top) = (x.max(0), y.max(0));
	let (right, bottom) = ((x + w).min(i64::from(width)), (y + h).min(i64::from(height)));
	(right > left && bottom > top).then(|| Rect {
		x:      left as u32,
		y:      top as u32,
		width:  (right - left) as u32,
		height: (bottom - top) as u32,
	})
}

/// Copies the RGB-ordered frame `src` (rows `stride` apart) into `dst` as
/// BGR rows of `width × 4` bytes, only within `dirty` when `dst` already
/// holds the previous frame (all of it otherwise, or when `dirty` is
/// empty).
fn swap_red_blue(
	src: &[u8],
	stride: usize,
	width: usize,
	height: usize,
	dirty: &[Rect],
	dst: &mut Vec<u8>,
) {
	let row = width * 4;
	let whole = [Rect { x: 0, y: 0, width: width as u32, height: height as u32 }];
	let rects = if dst.len() == row * height && !dirty.is_empty() {
		dirty
	} else {
		dst.resize(row * height, 0);
		&whole
	};
	for rect in rects {
		let (x, w) = (rect.x as usize * 4, rect.width as usize * 4);
		for y in rect.y as usize..(rect.y + rect.height) as usize {
			let from = &src[y * stride + x..y * stride + x + w];
			let to = &mut dst[y * row + x..y * row + x + w];
			for (to, from) in to
				.as_chunks_mut::<4>()
				.0
				.iter_mut()
				.zip(from.as_chunks::<4>().0)
			{
				*to = [from[2], from[1], from[0], from[3]];
			}
		}
	}
}

/// The pointer's shape as cursor metadata gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
	/// No image: the pointer is hidden.
	Hidden,
	/// This image.
	Image(Cursor),
}

/// The pointer shape a cursor bitmap describes: `bytes` start at its
/// `spa_meta_bitmap` and run to the end of the metadata; `None` when
/// unreadable (the previous shape stays).
///
/// Bitmaps with alpha are premultiplied (mutter and `KWin` draw them so);
/// the protocol's cursors are straight.
fn cursor_shape(bytes: &[u8], hotspot: [i32; 2]) -> Option<Shape> {
	if bytes.len() < pod::BITMAP_SIZE {
		return None;
	}
	// SAFETY: `bytes` holds a whole `spa_meta_bitmap`, read unaligned.
	let bitmap = unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<SpaMetaBitmap>()) };
	let [width, height] = bitmap.size;
	if bitmap.format == 0 || width == 0 || height == 0 {
		return Some(Shape::Hidden);
	}
	// Where red, green, blue and alpha sit in a pixel.
	let (order, alpha) = match bitmap.format {
		pod::VIDEO_RGBA => ([0, 1, 2], Some(3)),
		pod::VIDEO_BGRA => ([2, 1, 0], Some(3)),
		pod::VIDEO_ARGB => ([1, 2, 3], Some(0)),
		pod::VIDEO_ABGR => ([3, 2, 1], Some(0)),
		pod::VIDEO_RGBX => ([0, 1, 2], None),
		pod::VIDEO_BGRX => ([2, 1, 0], None),
		_ => return None,
	};
	let (w, h) = (width as usize, height as usize);
	let stride = usize::try_from(bitmap.stride)
		.ok()
		.filter(|&stride| stride >= w * 4)
		.unwrap_or(w * 4);
	let start = bitmap.offset as usize;
	let pixels = bytes.get(start..start.checked_add(stride * (h - 1) + w * 4)?)?;
	let mut rgba = Vec::with_capacity(w * h * 4);
	for row in pixels.chunks(stride).take(h) {
		for pixel in row[..w * 4].as_chunks::<4>().0 {
			let a = alpha.map_or(255, |at| pixel[at]);
			for at in order {
				rgba.push(straight(pixel[at], a));
			}
			rgba.push(a);
		}
	}
	Some(Shape::Image(Cursor { width, height, hotspot: hotspot.map(|at| at.max(0) as u32), rgba }))
}

/// The straight value of premultiplied channel `c` at alpha `a`.
fn straight(c: u8, a: u8) -> u8 {
	match a {
		0 => 0,
		255 => c,
		a => ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8,
	}
}

/// `state_changed`: an error or the stream's end fails the session.
unsafe extern "C" fn on_state_changed(
	data: *mut c_void,
	old: c_int,
	state: c_int,
	error: *const c_char,
) {
	// SAFETY: `data` is the listener's `State`, alive until the stream is
	// destroyed; callbacks run one at a time on the loop's thread.
	let this = unsafe { &*data.cast::<State>() };
	match state {
		STATE_ERROR => {
			let error = if error.is_null() {
				aiden_i18n::tr!("pipewire.unknown_error")
			} else {
				// SAFETY: a non-null error is a nul-terminated string for the
				// duration of the callback.
				unsafe { CStr::from_ptr(error) }.to_string_lossy()
			};
			this.status.fail(Failure::new(
				FailureKind::DisplayGone,
				aiden_i18n::tr!("pipewire.stream_failed", error = error),
			));
		},
		STATE_UNCONNECTED if old != STATE_UNCONNECTED => this
			.status
			.fail(Failure::new(FailureKind::DisplayGone, aiden_i18n::tr!("pipewire.ended"))),
		STATE_STREAMING => tracing::debug!("pipewire streaming"),
		_ => {},
	}
}

/// `param_changed`: the format the producer settled on.
unsafe extern "C" fn on_param_changed(data: *mut c_void, id: u32, param: *const u8) {
	if id != pod::PARAM_FORMAT {
		return;
	}
	// SAFETY: as in `on_state_changed`.
	let this = unsafe { &mut *data.cast::<State>() };
	let format = (!param.is_null()).then(|| {
		// SAFETY: a POD is its body's size, its type and that many bytes.
		let size = unsafe { ptr::read_unaligned(param.cast::<u32>()) } as usize + 8;
		// SAFETY: as above.
		pod::video_format(unsafe { slice::from_raw_parts(param, size) })
	});
	match format {
		None => this.format_changed(None),
		Some(Some(format)) => this.format_changed(Some(format)),
		Some(None) => this
			.status
			.fail(Failure::new(FailureKind::Other, aiden_i18n::tr!("pipewire.bad_format"))),
	}
}

/// `process`: every buffer waiting goes to the sink, in order.
unsafe extern "C" fn on_process(data: *mut c_void) {
	// SAFETY: as in `on_state_changed`.
	let this = unsafe { &mut *data.cast::<State>() };
	let _span = tracing::trace_span!("pipewire_frame").entered();
	loop {
		// SAFETY: on the loop's thread with the stream alive.
		let buffer = unsafe { (this.lib.stream_dequeue_buffer)(this.stream) };
		if buffer.is_null() {
			break;
		}
		// SAFETY: a dequeued buffer and its `spa_buffer` stay valid until
		// queued back.
		let spa = unsafe { (*buffer).buffer };
		if !spa.is_null()
			&& !this
				.status
				.closing
				.load(std::sync::atomic::Ordering::Acquire)
		{
			// SAFETY: as above.
			unsafe { this.buffer(&*spa) };
		}
		// SAFETY: queues back the buffer dequeued above.
		unsafe { (this.lib.stream_queue_buffer)(this.stream, buffer) };
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn takes_bgr_as_is_and_swaps_rgb() {
		let format = |format| pod::VideoFormat { format, width: 640, height: 480 };
		let negotiated = |format| Negotiated::of(format).map(|negotiated| negotiated.swap);
		assert_eq!(negotiated(format(pod::VIDEO_BGRX)), Some(false));
		assert_eq!(negotiated(format(pod::VIDEO_BGRA)), Some(false));
		assert_eq!(negotiated(format(pod::VIDEO_RGBX)), Some(true));
		assert_eq!(negotiated(format(pod::VIDEO_RGBA)), Some(true));
		// Anything else (xRGB, YUV…) is not taken.
		assert_eq!(negotiated(format(9)), None);
		assert_eq!(negotiated(format(2)), None);
		assert_eq!(
			negotiated(pod::VideoFormat { format: pod::VIDEO_BGRX, width: 0, height: 480 }),
			None
		);
	}

	#[test]
	fn rgb_frames_become_bgr_where_they_changed() {
		// 2×2 RGBx with a 12-byte stride (4 bytes of row padding).
		let mut src = vec![
			1, 2, 3, 0, 4, 5, 6, 0, 99, 99, 99, 99, //
			7, 8, 9, 0, 10, 11, 12, 0, 99, 99, 99, 99,
		];
		let mut dst = Vec::new();
		swap_red_blue(&src, 12, 2, 2, &[], &mut dst);
		assert_eq!(dst, [3, 2, 1, 0, 6, 5, 4, 0, 9, 8, 7, 0, 12, 11, 10, 0]);
		// Only the damaged pixel is copied again.
		src[16..20].copy_from_slice(&[40, 50, 60, 0]);
		src[0] = 100;
		let dirty = [Rect { x: 1, y: 1, width: 1, height: 1 }];
		swap_red_blue(&src, 12, 2, 2, &dirty, &mut dst);
		assert_eq!(dst, [3, 2, 1, 0, 6, 5, 4, 0, 9, 8, 7, 0, 60, 50, 40, 0]);
		// A new size starts over whole, whatever the damage.
		swap_red_blue(&src[..8], 8, 2, 1, &dirty, &mut dst);
		assert_eq!(dst, [3, 2, 100, 0, 6, 5, 4, 0]);
	}

	#[test]
	fn damage_is_clipped_to_the_frame() {
		let region = |x, y, w, h| SpaMetaRegion { position: [x, y], size: [w, h] };
		assert_eq!(
			clip(region(10, 20, 30, 40), 100, 100),
			Some(Rect { x: 10, y: 20, width: 30, height: 40 })
		);
		assert_eq!(
			clip(region(-5, 90, 20, 20), 100, 100),
			Some(Rect { x: 0, y: 90, width: 15, height: 10 })
		);
		assert_eq!(clip(region(100, 0, 5, 5), 100, 100), None);
	}

	/// A bitmap metadata of `format`, `width` × `height`, pixels right after
	/// the header.
	fn bitmap(format: u32, width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
		let header = SpaMetaBitmap {
			format,
			size: [width, height],
			stride: width as i32 * 4,
			offset: pod::BITMAP_SIZE as u32,
		};
		// SAFETY: a plain `repr(C)` struct of integers, read as its bytes.
		let mut bytes =
			unsafe { slice::from_raw_parts((&raw const header).cast::<u8>(), pod::BITMAP_SIZE) }
				.to_vec();
		bytes.extend_from_slice(pixels);
		bytes
	}

	#[test]
	fn cursor_bitmaps_become_straight_rgba() {
		// Premultiplied BGRA: opaque blue, half-transparent red, clear.
		let image = |bytes: &[u8], hotspot| match cursor_shape(bytes, hotspot) {
			Some(Shape::Image(image)) => image,
			other => panic!("not an image: {other:?}"),
		};
		let bytes = bitmap(pod::VIDEO_BGRA, 3, 1, &[255, 0, 0, 255, 0, 0, 128, 128, 0, 0, 0, 0]);
		let shape = image(&bytes, [1, 2]);
		assert_eq!((shape.width, shape.height, shape.hotspot), (3, 1, [1, 2]));
		assert_eq!(shape.rgba, [0, 0, 255, 255, 255, 0, 0, 128, 0, 0, 0, 0]);
		// Premultiplied RGBA (mutter's).
		let shape = image(&bitmap(pod::VIDEO_RGBA, 1, 1, &[64, 32, 0, 128]), [0, 0]);
		assert_eq!(shape.rgba, [128, 64, 0, 128]);
		// No format or no size: hidden.
		assert_eq!(cursor_shape(&bitmap(0, 0, 0, &[]), [0, 0]), Some(Shape::Hidden));
		// Pixels missing, or a format with no RGB: unreadable.
		assert_eq!(cursor_shape(&bitmap(pod::VIDEO_RGBA, 2, 2, &[0; 12]), [0, 0]), None);
		assert_eq!(cursor_shape(&bitmap(2, 1, 1, &[0; 4]), [0, 0]), None);
	}
}
