//! The Photos picker (`PHPickerViewController`): an [`OpenDialog`] asking
//! for [`PickSource::Photos`](crate::PickSource::Photos) picks pictures
//! from the photo library, without the app holding access to it. The
//! chosen pictures answer as [`DialogResult::Open`]'s blobs, in the order
//! chosen: each in the first type programs read that it has (PNG, JPEG,
//! GIF, WebP), a HEIC photo transcoded to JPEG by the picker (its
//! compatible representation), else as the picture it is.

use std::{cell::RefCell, sync::Arc};

use block2::RcBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::{
	DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, extern_protocol,
	msg_send,
	rc::{Allocated, Retained},
	runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol},
};
use objc2_foundation::{NSArray, NSData, NSError, NSString};
use parking_lot::Mutex;
use aiden_filetype::clipboard::CHAT_PICTURES;

use super::{app::AidenViewController, text::ns, view::AidenView};
use crate::{Blob, DialogId, DialogResult, Event, OpenDialog};

#[link(name = "PhotosUI", kind = "framework")]
unsafe extern "C" {}

/// `PHPickerConfigurationAssetRepresentationModeCompatible`: the picker
/// transcodes what other apps may not read (HEIC photos to JPEG).
const COMPATIBLE: isize = 2;
/// `PHPickerConfigurationSelectionOrdered`: number the selections and
/// deliver the results in tap order, not library order.
const ORDERED: isize = 1;

extern_protocol!(
	/// `PHPickerViewControllerDelegate`.
	unsafe trait PHPickerViewControllerDelegate: NSObjectProtocol {}
);

/// Instance variables of [`PhotosDelegate`].
pub struct PhotosIvars {
	/// The request's id.
	id:     DialogId,
	/// The view the answer goes to.
	target: Arc<MainThreadBound<Retained<AidenView>>>,
}

thread_local! {
	/// The delegates of the pickers shown (UIKit holds them weakly).
	static PICKERS: RefCell<Vec<Retained<PhotosDelegate>>> = const { RefCell::new(Vec::new()) };
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `PhotosDelegate` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = PhotosIvars]
	struct PhotosDelegate;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for PhotosDelegate {}

	// SAFETY: the signature matches `PHPickerViewControllerDelegate`'s one
	// required method.
	unsafe impl PHPickerViewControllerDelegate for PhotosDelegate {
		#[unsafe(method(picker:didFinishPicking:))]
		fn did_finish(&self, picker: &AnyObject, results: &NSArray<AnyObject>) {
			// SAFETY: the picker is a view controller this app presented.
			let _: () = unsafe {
				msg_send![picker, dismissViewControllerAnimated: true, completion: std::ptr::null::<AnyObject>()]
			};
			let id = self.ivars().id;
			let target = Arc::clone(&self.ivars().target);
			PICKERS.with_borrow_mut(|pickers| pickers.retain(|p| p.ivars().id != id));
			load(id, target, &results.to_vec());
		}
	}
);

/// Shows the Photos picker for `dialog` (one picture, or several when it
/// allows); the answer arrives once every chosen picture loaded.
pub fn open(
	view: &AidenView,
	controller: &AidenViewController,
	dialog: &OpenDialog,
) -> DialogId {
	let id = DialogId::next();
	let mtm = view.mtm();
	let (Some(config_class), Some(filter_class), Some(picker_class)) = (
		AnyClass::get(c"PHPickerConfiguration"),
		AnyClass::get(c"PHPickerFilter"),
		AnyClass::get(c"PHPickerViewController"),
	) else {
		tracing::warn!("PhotosUI is missing: no Photos picker");
		answer(id, &view.retain(), Vec::new());
		return id;
	};
	// SAFETY: PHPickerConfiguration's designated initializer and setters,
	// with the types they take; `imagesFilter` is a class property;
	// `initWithConfiguration:` copies the configuration.
	let picker: Retained<AnyObject> = unsafe {
		let config: Retained<AnyObject> = msg_send![config_class, new];
		let filter: Retained<AnyObject> = msg_send![filter_class, imagesFilter];
		let _: () = msg_send![&*config, setFilter: &*filter];
		let _: () = msg_send![&*config, setSelectionLimit: isize::from(!dialog.multiple)];
		if dialog.multiple {
			let _: () = msg_send![&*config, setSelection: ORDERED];
		}
		let _: () = msg_send![&*config, setPreferredAssetRepresentationMode: COMPATIBLE];
		let picker: Allocated<AnyObject> = msg_send![picker_class, alloc];
		msg_send![picker, initWithConfiguration: &*config]
	};
	let ivars = PhotosIvars { id, target: Arc::new(MainThreadBound::new(view.retain(), mtm)) };
	let this = PhotosDelegate::alloc(mtm).set_ivars(ivars);
	// SAFETY: `NSObject`'s designated initializer.
	let delegate: Retained<PhotosDelegate> = unsafe { msg_send![super(this), init] };
	PICKERS.with_borrow_mut(|pickers| pickers.push(delegate.clone()));
	tracing::debug!(id = id.0, multiple = dialog.multiple, "photos picker shown");
	// SAFETY: the delegate is kept in `PICKERS` until it answers; presenting
	// a fresh controller from the window's root.
	unsafe {
		let _: () = msg_send![&*picker, setDelegate: &*delegate];
		let _: () = msg_send![
			controller,
			presentViewController: &*picker,
			animated: true,
			completion: std::ptr::null::<AnyObject>()
		];
	}
	id
}

