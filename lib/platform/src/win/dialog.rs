//! Native dialogs, run modally (owned by the window) after the app callback
//! that requested them returns: the shell's common item dialogs
//! (`IFileOpenDialog`, `IFileSaveDialog`) and message boxes as task dialogs
//! (`TaskDialogIndirect`), with a `MessageBoxW` fallback. Control responses
//! close COM pickers or send task-dialog click messages; the same modal call
//! then returns the result. The legacy fallback reports unsupported.
//!
//! `TaskDialogIndirect` lives only in Common Controls 6, which a process
//! gets from a manifest. The executables embed none, so the first message
//! box creates an activation context from a Common Controls 6 manifest
//! written to the temporary directory (deleted right after) and loads the
//! function under it. When that fails, message boxes fall back to
//! `MessageBoxW` with the closest standard buttons (see [`fallback`]).

use std::{
	cell::RefCell,
	env,
	ffi::OsString,
	fs, mem,
	os::windows::ffi::OsStringExt,
	path::{Path, PathBuf},
	process, ptr,
	rc::Rc,
	sync::LazyLock,
};

use windows::{
	Win32::{
		Foundation::{ERROR_CANCELLED, HWND as WinHwnd, S_OK},
		System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
		UI::Shell::{
			Common::COMDLG_FILTERSPEC, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT,
			FOS_FORCEFILESYSTEM, FOS_FORCESHOWHIDDEN, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
			IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
			SIGDN_FILESYSPATH,
		},
	},
	core::PCWSTR as WinPcwstr,
};
use windows_sys::{
	Win32::{
		Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE},
		System::{
			ApplicationInstallationAndServicing::{
				ACTCTXW, ActivateActCtx, CreateActCtxW, DeactivateActCtx, ReleaseActCtx,
			},
			LibraryLoader::{GetProcAddress, LoadLibraryW},
		},
		UI::{
			Controls::{
				TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TD_ERROR_ICON,
				TD_INFORMATION_ICON, TD_WARNING_ICON, TDCBF_OK_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
				TDF_POSITION_RELATIVE_TO_WINDOW, TDF_USE_HICON_MAIN, TDF_VERIFICATION_FLAG_CHECKED,
				TDM_CLICK_BUTTON, TDM_CLICK_VERIFICATION, TDN_CREATED, TDN_DESTROYED,
			},
			WindowsAndMessaging::{
				GetWindowTextLengthW, GetWindowTextW, IDCANCEL, IDI_QUESTION, IDNO, IDOK, IDYES,
				LoadIconW, MB_DEFBUTTON1, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION,
				MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_YESNO, MB_YESNOCANCEL, MESSAGEBOX_RESULT,
				MessageBoxW, SendMessageW,
			},
		},
	},
	core::{BOOL, HRESULT, s, w},
};

use super::{menu::wide, shell::wide_path};
use crate::{
	Contents, DialogId, DialogResponse, DialogResult, Event, FileFilter, HostError, MessageBox,
	MessageKind, OpenDialog, Pick, SaveDialog,
};

/// Task dialog id of the first custom button (the next ones follow); above
/// the standard `IDOK`…`IDCONTINUE` ids.
const FIRST_BUTTON: i32 = 100;

/// A response supplied through control instead of a picker's selection.
enum Chosen {
	Open(Vec<PathBuf>),
	Save(PathBuf),
}

#[derive(Clone)]
enum Native {
	/// The legacy message box has no supported response interface here.
	Unsupported,
	File {
		picker:   IFileDialog,
		// Close(S_OK) ends Show without populating the shell's selection;
		// keep the supplied selection for Request::run's normal result.
		chosen:   Rc<RefCell<Option<Chosen>>>,
		save:     bool,
		multiple: bool,
	},
	Task {
		hwnd:     HWND,
		count:    usize,
		cancel:   Option<usize>,
		checkbox: bool,
		custom:   bool,
	},
}

struct Showing {
	id:     DialogId,
	owner:  HWND,
	native: Native,
}

thread_local! {
	static SHOWING: RefCell<Vec<Showing>> = const { RefCell::new(Vec::new()) };
}

/// Removes the entry even when creating or showing the dialog fails.
struct ShowingGuard(DialogId);

impl Drop for ShowingGuard {
	fn drop(&mut self) {
		SHOWING.with(|showing| showing.borrow_mut().retain(|entry| entry.id != self.0));
	}
}

