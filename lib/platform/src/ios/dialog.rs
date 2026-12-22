//! Dialogs: document pickers (`UIDocumentPickerViewController`) to open
//! files and folders and to export what the app saves, and alerts
//! (`UIAlertController`) for message boxes. Each answers with
//! [`Event::Dialog`] under the id the request returned. An open dialog
//! that picks from the photo library or the camera ([`PickSource`]) is
//! [`super::photos`]'s or [`super::capture`]'s.

use std::{cell::RefCell, path::PathBuf};

use block2::RcBlock;
use objc2::{
	ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
	rc::{Retained, Weak},
	runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol},
};
use objc2_foundation::{NSArray, NSURL};

use super::{
	app::AidenViewController,
	text::ns,
	uikit::{self, UIAlertController, UIDocumentPickerDelegate, UIDocumentPickerViewController},
	view::AidenView,
};
use crate::{
	Contents, DialogId, DialogResult, Event, MessageBox, OpenDialog, Pick, PickSource, SaveDialog,
};

/// What a picker is for.
enum Purpose {
	/// Choosing files or folders to open.
	Open,
	/// Exporting the temporary file at this path (removed afterwards).
	Export(PathBuf),
}

/// Instance variables of [`PickerDelegate`].
pub struct PickerIvars {
	/// The request's id.
	id:      DialogId,
	/// The view the answer goes to.
	target:  Weak<AidenView>,
	/// What the picker is for.
	purpose: Purpose,
}

thread_local! {
	/// The delegates of the pickers shown (UIKit holds them weakly).
	static PICKERS: RefCell<Vec<Retained<PickerDelegate>>> = const { RefCell::new(Vec::new()) };
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `PickerDelegate` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = PickerIvars]
	struct PickerDelegate;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for PickerDelegate {}

	// SAFETY: the signatures match `UIDocumentPickerDelegate`.
	unsafe impl UIDocumentPickerDelegate for PickerDelegate {
		#[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
		fn did_pick(&self, _picker: &AnyObject, urls: &NSArray<NSURL>) {
			let result = match &self.ivars().purpose {
				Purpose::Open => {
					let files = urls
						.iter()
						.filter_map(|url| {
							// SAFETY: keeps access to a folder opened in place for the
							// rest of the process; copies need none and answer NO.
							let _: bool =
								unsafe { msg_send![&*url, startAccessingSecurityScopedResource] };
							url.to_file_path()
						})
						.collect();
					DialogResult::Open { files, blobs: Vec::new() }
				},
				Purpose::Export(temp) => {
					if let Err(e) = std::fs::remove_file(temp) {
						tracing::debug!(error = %e, "cannot remove the export file");
					}
					DialogResult::Written(Ok(true))
				},
			};
			self.answer(result);
		}

		#[unsafe(method(documentPickerWasCancelled:))]
		fn was_canceled(&self, _picker: &AnyObject) {
			let result = match &self.ivars().purpose {
				Purpose::Open => DialogResult::Open { files: Vec::new(), blobs: Vec::new() },
				Purpose::Export(temp) => {
					if let Err(e) = std::fs::remove_file(temp) {
						tracing::debug!(error = %e, "cannot remove the export file");
					}
					DialogResult::Written(Ok(false))
				},
			};
			self.answer(result);
		}
	}
);

impl PickerDelegate {
	/// A delegate answering request `id` to `target`, kept until it answers.
	fn new(
		mtm: MainThreadMarker,
		id: DialogId,
		target: &AidenView,
		purpose: Purpose,
	) -> Retained<Self> {
		let this =
			Self::alloc(mtm).set_ivars(PickerIvars { id, target: Weak::from(target), purpose });
		// SAFETY: `NSObject`'s designated initializer.
		let delegate: Retained<Self> = unsafe { msg_send![super(this), init] };
		PICKERS.with_borrow_mut(|pickers| pickers.push(delegate.clone()));
		delegate
	}

