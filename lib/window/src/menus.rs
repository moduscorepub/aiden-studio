//! [`Menus`]: the native menus a document shows through its window (menu
//! bar, Dock menu, tray icon, context menus), kept by the app and pushed to
//! the host by the drivers; plus the `menus` control command's JSON.

use std::any::Any;

#[cfg(native)]
use serde_json::{Value, json};
#[cfg(feature = "tray")]
use aiden_platform::Tray;
use aiden_platform::{Action, Host, Menu, Vec2};
#[cfg(native)]
use aiden_platform::{Check, MenuItem, Role, Submenu, SubmenuKind};
use aiden_ui::{Document, InputEvent, Modifiers};

/// The menus a document shows through its window: its menu bar, Dock menu
/// and tray icon (the `tray` feature), and context-menu requests.
///
/// The app owns one (returned by [`Doc::menus`](crate::Doc::menus)) and
/// changes it from any handler; drivers push changes to the host after
/// every event, wake and frame. Chosen actions arrive at
/// [`Doc::menu_action`](crate::Doc::menu_action), closed context menus at
/// [`Doc::menu_closed`](crate::Doc::menu_closed) and tray clicks at
/// [`Doc::tray_clicked`](crate::Doc::tray_clicked). Menus are data: to
/// check or disable an item, set the menu again (unchanged menus are not
/// pushed). A context menu's rows may carry typed values instead of
/// app-chosen ids ([`Menus::popup_action`], [`Menus::chosen`]).
#[derive(Debug, Default)]
pub struct Menus {
	/// The window's menu bar.
	bar:     Option<Menu>,
	/// The Dock icon's menu.
	#[cfg(feature = "tray")]
	dock:    Option<Menu>,
	/// The tray icon.
	#[cfg(feature = "tray")]
	tray:    Option<Tray>,
	/// What changed since the last push.
	dirty:   Dirty,
	/// A context menu to show at the next push.
	pending: Option<Popup>,
	/// Close the open context menu at the next push.
	close:   bool,
	/// The context menu shown, until the host reports it closed.
	open:    Option<Popup>,
	/// The values of the actions built for the next context menu
	/// ([`Menus::popup_action`]), by id index.
	staged:  Vec<Box<dyn Any>>,
	/// The values of the last context menu's actions ([`Menus::chosen`]).
	chosen:  Vec<Box<dyn Any>>,
}

/// The id prefix of [`Menus::popup_action`]s.
const POPUP_ACTION: &str = "popup-action.";

/// Which of a [`Menus`]'s installed menus changed since the last push.
#[derive(Clone, Copy, Debug, Default)]
struct Dirty {
	/// The menu bar.
	bar:  bool,
	/// The Dock menu.
	#[cfg(feature = "tray")]
	dock: bool,
	/// The tray icon.
	#[cfg(feature = "tray")]
	tray: bool,
}

/// A context menu and where it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
	/// Its rows.
	pub menu: Menu,
	/// Top-left in viewport CSS px (= view points).
	pub at:   Vec2,
}

/// A context-menu request for the window to carry out
/// ([`Menus::take_request`]).
#[derive(Debug)]
pub enum Request<'a> {
	/// Show this menu, replacing the shown one.
	Open(&'a Popup),
	/// Close the shown menu.
	Close,
}

/// Sets `slot` to `value` unless equal; returns whether it changed.
fn replace<T: PartialEq>(slot: &mut Option<T>, value: Option<T>) -> bool {
	if *slot == value {
		return false;
	}
	*slot = value;
	true
}

impl Menus {
	/// Sets the window's menu bar (its rows are [`Submenu`]s); `None` goes
	/// back to the platform default (see
	/// [`Host::set_menu`](aiden_platform::Host::set_menu)).
	pub fn set_bar(&mut self, bar: Option<Menu>) {
		self.dirty.bar |= replace(&mut self.bar, bar);
	}

	/// Sets the Dock icon's menu (macOS; ignored elsewhere).
	#[cfg(feature = "tray")]
	pub fn set_dock(&mut self, dock: Option<Menu>) {
		self.dirty.dock |= replace(&mut self.dock, dock);
	}

	/// Sets the window's tray icon (macOS status item, Windows
	/// notification-area icon); `None` removes it.
	#[cfg(feature = "tray")]
	pub fn set_tray(&mut self, tray: Option<Tray>) {
		self.dirty.tray |= replace(&mut self.tray, tray);
	}

	/// Opens `menu` as a context menu with its top-left at `(x, y)` in
	/// viewport CSS px (= view points), once the current handler returns;
	/// replaces an open one.
	pub fn popup(&mut self, menu: Menu, x: f32, y: f32) {
		tracing::debug!(x, y, items = menu.items.len(), "context menu requested");
		self.pending = Some(Popup { menu, at: Vec2::new(x, y) });
		self.close = false;
		self.chosen = std::mem::take(&mut self.staged);
	}