fn set_native(id: DialogId, native: Native) {
	SHOWING.with(|showing| {
		if let Some(entry) = showing.borrow_mut().iter_mut().find(|entry| entry.id == id) {
			entry.native = native;
		}
	});
}

/// Whether this window is currently running the identified dialog.
pub fn is_showing(owner: HWND, id: DialogId) -> bool {
	SHOWING.with(|showing| {
		showing
			.borrow()
			.iter()
			.any(|entry| entry.id == id && entry.owner == owner)
	})
}

/// Answers COM pickers and task dialogs without bypassing their result path.
pub fn answer(owner: HWND, id: DialogId, answer: DialogResponse<'_>) -> Result<(), HostError> {
	let native = SHOWING.with(|showing| {
		showing
			.borrow()
			.iter()
			.find(|entry| entry.id == id && entry.owner == owner)
			.map(|entry| entry.native.clone())
	});
	match native.ok_or_else(|| {
		HostError::Failed(aiden_i18n::tr!("dialog_error.none_showing").into_owned())
	})? {
		Native::Unsupported => Err(HostError::Unsupported),
		Native::File { picker, chosen, save, multiple } => {
			let response = match answer {
				DialogResponse::Cancel => ERROR_CANCELLED.to_hresult(),
				DialogResponse::Open(paths) if !save => {
					if paths.len() > 1 && !multiple {
						return Err(HostError::Failed(
							aiden_i18n::tr!("dialog_error.single_selection").into_owned(),
						));
					}
					*chosen.borrow_mut() = Some(Chosen::Open(paths.to_vec()));
					S_OK
				},
				DialogResponse::Save(path) if save => {
					let path = if path.is_absolute() {
						path.to_path_buf()
					} else {
						env::current_dir()
							.map_err(|error| HostError::Failed(error.to_string()))?
							.join(path)
					};
					let name = path.file_name().ok_or_else(|| {
						HostError::Failed(aiden_i18n::tr!("dialog_error.missing_filename").into_owned())
					})?;
					let directory = path.parent().ok_or_else(|| {
						HostError::Failed(
							aiden_i18n::tr!("dialog_error.missing_directory").into_owned(),
						)
					})?;
					let directory = wide_path(directory);
					let name = wide_path(Path::new(name));
					// SAFETY: COM is initialized on this window's thread;
					// strings are NUL terminated and copied during these calls.
					unsafe {
						let folder: IShellItem =
							SHCreateItemFromParsingName(WinPcwstr(directory.as_ptr()), None)
								.map_err(|error| HostError::Failed(error.to_string()))?;
						picker
							.SetFolder(&folder)
							.and_then(|()| picker.SetFileName(WinPcwstr(name.as_ptr())))
							.map_err(|error| HostError::Failed(error.to_string()))?;
					}
					*chosen.borrow_mut() = Some(Chosen::Save(path));
					S_OK
				},
				_ => {
					return Err(HostError::Failed(
						aiden_i18n::tr!("dialog_error.wrong_answer").into_owned(),
					));
				},
			};
			// SAFETY: this is the live picker on its own UI thread. Close
			// ends Show; Request::run delivers the resulting dialog event.
			if let Err(error) = unsafe { picker.Close(response) } {
				chosen.borrow_mut().take();
				return Err(HostError::Failed(error.to_string()));
			}
			Ok(())
		},
		Native::Task { hwnd, count, cancel, checkbox, custom } => {
			if hwnd.is_null() {
				return Err(HostError::Unsupported);
			}
			let (button, checked) = match answer {
				DialogResponse::Button { index, checked } => {
					if index >= count {
						return Err(HostError::Failed(aiden_i18n::tr!(
							"dialog_error.invalid_button",
							count = count,
							index = index
						)));
					}
					if checked.is_some() && !checkbox {
						return Err(HostError::Failed(
							aiden_i18n::tr!("dialog_error.no_checkbox").into_owned(),
						));
					}
					(index, checked)
				},
				DialogResponse::Cancel => (
					cancel.ok_or_else(|| {
						HostError::Failed(aiden_i18n::tr!("dialog_error.no_cancel").into_owned())
					})?,
					None,
				),
				_ => {
					return Err(HostError::Failed(
						aiden_i18n::tr!("dialog_error.wrong_answer").into_owned(),
					));
				},
			};
			// SAFETY: hwnd is the task dialog's live window on this thread.
			// These documented messages update verification then click.
			unsafe {
				if let Some(checked) = checked {
					SendMessageW(hwnd, TDM_CLICK_VERIFICATION as u32, usize::from(checked), 0);
				}
				let button = if custom {
					FIRST_BUTTON as usize + button
				} else {
					IDOK as usize
				};
				SendMessageW(hwnd, TDM_CLICK_BUTTON as u32, button, 0);
			}
			Ok(())
		},
	}
}

