//! The parts of GLib and GObject the web engines need, and the default
//! `GMainContext` driven from the host's own poll loop: the loop asks the
//! context for its descriptors and deadline before it sleeps
//! ([`Glib::prepare`]) and dispatches what became ready after
//! ([`Glib::dispatch`]), so the engines' sources (their IPC with the web
//! processes, timers, GDK's own Wayland connection) run on the main thread
//! without a second loop.

use std::{
	any::Any,
	cell::{Cell, RefCell},
	collections::HashMap,
	ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
};

use aiden_thread::{Qos, pool};

use crate::dl::{Library, api};

/// `GClassInitFunc`.
type ClassInit = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// `GTypeQuery`.
#[repr(C)]
#[derive(Default)]
pub struct TypeQuery {
	type_id:       usize,
	type_name:     *const c_char,
	class_size:    c_uint,
	instance_size: c_uint,
}

/// `GObjectClass` (the same size in every GLib 2).
#[repr(C)]
pub struct ObjectClass {
	/// `GTypeClass`.
	type_class:             usize,
	/// `construct_properties`.
	construct_properties:   *mut c_void,
	/// `constructor` to `constructed`.
	functions:              [*mut c_void; 8],
	/// `flags`.
	flags:                  usize,
	/// `n_construct_properties`.
	n_construct_properties: usize,
	/// `pspecs`.
	pspecs:                 *mut c_void,
	/// `n_pspecs`.
	n_pspecs:               usize,
	/// Reserved.
	pdummy:                 [*mut c_void; 3],
}

/// A `GCallback`: any handler, cast to the signal's signature by GObject.
pub type Callback = unsafe extern "C" fn();

/// `GDestroyNotify`.
pub type Destroy = unsafe extern "C" fn(*mut c_void);

/// `GSourceFunc`.
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> c_int;

/// `GAsyncReadyCallback`: the source object, the `GAsyncResult`, the data.
pub type AsyncReady = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

/// `GPollFD`, what a main context waits on: a file descriptor on Unix,
/// where it is `pollfd`.
#[cfg(unix)]
pub type PollFd = libc::pollfd;

/// `GPollFD`, what a main context waits on: a waitable handle on Windows.
#[cfg(windows)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct PollFd {
	/// The handle (64 bits wide on 64-bit Windows).
	pub fd:      i64,
	/// What to wait for.
	pub events:  u16,
	/// What happened.
	pub revents: u16,
}

/// A [`PollFd`] that waits on nothing.
#[cfg(unix)]
const IDLE: PollFd = PollFd { fd: -1, events: 0, revents: 0 };
/// A [`PollFd`] that waits on nothing.
#[cfg(windows)]
const IDLE: PollFd = PollFd { fd: 0, events: 0, revents: 0 };

/// `GList`.
#[repr(C)]
pub struct GList {
	/// The element.
	pub data: *mut c_void,
	/// The next link.
	pub next: *mut Self,
	/// The previous link.
	pub prev: *mut Self,
}

/// `GError`.
#[repr(C)]
pub struct GError {
	/// Its domain quark.
	pub domain:  u32,
	/// The domain's code.
	pub code:    c_int,
	/// What went wrong.
	pub message: *const c_char,
}

