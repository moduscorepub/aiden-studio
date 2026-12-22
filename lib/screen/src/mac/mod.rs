//! macOS hosting: `ScreenCaptureKit` capture, Quartz event injection.
//!
//! [`displays`] asks `ScreenCaptureKit` what it may capture and names each
//! display as `CoreDisplay` does ([`display_name`]); [`open`] starts an
//! `SCStream` of one
//! ([`capture`]), a thread that follows the pointer and the display layout
//! ([`watch`]), and returns a [`Source`] that posts Quartz events at the HID
//! level ([`input`]) and reads and writes the general pasteboard
//! ([`clipboard`]).
//!
//! Both halves need the person's consent: Screen Recording for capture
//! (asked once per process, then [`FailureKind::CapturePermission`]) and
//! Accessibility for input (asked before the first injection, then
//! [`FailureKind::InputPermission`]).

mod capture;
mod clipboard;
mod input;
mod watch;

use std::{
	sync::{
		LazyLock,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};

use block2::RcBlock;
use objc2::{
	rc::{Retained, autoreleasepool},
	runtime::AnyObject,
};
use objc2_core_graphics::{
	CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError,
	CGGetActiveDisplayList, CGMainDisplayID, CGPreflightScreenCaptureAccess,
	CGRequestScreenCaptureAccess,
};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSString, ns_string};
use objc2_screen_capture_kit::{
	SCDisplay, SCShareableContent, SCStreamErrorCode, SCStreamErrorDomain,
};

use crate::{
	Display, Failure, FailureKind,
	keys::Code,
	source::{Sink, Source},
};

/// How long `ScreenCaptureKit` may take to answer before sharing gives up.
const ANSWER: Duration = Duration::from_secs(10);

/// The displays `ScreenCaptureKit` can capture, the main one first.
///
/// # Errors
///
/// [`FailureKind::CapturePermission`] without Screen Recording consent (the
/// first call of a process asks for it), [`FailureKind::Unsupported`] when
/// there is no display (no graphical session), [`FailureKind::Other`] when
/// `ScreenCaptureKit` fails otherwise.
pub fn displays() -> Result<Vec<Display>, Failure> {
	let _span = tracing::debug_span!("screen_displays").entered();
	let content = shareable()?;
	let main = CGMainDisplayID();
	let mut ids: Vec<CGDirectDisplayID> =
		content.displays.iter().map(|display| display.id).collect();
	// Stable: the main display first, the others in ScreenCaptureKit's order.
	ids.sort_by_key(|&id| id != main);
	let list: Vec<Display> = ids
		.iter()
		.enumerate()
		.map(|(index, &id)| {
			let geometry = Geometry::of(id);
			let name = display_name(id)
				.unwrap_or_else(|| aiden_i18n::tr!("mac.display_name", number = index + 1));
			#[expect(clippy::cast_possible_truncation, reason = "a display's scale is a small number")]
			let scale = geometry.scale as f32;
			Display {
				id: id.to_string(),
				name,
				width: geometry.width,
				height: geometry.height,
				scale,
				primary: id == main,
			}
		})
		.collect();
	if list.is_empty() {
		return Err(Failure::new(FailureKind::Unsupported, aiden_i18n::tr!("mac.no_display")));
	}
	Ok(list)
}

/// Starts capturing `display` into `sink`.
///
/// # Errors
///
/// As [`displays`], plus [`FailureKind::DisplayGone`] for a display this
/// Mac no longer has and [`FailureKind::Other`] when the stream cannot start.
pub fn open(display: &Display, sink: Sink) -> Result<Box<dyn Source>, Failure> {
	let _span = tracing::debug_span!("screen_open").entered();
	let id: CGDirectDisplayID = display.id.parse().map_err(|_| gone())?;
	let content = shareable()?;
	let target = content.find(id).ok_or_else(gone)?;
	let geometry = Geometry::of(id);
	let cursor = watch::cursor_supported();
	let capture = capture::Capture::start(&target, id, geometry, !cursor, sink.clone())?;
	let watch = watch::Watch::start(id, geometry, cursor, sink)?;
	Ok(Box::new(MacSource {
		input: input::Injector::new(id, geometry),
		clipboard: clipboard::Clipboard::new(),
		watch,
		capture,
	}))
}

/// A display being shared: the stream, the pointer watch, and input and
/// clipboard access. Dropping it stops capture and the watch's thread before
/// it returns.
struct MacSource {
	/// Posts input events.
	input:     input::Injector,
	/// The general pasteboard.
	clipboard: clipboard::Clipboard,
	/// Follows the pointer and the display layout.
	#[expect(dead_code, reason = "only held to stop it on drop")]
	watch:     watch::Watch,
	/// The `SCStream`.
	#[expect(dead_code, reason = "only held to stop it on drop")]
	capture:   capture::Capture,
}

impl Source for MacSource {
	fn motion(&mut self, x: f32, y: f32) -> Result<(), Failure> {
		self.input.motion(x, y)
	}