	/// Delivers `result` and lets the delegate go.
	fn answer(&self, result: DialogResult) {
		let id = self.ivars().id;
		PICKERS.with_borrow_mut(|pickers| pickers.retain(|p| p.ivars().id != id));
		if let Some(view) = self.ivars().target.load() {
			view.dispatch(Event::Dialog { id, result });
		}
	}
}

/// A `UTType` by identifier.
fn content_type(identifier: &str) -> Retained<AnyObject> {
	let class = AnyClass::get(c"UTType").expect("UniformTypeIdentifiers defines UTType");
	// SAFETY: `typeWithIdentifier:` takes an identifier string; the system
	// identifiers used here always exist.
	unsafe { msg_send![class, typeWithIdentifier: &*ns(identifier)] }
}

/// Presents `picker` with `delegate` from `controller`.
fn present(
	controller: &AidenViewController,
	picker: &UIDocumentPickerViewController,
	delegate: &PickerDelegate,
) {
	// SAFETY: the delegate is kept in `PICKERS` until it answers; presenting
	// a fresh controller from the window's root.
	unsafe {
		let _: () = msg_send![picker, setDelegate: delegate];
		let _: () = msg_send![
			controller,
			presentViewController: picker,
			animated: true,
			completion: std::ptr::null::<AnyObject>()
		];
	}
}

/// Shows a picker for `dialog`.
pub fn open(
	view: &AidenView,
	controller: &AidenViewController,
	dialog: &OpenDialog,
) -> DialogId {
	match dialog.source {
		PickSource::Files => {},
		PickSource::Photos => return super::photos::open(view, controller, dialog),
		PickSource::Camera => return super::capture::open(view, controller, dialog),
	}
	let id = DialogId::next();
	let mtm = view.mtm();
	let folders = dialog.pick == Pick::Directories;
	let types = NSArray::from_retained_slice(&[content_type(if folders {
		"public.folder"
	} else {
		"public.item"
	})]);
	// SAFETY: `initForOpeningContentTypes:asCopy:` takes `UTType`s and whether
	// to copy (files) or open in place (folders).
	let picker: Retained<UIDocumentPickerViewController> = unsafe {
		msg_send![
			UIDocumentPickerViewController::alloc(mtm),
			initForOpeningContentTypes: &*types,
			asCopy: !folders
		]
	};
	// SAFETY: `setAllowsMultipleSelection:` takes a `BOOL`.
	let _: () = unsafe { msg_send![&*picker, setAllowsMultipleSelection: dialog.multiple] };
	tracing::debug!(id = id.0, folders, multiple = dialog.multiple, "open dialog shown");
	let delegate = PickerDelegate::new(mtm, id, view, Purpose::Open);
	present(controller, &picker, &delegate);
	id
}

/// Answers a save dialog with no path: iOS pickers export files, they do
/// not name paths ([`save_file`] exports). The answer arrives after the
/// current callback (the app is inside one while it asks).
pub fn save(view: &AidenView, _dialog: &SaveDialog) -> DialogId {
	let id = DialogId::next();
	view.dispatch(Event::Dialog { id, result: DialogResult::Save(None) });
	id
}