/// An application manifest depending on Common Controls 6.
const MANIFEST: &str = concat!(
	r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
	r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">"#,
	r#"<dependency><dependentAssembly><assemblyIdentity type="win32" "#,
	r#"name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" "#,
	r#"publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>"#,
	r#"</assembly>"#,
);

/// A dialog the app requested, waiting for its callback to return.
pub struct Request {
	/// The id reported with its answer.
	id:   DialogId,
	/// What to show.
	kind: Kind,
}

/// The dialog a [`Request`] shows.
pub enum Kind {
	/// An open-file or folder dialog.
	Open(OpenDialog),
	/// A save dialog answering with the path.
	Save(SaveDialog),
	/// A save dialog, then writing the contents to the chosen path.
	SaveFile(SaveDialog, Contents),
	/// A message box.
	Message(MessageBox),
}

impl Request {
	/// A request with a fresh id.
	pub fn new(kind: Kind) -> Self {
		Self { id: DialogId::next(), kind }
	}

	/// The id its answer carries.
	pub const fn id(&self) -> DialogId {
		self.id
	}

	/// Shows the dialog modally, owned by `owner` (its modal loop keeps
	/// dispatching the window's messages), and returns the event carrying
	/// its answer.
	pub fn run(self, owner: HWND) -> Event {
		SHOWING.with(|showing| {
			showing
				.borrow_mut()
				.push(Showing { id: self.id, owner, native: Native::Unsupported });
		});
		let _showing = ShowingGuard(self.id);
		let _span = tracing::debug_span!(
			"dialog",
			kind = match &self.kind {
				Kind::Open(_) => "open",
				Kind::Save(_) => "save",
				Kind::SaveFile(..) => "save_file",
				Kind::Message(_) => "message",
			}
		)
		.entered();
		let result = match self.kind {
			Kind::Open(dialog) => {
				let files = open(owner, self.id, &dialog).unwrap_or_else(|e| {
					tracing::warn!(code = e.code().0, error = %e, "the open dialog failed");
					Vec::new()
				});
				tracing::debug!(count = files.len(), "open dialog closed");
				DialogResult::Open { files, blobs: Vec::new() }
			},
			Kind::Save(dialog) => {
				let path = save(owner, self.id, &dialog)
					.inspect_err(|e| {
						tracing::warn!(code = e.code().0, error = %e, "the save dialog failed");
					})
					.ok()
					.flatten();
				tracing::debug!(chosen = path.is_some(), "save dialog closed");
				DialogResult::Save(path)
			},
			Kind::SaveFile(dialog, contents) => {
				DialogResult::Written(match save(owner, self.id, &dialog) {
					Ok(Some(path)) => fs::write(&path, &*contents)
						.map(|()| true)
						.map_err(|error| {
							tracing::warn!(
								path = %path.display(),
								bytes = contents.len(),
								error = %error,
								"cannot write the file chosen in the save dialog"
							);
							error.to_string()
						}),
					Ok(None) => Ok(false),
					Err(error) => {
						tracing::warn!(code = error.code().0, error = %error, "save dialog failed");
						Err(error.message())
					},
				})
			},
			Kind::Message(message) => message_box(owner, self.id, &message),
		};
		Event::Dialog { id: self.id, result }
	}
}