/// The pictures still loading for one answer, by place in the choice.
struct Loading {
	/// One per chosen picture: `None` until it loads (or failed to).
	blobs: Vec<Option<Blob>>,
	/// How many have yet to answer.
	left:  usize,
}

/// Loads each picker result's picture (`NSItemProvider`, off the main
/// thread) and answers request `id` once all have.
fn load(
	id: DialogId,
	target: Arc<MainThreadBound<Retained<AidenView>>>,
	results: &[Retained<AnyObject>],
) {
	if results.is_empty() {
		// Canceled.
		dispatch(id, target, Vec::new());
		return;
	}
	let loading =
		Arc::new(Mutex::new(Loading { blobs: vec![None; results.len()], left: results.len() }));
	for (at, result) in results.iter().enumerate() {
		// SAFETY: a PHPickerResult's item provider.
		let provider: Retained<AnyObject> = unsafe { msg_send![&**result, itemProvider] };
		// SAFETY: an `NSString` property, possibly nil.
		let suggested: Option<Retained<NSString>> = unsafe { msg_send![&*provider, suggestedName] };
		let stem = suggested.map_or_else(|| String::from("Photo"), |s| s.to_string());
		let picture = CHAT_PICTURES.iter().find(|picture| {
			// SAFETY: takes a type identifier, answers a BOOL.
			unsafe { msg_send![&*provider, hasItemConformingToTypeIdentifier: &*ns(picture.apple)] }
		});
		let (uti, mime) = picture.map_or(("public.image", ""), |p| (p.apple, p.kind.mime()));
		let name = match picture.and_then(|p| p.kind.extension()) {
			Some(ext) => format!("{stem}.{ext}"),
			None => stem,
		};
		let (loading, target) = (Arc::clone(&loading), Arc::clone(&target));
		let handler = RcBlock::new(move |data: *mut NSData, _error: *mut NSError| {
			// SAFETY: the provider hands a valid `NSData` or nil, alive for
			// the block's run.
			let bytes = unsafe { data.as_ref() }.map(NSData::to_vec);
			if bytes.is_none() {
				tracing::warn!(at, "a chosen picture didn't load");
			}
			let mut l = loading.lock();
			l.blobs[at] = bytes.map(|b| Blob {
				name:  name.clone(),
				mime:  String::from(mime),
				bytes: Arc::from(b),
			});
			l.left -= 1;
			if l.left == 0 {
				let blobs = l.blobs.drain(..).flatten().collect();
				drop(l);
				dispatch(id, Arc::clone(&target), blobs);
			}
		});
		// SAFETY: takes a type identifier and a block of the type
		// `(NSData *, NSError *)`, which the provider copies; the returned
		// `NSProgress` is not needed.
		let _: *mut AnyObject = unsafe {
			msg_send![&*provider, loadDataRepresentationForTypeIdentifier: &*ns(uti), completionHandler: &*handler]
		};
	}
}

/// Answers request `id` with `blobs` on the main thread, from any thread
/// (the camera's too, [`super::capture`]).
pub(super) fn dispatch(
	id: DialogId,
	target: Arc<MainThreadBound<Retained<AidenView>>>,
	blobs: Vec<Blob>,
) {
	DispatchQueue::main().exec_async(move || {
		if let Some(mtm) = MainThreadMarker::new() {
			answer(id, target.get(mtm), blobs);
		}
	});
}

/// Delivers `blobs` to `view` as request `id`'s answer.
fn answer(id: DialogId, view: &AidenView, blobs: Vec<Blob>) {
	tracing::debug!(id = id.0, chosen = blobs.len(), "pictures answered");
	view.dispatch(Event::Dialog { id, result: DialogResult::Open { files: Vec::new(), blobs } });
}
