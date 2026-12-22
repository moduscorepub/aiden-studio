//! A PAM login session (service `aiden`, `/etc/pam.d/aiden`), loaded at run
//! time so hosts without PAM still work: account checks (expired accounts,
//! `/etc/nologin`), credentials, and the session modules (`pam_limits`'
//! per-user limits, `pam_systemd`'s runtime directory, `pam_launchd`),
//! whose environment the login adopts.
//!
//! Aiden verifies who the client is itself (an SSH key or a Tailscale
//! login), so there is no `pam_authenticate` and no prompt: the
//! conversation passes messages to the log and refuses prompts.
//!
//! Every PAM call's result is checked: a login whose items (`PAM_RHOST`,
//! `PAM_TTY`) or steps fail is refused, and failures while ending the
//! session are logged. Whether a host without libpam may log users in at
//! all is the policy's call ([`Pam`](super::access::Pam)).
//!
//! Only the system service (root) opens real sessions; the tests drive the
//! same code against a stub library.

use std::{
	ffi::{CStr, CString, c_char, c_int, c_void},
	ptr,
};

/// `PAM_SUCCESS`.
const SUCCESS: c_int = 0;
/// `PAM_TTY`.
const ITEM_TTY: c_int = 3;
/// `PAM_RHOST`.
const ITEM_RHOST: c_int = 4;
/// `PAM_PROMPT_ECHO_OFF` / `PAM_PROMPT_ECHO_ON`: questions nobody answers.
const PROMPTS: [c_int; 2] = [1, 2];

/// `OpenPAM` (macOS) constants.
#[cfg(target_os = "macos")]
mod consts {
	/// `PAM_CONV_ERR`.
	pub const CONV_ERR: std::ffi::c_int = 6;
	/// `PAM_ESTABLISH_CRED`.
	pub const ESTABLISH_CRED: std::ffi::c_int = 0x1;
	/// `PAM_DELETE_CRED`.
	pub const DELETE_CRED: std::ffi::c_int = 0x2;
	/// The library.
	pub const LIBRARIES: [&std::ffi::CStr; 2] = [c"/usr/lib/libpam.2.dylib", c"libpam.dylib"];
}

/// Linux-PAM constants.
#[cfg(not(target_os = "macos"))]
mod consts {
	/// `PAM_CONV_ERR`.
	pub const CONV_ERR: std::ffi::c_int = 19;
	/// `PAM_ESTABLISH_CRED`.
	pub const ESTABLISH_CRED: std::ffi::c_int = 0x2;
	/// `PAM_DELETE_CRED`.
	pub const DELETE_CRED: std::ffi::c_int = 0x4;
	/// The library.
	pub const LIBRARIES: [&std::ffi::CStr; 2] = [c"libpam.so.0", c"libpam.so"];
}

/// `struct pam_message`.
#[repr(C)]
struct Message {
	/// `msg_style`.
	style: c_int,
	/// `msg`.
	text:  *const c_char,
}

/// `struct pam_response`.
#[repr(C)]
struct Response {
	/// `resp`.
	resp:    *mut c_char,
	/// `resp_retcode`.
	retcode: c_int,
}

/// The conversation callback's type.
type ConvFn =
	unsafe extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int;

/// `struct pam_conv`.
#[repr(C)]
struct Conv {
	/// `conv`.
	conv: ConvFn,
	/// `appdata_ptr`.
	data: *mut c_void,
}

/// `pam_start`.
type StartFn =
	unsafe extern "C" fn(*const c_char, *const c_char, *const Conv, *mut *mut c_void) -> c_int;
/// `pam_set_item`.
type SetItemFn = unsafe extern "C" fn(*mut c_void, c_int, *const c_void) -> c_int;
/// `pam_acct_mgmt`, `pam_setcred`, `pam_open_session`,
/// `pam_close_session`, `pam_end`.
type FlagsFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
/// `pam_getenvlist`.
type EnvFn = unsafe extern "C" fn(*mut c_void) -> *mut *mut c_char;
/// `pam_strerror`.
type StrerrorFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char;

/// libpam's entry points.
struct Lib {
	/// `pam_start`.
	start:         StartFn,
	/// `pam_set_item`.
	set_item:      SetItemFn,
	/// `pam_acct_mgmt`.
	acct_mgmt:     FlagsFn,
	/// `pam_setcred`.
	setcred:       FlagsFn,
	/// `pam_open_session`.
	open_session:  FlagsFn,
	/// `pam_close_session`.
	close_session: FlagsFn,
	/// `pam_end`.
	end:           FlagsFn,
	/// `pam_getenvlist`.
	getenvlist:    EnvFn,
	/// `pam_strerror`.
	strerror:      StrerrorFn,
}

