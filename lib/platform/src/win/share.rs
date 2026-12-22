//! The Windows share sheet (`Windows.ApplicationModel.DataTransfer`) for a
//! desktop window, through `IDataTransferManagerInterop`.
//!
//! The window's `DataTransferManager` is created on the first share
//! (`GetForWindow`) with two handlers: `DataRequested` fills the share's
//! `DataPackage` (title, text, the first URL as its web link, files as
//! storage items resolved off the window's thread under a deferral) and
//! `TargetApplicationChosen` records the app the user picked.
//! `ShowShareUIForWindow` runs from a posted [`WM_SHARE`] once the app
//! callback returned; Windows places the sheet itself (there is no anchor).
//!
//! The outcome reaches the app as [`Event::ShareFinished`]: the chosen
//! app's display name (`share` when Windows gives none) once a target is
//! picked, `None` when the sheet is dismissed. Windows 11 reports dismissal
//! (`DataPackage.ShareCanceled`); older systems have no API for it, so the
//! window coming back to the foreground after the sheet took it without a
//! target being chosen counts as dismissal. A sheet dismissed by activating
//! another app therefore reports `None` only once the user returns. A share
//! started while another is open ends the earlier one with `None`.
//!
//! The `WinRT` handlers run as COM callbacks and must be `Send`, so they only
//! touch the shared [`State`] and post [`WM_SHARE`] to the window, whose
//! thread delivers the events.

use std::{cell::RefCell, sync::Arc};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos};
use windows::{
	ApplicationModel::DataTransfer::{
		DataPackage, DataRequest, DataRequestedEventArgs, DataTransferManager,
		TargetApplicationChosenEventArgs,
	},
	Foundation::{TypedEventHandler, Uri},
	Storage::{IStorageItem, StorageFile},
	Win32::{Foundation::HWND as WinHwnd, UI::Shell::IDataTransferManagerInterop},
};
use windows_collections::IIterable;
use windows_core::{HSTRING, IInspectable, Interface, factory};
use windows_sys::Win32::{
	Foundation::{HWND, LPARAM, WPARAM},
	UI::WindowsAndMessaging::PostMessageW,
};

use super::window::{Shared, WM_SHARE};
use crate::{Event, HostError, ShareData, app_identity};

/// [`WM_SHARE`] `wParam`: show the sheet for the share in `lParam`.
const SHOW: WPARAM = 0;
/// [`WM_SHARE`] `wParam`: the share in `lParam` ended (a target was chosen,
/// the sheet was canceled, or the window came back without a target).
const FINISH: WPARAM = 1;

/// Outcome reported when Windows names no target app.
const SHARED: &str = "share";

/// The share in flight, shared with the `WinRT` handlers.
#[derive(Default)]
struct State {
	/// Serial of the next share.
	next:    usize,
	/// The share waiting for its outcome.
	pending: Option<Pending>,
}

/// A share waiting for its outcome.
struct Pending {
	/// Its serial (the `lParam` of its [`WM_SHARE`] messages).
	serial:      usize,
	/// What it shares.
	data:        ShareData,
	/// `ShowShareUIForWindow` was called.
	shown:       bool,
	/// The window lost the foreground since the sheet was shown.
	deactivated: bool,
	/// The app the user picked.
	target:      Option<String>,
}

/// One window's sharing: the `DataTransferManager` and the share in flight.
pub struct Sharing {
	/// State the `WinRT` handlers read and write.
	state:   Arc<Mutex<State>>,
	/// The window's manager, created (and its handlers attached) on the first
	/// share.
	manager: RefCell<Option<DataTransferManager>>,
}

impl Sharing {
	/// No share yet.
	pub fn new() -> Self {
		Self { state: Arc::default(), manager: RefCell::new(None) }
	}

	/// Queues the sheet for `data` on `hwnd`; returns the
	/// [`Event::ShareFinished`] of a share it replaces.
	fn start(&self, hwnd: HWND, data: &ShareData) -> Result<Option<Event>, HostError> {
		if data.is_empty() {
			return Err(HostError::Failed(aiden_i18n::tr!("share.empty").into_owned()));
		}
		self.manager(hwnd)?;
		tracing::debug!(
			files = data.files.len(),
			urls = data.urls.len(),
			has_text = data.text.is_some(),
			"share requested"
		);
		let (serial, replaced) = {
			let mut state = self.state.lock();
			let serial = state.next;
			state.next = serial.wrapping_add(1);
			let replaced = state.pending.replace(Pending {
				serial,
				data: data.clone(),
				shown: false,
				deactivated: false,
				target: None,
			});
			(serial, replaced)
		};
		// SAFETY: posting to this thread's window; the message carries plain
		// integers.
		if unsafe { PostMessageW(hwnd, WM_SHARE, SHOW, serial as LPARAM) } == 0 {
			let error = std::io::Error::last_os_error();
			tracing::warn!(error = %error, "cannot post the share request to the window");
			self.state.lock().pending = replaced;
			return Err(HostError::Failed(error.to_string()));
		}
		Ok(replaced.map(|pending| Event::ShareFinished(pending.target)))
	}

