//! Context menus as action sheets (`UIAlertController`): the resolved
//! menu's items are the sheet's actions (submenus open a sheet of their
//! own), and the chosen command reaches the app as its menu event, then
//! [`Event::MenuClosed`].

use std::cell::RefCell;

use block2::RcBlock;
use objc2::{
	ClassType, msg_send,
	rc::{Retained, Weak},
	runtime::{AnyClass, AnyObject},
};

#[cfg(feature = "share")]
use super::share;
use super::{
	app::AidenViewController,
	text::ns,
	uikit::{self, UIAlertController},
	view::AidenView,
};
use crate::{
	DRect, DSize, DVec2, EditCommand, Event, Keymap, Menu, Role,
	menu::{self, Command, Entry, Target},
};

thread_local! {
	/// The sheet shown, until it is dismissed.
	static OPEN: RefCell<Option<Retained<UIAlertController>>> = const { RefCell::new(None) };
}

/// The event a menu command delivers: [`Event::Menu`] for app actions, the
/// [`EditCommand`] of Edit roles; window and app roles do nothing on iOS.
pub fn perform(command: Command) -> Option<Event> {
	let role = match command {
		Command::Id(id) => return Some(Event::Menu(id)),
		Command::Role(role) => role,
	};
	let edit = match role {
		Role::Undo => EditCommand::Undo,
		Role::Redo => EditCommand::Redo,
		Role::Cut => EditCommand::Cut,
		Role::Copy => EditCommand::Copy,
		Role::Paste => EditCommand::Paste,
		Role::SelectAll => EditCommand::SelectAll,
		Role::About
		| Role::Services
		| Role::Hide
		| Role::HideOthers
		| Role::ShowAll
		| Role::Quit
		| Role::Minimize
		| Role::Zoom
		| Role::Close
		| Role::BringAllToFront
		| Role::ToggleFullScreen => return None,
	};
	Some(Event::Command(edit))
}

/// Shows `menu` as a sheet pointing at `at`, replacing an open one.
pub fn popup(view: &AidenView, controller: &AidenViewController, menu: &Menu, at: DVec2) {
	close(view);
	let entries = menu::resolve(menu, Target::Web(Keymap::Apple), &crate::app_identity().name);
	present(view, controller, None, &entries, at);
}

/// Dismisses the open sheet, then delivers [`Event::MenuClosed`].
pub fn close(view: &AidenView) {
	let Some(open) = OPEN.with_borrow_mut(Option::take) else {
		return;
	};
	// SAFETY: dismissing a presented controller without a completion.
	let _: () = unsafe {
		msg_send![&*open, dismissViewControllerAnimated: true, completion: std::ptr::null::<AnyObject>()]
	};
	view.dispatch(Event::MenuClosed);
}