api! {
	/// GLib and GObject functions.
	pub struct Api {
		fn g_type_query(usize, *mut TypeQuery);
		fn g_type_register_static_simple(usize, *const c_char, c_uint, ClassInit, c_uint, Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>, c_uint) -> usize;
		fn g_main_context_default() -> *mut c_void;
		fn g_main_context_acquire(*mut c_void) -> c_int;
		fn g_main_context_prepare(*mut c_void, *mut c_int) -> c_int;
		fn g_main_context_query(*mut c_void, c_int, *mut c_int, *mut PollFd, c_int) -> c_int;
		fn g_main_context_check(*mut c_void, c_int, *mut PollFd, c_int) -> c_int;
		fn g_main_context_dispatch(*mut c_void);
		#[cfg_attr(
			target_os = "linux",
			expect(dead_code, reason = "the Linux hosts wait in their own poll loop")
		)]
		fn g_poll(*mut PollFd, c_uint, c_int) -> c_int;
		fn g_signal_connect_data(*mut c_void, *const c_char, Callback, *mut c_void, Option<Destroy>, c_uint) -> u64;
		fn g_signal_handlers_disconnect_matched(*mut c_void, c_uint, c_uint, u32, *mut c_void, *mut c_void, *mut c_void) -> c_uint;
		fn g_object_ref(*mut c_void) -> *mut c_void;
		fn g_object_unref(*mut c_void);
		fn g_object_ref_sink(*mut c_void) -> *mut c_void;
		fn g_free(*mut c_void);
		fn g_error_free(*mut GError);
		fn g_idle_add_full(c_int, SourceFunc, *mut c_void, Option<Destroy>) -> c_uint;
		fn g_timeout_add_full(c_int, c_uint, SourceFunc, *mut c_void, Option<Destroy>) -> c_uint;
		fn g_source_remove(c_uint) -> c_int;
		fn g_variant_dict_new(*mut c_void) -> *mut c_void;
		fn g_variant_dict_insert_value(*mut c_void, *const c_char, *mut c_void);
		fn g_variant_dict_end(*mut c_void) -> *mut c_void;
		fn g_variant_dict_unref(*mut c_void);
		fn g_variant_new_string(*const c_char) -> *mut c_void;
		fn g_variant_ref_sink(*mut c_void) -> *mut c_void;
		fn g_variant_unref(*mut c_void);
		fn g_bytes_new(*const c_void, usize) -> *mut c_void;
		fn g_bytes_unref(*mut c_void);
		fn g_list_free(*mut GList);
		fn g_date_time_new_from_unix_utc(i64) -> *mut c_void;
		fn g_date_time_to_unix(*mut c_void) -> i64;
		fn g_date_time_unref(*mut c_void);
		fn g_quark_to_string(u32) -> *const c_char;
		fn g_get_user_special_dir(c_uint) -> *const c_char;
	}
}

/// `G_PRIORITY_DEFAULT`.
const PRIORITY_DEFAULT: c_int = 0;

/// What runs on the main thread with a worker's result.
type AfterWork = Box<dyn FnOnce(Box<dyn Any + Send>)>;

thread_local! {
	/// What runs on the main thread once work [`Glib::off_main`] started
	/// is done, by ticket.
	static AFTER_WORK: RefCell<HashMap<u64, AfterWork>> = RefCell::new(HashMap::new());
	/// The last ticket given.
	static TICKETS: Cell<u64> = const { Cell::new(0) };
}

/// `G_SIGNAL_MATCH_DATA`.
const MATCH_DATA: c_uint = 1 << 4;
/// `G_CONNECT_AFTER`.
const CONNECT_AFTER: c_uint = 1;
/// `G_USER_DIRECTORY_DOWNLOAD`.
pub const USER_DIRECTORY_DOWNLOAD: c_uint = 2;

/// The loaded GLib.
pub struct Glib {
	/// The engine exporting these symbols.
	#[cfg(target_os = "linux")]
	pub library: Library,
	/// Its functions.
	pub api:     Api,
	/// The default main context (acquired by the main thread).
	context:     *mut c_void,
	/// Its descriptors for the current poll, and the priority it prepared.
	polled:      RefCell<(Vec<PollFd>, c_int)>,
}

impl Glib {
	/// GLib through `lib` (an engine linking it), the default main context
	/// acquired for this (the main) thread.
	pub fn load(lib: Library) -> Result<Self, String> {
		let api = Api::load(lib)?;
		// SAFETY: the default context always exists; acquiring it on the
		// main thread makes this thread its owner.
		let context = unsafe { (api.g_main_context_default)() };
		// SAFETY: as above.
		let acquired = unsafe { (api.g_main_context_acquire)(context) };
		if acquired == 0 {
			tracing::warn!("cannot acquire the glib main context for the main thread");
		} else {
			tracing::debug!("glib main context acquired");
		}
		Ok(Self {
			#[cfg(target_os = "linux")]
			library: lib,
			api,
			context,
			polled: RefCell::new((Vec::new(), 0)),
		})
	}