	/// A context-menu row labeled `label` carrying `value`, for the menu the
	/// next [`Menus::popup`] opens: when it is chosen,
	/// [`Doc::menu_action`](crate::Doc::menu_action) gets its id, which
	/// [`Menus::chosen`] turns back into `value` until the popup after that.
	pub fn popup_action<T: 'static>(&mut self, value: T, label: impl Into<String>) -> Action {
		let id = format!("{POPUP_ACTION}{}", self.staged.len());
		self.staged.push(Box::new(value));
		Action::new(id, label)
	}

	/// The value of the last context menu's [`Menus::popup_action`] `id`,
	/// when it is one of type `T`.
	pub fn chosen<T: 'static>(&self, id: &str) -> Option<&T> {
		let index: usize = id.strip_prefix(POPUP_ACTION)?.parse().ok()?;
		self.chosen.get(index)?.downcast_ref()
	}

	/// Closes the open (or requested) context menu; its
	/// [`Doc::menu_closed`](crate::Doc::menu_closed) follows. No-op without
	/// one.
	pub fn close_popup(&mut self) {
		self.pending = None;
		self.close = true;
	}

	/// The menu bar.
	pub const fn bar(&self) -> Option<&Menu> {
		self.bar.as_ref()
	}

	/// The Dock menu.
	#[cfg(feature = "tray")]
	pub const fn dock(&self) -> Option<&Menu> {
		self.dock.as_ref()
	}

	/// The tray icon.
	#[cfg(feature = "tray")]
	pub const fn tray(&self) -> Option<&Tray> {
		self.tray.as_ref()
	}

	/// Pushes changed menus to `host`, and the context-menu request the
	/// window did not take itself ([`Menus::take_request`]).
	pub(crate) fn push(&mut self, host: &mut Host) {
		let dirty = std::mem::take(&mut self.dirty);
		if dirty.bar {
			host.set_menu(self.bar.as_ref());
		}
		#[cfg(feature = "tray")]
		if dirty.dock {
			host.set_dock_menu(self.dock.as_ref());
		}
		#[cfg(feature = "tray")]
		if dirty.tray {
			host.set_tray(self.tray.as_ref());
		}
		match self.take_request() {
			Some(Request::Open(popup)) => {
				host.popup_menu(&popup.menu, popup.at);
			},
			Some(Request::Close) => host.close_popup_menu(),
			None => {},
		}
	}

	/// The context-menu request since the last call: a requested menu, now
	/// remembered as shown until [`Menus::forget_popup`], or closing the
	/// shown one.
	pub(crate) fn take_request(&mut self) -> Option<Request<'_>> {
		if let Some(popup) = self.pending.take() {
			return Some(Request::Open(self.open.insert(popup)));
		}
		(std::mem::take(&mut self.close) && self.open.is_some()).then_some(Request::Close)
	}

	/// Headless: applies context-menu requests without a host (a close
	/// request closes the open menu, a new one replaces it). Returns whether
	/// an open menu closed.
	#[cfg(native)]
	pub fn settle(&mut self) -> bool {
		let closed = std::mem::take(&mut self.close) && self.open.take().is_some();
		match self.pending.take() {
			Some(popup) => self.open.replace(popup).is_some() || closed,
			None => closed,
		}
	}

	/// The context menu closed (the host reported it, or a headless driver
	/// dismissed it); returns whether one was open.
	pub fn forget_popup(&mut self) -> bool {
		self.open.take().is_some()
	}

	/// Whether a context menu is shown.
	#[cfg(native)]
	pub const fn popup_open(&self) -> bool {
		self.open.is_some()
	}

	/// Where the enabled action `id` can be chosen: in the open context menu
	/// (`Some(true)`), the menu bar, Dock menu or tray menu (`Some(false)`),
	/// or nowhere (`None`).
	#[cfg(native)]
	pub fn find(&self, id: &str) -> Option<bool> {
		if self
			.open
			.as_ref()
			.is_some_and(|p| p.menu.action(id).is_some())
		{
			return Some(true);
		}
		#[cfg(feature = "tray")]
		let installed =
			[self.bar.as_ref(), self.dock.as_ref(), self.tray.as_ref().and_then(|t| t.menu.as_ref())];
		#[cfg(not(feature = "tray"))]
		let installed = [self.bar.as_ref()];
		installed
			.into_iter()
			.flatten()
			.any(|menu| menu.action(id).is_some())
			.then_some(false)
	}

	/// The `menus` control command's JSON: the menu bar, Dock menu, tray and
	/// open context menu (`dock` and `tray` are `null` without the `tray`
	/// feature).
	#[cfg(native)]
	pub fn json(&self) -> Value {
		#[cfg(feature = "tray")]
		let (dock, tray) = (
			self.dock.as_ref().map(menu_json),
			self.tray.as_ref().map(|tray| {
				json!({
					"title": tray.title,
					"tooltip": tray.tooltip,
					"icon": tray.icon.is_some(),
					"menu": tray.menu.as_ref().map(menu_json),
				})
			}),
		);
		#[cfg(not(feature = "tray"))]
		let (dock, tray): (Option<Value>, Option<Value>) = (None, None);
		json!({
			"bar": self.bar.as_ref().map(menu_json),
			"dock": dock,
			"tray": tray,
			"popup": self.open.as_ref().map(|p| json!({ "at": p.at.to_array(), "items": menu_json(&p.menu) })),
		})
	}
}