impl Lib {
	/// libpam, if this system has it.
	fn load() -> Option<Self> {
		let handle = consts::LIBRARIES.iter().find_map(|name| {
			// SAFETY: dlopen with a valid C string; the handle is never
			// closed, so symbols stay valid for the process's life.
			let h = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
			(!h.is_null()).then_some(h)
		})?;
		/// Looks up `name` as a function of type `T`.
		fn sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
			// SAFETY: dlsym on a live handle with a valid C string.
			let p = unsafe { libc::dlsym(handle, name.as_ptr()) };
			// SAFETY: `T` is always the declared C signature of `name` in
			// libpam's public header (the callers name each type).
			(!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
		}
		Some(Self {
			start:         sym(handle, c"pam_start")?,
			set_item:      sym(handle, c"pam_set_item")?,
			acct_mgmt:     sym(handle, c"pam_acct_mgmt")?,
			setcred:       sym(handle, c"pam_setcred")?,
			open_session:  sym(handle, c"pam_open_session")?,
			close_session: sym(handle, c"pam_close_session")?,
			end:           sym(handle, c"pam_end")?,
			getenvlist:    sym(handle, c"pam_getenvlist")?,
			strerror:      sym(handle, c"pam_strerror")?,
		})
	}
}

/// Passes informational messages to the log and refuses prompts.
///
/// # Safety
/// Called by libpam with `n` messages at `msgs` and a slot for responses.
unsafe extern "C" fn converse(
	n: c_int,
	msgs: *mut *const Message,
	resp: *mut *mut Response,
	_data: *mut c_void,
) -> c_int {
	let Ok(count) = usize::try_from(n) else {
		return consts::CONV_ERR;
	};
	for i in 0..count {
		// SAFETY: libpam passes `n` valid message pointers.
		let msg = unsafe { &**msgs.add(i) };
		if PROMPTS.contains(&msg.style) {
			return consts::CONV_ERR;
		}
		if !msg.text.is_null() {
			// SAFETY: a valid C string from the module.
			let text = unsafe { CStr::from_ptr(msg.text) }.to_string_lossy();
			aiden_trace::errln!(
				"{}",
				aiden_i18n::tr!(
					"daemon.remote_pam.login_pam",
					value_1 = aiden_i18n::Arg::display(&crate::daemon::identity::sanitize(&text)),
				)
			);
		}
	}
	// libpam frees the responses with free(): allocate them with calloc.
	// SAFETY: calloc of `count` zeroed responses (null `resp`, code 0).
	let out =
		unsafe { libc::calloc(count.max(1), std::mem::size_of::<Response>()) }.cast::<Response>();
	if out.is_null() {
		return consts::CONV_ERR;
	}
	// SAFETY: `resp` is libpam's out-parameter.
	unsafe { *resp = out };
	SUCCESS
}

/// An open PAM session; dropping it closes the session, deletes the
/// credentials and ends the transaction.
pub(super) struct Session {
	/// libpam.
	lib:    Lib,
	/// `pam_handle_t *`.
	handle: *mut c_void,
	/// The conversation, which must outlive the handle.
	_conv:  Box<Conv>,
}

impl Session {
	/// Opens a session for `user` from `rhost` on line `tty`; `Ok(None)`
	/// when this system has no PAM.
	///
	/// # Errors
	/// When PAM refuses: the account is expired or locked, logins are
	/// disabled (`/etc/nologin`), or a required module fails.
	pub(super) fn open(user: &str, rhost: &str, tty: &str) -> Result<Option<Self>, String> {
		let _span = tracing::debug_span!("pam_open").entered();
		let Some(lib) = Lib::load() else {
			return Ok(None);
		};
		Self::open_with(lib, user, rhost, tty).map(Some)
	}

	/// [`open`](Self::open) with `lib`.
	fn open_with(lib: Lib, user: &str, rhost: &str, tty: &str) -> Result<Self, String> {
		let cstr = |s: &str| CString::new(s).map_err(|_| String::from("NUL in a PAM item"));
		let (service, user, rhost, tty) = (cstr("aiden")?, cstr(user)?, cstr(rhost)?, cstr(tty)?);
		let conv = Box::new(Conv { conv: converse, data: ptr::null_mut() });
		let mut handle = ptr::null_mut();
		// SAFETY: valid C strings and conversation, and an out-pointer.
		let rc =
			unsafe { (lib.start)(service.as_ptr(), user.as_ptr(), &raw const *conv, &raw mut handle) };
		if rc != SUCCESS || handle.is_null() {
			return Err(aiden_i18n::tr!(
				"daemon.remote_pam.pam_start_failed",
				rc = aiden_i18n::Arg::display(&rc),
			));
		}
		let mut session = Self { lib, handle, _conv: conv };
		for (what, item, value) in [("PAM_RHOST", ITEM_RHOST, &rhost), ("PAM_TTY", ITEM_TTY, &tty)] {
			// SAFETY: a live handle and a valid C string, copied by libpam.
			let rc = unsafe { (session.lib.set_item)(handle, item, value.as_ptr().cast()) };
			if rc != SUCCESS {
				let error = format!("PAM {what}: {}", session.strerror(rc));
				session.abort(false);
				return Err(error);
			}
		}
		let steps = [
			("account", session.lib.acct_mgmt, 0),
			("credentials", session.lib.setcred, consts::ESTABLISH_CRED),
			("session", session.lib.open_session, 0),
		];
		for (i, (what, f, flags)) in steps.into_iter().enumerate() {
			if let Err(error) = session.step(what, f, flags) {
				session.abort(i == 2);
				return Err(error);
			}
		}
		Ok(session)
	}