/// Presents a sheet of `entries` titled `title` at `at`.
fn present(
	view: &AidenView,
	controller: &AidenViewController,
	title: Option<&str>,
	entries: &[Entry],
	at: DVec2,
) {
	let title = title.map(ns);
	let header = entries.iter().find_map(|entry| match entry {
		Entry::Header(text) => Some(ns(text)),
		_ => None,
	});
	// SAFETY: `alertControllerWithTitle:message:preferredStyle:` takes two
	// optional strings and a `UIAlertControllerStyle`.
	let sheet: Retained<UIAlertController> = unsafe {
		msg_send![
			UIAlertController::class(),
			alertControllerWithTitle: title.as_deref(),
			message: header.as_deref(),
			preferredStyle: uikit::ALERT_STYLE_ACTION_SHEET
		]
	};
	let target = Weak::from(view);
	let parent = Weak::from(controller);
	for entry in entries {
		match entry {
			Entry::Item(item) => {
				let mark = if item.check.is_some_and(crate::Check::is_on) {
					"✓ "
				} else {
					""
				};
				let command = item.command.clone();
				let target = target.clone();
				add(
					&sheet,
					&format!("{mark}{}", item.label),
					uikit::ACTION_STYLE_DEFAULT,
					item.enabled,
					move || {
						finish(&target, perform(command.clone()));
					},
				);
			},
			Entry::Branch(branch) => {
				let (target, parent) = (target.clone(), parent.clone());
				let (label, entries) = (branch.label.clone(), branch.entries.clone());
				add(
					&sheet,
					&aiden_i18n::tr!("menu.submenu", label = &branch.label),
					uikit::ACTION_STYLE_DEFAULT,
					branch.enabled,
					move || {
						OPEN.with_borrow_mut(|open| *open = None);
						if let (Some(view), Some(parent)) = (target.load(), parent.load()) {
							present(&view, &parent, Some(&label), &entries, at);
						}
					},
				);
			},
			#[cfg(feature = "share")]
			Entry::Share(share) => {
				let (target, parent) = (target.clone(), parent.clone());
				let data = share.data.clone();
				add(&sheet, &share.label, uikit::ACTION_STYLE_DEFAULT, true, move || {
					OPEN.with_borrow_mut(|open| *open = None);
					if let (Some(view), Some(parent)) = (target.load(), parent.load()) {
						let anchor = DRect::from_origin_size(at, DSize::new(1.0, 1.0));
						if let Err(e) = share::share(&view, &parent, &data, anchor) {
							tracing::warn!(error = %e, "cannot share from the menu");
						}
						view.dispatch(Event::MenuClosed);
					}
				});
			},
			Entry::Separator | Entry::Header(_) => {},
		}
	}
	let cancel = target.clone();
	add(&sheet, &aiden_i18n::tr!("dialog.cancel"), uikit::ACTION_STYLE_CANCEL, true, move || {
		finish(&cancel, None);
	});
	anchor(&sheet, view, DRect::from_origin_size(at, DSize::new(1.0, 1.0)));
	OPEN.with_borrow_mut(|open| *open = Some(sheet.clone()));
	// SAFETY: presenting a fresh controller from the window's root.
	let _: () = unsafe {
		msg_send![
			controller,
			presentViewController: &*sheet,
			animated: true,
			completion: std::ptr::null::<AnyObject>()
		]
	};
}

/// Points `presented`'s popover (iPad) at `rect` in `view`; no-op where it
/// presents as a sheet.
pub fn anchor(presented: &AnyObject, view: &AidenView, rect: DRect) {
	// SAFETY: `popoverPresentationController` is nil on phones; its source
	// setters take a view and a `CGRect`.
	unsafe {
		let popover: Option<Retained<AnyObject>> =
			msg_send![presented, popoverPresentationController];
		if let Some(popover) = popover {
			let _: () = msg_send![&*popover, setSourceView: view];
			let source = uikit::rect(rect.x, rect.y, rect.w.max(1.0), rect.h.max(1.0));
			let _: () = msg_send![&*popover, setSourceRect: source];
		}
	}
}

/// Adds an action titled `title` running `chosen` to `sheet`.
fn add(
	sheet: &UIAlertController,
	title: &str,
	style: isize,
	enabled: bool,
	chosen: impl Fn() + 'static,
) {
	let handler = RcBlock::new(move |_action: *mut AnyObject| chosen());
	// SAFETY: `actionWithTitle:style:handler:` takes a string, a
	// `UIAlertActionStyle` and a block taking the action; `setEnabled:` and
	// `addAction:` take their documented types.
	unsafe {
		let action: Retained<AnyObject> = msg_send![
			AnyClass::get(c"UIAlertAction").expect("UIKit defines UIAlertAction"),
			actionWithTitle: &*ns(title),
			style: style,
			handler: &*handler
		];
		let _: () = msg_send![&*action, setEnabled: enabled];
		let _: () = msg_send![sheet, addAction: &*action];
	}
}

/// A sheet closed: delivers `event` (the chosen command's), then
/// [`Event::MenuClosed`].
fn finish(target: &Weak<AidenView>, event: Option<Event>) {
	OPEN.with_borrow_mut(|open| *open = None);
	let Some(view) = target.load() else {
		return;
	};
	if let Some(event) = event {
		view.dispatch(event);
	}
	view.dispatch(Event::MenuClosed);
}