/// Runs an `IFileOpenDialog`: the chosen paths, empty when canceled.
/// [`Pick::Both`] picks files (the dialog cannot mix files and folders).
fn open(owner: HWND, id: DialogId, dialog: &OpenDialog) -> windows::core::Result<Vec<PathBuf>> {
	// SAFETY: COM is initialized on the window's thread (OLE, `drag::init`).
	let picker: IFileOpenDialog =
		unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
	let mut options = FOS_FORCEFILESYSTEM;
	if dialog.pick == Pick::Directories {
		options |= FOS_PICKFOLDERS;
	}
	if dialog.multiple {
		options |= FOS_ALLOWMULTISELECT;
	}
	let filters = if dialog.pick == Pick::Directories {
		Filters::default()
	} else {
		Filters::new(&dialog.filters)
	};
	let common = Common {
		title:       dialog.title.as_deref(),
		button:      dialog.button.as_deref(),
		directory:   dialog.directory.as_deref(),
		filters:     &filters,
		show_hidden: dialog.show_hidden,
	};
	configure(&picker, options, &common)?;
	let chosen = Rc::new(RefCell::new(None));
	set_native(id, Native::File {
		picker:   picker.clone().into(),
		chosen:   Rc::clone(&chosen),
		save:     false,
		multiple: dialog.multiple,
	});
	if !show(&picker, owner)? {
		return Ok(Vec::new());
	}
	if let Some(Chosen::Open(files)) = chosen.borrow_mut().take() {
		return Ok(files);
	}
	// SAFETY: the dialog closed with a choice.
	let items = unsafe { picker.GetResults() }?;
	// SAFETY: plain queries of the result array.
	let count = unsafe { items.GetCount() }?;
	// SAFETY: `index` is below the array's count.
	(0..count)
		.map(|index| unsafe { items.GetItemAt(index) }.and_then(|item| path(&item)))
		.collect()
}

/// Runs an `IFileSaveDialog` (which confirms overwriting): the chosen path,
/// `None` when canceled.
fn save(owner: HWND, id: DialogId, dialog: &SaveDialog) -> windows::core::Result<Option<PathBuf>> {
	// SAFETY: COM is initialized on the window's thread (OLE, `drag::init`).
	let picker: IFileSaveDialog =
		unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }?;
	let filters = Filters::new(&dialog.filters);
	let common = Common {
		title:       dialog.title.as_deref(),
		button:      dialog.button.as_deref(),
		directory:   dialog.directory.as_deref(),
		filters:     &filters,
		show_hidden: dialog.show_hidden,
	};
	configure(&picker, FOS_FORCEFILESYSTEM, &common)?;
	if let Some(name) = &dialog.name {
		let name = wide(name);
		// SAFETY: `name` is NUL-terminated and outlives the call (copied).
		unsafe { picker.SetFileName(WinPcwstr(name.as_ptr())) }?;
	}
	if let Some(extension) = default_extension(&dialog.filters) {
		let extension = wide(extension);
		// SAFETY: as above.
		unsafe { picker.SetDefaultExtension(WinPcwstr(extension.as_ptr())) }?;
	}
	let chosen = Rc::new(RefCell::new(None));
	set_native(id, Native::File {
		picker:   picker.clone().into(),
		chosen:   Rc::clone(&chosen),
		save:     true,
		multiple: false,
	});
	if !show(&picker, owner)? {
		return Ok(None);
	}
	if let Some(Chosen::Save(path)) = chosen.borrow_mut().take() {
		return Ok(Some(path));
	}
	// SAFETY: the dialog closed with a choice.
	let item = unsafe { picker.GetResult() }?;
	path(&item).map(Some)
}

/// Settings both file dialogs share.
struct Common<'a> {
	/// Window title.
	title:       Option<&'a str>,
	/// Confirm button label.
	button:      Option<&'a str>,
	/// Starting folder.
	directory:   Option<&'a Path>,
	/// File types.
	filters:     &'a Filters,
	/// List hidden (and protected system) files.
	show_hidden: bool,
}

/// File types as the NUL-terminated strings `SetFileTypes` points at.
#[derive(Default)]
struct Filters {
	/// (Shown name, `*.ext;*.ext` pattern) per filter.
	wide: Vec<(Vec<u16>, Vec<u16>)>,
}

impl Filters {
	/// The wide strings of `filters`.
	fn new(filters: &[FileFilter]) -> Self {
		Self {
			wide: filters
				.iter()
				.map(|filter| (wide(&filter.name), wide(&filter_spec(filter))))
				.collect(),
		}
	}

	/// The filter specs pointing into `self`.
	fn specs(&self) -> Vec<COMDLG_FILTERSPEC> {
		self
			.wide
			.iter()
			.map(|(name, spec)| COMDLG_FILTERSPEC {
				pszName: WinPcwstr(name.as_ptr()),
				pszSpec: WinPcwstr(spec.as_ptr()),
			})
			.collect()
	}
}