	/// Ends the transaction after a failed step (deleting the credentials
	/// first once they were established); [`Drop`] then does nothing.
	fn abort(&mut self, established: bool) {
		for error in self.finish(false, established, SUCCESS + 1) {
			tracing::warn!(error = %error, "cannot close pam session");
		}
	}

	/// Ends the transaction once: closes the session (`close`), deletes the
	/// credentials (`established`), ends the handle (with `status` unless
	/// closing failed). Returns what failed.
	fn finish(&mut self, close: bool, established: bool, status: c_int) -> Vec<String> {
		if self.handle.is_null() {
			return Vec::new();
		}
		let mut errors = Vec::new();
		let mut status = status;
		// SAFETY: a live handle, ended exactly once (then forgotten).
		unsafe {
			if close {
				status = (self.lib.close_session)(self.handle, 0);
				if status != SUCCESS {
					errors.push(format!("PAM close session: {}", self.strerror(status)));
				}
			}
			if established {
				let rc = (self.lib.setcred)(self.handle, consts::DELETE_CRED);
				if rc != SUCCESS {
					errors.push(format!("PAM delete credentials: {}", self.strerror(rc)));
				}
			}
			let rc = (self.lib.end)(self.handle, status);
			if rc != SUCCESS {
				errors.push(format!("PAM end: error {rc}"));
			}
		}
		self.handle = ptr::null_mut();
		errors
	}

	/// libpam's description of `rc`.
	fn strerror(&self, rc: c_int) -> String {
		// SAFETY: pam_strerror returns a static C string or null.
		let text = unsafe { (self.lib.strerror)(self.handle, rc) };
		if text.is_null() {
			format!("error {rc}")
		} else {
			// SAFETY: non-null C string from libpam.
			unsafe { CStr::from_ptr(text) }
				.to_string_lossy()
				.into_owned()
		}
	}

	/// Runs one PAM step on the handle.
	fn step(&self, what: &str, f: FlagsFn, flags: c_int) -> Result<(), String> {
		let _span = tracing::debug_span!("pam_step", kind = what).entered();
		// SAFETY: a live handle.
		let rc = unsafe { f(self.handle, flags) };
		if rc == SUCCESS {
			return Ok(());
		}
		tracing::warn!(kind = what, status = rc, "pam step failed");
		Err(aiden_i18n::tr!(
			"daemon.remote_pam.pam",
			what = aiden_i18n::Arg::display(&what),
			strerror = aiden_i18n::Arg::display(&self.strerror(rc)),
		))
	}

	/// The environment the session modules set (`XDG_RUNTIME_DIR`, `PATH`,
	/// locale, …).
	pub(super) fn env(&self) -> Vec<(String, String)> {
		// SAFETY: a live handle; the list and its strings are ours to free.
		unsafe {
			let list = (self.lib.getenvlist)(self.handle);
			if list.is_null() {
				return Vec::new();
			}
			let mut out = Vec::new();
			let mut i = 0;
			while !(*list.add(i)).is_null() {
				let entry = *list.add(i);
				if let Some((k, v)) = CStr::from_ptr(entry).to_string_lossy().split_once('=') {
					out.push((k.to_owned(), v.to_owned()));
				}
				libc::free(entry.cast());
				i += 1;
			}
			libc::free(list.cast());
			out
		}
	}
}

impl Drop for Session {
	fn drop(&mut self) {
		for error in self.finish(true, true, SUCCESS) {
			tracing::warn!(error = %error, "cannot close pam session");
		}
	}
}

#[cfg(test)]
mod tests {
	use std::cell::{Cell, RefCell};

	use super::*;

	thread_local! {
		/// The item `pam_set_item` refuses.
		static REFUSED_ITEM: Cell<Option<c_int>> = const { Cell::new(None) };
		/// What the cleanup calls return.
		static CLEANUP: Cell<c_int> = const { Cell::new(SUCCESS) };
		/// The calls made, in order.
		static CALLS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
	}