	/// Derives `name` from `parent` without adding instance storage. Only
	/// install the vtable if the parent's class has room for it.
	pub fn register(
		&self,
		parent: usize,
		name: &'static CStr,
		needs: usize,
		class_init: ClassInit,
	) -> Result<usize, String> {
		let mut query = TypeQuery::default();
		// SAFETY: a registered type and a query to fill.
		unsafe { (self.api.g_type_query)(parent, &mut query) };
		if query.type_id == 0 || (query.class_size as usize) < needs {
			return Err(format!("incompatible parent class for {}", name.to_string_lossy()));
		}
		// SAFETY: a derivable parent, static name and class initializer.
		// Both sizes are the parent's; the instance needs no initializer.
		let registered = unsafe {
			(self.api.g_type_register_static_simple)(
				parent,
				name.as_ptr(),
				query.class_size,
				class_init,
				query.instance_size,
				None,
				0,
			)
		};
		if registered == 0 {
			return Err(format!("cannot register {}", name.to_string_lossy()));
		}
		Ok(registered)
	}

	/// Whether `error` (a `load-failed` signal's) only hands a video or
	/// audio file opened as the page over to the media document that plays
	/// it (`WILL_HANDLE_LOAD` of the media error domain, named the plug-in
	/// domain before WebKit 2.40): nothing failed.
	///
	/// # Safety
	/// `error` is null or a live `GError`.
	pub unsafe fn media_handover(&self, error: *const GError) -> bool {
		/// `WEBKIT_MEDIA_ERROR_WILL_HANDLE_LOAD`.
		const WILL_HANDLE_LOAD: c_int = 204;
		if error.is_null() {
			return false;
		}
		// SAFETY: the caller hands a live error; GLib owns quark names.
		let (domain, code) =
			unsafe { ((self.api.g_quark_to_string)((*error).domain), (*error).code) };
		code == WILL_HANDLE_LOAD
			&& !domain.is_null()
			// SAFETY: a quark's name is a static NUL-terminated string.
			&& matches!(unsafe { CStr::from_ptr(domain) }.to_bytes(), b"WebKitMediaError" | b"WebKitPluginError")
	}

	/// Prepares the context for a poll: appends its descriptors to `fds`
	/// and returns the milliseconds it may sleep (`-1`: forever).
	pub fn prepare(&self, fds: &mut Vec<PollFd>) -> c_int {
		let mut polled = self.polled.borrow_mut();
		let (own, priority) = &mut *polled;
		let mut timeout = -1;
		// SAFETY: the context is acquired by this thread; `own` has room
		// for the count `query` asks for (grown and asked again).
		unsafe {
			if (self.api.g_main_context_prepare)(self.context, priority) != 0 {
				timeout = 0;
			}
			let mut wait = -1;
			loop {
				let n = (self.api.g_main_context_query)(
					self.context,
					*priority,
					&mut wait,
					own.as_mut_ptr(),
					own.len() as c_int,
				) as usize;
				if n <= own.len() {
					own.truncate(n);
					break;
				}
				own.resize(n, IDLE);
			}
			if timeout != 0 {
				timeout = wait;
			}
		}
		fds.extend_from_slice(own);
		timeout
	}

	/// Hands the context what the poll found on its descriptors (`fds`,
	/// in the order [`prepare`](Self::prepare) appended them) and runs
	/// whatever became ready.
	pub fn dispatch(&self, fds: &[PollFd]) {
		let ready = {
			let mut polled = self.polled.borrow_mut();
			let (own, priority) = &mut *polled;
			for (own, polled) in own.iter_mut().zip(fds) {
				own.revents = polled.revents;
			}
			// SAFETY: the context is acquired; `own` holds what `query`
			// filled.
			unsafe {
				(self.api.g_main_context_check)(
					self.context,
					*priority,
					own.as_mut_ptr(),
					own.len() as c_int,
				) != 0
			}
		};
		if ready {
			let _span = tracing::trace_span!("glib_dispatch").entered();
			// SAFETY: as above; callbacks may reenter `prepare` only through a
			// nested loop, which they do not run.
			unsafe { (self.api.g_main_context_dispatch)(self.context) };
		}
	}