/// Applies `options` (on top of the dialog's defaults) and `common`.
fn configure(
	picker: &IFileDialog,
	options: FILEOPENDIALOGOPTIONS,
	common: &Common<'_>,
) -> windows::core::Result<()> {
	let mut options = options;
	if common.show_hidden {
		options |= FOS_FORCESHOWHIDDEN;
	}
	// SAFETY: plain calls on a live dialog; every string is NUL-terminated
	// and lives until the call returns (the dialog copies them).
	unsafe {
		picker.SetOptions(picker.GetOptions()? | options)?;
		if let Some(title) = common.title {
			picker.SetTitle(WinPcwstr(wide(title).as_ptr()))?;
		}
		if let Some(button) = common.button {
			picker.SetOkButtonLabel(WinPcwstr(wide(button).as_ptr()))?;
		}
		if let Some(directory) = common.directory {
			let directory = wide_path(&std::path::absolute(directory).unwrap_or_default());
			// A missing folder is not an error: the dialog starts elsewhere.
			if let Ok(folder) =
				SHCreateItemFromParsingName::<_, _, IShellItem>(WinPcwstr(directory.as_ptr()), None)
			{
				picker.SetFolder(&folder)?;
			}
		}
		let specs = common.filters.specs();
		if !specs.is_empty() {
			picker.SetFileTypes(&specs)?;
			picker.SetFileTypeIndex(1)?;
		}
	}
	Ok(())
}

/// Shows `picker` modally over `owner`: `false` when the user canceled.
fn show(picker: &IFileDialog, owner: HWND) -> windows::core::Result<bool> {
	// SAFETY: `owner` is the window's handle, on its thread.
	match unsafe { picker.Show(Some(WinHwnd(owner))) } {
		Ok(()) => Ok(true),
		Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => {
			tracing::debug!("file dialog canceled by the user");
			Ok(false)
		},
		Err(error) => Err(error),
	}
}

/// The file-system path of a chosen item.
fn path(item: &IShellItem) -> windows::core::Result<PathBuf> {
	// SAFETY: a plain query; the returned string is ours to free.
	let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }?;
	// SAFETY: `name` is a NUL-terminated string from `GetDisplayName`, freed
	// with the COM allocator once copied.
	unsafe {
		let path = PathBuf::from(OsString::from_wide(name.as_wide()));
		CoTaskMemFree(Some(name.0.cast_const().cast()));
		Ok(path)
	}
}

/// The `SetFileTypes` pattern of `filter`: `*.png;*.jpg`, or `*.*` when it
/// has no extensions or one of them is `*`.
fn filter_spec(filter: &FileFilter) -> String {
	let any = filter.extensions.is_empty() || filter.extensions.iter().any(|ext| ext == "*");
	if any {
		return "*.*".to_owned();
	}
	filter
		.extensions
		.iter()
		.map(|ext| format!("*.{}", ext.trim_start_matches('.')))
		.collect::<Vec<_>>()
		.join(";")
}

/// The extension a save dialog appends to a name without one: the first
/// filter's first extension, unless that is `*`.
fn default_extension(filters: &[FileFilter]) -> Option<&str> {
	let ext = filters.first()?.extensions.first()?.trim_start_matches('.');
	(!ext.is_empty() && ext != "*").then_some(ext)
}

/// `TaskDialogIndirect`.
type TaskDialogIndirect =
	unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> HRESULT;

/// Common Controls 6, loaded under its own activation context.
struct Comctl6 {
	/// The activation context (a `HANDLE`), kept for the process.
	context:     usize,
	/// Its `TaskDialogIndirect`.
	task_dialog: TaskDialogIndirect,
}