	/// Notes a call.
	fn called(name: &'static str) {
		CALLS.with(|c| c.borrow_mut().push(name));
	}

	/// `pam_start`: a dangling, never-read handle.
	unsafe extern "C" fn start(
		_: *const c_char,
		_: *const c_char,
		_: *const Conv,
		handle: *mut *mut c_void,
	) -> c_int {
		called("start");
		// SAFETY: the out-pointer `open_with` passes.
		unsafe { *handle = ptr::NonNull::<c_void>::dangling().as_ptr() };
		SUCCESS
	}
	/// `pam_set_item`: refuses [`REFUSED_ITEM`].
	unsafe extern "C" fn set_item(_: *mut c_void, item: c_int, _: *const c_void) -> c_int {
		called("set_item");
		if REFUSED_ITEM.get() == Some(item) {
			4
		} else {
			SUCCESS
		}
	}
	/// `pam_acct_mgmt`.
	unsafe extern "C" fn acct_mgmt(_: *mut c_void, _: c_int) -> c_int {
		called("account");
		SUCCESS
	}
	/// `pam_setcred`: deleting returns [`CLEANUP`].
	unsafe extern "C" fn setcred(_: *mut c_void, flags: c_int) -> c_int {
		if flags == consts::DELETE_CRED {
			called("delete credentials");
			CLEANUP.get()
		} else {
			called("credentials");
			SUCCESS
		}
	}
	/// `pam_open_session`.
	unsafe extern "C" fn open_session(_: *mut c_void, _: c_int) -> c_int {
		called("open session");
		SUCCESS
	}
	/// `pam_close_session`: returns [`CLEANUP`].
	unsafe extern "C" fn close_session(_: *mut c_void, _: c_int) -> c_int {
		called("close session");
		CLEANUP.get()
	}
	/// `pam_end`: returns [`CLEANUP`].
	unsafe extern "C" fn end(_: *mut c_void, _: c_int) -> c_int {
		called("end");
		CLEANUP.get()
	}
	/// `pam_getenvlist`: nothing.
	unsafe extern "C" fn getenvlist(_: *mut c_void) -> *mut *mut c_char {
		ptr::null_mut()
	}
	/// `pam_strerror`.
	unsafe extern "C" fn strerror(_: *mut c_void, _: c_int) -> *const c_char {
		c"stub failure".as_ptr()
	}

	/// A libpam that succeeds unless told otherwise.
	fn stub() -> Lib {
		CALLS.with(|c| c.borrow_mut().clear());
		Lib {
			start,
			set_item,
			acct_mgmt,
			setcred,
			open_session,
			close_session,
			end,
			getenvlist,
			strerror,
		}
	}

	/// The calls made since [`stub`].
	fn calls() -> Vec<&'static str> {
		CALLS.with(|c| c.borrow().clone())
	}

	#[test]
	fn a_refused_item_refuses_the_login_before_any_step() {
		for (item, name) in [(ITEM_RHOST, "PAM_RHOST"), (ITEM_TTY, "PAM_TTY")] {
			REFUSED_ITEM.set(Some(item));
			let error = Session::open_with(stub(), "me", "192.0.2.1", "aiden/1")
				.err()
				.expect("refused");
			assert_eq!(error, format!("PAM {name}: stub failure"));
			let calls = calls();
			assert!(
				!calls
					.iter()
					.any(|c| ["account", "credentials", "open session"].contains(c)),
				"{calls:?}"
			);
			assert_eq!(calls.last(), Some(&"end"), "the transaction still ends");
		}
		REFUSED_ITEM.set(None);
	}

	#[test]
	fn a_session_runs_every_step_and_reports_failed_cleanup() {
		REFUSED_ITEM.set(None);
		CLEANUP.set(SUCCESS);
		let session = Session::open_with(stub(), "me", "192.0.2.1", "aiden/1").expect("opens");
		assert_eq!(calls(), [
			"start",
			"set_item",
			"set_item",
			"account",
			"credentials",
			"open session"
		]);
		drop(session);
		assert_eq!(&calls()[6..], ["close session", "delete credentials", "end"]);
		let mut session = Session::open_with(stub(), "me", "192.0.2.1", "aiden/1").expect("opens");
		CLEANUP.set(4);
		let errors = session.finish(true, true, SUCCESS);
		CLEANUP.set(SUCCESS);
		assert_eq!(errors, [
			"PAM close session: stub failure",
			"PAM delete credentials: stub failure",
			"PAM end: error 4"
		]);
		assert!(session.finish(true, true, SUCCESS).is_empty(), "ended once");
		drop(session);
		assert_eq!(
			calls().iter().filter(|c| **c == "end").count(),
			1,
			"drop after finishing does nothing"
		);
	}
}