/// Writes `contents` to a temporary file named as `dialog` proposes and
/// shows the export picker for it.
pub fn save_file(
	view: &AidenView,
	controller: &AidenViewController,
	dialog: &SaveDialog,
	contents: Contents,
) -> DialogId {
	let id = DialogId::next();
	let mut name = dialog
		.name
		.clone()
		.unwrap_or_else(|| aiden_i18n::tr!("dialog.untitled").into_owned());
	if !name.contains('.')
		&& let Some(ext) = dialog
			.filters
			.first()
			.and_then(|f| f.extensions.first())
			.filter(|e| *e != "*")
	{
		name = format!("{name}.{ext}");
	}
	let dir = std::env::temp_dir().join(format!("aiden-export-{}", id.0));
	let path = dir.join(&name);
	let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &*contents));
	let url = written.map_err(|e| e.to_string()).and_then(|()| {
		NSURL::from_file_path(&path).ok_or_else(|| format!("{}: not a file URL", path.display()))
	});
	let url = match url {
		Ok(url) => url,
		Err(error) => {
			tracing::warn!(error = %error, "cannot prepare the export file");
			view.dispatch(Event::Dialog { id, result: DialogResult::Written(Err(error)) });
			return id;
		},
	};
	let mtm = view.mtm();
	let urls = NSArray::from_retained_slice(&[url]);
	// SAFETY: `initForExportingURLs:asCopy:` takes file URLs and whether to
	// copy them.
	let picker: Retained<UIDocumentPickerViewController> = unsafe {
		msg_send![UIDocumentPickerViewController::alloc(mtm), initForExportingURLs: &*urls, asCopy: true]
	};
	tracing::debug!(id = id.0, "export dialog shown");
	let delegate = PickerDelegate::new(mtm, id, view, Purpose::Export(path));
	present(controller, &picker, &delegate);
	id
}

/// Shows `message` as an alert.
pub fn message(
	view: &AidenView,
	controller: &AidenViewController,
	message: &MessageBox,
) -> DialogId {
	let id = DialogId::next();
	let buttons = if message.buttons.is_empty() {
		vec![aiden_i18n::tr!("dialog.ok").into_owned()]
	} else {
		message.buttons.iter().map(|b| b.replace('&', "")).collect()
	};
	let checked = message.checkbox.as_ref().is_some_and(|(_, on)| *on);
	// SAFETY: `alertControllerWithTitle:message:preferredStyle:` takes two
	// optional strings and a `UIAlertControllerStyle`.
	let alert: Retained<UIAlertController> = unsafe {
		msg_send![
			UIAlertController::class(),
			alertControllerWithTitle: &*ns(&message.message),
			message: message.detail.as_deref().map(ns).as_deref(),
			preferredStyle: uikit::ALERT_STYLE_ALERT
		]
	};
	tracing::debug!(id = id.0, buttons = buttons.len(), "message box shown");
	let action_class = AnyClass::get(c"UIAlertAction").expect("UIKit defines UIAlertAction");
	let mut preferred = None;
	for (button, label) in buttons.iter().enumerate() {
		let target = Weak::from(view);
		let handler = RcBlock::new(move |_action: *mut AnyObject| {
			answer_later(&target, id, DialogResult::Message { button, checked });
		});
		let style = if message.cancel == Some(button) {
			uikit::ACTION_STYLE_CANCEL
		} else {
			uikit::ACTION_STYLE_DEFAULT
		};
		// SAFETY: `actionWithTitle:style:handler:` takes a string, a
		// `UIAlertActionStyle` and a block taking the action.
		let action: Retained<AnyObject> = unsafe {
			msg_send![action_class, actionWithTitle: &*ns(label), style: style, handler: &*handler]
		};
		// SAFETY: `addAction:` takes an alert action.
		let _: () = unsafe { msg_send![&*alert, addAction: &*action] };
		if button == message.default {
			preferred = Some(action);
		}
	}
	// SAFETY: `setPreferredAction:` takes one of the alert's actions;
	// presenting a fresh controller from the window's root.
	unsafe {
		if let Some(action) = preferred {
			let _: () = msg_send![&*alert, setPreferredAction: &*action];
		}
		let _: () = msg_send![
			controller,
			presentViewController: &*alert,
			animated: true,
			completion: std::ptr::null::<AnyObject>()
		];
	}
	id
}

/// Delivers `result` for request `id` to `target`'s app.
fn answer_later(target: &Weak<AidenView>, id: DialogId, result: DialogResult) {
	if let Some(view) = target.load() {
		view.dispatch(Event::Dialog { id, result });
	}
}
