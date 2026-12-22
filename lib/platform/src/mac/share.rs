//! Sharing through the macOS sharing services (Mail, Messages, `AirDrop`,
//! Notes, …): [`share`] shows an `NSSharingServicePicker` anchored in the
//! view, [`menu_row`] builds the picker's standard Share menu row. A
//! [`ShareDelegate`] follows the picker and the chosen service and delivers
//! [`Event::ShareFinished`] to the view that asked.

use std::{
	cell::{Cell, RefCell},
	ffi::c_void,
};

use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::{
	AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, ffi, msg_send,
	rc::{Retained, Weak},
	runtime::{AnyObject, ProtocolObject},
};
use objc2_app_kit::{
	NSMenuItem, NSSharingService, NSSharingServiceDelegate, NSSharingServicePicker,
	NSSharingServicePickerDelegate,
};
use objc2_foundation::{
	NSArray, NSError, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize, NSString,
	NSURL,
};

use super::{Post as _, view::AidenView};
use crate::{DRect, Event, HostError, ShareData, ShareMenu};

thread_local! {
	/// Delegates of shares in progress (a picker shown, or a service
	/// performing): pickers and services reference their delegates weakly.
	static ACTIVE: RefCell<Vec<Retained<ShareDelegate>>> = const { RefCell::new(Vec::new()) };
}

/// Key of the [`ShareDelegate`] associated with a Share menu row (its
/// address is the key; the value is unused).
static ROW_DELEGATE: u8 = 0;

/// Shows the sharing-service picker for `data` from the main queue, after
/// the current app callback returned, anchored to `anchor` (view points);
/// [`Event::ShareFinished`] follows. A window closed before the picker
/// showed drops the request.
///
/// # Errors
/// [`HostError::Unsupported`] when `data` has nothing a service could share
/// (no text, and no valid URL or file path). Any other data has services:
/// the picker always offers at least Copy and `AirDrop`.
pub fn share(view: &AidenView, data: &ShareData, anchor: DRect) -> Result<(), HostError> {
	let items = items(data).ok_or(HostError::Unsupported)?;
	let subject = data.title.as_deref().map(NSString::from_str);
	let bound = MainThreadBound::new((Weak::from(view), items, subject), view.mtm());
	DispatchQueue::main().post(move || {
		let Some(mtm) = MainThreadMarker::new() else {
			return;
		};
		let (view, items, subject) = bound.into_inner(mtm);
		let Some(view) = view.load().filter(|view| view.is_attached()) else {
			return;
		};
		// SAFETY: every item is an NSString or NSURL (`NSPasteboardWriting`).
		let picker =
			unsafe { NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items) };
		let delegate = ShareDelegate::new(mtm, Some(&view), subject, &picker, false);
		picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
		delegate.keep_alive();
		let rect = NSRect::new(
			NSPoint::new(anchor.x, anchor.y),
			NSSize::new(anchor.w.max(1.0), anchor.h.max(1.0)),
		);
		tracing::debug!("share picker shown");
		// The view is flipped: the maximum-y edge is the bottom one.
		picker.showRelativeToRect_ofView_preferredEdge(rect, &view, NSRectEdge::MaxY);
	});
	Ok(())
}