	fn button(&mut self, button: crate::Button, down: bool) -> Result<(), Failure> {
		self.input.button(button, down)
	}

	fn wheel(&mut self, dx: f32, dy: f32, lines: bool) -> Result<(), Failure> {
		self.input.wheel(dx, dy, lines)
	}

	fn key(&mut self, code: Code, down: bool) -> Result<(), Failure> {
		self.input.key(code, down)
	}

	fn text(&mut self, text: &str) -> Result<(), Failure> {
		self.input.text(text)
	}

	fn clipboard(&mut self) -> Option<String> {
		self.clipboard.changed()
	}

	fn set_clipboard(&mut self, text: &str) -> Result<(), Failure> {
		self.clipboard.set(text)
	}
}

/// Where a display sits and how dense it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
	/// Width in native pixels.
	width:  u32,
	/// Height in native pixels.
	height: u32,
	/// Pixels per point.
	scale:  f64,
}

impl Geometry {
	/// `display`'s current size: its bounds in points times its mode's
	/// backing scale (1 when the mode is unknown).
	fn of(display: CGDirectDisplayID) -> Self {
		let bounds = CGDisplayBounds(display);
		let mode = CGDisplayCopyDisplayMode(display);
		let points = CGDisplayMode::width(mode.as_deref());
		let pixels = CGDisplayMode::pixel_width(mode.as_deref());
		#[expect(clippy::cast_precision_loss, reason = "display sides are far below 2^52")]
		let scale = if points > 0 && pixels > 0 {
			pixels as f64 / points as f64
		} else {
			1.0
		};
		Self { width: px(bounds.size.width * scale), height: px(bounds.size.height * scale), scale }
	}
}

/// Most displays [`active_displays`] lists.
const MAX_DISPLAYS: u32 = 32;

/// The displays that are on (connected, awake, not mirrored away).
fn active_displays() -> Vec<CGDirectDisplayID> {
	let mut ids = [0; MAX_DISPLAYS as usize];
	let mut count = 0;
	// SAFETY: `ids` has room for `MAX_DISPLAYS` ids; `count` is a valid
	// place to write.
	let error = unsafe { CGGetActiveDisplayList(MAX_DISPLAYS, ids.as_mut_ptr(), &raw mut count) };
	if error != CGError::Success {
		return Vec::new();
	}
	ids.into_iter().take(count as usize).collect()
}

/// A length in points times scale, as whole pixels.
#[expect(
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss,
	reason = "clamped to u32's range"
)]
fn px(length: f64) -> u32 {
	length.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// What `ScreenCaptureKit` lists: the displays (`SCDisplay`s and their ids).
struct Shareable {
	/// Each display `ScreenCaptureKit` can capture.
	displays: Vec<Shared>,
}

/// One `SCDisplay`.
struct Shared {
	/// Its `CGDirectDisplayID`.
	id:      CGDirectDisplayID,
	/// The display, for a content filter.
	display: Retained<SCDisplay>,
}

impl Shareable {
	/// The display with `id`.
	fn find(&self, id: CGDirectDisplayID) -> Option<Retained<SCDisplay>> {
		self
			.displays
			.iter()
			.find(|shared| shared.id == id)
			.map(|shared| shared.display.clone())
	}
}

/// Something a completion handler hands to the thread waiting for it.
struct Handoff<T>(T);

// SAFETY: ScreenCaptureKit's completion handlers run on its own queues and
// hand their results (immutable `SCShareableContent` snapshots, `NSError`s)
// to whatever thread asked; the receiver is their only user afterwards.
#[expect(clippy::non_send_fields_in_send_ty, reason = "see the safety comment")]
unsafe impl<T> Send for Handoff<T> {}

/// Asks `ScreenCaptureKit` what this process may capture, waiting for its
/// answer.
fn shareable() -> Result<Shareable, Failure> {
	capture_access()?;
	// Connects the process to the window server before ScreenCaptureKit
	// asks it anything (command-line processes have no `NSApplication`).
	let _ = CGMainDisplayID();
	let (tx, rx) = flume::bounded::<Handoff<Result<Shareable, Failure>>>(1);
	let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
		// SAFETY: the handler's arguments are valid objects or null for its
		// duration; retaining keeps them past it.
		let (content, error) = unsafe { (Retained::retain(content), Retained::retain(error)) };
		let result = match (content, error) {
			(Some(content), _) => Ok(autoreleasepool(|_| {
				// SAFETY: a plain getter.
				let displays = unsafe { content.displays() };
				let displays = displays
					.iter()
					.map(|display| {
						// SAFETY: a plain getter.
						let id = unsafe { display.displayID() };
						Shared { id, display }
					})
					.collect();
				Shareable { displays }
			})),
			(None, Some(error)) => Err(capture_failure(&error)),
			(None, None) => Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("mac.sck_empty"))),
		};
		let _ = tx.try_send(Handoff(result));
	});
	// SAFETY: the handler matches the method's block type and lives as long
	// as ScreenCaptureKit keeps it (it copies the block).
	unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
	match rx.recv_timeout(ANSWER) {
		Ok(Handoff(result)) => result,
		Err(_) => Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("mac.sck_no_answer"))),
	}
}