impl Comctl6 {
	/// Common Controls 6, loaded on first use; `None` when unavailable.
	fn get() -> Option<&'static Self> {
		static COMCTL6: LazyLock<Option<Comctl6>> = LazyLock::new(Comctl6::load);
		COMCTL6.as_ref()
	}

	/// Creates the activation context from a temporary manifest and loads
	/// `comctl32.dll` under it.
	fn load() -> Option<Self> {
		let manifest = env::temp_dir().join(format!("aiden-comctl6-{}.manifest", process::id()));
		fs::write(&manifest, MANIFEST)
			.inspect_err(|e| tracing::warn!(error = %e, "cannot write the comctl6 manifest"))
			.ok()?;
		let source = wide_path(&manifest);
		let request = ACTCTXW {
			cbSize: mem::size_of::<ACTCTXW>() as u32,
			lpSource: source.as_ptr(),
			..Default::default()
		};
		// SAFETY: `request` points at the NUL-terminated manifest path, which
		// is read before the call returns.
		let context = unsafe { CreateActCtxW(&request) };
		let created = (context != INVALID_HANDLE_VALUE).ok_or_else(std::io::Error::last_os_error);
		let _ = fs::remove_file(&manifest);
		if let Err(e) = created {
			tracing::warn!(error = %e, "cannot create the comctl6 activation context");
			return None;
		}
		let module = {
			let _active = Activation::new(context);
			// SAFETY: loads the system library; under the context it resolves
			// to Common Controls 6.
			unsafe { LoadLibraryW(w!("comctl32.dll")) }
		};
		// SAFETY: a plain export lookup (null module: `None`).
		let found = (!module.is_null())
			.then(|| unsafe { GetProcAddress(module, s!("TaskDialogIndirect")) })
			.flatten();
		let Some(found) = found else {
			tracing::warn!(loaded = !module.is_null(), "cannot find TaskDialogIndirect");
			// SAFETY: the context is unused.
			unsafe { ReleaseActCtx(context) };
			return None;
		};
		tracing::debug!("comctl6 task dialogs available");
		Some(Self {
			context:     context as usize,
			// SAFETY: the export has `TaskDialogIndirect`'s documented
			// signature; the module stays loaded for the process.
			task_dialog: unsafe {
				mem::transmute::<unsafe extern "system" fn() -> isize, TaskDialogIndirect>(found)
			},
		})
	}
}

/// An activated activation context; deactivated when dropped.
struct Activation(Option<usize>);

impl Activation {
	/// Activates `context` on this thread (a no-op guard when that fails).
	fn new(context: HANDLE) -> Self {
		let mut cookie = 0;
		// SAFETY: `context` is a live activation context.
		let activated = unsafe { ActivateActCtx(context, &mut cookie) } != 0;
		if !activated {
			tracing::warn!(
				error = %std::io::Error::last_os_error(),
				"cannot activate the comctl6 context"
			);
		}
		Self(activated.then_some(cookie))
	}
}

impl Drop for Activation {
	fn drop(&mut self) {
		if let Some(cookie) = self.0 {
			// SAFETY: balances the activation above, on the same thread.
			unsafe { DeactivateActCtx(0, cookie) };
		}
	}
}

/// Shows `message` as a task dialog, or with `MessageBoxW` when task dialogs
/// are unavailable.
///
/// An owner behind other windows (Windows keeps a process that was not in
/// the foreground from taking it, as after an update's relaunch) flashes its
/// taskbar button until it comes forward, or the box would wait unseen.
fn message_box(owner: HWND, id: DialogId, message: &MessageBox) -> DialogResult {
	if !owner.is_null() {
		super::taskbar::flash(owner, true);
	}
	Comctl6::get()
		.and_then(|comctl6| task_dialog(comctl6, owner, id, message))
		.unwrap_or_else(|| {
			tracing::debug!("showing the message box with MessageBoxW");
			fallback(owner, message)
		})
}

/// Callback state stays on the stack throughout `TaskDialogIndirect`.
struct TaskContext {
	id:       DialogId,
	count:    usize,
	cancel:   Option<usize>,
	checkbox: bool,
	custom:   bool,
}

/// Keeps the task dialog's window available only during its lifetime.
unsafe extern "system" fn task_callback(
	hwnd: HWND,
	notification: u32,
	_wparam: usize,
	_lparam: isize,
	data: isize,
) -> HRESULT {
	// SAFETY: data points to TaskContext for the duration of TaskDialogIndirect.
	let context = unsafe { &*(data as *const TaskContext) };
	if notification == TDN_CREATED as u32 {
		set_native(context.id, Native::Task {
			hwnd,
			count: context.count,
			cancel: context.cancel,
			checkbox: context.checkbox,
			custom: context.custom,
		});
	} else if notification == TDN_DESTROYED as u32 {
		set_native(context.id, Native::Unsupported);
	}
	0
}