/// The Share menu row for `share`: `NSSharingServicePicker`'s standard
/// Share item (a submenu of the services that can share the data) titled
/// with the row's label; a disabled row when nothing in the data can be
/// shared. The chosen service's outcome reaches `view` as
/// [`Event::ShareFinished`] (nothing without a view). In a context menu
/// (`popup`), choosing a service also ends the view's popup with
/// [`Event::MenuClosed`], as the service's row is not one of the view's.
pub fn menu_row(
	mtm: MainThreadMarker,
	share: &ShareMenu,
	view: Option<&AidenView>,
	popup: bool,
) -> Retained<NSMenuItem> {
	let title = NSString::from_str(&share.label);
	let Some(items) = items(&share.data) else {
		// SAFETY: a row without action.
		let row = unsafe {
			NSMenuItem::initWithTitle_action_keyEquivalent(
				NSMenuItem::alloc(mtm),
				&title,
				None,
				&NSString::new(),
			)
		};
		row.setEnabled(false);
		return row;
	};
	// SAFETY: every item is an NSString or NSURL (`NSPasteboardWriting`).
	let picker =
		unsafe { NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items) };
	let subject = share.data.title.as_deref().map(NSString::from_str);
	let delegate = ShareDelegate::new(mtm, view, subject, &picker, popup);
	picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
	let row = picker.standardShareMenuItem(mtm);
	row.setTitle(&title);
	row.setEnabled(true);
	let row_object: &AnyObject = &row;
	let delegate_object: &AnyObject = &delegate;
	// SAFETY: both are live objects; the row retains the delegate (which
	// holds the picker) for as long as the row lives, the key is a static
	// address and RETAIN_NONATOMIC is a valid policy.
	unsafe {
		ffi::objc_setAssociatedObject(
			std::ptr::from_ref(row_object).cast_mut(),
			std::ptr::from_ref(&ROW_DELEGATE).cast::<c_void>(),
			std::ptr::from_ref(delegate_object).cast_mut(),
			ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
		);
	}
	row
}

/// The items a sharing service receives for `data`: the text as an
/// `NSString`, each URL that parses as an `NSURL`, each file as a file URL;
/// `None` when there is none. The title is not an item (it becomes the
/// service's subject).
fn items(data: &ShareData) -> Option<Retained<NSArray>> {
	let mut items: Vec<Retained<AnyObject>> = Vec::new();
	if let Some(text) = &data.text {
		items.push(Retained::into_super(Retained::into_super(NSString::from_str(text))));
	}
	for url in &data.urls {
		if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
			items.push(Retained::into_super(Retained::into_super(url)));
		}
	}
	for file in &data.files {
		if let Some(url) = NSURL::from_file_path(file) {
			items.push(Retained::into_super(Retained::into_super(url)));
		}
	}
	(!items.is_empty()).then(|| NSArray::from_retained_slice(&items))
}

/// Instance variables of [`ShareDelegate`].
struct ShareDelegateIvars {
	/// Who receives [`Event::ShareFinished`].
	view:    Option<Weak<AidenView>>,
	/// The data's title, set as each chosen service's subject.
	subject: Option<Retained<NSString>>,
	/// The picker it follows (pickers hold their delegate weakly; this keeps
	/// a menu row's picker alive with the row).
	#[expect(dead_code, reason = "only held to keep the picker alive")]
	picker:  Retained<NSSharingServicePicker>,
	/// Title of the service performing, while one is.
	chosen:  RefCell<Option<String>>,
	/// Whether it belongs to a context-menu row.
	popup:   bool,
	/// Whether it is in [`ACTIVE`].
	active:  Cell<bool>,
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `ShareDelegate` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = ShareDelegateIvars]
	struct ShareDelegate;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for ShareDelegate {}

	// SAFETY: the method signatures match `NSSharingServicePickerDelegate`.
	unsafe impl NSSharingServicePickerDelegate for ShareDelegate {
		#[unsafe(method_id(sharingServicePicker:delegateForSharingService:))]
		fn delegate_for_service(
			&self,
			_picker: &NSSharingServicePicker,
			service: &NSSharingService,
		) -> Option<Retained<ProtocolObject<dyn NSSharingServiceDelegate>>> {
			self.chose(service);
			Some(ProtocolObject::from_retained(self.retain()))
		}

		#[unsafe(method(sharingServicePicker:didChooseSharingService:))]
		fn did_choose_service(
			&self,
			_picker: &NSSharingServicePicker,
			service: Option<&NSSharingService>,
		) {
			match service {
				Some(service) => self.chose(service),
				None => self.finish(None),
			}
		}
	}

	// SAFETY: the method signatures match `NSSharingServiceDelegate`.
	unsafe impl NSSharingServiceDelegate for ShareDelegate {
		#[unsafe(method(sharingService:didShareItems:))]
		fn did_share(&self, service: &NSSharingService, _items: &NSArray) {
			let name = self
				.ivars()
				.chosen
				.take()
				.unwrap_or_else(|| service.title().to_string());
			self.finish(Some(name));
		}

		#[unsafe(method(sharingService:didFailToShareItems:error:))]
		fn did_fail(&self, _service: &NSSharingService, _items: &NSArray, error: &NSError) {
			tracing::warn!(error = %error.localizedDescription(), "sharing failed");
			self.finish(None);
		}
	}
);