	/// Connects `handler` to `instance`'s `signal`, passing `data`, which
	/// `destroy` frees when the handler goes.
	///
	/// # Safety
	/// `instance` is a live `GObject` with that signal; `handler` has the
	/// signal's signature; `data` lives until `destroy`.
	pub unsafe fn connect(
		&self,
		instance: *mut c_void,
		signal: &CStr,
		handler: Callback,
		data: *mut c_void,
		destroy: Option<Destroy>,
	) {
		// SAFETY: per the caller.
		unsafe {
			(self.api.g_signal_connect_data)(instance, signal.as_ptr(), handler, data, destroy, 0)
		};
	}

	/// Connects `handler` to `instance`'s `signal` to run after the handlers
	/// [`connect`](Self::connect)ed, passing `data`, which outlives
	/// `instance`.
	///
	/// # Safety
	/// As for [`connect`](Self::connect).
	pub unsafe fn connect_after(
		&self,
		instance: *mut c_void,
		signal: &CStr,
		handler: Callback,
		data: *mut c_void,
	) {
		// SAFETY: per the caller.
		unsafe {
			(self.api.g_signal_connect_data)(
				instance,
				signal.as_ptr(),
				handler,
				data,
				None,
				CONNECT_AFTER,
			)
		};
	}

	/// Disconnects every handler of `instance` connected with `data`.
	///
	/// # Safety
	/// `instance` is a live `GObject`.
	pub unsafe fn disconnect_data(&self, instance: *mut c_void, data: *mut c_void) {
		// SAFETY: per the caller.
		unsafe {
			(self.api.g_signal_handlers_disconnect_matched)(
				instance,
				MATCH_DATA,
				0,
				0,
				std::ptr::null_mut(),
				std::ptr::null_mut(),
				data,
			);
		}
	}

	/// Releases a reference to `object`.
	///
	/// # Safety
	/// The caller owns one reference to the live `object`.
	pub unsafe fn unref(&self, object: *mut c_void) {
		// SAFETY: per the caller.
		unsafe { (self.api.g_object_unref)(object) };
	}

	/// Runs `then` on this (the main) thread after `ms` milliseconds, unless
	/// [`cancel`](Self::cancel)led with the id returned first.
	pub fn after(&self, ms: u32, then: impl FnOnce() + 'static) -> c_uint {
		/// Runs the boxed closure once.
		unsafe extern "C" fn fire(data: *mut c_void) -> c_int {
			// SAFETY: the slot `after` made, alive until `drop_slot`.
			if let Some(then) = unsafe { (*data.cast::<Option<Box<dyn FnOnce()>>>()).take() } {
				then();
			}
			0
		}
		/// Frees the slot once the source is gone.
		unsafe extern "C" fn drop_slot(data: *mut c_void) {
			// SAFETY: the slot `after` made, freed once.
			drop(unsafe { Box::from_raw(data.cast::<Option<Box<dyn FnOnce()>>>()) });
		}
		let slot: Box<Option<Box<dyn FnOnce()>>> = Box::new(Some(Box::new(then)));
		// SAFETY: GLib calls `fire` on the context's thread (this one) and
		// `drop_slot` once the source is destroyed.
		unsafe {
			(self.api.g_timeout_add_full)(
				PRIORITY_DEFAULT,
				ms,
				fire,
				Box::into_raw(slot).cast(),
				Some(drop_slot),
			)
		}
	}

	/// Drops timer `id` ([`after`](Self::after)) before it fires (GLib
	/// warns about the ids of timers that fired already).
	pub fn cancel(&self, id: c_uint) {
		// SAFETY: removing a live source by id.
		unsafe { (self.api.g_source_remove)(id) };
	}