/// The dialog title: the message's, else the owner window's.
fn title(owner: HWND, message: &MessageBox) -> Vec<u16> {
	if let Some(title) = &message.title {
		return wide(title);
	}
	// SAFETY: plain queries of the window's text into a buffer with room for
	// it and its NUL.
	unsafe {
		let len = usize::try_from(GetWindowTextLengthW(owner)).unwrap_or(0);
		let mut text = vec![0u16; len + 1];
		let written = GetWindowTextW(owner, text.as_mut_ptr(), text.len() as i32);
		text.truncate(usize::try_from(written).unwrap_or(0));
		text.push(0);
		text
	}
}

/// Shows `message` with `TaskDialogIndirect`: custom buttons (ids from
/// [`FIRST_BUTTON`], `&` access keys), the default button, the checkbox as
/// the verification checkbox, Escape and the close button allowed only with
/// a cancel button. `None` when the call fails.
fn task_dialog(
	comctl6: &Comctl6,
	owner: HWND,
	id: DialogId,
	message: &MessageBox,
) -> Option<DialogResult> {
	let title = title(owner, message);
	let text = wide(&message.message);
	let detail = message.detail.as_deref().map(wide);
	let labels: Vec<Vec<u16>> = message.buttons.iter().map(|label| wide(label)).collect();
	let buttons: Vec<TASKDIALOG_BUTTON> = (FIRST_BUTTON..)
		.zip(&labels)
		.map(|(id, label)| TASKDIALOG_BUTTON { nButtonID: id, pszButtonText: label.as_ptr() })
		.collect();
	let checkbox = message.checkbox.as_ref().map(|(label, _)| wide(label));
	let mut flags = TDF_POSITION_RELATIVE_TO_WINDOW;
	if message.cancel.is_some() {
		flags |= TDF_ALLOW_DIALOG_CANCELLATION;
	}
	if message
		.checkbox
		.as_ref()
		.is_some_and(|&(_, checked)| checked)
	{
		flags |= TDF_VERIFICATION_FLAG_CHECKED;
	}
	let icon = match message.kind {
		MessageKind::None => TASKDIALOGCONFIG_0 { pszMainIcon: ptr::null() },
		MessageKind::Info => TASKDIALOGCONFIG_0 { pszMainIcon: TD_INFORMATION_ICON },
		MessageKind::Warning => TASKDIALOGCONFIG_0 { pszMainIcon: TD_WARNING_ICON },
		MessageKind::Error => TASKDIALOGCONFIG_0 { pszMainIcon: TD_ERROR_ICON },
		MessageKind::Question => {
			flags |= TDF_USE_HICON_MAIN;
			// SAFETY: a shared system icon; never destroyed.
			TASKDIALOGCONFIG_0 { hMainIcon: unsafe { LoadIconW(ptr::null_mut(), IDI_QUESTION) } }
		},
	};
	let default = message.default.min(buttons.len().saturating_sub(1));
	let context = TaskContext {
		id,
		count: message.buttons.len().max(1),
		cancel: message.cancel,
		checkbox: message.checkbox.is_some(),
		custom: !buttons.is_empty(),
	};
	let config = TASKDIALOGCONFIG {
		cbSize: mem::size_of::<TASKDIALOGCONFIG>() as u32,
		hwndParent: owner,
		dwFlags: flags,
		dwCommonButtons: if buttons.is_empty() {
			TDCBF_OK_BUTTON
		} else {
			0
		},
		pszWindowTitle: title.as_ptr(),
		Anonymous1: icon,
		pszMainInstruction: text.as_ptr(),
		pszContent: detail
			.as_ref()
			.map_or(ptr::null(), |detail| detail.as_ptr()),
		cButtons: buttons.len() as u32,
		pButtons: buttons.as_ptr(),
		nDefaultButton: if buttons.is_empty() {
			IDOK
		} else {
			FIRST_BUTTON + default as i32
		},
		pszVerificationText: checkbox
			.as_ref()
			.map_or(ptr::null(), |label| label.as_ptr()),
		pfCallback: Some(task_callback),
		lpCallbackData: &raw const context as isize,
		..Default::default()
	};
	let (mut chosen, mut checked): (i32, BOOL) = (0, 0);
	let result = {
		let _active = Activation::new(comctl6.context as HANDLE);
		// SAFETY: `config` and every string and button it points at outlive
		// the call; the outputs are writable locals.
		unsafe { (comctl6.task_dialog)(&config, &mut chosen, ptr::null_mut(), &mut checked) }
	};
	if result < 0 {
		tracing::warn!(code = result, "TaskDialogIndirect failed");
	}
	(result >= 0).then(|| DialogResult::Message {
		button:  task_dialog_answer(chosen, buttons.len(), message.cancel),
		checked: checked != 0,
	})
}