impl ShareDelegate {
	/// A delegate reporting `picker`'s outcome to `view`, giving chosen
	/// services `subject`.
	fn new(
		mtm: MainThreadMarker,
		view: Option<&AidenView>,
		subject: Option<Retained<NSString>>,
		picker: &NSSharingServicePicker,
		popup: bool,
	) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(ShareDelegateIvars {
			view: view.map(Weak::from),
			subject,
			picker: picker.retain(),
			chosen: RefCell::new(None),
			popup,
			active: Cell::new(false),
		});
		// SAFETY: `init` is NSObject's designated initializer.
		unsafe { msg_send![super(this), init] }
	}

	/// Keeps it alive until the share finishes.
	fn keep_alive(&self) {
		if !self.ivars().active.replace(true) {
			ACTIVE.with(|active| active.borrow_mut().push(self.retain()));
		}
	}

	/// The user chose `service`: it gets the subject and this delegate, and
	/// the share is in progress until the service reports.
	fn chose(&self, service: &NSSharingService) {
		let iv = self.ivars();
		if iv.chosen.borrow().is_some() {
			return;
		}
		if let Some(subject) = &iv.subject {
			service.setSubject(Some(subject));
		}
		service.setDelegate(Some(ProtocolObject::from_ref(self)));
		tracing::debug!("share service chosen");
		iv.chosen.replace(Some(service.title().to_string()));
		self.keep_alive();
		self.end_popup();
	}

	/// Ends a context menu whose Share submenu row was chosen: the view
	/// counts the service's row as a chosen row of its own and waits for its
	/// `stencilPopupItem:`, which this sends with an empty row (no action,
	/// only [`Event::MenuClosed`]). No-op outside context menus, and for the
	/// view when no popup is open or pending.
	fn end_popup(&self) {
		let iv = self.ivars();
		if !iv.popup {
			return;
		}
		if let Some(view) = iv.view.as_ref().and_then(Weak::load) {
			let row = NSMenuItem::new(self.mtm());
			// SAFETY: `AidenView` implements `stencilPopupItem:` taking an
			// NSMenuItem, and reads its (absent) `representedObject`.
			let () = unsafe { msg_send![&*view, stencilPopupItem: &*row] };
		}
	}

	/// Delivers [`Event::ShareFinished`] and lets it go (a menu row's
	/// delegate stays with its row, ready for the next choice).
	fn finish(&self, service: Option<String>) {
		let iv = self.ivars();
		iv.chosen.replace(None);
		if let Some(view) = iv.view.as_ref().and_then(Weak::load) {
			view.dispatch(Event::ShareFinished(service));
		}
		if iv.active.replace(false) {
			let this: *const Self = self;
			let kept = ACTIVE.with(|active| {
				let mut active = active.borrow_mut();
				let index = active.iter().position(|kept| std::ptr::eq(&**kept, this))?;
				Some(active.swap_remove(index))
			});
			// Released when the current autorelease pool drains, after the
			// AppKit callback running on it returned.
			if let Some(kept) = kept {
				let _ = Retained::autorelease_ptr(kept);
			}
		}
	}
}