	/// Runs `work`, short and CPU-bound (encoding a capture), on the user
	/// pool ([`pool`]), then `then` with its result on this (the main)
	/// thread, from the context's dispatch.
	pub fn off_main<T: Send + 'static>(
		&self,
		work: impl FnOnce() -> T + Send + 'static,
		then: impl FnOnce(T) + 'static,
	) {
		/// What the worker hands the main thread.
		type Done = (u64, Box<dyn Any + Send>);
		/// Runs the ticket's continuation with the result.
		unsafe extern "C" fn deliver(data: *mut c_void) -> c_int {
			// SAFETY: the box the worker handed over, taken once.
			let (ticket, result) = *unsafe { Box::from_raw(data.cast::<Done>()) };
			if let Some(then) = AFTER_WORK.with_borrow_mut(|after| after.remove(&ticket)) {
				then(result);
			}
			0
		}
		let ticket = TICKETS.get() + 1;
		TICKETS.set(ticket);
		AFTER_WORK.with_borrow_mut(|after| {
			after.insert(
				ticket,
				Box::new(move |result: Box<dyn Any + Send>| {
					if let Ok(result) = result.downcast::<T>() {
						then(*result);
					}
				}),
			);
		});
		let idle = self.api.g_idle_add_full;
		pool(Qos::User).spawn(move || {
			tracing::debug!(ticket, "web work started");
			let done: Box<Done> = Box::new((ticket, Box::new(work())));
			// SAFETY: `g_idle_add_full` may be called from any thread; it
			// wakes the default context, whose dispatch (the main thread)
			// runs `deliver` once with the box.
			unsafe { idle(PRIORITY_DEFAULT, deliver, Box::into_raw(done).cast(), None) };
			tracing::debug!(ticket, "web work finished");
		});
	}
}

/// A `GAsyncReadyCallback` and its data running `then` once with the
/// source object and the `GAsyncResult`.
pub fn ready(then: impl FnOnce(*mut c_void, *mut c_void) + 'static) -> (AsyncReady, *mut c_void) {
	/// The boxed continuation.
	type Then = Box<dyn FnOnce(*mut c_void, *mut c_void)>;
	/// Runs it.
	unsafe extern "C" fn fire(source: *mut c_void, result: *mut c_void, data: *mut c_void) {
		// SAFETY: the box `ready` handed over, called once by GIO.
		let then = unsafe { Box::from_raw(data.cast::<Then>()) };
		then(source, result);
	}
	let then: Box<Then> = Box::new(Box::new(then));
	(fire, Box::into_raw(then).cast())
}

/// A `GError`'s message, freeing it (`what` when there is none).
///
/// # Safety
/// `error` is null or a `GError` the caller owns.
pub unsafe fn take_error(glib: &Glib, error: *mut GError, what: &str) -> String {
	if error.is_null() {
		return what.to_owned();
	}
	// SAFETY: per the caller; freed once.
	unsafe {
		let message = text((*error).message).unwrap_or_else(|| what.to_owned());
		(glib.api.g_error_free)(error);
		message
	}
}

/// A C string GLib allocated, as Rust text, freeing it (`None` for null).
///
/// # Safety
/// `ptr` is null or a NUL-terminated string the caller owns.
pub unsafe fn take_text(glib: &Glib, ptr: *mut c_char) -> Option<String> {
	// SAFETY: per the caller; freed once.
	unsafe {
		let out = text(ptr);
		if !ptr.is_null() {
			(glib.api.g_free)(ptr.cast());
		}
		out
	}
}

/// A C string as Rust text (`None` for null).
///
/// # Safety
/// `ptr` is null or NUL-terminated.
pub unsafe fn text(ptr: *const c_char) -> Option<String> {
	(!ptr.is_null()).then(|| {
		// SAFETY: per the caller.
		unsafe { CStr::from_ptr(ptr) }
			.to_string_lossy()
			.into_owned()
	})
}

/// `text` as a C string, cut at an interior NUL.
pub fn c_string(text: &str) -> CString {
	let text = text.split('\0').next().unwrap_or_default();
	CString::new(text).unwrap_or_default()
}