	/// The window's `DataTransferManager`, created with its handlers on first
	/// use.
	fn manager(&self, hwnd: HWND) -> Result<DataTransferManager, HostError> {
		if let Some(manager) = self.manager.borrow().as_ref() {
			return Ok(manager.clone());
		}
		let interop = interop()?;
		// SAFETY: `hwnd` is this thread's top-level window.
		let manager: DataTransferManager =
			unsafe { interop.GetForWindow(WinHwnd(hwnd)) }.map_err(failed)?;
		let state = Arc::clone(&self.state);
		let window = hwnd as isize;
		manager
			.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(
				move |_, args| {
					let request = args.ok()?.Request()?;
					let pending = state
						.lock()
						.pending
						.as_ref()
						.map(|pending| (pending.serial, pending.data.clone()));
					match pending {
						Some((serial, data)) => fill(&request, &data, window, serial),
						None => request.FailWithDisplayText(&HSTRING::from(
							aiden_i18n::tr!("share.empty_title").as_ref(),
						)),
					}
				},
			))
			.map_err(failed)?;
		let state = Arc::clone(&self.state);
		manager
			.TargetApplicationChosen(&TypedEventHandler::<
				DataTransferManager,
				TargetApplicationChosenEventArgs,
			>::new(move |_, args| {
				let name = args
					.as_ref()
					.and_then(|args| args.ApplicationName().ok())
					.map(|name| name.to_string_lossy())
					.filter(|name| !name.is_empty())
					.unwrap_or_else(|| SHARED.to_owned());
				let serial = {
					let mut state = state.lock();
					let Some(pending) = state.pending.as_mut() else {
						return Ok(());
					};
					pending.target = Some(name);
					pending.serial
				};
				tracing::debug!("share target chosen");
				post_finish(window, serial);
				Ok(())
			}))
			.map_err(failed)?;
		self.manager.replace(Some(manager.clone()));
		Ok(manager)
	}

	/// A [`WM_SHARE`] message: shows the sheet or ends the share; the event
	/// to deliver, if any.
	pub fn message(&self, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<Event> {
		let serial = lparam as usize;
		if wparam == SHOW {
			{
				let mut state = self.state.lock();
				let pending = state
					.pending
					.as_mut()
					.filter(|pending| pending.serial == serial && !pending.shown)?;
				pending.shown = true;
			}
			let span = tracing::debug_span!("share_sheet").entered();
			let shown = interop().and_then(|interop| {
				// SAFETY: `hwnd` is this thread's window, whose manager exists
				// (created by `start`).
				unsafe { interop.ShowShareUIForWindow(WinHwnd(hwnd)) }.map_err(failed)
			});
			drop(span);
			if shown.is_ok() {
				tracing::debug!("share sheet shown");
				return None;
			}
		}
		self.finish(serial)
	}

	/// Ends share `serial` if it is still pending: its
	/// [`Event::ShareFinished`].
	fn finish(&self, serial: usize) -> Option<Event> {
		let mut state = self.state.lock();
		if state.pending.as_ref()?.serial != serial {
			return None;
		}
		let pending = state.pending.take()?;
		tracing::debug!(chosen = pending.target.is_some(), "share finished");
		Some(Event::ShareFinished(pending.target))
	}

	/// `WM_ACTIVATE`: the window lost (`false`) or regained the foreground.
	/// Regaining it after the open sheet took it ends the share (as
	/// dismissed unless a target was chosen), through a posted message so a
	/// target chosen meanwhile is recorded first.
	pub fn activated(&self, hwnd: HWND, active: bool) {
		let mut state = self.state.lock();
		let Some(pending) = state.pending.as_mut().filter(|pending| pending.shown) else {
			return;
		};
		if !active {
			pending.deactivated = true;
		} else if pending.deactivated {
			pending.deactivated = false;
			let serial = pending.serial;
			drop(state);
			post_finish(hwnd as isize, serial);
		}
	}
}