/// The button index a task dialog's result `chosen` stands for: a custom
/// button's index, else (Escape, the close button, the lone OK) the cancel
/// button, else the first.
fn task_dialog_answer(chosen: i32, buttons: usize, cancel: Option<usize>) -> usize {
	usize::try_from(chosen - FIRST_BUTTON)
		.ok()
		.filter(|&index| index < buttons)
		.or(cancel)
		.unwrap_or(0)
}

/// Shows `message` with `MessageBoxW`, which only has standard buttons with
/// system labels: one button (or none) shows OK; two show OK/Cancel when
/// the second is the cancel button, else Yes/No; three or more show
/// Yes/No/Cancel (buttons past the third are unreachable). The buttons
/// answer with their position; Escape and the close button, available only
/// with a Cancel button, answer with Cancel's. The message and detail share
/// the body, and there is no checkbox (it reports its initial state).
fn fallback(owner: HWND, message: &MessageBox) -> DialogResult {
	let (style, ids): (u32, &[MESSAGEBOX_RESULT]) = match message.buttons.len() {
		0 | 1 => (MB_OK, &[IDOK]),
		2 if message.cancel == Some(1) => (MB_OKCANCEL, &[IDOK, IDCANCEL]),
		2 => (MB_YESNO, &[IDYES, IDNO]),
		_ => (MB_YESNOCANCEL, &[IDYES, IDNO, IDCANCEL]),
	};
	let icon = match message.kind {
		MessageKind::None => 0,
		MessageKind::Info => MB_ICONINFORMATION,
		MessageKind::Question => MB_ICONQUESTION,
		MessageKind::Warning => MB_ICONWARNING,
		MessageKind::Error => MB_ICONERROR,
	};
	// `MB_DEFBUTTON2` and `MB_DEFBUTTON3` follow `MB_DEFBUTTON1` in steps of
	// 0x100.
	let default = MB_DEFBUTTON1 + 0x100 * message.default.min(ids.len() - 1) as u32;
	let body = match &message.detail {
		Some(detail) => format!("{}\n\n{detail}", message.message),
		None => message.message.clone(),
	};
	let (title, body) = (title(owner, message), wide(&body));
	// SAFETY: both strings are NUL-terminated and outlive the call.
	let chosen =
		unsafe { MessageBoxW(owner, body.as_ptr(), title.as_ptr(), style | icon | default) };
	DialogResult::Message {
		button:  ids
			.iter()
			.position(|&id| id == chosen)
			.or(message.cancel)
			.unwrap_or(0),
		checked: message
			.checkbox
			.as_ref()
			.is_some_and(|&(_, checked)| checked),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn filter(extensions: &[&str]) -> FileFilter {
		FileFilter {
			name:       "Images".to_owned(),
			extensions: extensions.iter().map(|&ext| ext.to_owned()).collect(),
		}
	}

	#[test]
	fn filter_specs_join_extensions_and_treat_star_as_any() {
		assert_eq!(filter_spec(&filter(&["png", "jpg"])), "*.png;*.jpg");
		assert_eq!(filter_spec(&filter(&[".svg"])), "*.svg");
		assert_eq!(filter_spec(&filter(&["png", "*"])), "*.*");
		assert_eq!(filter_spec(&filter(&[])), "*.*");
	}

	#[test]
	fn default_extension_is_the_first_filters_first_concrete_extension() {
		assert_eq!(default_extension(&[filter(&["png", "jpg"]), filter(&["gif"])]), Some("png"));
		assert_eq!(default_extension(&[filter(&["*"])]), None);
		assert_eq!(default_extension(&[]), None);
	}

	#[test]
	fn task_dialog_answers_map_to_button_indices() {
		assert_eq!(task_dialog_answer(FIRST_BUTTON + 2, 3, Some(0)), 2);
		// Escape or the close button: the cancel button.
		assert_eq!(task_dialog_answer(IDCANCEL, 3, Some(1)), 1);
		// The lone standard OK button.
		assert_eq!(task_dialog_answer(IDOK, 0, None), 0);
	}
}