/// Set once this process asked for Screen Recording consent.
static CAPTURE_ASKED: AtomicBool = AtomicBool::new(false);

/// Whether this process may capture the screen; asks the person the first
/// time it may not.
fn capture_access() -> Result<(), Failure> {
	if CGPreflightScreenCaptureAccess() {
		return Ok(());
	}
	if !CAPTURE_ASKED.swap(true, Ordering::Relaxed) && CGRequestScreenCaptureAccess() {
		return Ok(());
	}
	Err(capture_denied())
}

/// The failure of a process without Screen Recording consent.
fn capture_denied() -> Failure {
	Failure::new(FailureKind::CapturePermission, aiden_i18n::tr!("mac.recording_permission"))
}

/// The failure of a display this Mac no longer has.
fn gone() -> Failure {
	Failure::new(FailureKind::DisplayGone, aiden_i18n::tr!("mac.disconnected"))
}

/// What a `ScreenCaptureKit` `error` means for sharing.
fn capture_failure(error: &NSError) -> Failure {
	// SAFETY: an immutable ScreenCaptureKit constant.
	let ours = &*error.domain() == unsafe { SCStreamErrorDomain };
	let code = SCStreamErrorCode(error.code());
	if (ours && code == SCStreamErrorCode::UserDeclined) || !CGPreflightScreenCaptureAccess() {
		capture_denied()
	} else if ours
		&& matches!(code, SCStreamErrorCode::NoCaptureSource | SCStreamErrorCode::SystemStoppedStream)
	{
		Failure::new(FailureKind::DisplayGone, aiden_i18n::tr!("mac.display_stopped"))
	} else if ours && code == SCStreamErrorCode::UserStopped {
		Failure::new(FailureKind::Other, aiden_i18n::tr!("mac.sharing_stopped"))
	} else {
		Failure::new(FailureKind::Other, error.localizedDescription().to_string())
	}
}

/// `CoreDisplay_DisplayCreateInfoDictionary`: a display's info dictionary
/// (retained, the Create rule; null for no such display), whose
/// `DisplayProductName` maps locale identifiers to the display's name.
type InfoDictionary =
	unsafe extern "C" fn(CGDirectDisplayID) -> *mut NSDictionary<NSString, AnyObject>;

/// `display`'s product name in the person's language, the one `NSScreen`
/// gives; `None` when `CoreDisplay` names no such display or this macOS
/// lacks the function.
///
/// Not `NSScreen`: its first use checks the process in with Launch
/// Services as its bundle's app. The session daemon runs Aiden's executable
/// from Aiden's bundle and never runs `NSApplication`, so once checked in it
/// would be sent, and fail, every launch of Aiden after ("The application
/// is not open anymore").
fn display_name(display: CGDirectDisplayID) -> Option<String> {
	let info = (*INFO_DICTIONARY)?;
	autoreleasepool(|_| {
		// SAFETY: `info` has `CoreDisplay`'s signature and returns a retained
		// dictionary or null, which `Retained` takes over.
		let info = unsafe { Retained::from_raw(info(display)) }?;
		let names = info
			.objectForKey(ns_string!("DisplayProductName"))?
			.downcast::<NSDictionary>()
			.ok()?;
		let locales: Vec<Retained<NSString>> = names
			.allKeys()
			.into_iter()
			.filter_map(|key| key.downcast::<NSString>().ok())
			.collect();
		let locales = NSArray::from_retained_slice(&locales);
		let locale = NSBundle::preferredLocalizationsFromArray(&locales)
			.firstObject()
			.or_else(|| locales.firstObject())?;
		let name = names.objectForKey(&locale)?.downcast::<NSString>().ok()?;
		Some(name.to_string())
	})
}

/// `CoreDisplay`'s [`InfoDictionary`], looked up at run time: it is
/// private, so a macOS without it names displays by number rather than
/// failing to load.
static INFO_DICTIONARY: LazyLock<Option<InfoDictionary>> = LazyLock::new(|| {
	// SAFETY: NUL-terminated path and name; the handle is never closed, so
	// the symbol stays valid for the process's life.
	let symbol = unsafe {
		let handle = libc::dlopen(
			c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay".as_ptr(),
			libc::RTLD_LAZY | libc::RTLD_LOCAL,
		);
		if handle.is_null() {
			return None;
		}
		libc::dlsym(handle, c"CoreDisplay_DisplayCreateInfoDictionary".as_ptr())
	};
	// SAFETY: the symbol is `CoreDisplay`'s function of this signature.
	(!symbol.is_null())
		.then(|| unsafe { std::mem::transmute::<*mut libc::c_void, InfoDictionary>(symbol) })
});