impl Shared {
	/// [`Host::share`](crate::Host::share): shows the share sheet for `data`
	/// once the current callback returns.
	pub fn share(&self, data: &ShareData) -> Result<(), HostError> {
		if let Some(replaced) = self.sharing.start(self.hwnd(), data)? {
			self.dispatch(replaced);
		}
		Ok(())
	}

	/// A share menu row was chosen: shares `data`; a share that cannot start
	/// ends right away with [`Event::ShareFinished`] carrying `None`.
	pub fn share_from_menu(&self, data: &ShareData) {
		if let Err(e) = self.share(data) {
			tracing::debug!(error = %e, "cannot share from the menu");
			self.dispatch(Event::ShareFinished(None));
		}
	}
}

/// The share sheet's activation factory; [`HostError::Unsupported`] where
/// Windows lacks it (before Windows 10).
fn interop() -> Result<IDataTransferManagerInterop, HostError> {
	factory::<DataTransferManager, IDataTransferManagerInterop>().map_err(|e| {
		tracing::debug!(error = %e, "the share sheet is not available");
		HostError::Unsupported
	})
}

/// Fills `request`'s package with `data` for share `serial` of `window`:
/// the title (the app's name without one, as Windows requires one), the
/// text with the URLs after the first on their own lines, the first URL as
/// the web link (appended to the text when it does not parse), and the
/// files, resolved on another thread under a deferral. Registers the
/// package's `ShareCanceled` handler where Windows has it.
fn fill(
	request: &DataRequest,
	data: &ShareData,
	window: isize,
	serial: usize,
) -> windows_core::Result<()> {
	let package = request.Data()?;
	let title = data
		.title
		.as_deref()
		.unwrap_or_else(|| &app_identity().name);
	package.Properties()?.SetTitle(&HSTRING::from(title))?;
	let (link, rest) = data
		.urls
		.split_first()
		.map_or_default(|(first, rest)| (Some(first), rest));
	let uri = link.and_then(|link| Uri::CreateUri(&HSTRING::from(link.as_str())).ok());
	let mut lines: Vec<&str> = data.text.as_deref().into_iter().collect();
	if uri.is_none() {
		lines.extend(link.map(String::as_str));
	}
	lines.extend(rest.iter().map(String::as_str));
	if !lines.is_empty() {
		package.SetText(&HSTRING::from(lines.join("\n")))?;
	}
	if let Some(uri) = uri
		&& package.SetWebLink(&uri).is_err()
	{
		package.SetUri(&uri)?;
	}
	// Windows 11 only; older systems fall back to window activation.
	let canceled =
		package.ShareCanceled(&TypedEventHandler::<DataPackage, IInspectable>::new(move |_, _| {
			post_finish(window, serial);
			Ok(())
		}));
	if let Err(e) = canceled {
		tracing::debug!(error = %e, "no share cancel notification");
	}
	if !data.files.is_empty() {
		let deferral = request.GetDeferral()?;
		let paths = data.files.clone();
		Builder::new("aiden-share-files", Qos::User)
			.spawn(move || {
				let _span = tracing::debug_span!("share_files", requested = paths.len()).entered();
				let items = paths
					.iter()
					.filter_map(|path| {
						StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
							.and_then(|operation| operation.join())
							.and_then(|file| file.cast::<IStorageItem>())
							.ok()
					})
					.map(Some)
					.collect::<Vec<_>>();
				tracing::debug!(resolved = items.len(), "share files resolved");
				if !items.is_empty()
					&& let Err(e) =
						package.SetStorageItems(&IIterable::<IStorageItem>::from(items), true)
				{
					tracing::warn!(error = %e, "cannot attach the files to the share");
				}
				if let Err(e) = deferral.Complete() {
					tracing::warn!(error = %e, "cannot complete the share deferral");
				}
			})
			.expect("cannot spawn the share files thread");
	}
	Ok(())
}

/// Posts [`WM_SHARE`] ending share `serial` to `window` (from any thread).
fn post_finish(window: isize, serial: usize) {
	// SAFETY: posting is thread-safe; the message carries plain integers.
	if unsafe { PostMessageW(window as HWND, WM_SHARE, FINISH, serial as LPARAM) } == 0 {
		tracing::warn!(
			error = %std::io::Error::last_os_error(),
			"cannot post the share outcome to the window"
		);
	}
}

/// A `WinRT` error as [`HostError::Failed`].
fn failed(error: windows_core::Error) -> HostError {
	tracing::warn!(code = error.code().0, error = %error, "share sheet call failed");
	HostError::Failed(error.message())
}