/// The `menus` JSON of a document without [`Menus`].
#[cfg(native)]
pub fn no_menus_json() -> Value {
	Menus::default().json()
}

/// The release a native modal loop (a context menu) swallowed: a primary or
/// other button (or finger) `doc` still thinks is down, released by the
/// pointer that pressed it at its last position.
pub fn swallowed_release(doc: &Document) -> Option<InputEvent> {
	let button = doc.input().pressed()?;
	let (pointer, Vec2 { x, y }) = doc.input().pressed_pointer()?;
	Some(InputEvent::PointerUp { x, y, button, pointer, mods: Modifiers::default() })
}

/// A menu's rows as JSON.
#[cfg(native)]
fn menu_json(menu: &Menu) -> Value {
	Value::Array(menu.items.iter().map(item_json).collect())
}

/// One row as JSON: actions with their state, nested submenus, roles as
/// `{"role":"copy"}`, separators, headers, and share rows as
/// `{"share":label,"title":…,"text":…,"urls":[…],"files":[…]}`.
#[cfg(native)]
fn item_json(item: &MenuItem) -> Value {
	match item {
		MenuItem::Action(action) => action_json(action),
		MenuItem::Submenu(sub) => submenu_json(sub),
		MenuItem::Role(item) => {
			let mut row = json!({ "role": role_name(item.role) });
			if let Some(label) = &item.label {
				row["label"] = json!(label);
			}
			if let Some(accelerator) = &item.accelerator {
				row["accelerator"] = json!(accelerator.to_string());
			}
			row
		},
		MenuItem::Separator => json!({ "separator": true }),
		MenuItem::Header(label) => json!({ "header": label }),
		#[cfg(feature = "share")]
		MenuItem::Share(share) => json!({
			"title": share.data.title,
			"text": share.data.text,
			"urls": share.data.urls,
			"files": share.data.files.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
			"share": share.label,
		}),
		// A share row without this crate's `share` feature.
		_ => Value::Null,
	}
}

/// An action row: id, label, enabled, and its check mark, shortcut and
/// sublabel when it has them.
#[cfg(native)]
fn action_json(action: &Action) -> Value {
	let mut row = json!({ "id": action.id, "label": action.label, "enabled": action.enabled });
	if let Some(check) = action.check {
		row["checked"] = json!(check.is_on());
		row["radio"] = json!(matches!(check, Check::Radio(_)));
	}
	if let Some(accelerator) = &action.accelerator {
		row["accelerator"] = json!(accelerator.to_string());
	}
	if let Some(sublabel) = &action.sublabel {
		row["sublabel"] = json!(sublabel);
	}
	row
}

/// A submenu row with its rows nested.
#[cfg(native)]
fn submenu_json(sub: &Submenu) -> Value {
	let mut row =
		json!({ "label": sub.label, "enabled": sub.enabled, "items": menu_json(&sub.menu) });
	let kind = match sub.kind {
		SubmenuKind::Plain => None,
		SubmenuKind::App => Some("app"),
		SubmenuKind::Window => Some("window"),
		SubmenuKind::Help => Some("help"),
	};
	if let Some(kind) = kind {
		row["kind"] = json!(kind);
	}
	row
}

/// A role's JSON name (lower camel case).
#[cfg(native)]
const fn role_name(role: Role) -> &'static str {
	match role {
		Role::About => "about",
		Role::Services => "services",
		Role::Hide => "hide",
		Role::HideOthers => "hideOthers",
		Role::ShowAll => "showAll",
		Role::Quit => "quit",
		Role::Undo => "undo",
		Role::Redo => "redo",
		Role::Cut => "cut",
		Role::Copy => "copy",
		Role::Paste => "paste",
		Role::SelectAll => "selectAll",
		Role::Minimize => "minimize",
		Role::Zoom => "zoom",
		Role::Close => "close",
		Role::BringAllToFront => "bringAllToFront",
		Role::ToggleFullScreen => "toggleFullScreen",
	}
}

#[cfg(all(test, native))]
mod tests {
	use super::*;

	#[test]
	fn a_close_request_before_a_popup_is_superseded_and_after_it_cancels_it() {
		let mut menus = Menus::default();
		let menu = Menu::new().item(Action::new("cut", "Cut"));
		menus.close_popup();
		menus.popup(menu.clone(), 1.0, 2.0);
		assert!(!menus.settle());
		assert!(menus.open.is_some());
		menus.popup(menu, 3.0, 4.0);
		menus.close_popup();
		assert!(menus.settle());
		assert!(menus.open.is_none());
	}
}
