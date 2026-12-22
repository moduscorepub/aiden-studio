//! Menus in the browser: the window menu's accelerators and context menus.
//!
//! The page has no menu bar, so [`Host::set_menu`](crate::Host::set_menu)
//! only installs accelerators. [`Host::popup_menu`](crate::Host::popup_menu)
//! draws the menu as an HTML overlay (the browser's own UI layer): a
//! full-viewport layer in the top layer (a manual popover, so it shows over a
//! fullscreen canvas) holding one `position: fixed` panel per open level,
//! styled by one injected `<style>` like a system menu. While it is open the
//! layer takes the pointer and its panels the keyboard focus, so the canvas's
//! own listeners see none of those events.

use std::rc::Weak;

use wasm_bindgen::{Clamped, JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::{
	CanvasRenderingContext2d, Document, Element, HtmlCanvasElement, HtmlElement, ImageData,
	KeyboardEvent, Node, Window,
};

#[cfg(feature = "share")]
use super::share;
use super::shared::{Listener, Shared, focus};
#[cfg(feature = "share")]
use crate::ShareData;
use crate::{
	Check, DVec2, EditCommand, Event, Image, Keymap, Menu, Role,
	menu::{self, Command, Entry, Target},
};

/// `id` of the injected stylesheet.
const STYLE_ID: &str = "aiden-menu-style";
/// Class of the full-viewport layer holding the panels.
const LAYER_CLASS: &str = "aiden-menu-layer";
/// Class of a panel (one menu level).
const PANEL_CLASS: &str = "aiden-menu";
/// Selector of a panel.
const PANEL_SELECTOR: &str = ".aiden-menu";
/// Closest distance of a panel to the viewport edge, in CSS px.
const MARGIN: f64 = 4.0;
/// A panel's padding (see [`STYLE`]), which a submenu's first row is offset
/// by to line up with its parent row.
const PADDING: f64 = 5.0;
/// How long the pointer rests on a row before its submenu opens (or the
/// open one closes), in ms.
const HOVER_DELAY_MS: i32 = 200;
/// A button released over an item this long after the menu opened chooses
/// it even when it was pressed outside (press, drag, release), in seconds.
const RELEASE_DELAY: f64 = 0.15;
/// Largest icon edge, in CSS px; bigger icons are scaled down to fit.
const ICON_SIZE: f64 = 16.0;

/// The overlay's stylesheet: system font at 13 px, 8 px rounded translucent
/// panels with a subtle shadow and backdrop blur, light and dark schemes, no
/// animation under Reduce Motion. The layer resets the UA popover styles.
const STYLE: &str = include_str!("../../styles/menu.css");

#[wasm_bindgen]
extern "C" {
	/// An element whose promise-returning methods web-sys binds without the
	/// promise.
	#[wasm_bindgen(extends = Element)]
	pub type PromisingElement;

	/// `requestFullscreen()`: a promise, or `undefined` in older browsers.
	#[wasm_bindgen(method, catch, js_name = requestFullscreen)]
	fn request_fullscreen(this: &PromisingElement) -> Result<JsValue, JsValue>;

	/// `showPopover()`: puts the element in the top layer.
	#[wasm_bindgen(method, catch, js_name = showPopover)]
	pub fn show_popover(this: &PromisingElement) -> Result<(), JsValue>;

	/// A document whose `exitFullscreen` returns its promise.
	#[wasm_bindgen(extends = Document)]
	type PromisingDocument;

	/// `exitFullscreen()`: a promise, or `undefined` in older browsers.
	#[wasm_bindgen(method, catch, js_name = exitFullscreen)]
	fn exit_fullscreen(this: &PromisingDocument) -> Result<JsValue, JsValue>;
}

/// Awaits a browser promise so a refusal settles quietly instead of logging
/// an unhandled rejection.
fn settle(result: Result<JsValue, JsValue>) {
	if let Ok(value) = result
		&& let Ok(promise) = value.dyn_into::<js_sys::Promise>()
	{
		wasm_bindgen_futures::spawn_local(async move {
			let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
		});
	}
}

/// A context menu requested during a callback, shown once it returns.
pub struct PendingPopup {
	/// Its resolved rows.
	entries: Vec<Entry>,
	/// Top-left corner in view points.
	at:      DVec2,
}

/// An open context menu.
pub struct Popup {
	/// The browser window (hover timers).
	window:    Window,
	/// The page.
	document:  Document,
	/// Keyboard conventions for accelerator labels.
	keymap:    Keymap,
	/// Full-viewport layer holding the panels; catches the pointer outside
	/// them.
	layer:     HtmlElement,
	/// The root menu's rows.
	entries:   Vec<Entry>,
	/// Open levels, the root first.
	panels:    Vec<Panel>,
	/// The canvas or its text-input element had focus when the menu opened.
	had_focus: bool,
	/// Another element that had focus when the menu opened.
	previous:  Option<HtmlElement>,
	/// [`Shared::now`] when the menu opened.
	opened:    f64,
	/// A button went down inside the menu (so its release is a click).
	pressed:   bool,
	/// The pending hover action.
	hover:     Option<Hover>,
	/// Hover-timer callback.
	on_hover:  Closure<dyn FnMut()>,
	/// Listeners on the layer, window and document.
	listeners: Vec<Listener>,
}

/// One open menu level.
struct Panel {
	/// The panel element.
	element: HtmlElement,
	/// Index of the row in the parent level that opened it (0 for the root).
	opener:  usize,
	/// The row element of each entry (`None` for separators and headers).
	rows:    Vec<Option<HtmlElement>>,
	/// Highlighted row.
	active:  Option<usize>,
}

/// A hover action waiting for [`HOVER_DELAY_MS`].
#[derive(Clone, Copy)]
struct Hover {
	/// `setTimeout` handle.
	timer: i32,
	/// Level the pointer rests on.
	level: usize,
	/// Selectable row it rests on.
	index: Option<usize>,
}

/// What a menu interaction leads to.
enum Outcome {
	/// Not the menu's: the browser keeps the event.
	Ignored,
	/// Handled inside the menu.
	Handled,
	/// An item was chosen.
	Choose(Command),
	/// A share row was chosen.
	#[cfg(feature = "share")]
	Share(ShareData),
	/// The menu is dismissed.
	Dismiss,
}

impl Shared {
	/// `menu` resolved for this page (`document.title` names the app).
	fn resolve(&self, menu: &Menu) -> Vec<Entry> {
		menu::resolve(menu, Target::Web(self.keymap), &self.document.title())
	}

	/// [`Host::set_menu`](crate::Host::set_menu): installs (or removes) the
	/// accelerators of the window menu.
	pub fn set_menu(&self, menu: Option<&Menu>) {
		let entries = menu.map_or_default(|menu| self.resolve(menu));
		self.menu.replace(entries);
	}

	/// [`Host::popup_menu`](crate::Host::popup_menu): closes the open menu
	/// (its [`Event::MenuClosed`] queued first) and shows `menu` once the
	/// running callback returns.
	pub fn request_popup(&self, menu: &Menu, at: DVec2) {
		let pending = PendingPopup { entries: self.resolve(menu), at };
		if self.pending_popup.replace(Some(pending)).is_some() {
			// The replaced request never showed.
			self.dispatch(Event::MenuClosed);
		} else {
			self.dismiss_popup(None);
		}
	}

	/// [`Host::close_popup_menu`](crate::Host::close_popup_menu).
	pub fn close_popup(&self) {
		if self.pending_popup.take().is_some() {
			self.dispatch(Event::MenuClosed);
		} else {
			self.dismiss_popup(None);
		}
	}

	/// Opens `pending` at its point, flipped and clamped into the viewport,
	/// and gives it the pointer and keyboard focus.
	pub fn show_popup(&self, pending: PendingPopup) {
		let PendingPopup { entries, at } = pending;
		let body = self.document.body().filter(|_| !entries.is_empty());
		let layer = body
			.as_ref()
			.and_then(|_| element(&self.document, "div", LAYER_CLASS));
		let (Some(body), Some(layer)) = (body, layer) else {
			self.dispatch(Event::MenuClosed);
			return;
		};
		ensure_style(&self.document, STYLE_ID, STYLE);
		// The press that opened the menu may be captured by the canvas; let
		// its release reach the menu (press, drag, release chooses).
		if let Some(id) = self.pointer_id.get()
			&& self.canvas.has_pointer_capture(id)
		{
			let _ = self.canvas.release_pointer_capture(id);
		}
		let had_focus = self.has_focus();
		let previous = if had_focus {
			None
		} else {
			self
				.document
				.active_element()
				.and_then(|active| active.dyn_into::<HtmlElement>().ok())
		};
		let _ = layer.set_attribute("popover", "manual");
		let _ = layer.set_attribute("role", "presentation");
		let _ = body.append_child(&layer);
		// The top layer shows over a fullscreen canvas; browsers without
		// popovers fall back to the z-index.
		let _ = layer.unchecked_ref::<PromisingElement>().show_popover();
		let Some(root) = build_panel(&self.document, &entries, self.keymap, 0, 0) else {
			layer.remove();
			self.dispatch(Event::MenuClosed);
			return;
		};
		let _ = layer.append_child(&root.element);
		let canvas = self.canvas.get_bounding_client_rect();
		let (x, y) = (canvas.left() + at.x, canvas.top() + at.y);
		let size = root.element.get_bounding_client_rect();
		let (width, height) = (size.width(), size.height());
		let viewport = viewport(&self.document);
		set_position(
			&root.element,
			fit(x, x - width, width, viewport.w),
			fit(y, y - height, height, viewport.h),
		);
		let shared = self.weak();
		let on_hover = Closure::new(move || {
			if let Some(shared) = Weak::upgrade(&shared) {
				hover_fired(&shared);
			}
		});
		let root_element = root.element.clone();
		let mut popup = Popup {
			window: self.window.clone(),
			document: self.document.clone(),
			keymap: self.keymap,
			layer,
			entries,
			panels: vec![root],
			had_focus,
			previous,
			opened: self.now(),
			pressed: false,
			hover: None,
			on_hover,
			listeners: Vec::new(),
		};
		let layer: &web_sys::EventTarget = &popup.layer;
		let window: &web_sys::EventTarget = &self.window;
		let document: &web_sys::EventTarget = &self.document;
		let listeners = [
			(layer, "pointerdown", layer_pointer_down as super::shared::Handler, false),
			(layer, "pointermove", layer_pointer_move, false),
			(layer, "pointerup", layer_pointer_up, false),
			(layer, "mousedown", prevent_default, false),
			(layer, "contextmenu", prevent_default, false),
			(layer, "wheel", layer_wheel, false),
			(layer, "keydown", layer_key_down, false),
			(window, "blur", window_blur, false),
			(window, "resize", dismiss, false),
			(document, "scroll", page_scroll, true),
		];
		popup.listeners = listeners
			.into_iter()
			.filter_map(|(target, kind, handler, capture)| {
				self.listener(target, kind, handler, capture)
			})
			.collect();
		self.popup.replace(Some(popup));
		focus(&root_element);
	}

	/// Closes the open menu, if any: focus goes back where it was, then the
	/// chosen `command` runs and [`Event::MenuClosed`] follows.
	pub fn dismiss_popup(&self, command: Option<Command>) {
		let Some(popup) = self.popup.take() else {
			return;
		};
		self.restore_focus(&popup);
		popup.remove();
		let event = command.and_then(|command| self.perform(command));
		self.dispatch_all(event.into_iter().chain([Event::MenuClosed]));
	}

	/// Returns keyboard focus from `popup` to where it was when it opened
	/// (the text-input element if text input is on now, else the canvas).
	fn restore_focus(&self, popup: &Popup) {
		let in_menu = self.document.active_element().is_none_or(|active| {
			popup.layer.contains(Some(&active))
				|| self
					.document
					.body()
					.is_some_and(|body| body.is_same_node(Some(&active)))
		});
		if !in_menu {
			return;
		}
		if popup.had_focus {
			self.focus_input();
		} else if let Some(previous) = &popup.previous {
			focus(previous);
		}
	}

	/// Runs a menu command: [`Event::Menu`] for app actions, the
	/// [`EditCommand`] of Edit roles; Toggle Full Screen is performed here.
	pub fn perform(&self, command: Command) -> Option<Event> {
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
			Role::ToggleFullScreen => {
				if self.fullscreen.get() {
					settle(
						self
							.document
							.unchecked_ref::<PromisingDocument>()
							.exit_fullscreen(),
					);
				} else {
					settle(
						self
							.canvas
							.unchecked_ref::<PromisingElement>()
							.request_fullscreen(),
					);
				}
				return None;
			},
			// `menu::resolve` drops the window and app roles on the web.
			Role::About
			| Role::Services
			| Role::Hide
			| Role::HideOthers
			| Role::ShowAll
			| Role::Quit
			| Role::Minimize
			| Role::Zoom
			| Role::Close
			| Role::BringAllToFront => return None,
		};
		Some(Event::Command(edit))
	}

	/// Whether `node` is part of the open context menu.
	pub fn in_popup(&self, node: &Node) -> bool {
		self.popup.try_borrow().is_ok_and(|popup| {
			popup
				.as_ref()
				.is_some_and(|popup| popup.layer.contains(Some(node)))
		})
	}
}

impl Popup {
	/// Removes the overlay, its listeners and its hover timer.
	pub fn remove(mut self) {
		self.cancel_hover();
		for listener in self.listeners.drain(..) {
			listener.remove();
		}
		self.layer.remove();
	}

	/// The rows of open level `level`.
	fn entries_at(&self, level: usize) -> &[Entry] {
		self
			.panels
			.iter()
			.take(level + 1)
			.skip(1)
			.fold(self.entries.as_slice(), |entries, panel| match entries.get(panel.opener) {
				Some(Entry::Branch(branch)) => branch.entries.as_slice(),
				_ => &[],
			})
	}

	/// Whether row `index` of `level` can be highlighted and chosen.
	fn selectable(&self, level: usize, index: usize) -> bool {
		match self.entries_at(level).get(index) {
			Some(Entry::Item(item)) => item.enabled,
			Some(Entry::Branch(branch)) => branch.enabled,
			#[cfg(feature = "share")]
			Some(Entry::Share(_)) => true,
			_ => false,
		}
	}

	/// Whether row `index` of `level` is an enabled submenu.
	fn is_branch(&self, level: usize, index: usize) -> bool {
		matches!(self.entries_at(level).get(index), Some(Entry::Branch(branch)) if branch.enabled)
	}

	/// What choosing row `index` of `level` does if it is an enabled item or
	/// a share row.
	fn choice(&self, level: usize, index: usize) -> Option<Outcome> {
		match self.entries_at(level).get(index) {
			Some(Entry::Item(item)) if item.enabled => Some(Outcome::Choose(item.command.clone())),
			#[cfg(feature = "share")]
			Some(Entry::Share(share)) => Some(Outcome::Share(share.data.clone())),
			_ => None,
		}
	}

	/// Highlights row `index` of `level` (none for `None`), scrolling it
	/// into view when `reveal`.
	fn highlight(&mut self, level: usize, index: Option<usize>, reveal: bool) {
		let Some(panel) = self.panels.get_mut(level) else {
			return;
		};
		if panel.active == index {
			return;
		}
		let row = |index: Option<usize>| index.and_then(|index| panel.rows.get(index)?.as_ref());
		if let Some(old) = row(panel.active) {
			let _ = old.remove_attribute("data-active");
		}
		match row(index) {
			Some(new) => {
				let _ = new.set_attribute("data-active", "");
				let _ = panel
					.element
					.set_attribute("aria-activedescendant", &new.id());
				if reveal {
					scroll_into_view(&panel.element, new);
				}
			},
			None => {
				let _ = panel.element.remove_attribute("aria-activedescendant");
			},
		}
		panel.active = index;
	}

	/// Closes the levels deeper than `level`.
	fn close_above(&mut self, level: usize) {
		while self.panels.len() > level + 1 {
			let Some(panel) = self.panels.pop() else {
				break;
			};
			panel.element.remove();
			if let Some(Some(opener)) = self
				.panels
				.last()
				.and_then(|parent| parent.rows.get(panel.opener))
			{
				let _ = opener.set_attribute("aria-expanded", "false");
			}
		}
	}

	/// Opens the submenu of row `index` of `level` next to it (closing
	/// deeper levels), highlighting its first row when `select_first`.
	fn open_submenu(&mut self, level: usize, index: usize, select_first: bool) {
		if self
			.panels
			.get(level + 1)
			.is_some_and(|child| child.opener == index)
		{
			self.close_above(level + 1);
		} else {
			self.close_above(level);
			let Some(Entry::Branch(branch)) = self.entries_at(level).get(index) else {
				return;
			};
			let Some(panel) =
				build_panel(&self.document, &branch.entries, self.keymap, level + 1, index)
			else {
				return;
			};
			let (Some(parent), Some(Some(row))) = (
				self.panels.get(level),
				self
					.panels
					.get(level)
					.and_then(|parent| parent.rows.get(index)),
			) else {
				return;
			};
			let _ = self.layer.append_child(&panel.element);
			let parent = parent.element.get_bounding_client_rect();
			let row_rect = row.get_bounding_client_rect();
			let size = panel.element.get_bounding_client_rect();
			let (width, height) = (size.width(), size.height());
			let viewport = viewport(&self.document);
			set_position(
				&panel.element,
				fit(parent.right() - 3.0, parent.left() - width + 3.0, width, viewport.w),
				fit(row_rect.top() - PADDING, row_rect.bottom() + PADDING - height, height, viewport.h),
			);
			let _ = row.set_attribute("aria-expanded", "true");
			self.panels.push(panel);
		}
		self.highlight(level, Some(index), false);
		if select_first {
			let first = self.step(level + 1, None, true);
			self.highlight(level + 1, first, true);
		}
	}

	/// The next selectable row of `level` after `from` (`forward`) or before
	/// it, wrapping around; the first or last one without `from`.
	fn step(&self, level: usize, from: Option<usize>, forward: bool) -> Option<usize> {
		let count = self.entries_at(level).len();
		let candidates = (1..=count).map(|offset| match (from, forward) {
			(None, true) => offset - 1,
			(None, false) => count - offset,
			(Some(from), true) => (from + offset) % count,
			(Some(from), false) => (from + count - offset % count) % count,
		});
		candidates
			.into_iter()
			.find(|&index| self.selectable(level, index))
	}

	/// Cancels the pending hover action.
	fn cancel_hover(&mut self) {
		if let Some(hover) = self.hover.take() {
			self.window.clear_timeout_with_handle(hover.timer);
		}
	}

	/// The pointer moved over row `index` of `level` (`None`: over no
	/// selectable row), or outside every panel (`hit` is `None`).
	fn hover(&mut self, hit: Option<(usize, Option<usize>)>) {
		let Some((level, index)) = hit else {
			self.cancel_hover();
			let deepest = self.panels.len() - 1;
			self.highlight(deepest, None, false);
			return;
		};
		let index = index.filter(|&index| self.selectable(level, index));
		if self
			.hover
			.is_some_and(|hover| hover.level == level && hover.index == index)
		{
			return;
		}
		self.cancel_hover();
		// The path to this level stays highlighted.
		for parent in 0..level {
			if let Some(opener) = self.panels.get(parent + 1).map(|child| child.opener) {
				self.highlight(parent, Some(opener), false);
			}
		}
		let child = self.panels.get(level + 1).map(|child| child.opener);
		let Some(index) = index else {
			// Over a separator, header, disabled row or padding: an open
			// submenu stays, with its row highlighted.
			self.highlight(level, child, false);
			return;
		};
		self.highlight(level, Some(index), false);
		if child == Some(index) {
			self.close_above(level + 1);
			return;
		}
		if child.is_none() && !self.is_branch(level, index) {
			return;
		}
		let timer = self
			.window
			.set_timeout_with_callback_and_timeout_and_arguments_0(
				self.on_hover.as_ref().unchecked_ref(),
				HOVER_DELAY_MS,
			)
			.ok();
		self.hover = timer.map(|timer| Hover { timer, level, index: Some(index) });
	}

	/// A key went down in the menu (the deepest level has the keyboard).
	fn key(&mut self, key: &str, plain: bool) -> Outcome {
		let level = self.panels.len() - 1;
		let active = self.panels[level].active;
		match key {
			"ArrowDown" | "ArrowUp" => {
				self.cancel_hover();
				let next = self.step(level, active, key == "ArrowDown");
				self.highlight(level, next, true);
			},
			"Home" | "End" => {
				self.cancel_hover();
				let next = self.step(level, None, key == "Home");
				self.highlight(level, next, true);
			},
			"ArrowRight" => {
				if let Some(index) = active.filter(|&index| self.is_branch(level, index)) {
					self.cancel_hover();
					self.open_submenu(level, index, true);
				}
			},
			"ArrowLeft" if level > 0 => {
				self.cancel_hover();
				self.close_above(level - 1);
			},
			"Escape" if level > 0 => {
				self.cancel_hover();
				self.close_above(level - 1);
			},
			"Escape" => return Outcome::Dismiss,
			"Enter" | " " => {
				let Some(index) = active else {
					return Outcome::Handled;
				};
				if let Some(choice) = self.choice(level, index) {
					return choice;
				}
				if self.is_branch(level, index) {
					self.cancel_hover();
					self.open_submenu(level, index, true);
				}
			},
			"ArrowLeft" | "Tab" => {},
			typed => {
				let mut chars = typed.chars();
				let (Some(ch), None, true) = (chars.next(), chars.next(), plain) else {
					return Outcome::Ignored;
				};
				// Type-ahead: the next row whose label starts with `ch`.
				let entries = self.entries_at(level);
				let count = entries.len();
				let start = active.map_or_default(|index| index + 1);
				let next = (0..count)
					.map(|offset| (start + offset) % count)
					.find(|&index| {
						let label = match &entries[index] {
							Entry::Item(item) => &item.label,
							Entry::Branch(branch) => &branch.label,
							#[cfg(feature = "share")]
							Entry::Share(share) => &share.label,
							Entry::Separator | Entry::Header(_) => return false,
						};
						label
							.chars()
							.next()
							.is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
							&& self.selectable(level, index)
					});
				if next.is_some() {
					self.cancel_hover();
					self.highlight(level, next, true);
				}
			},
		}
		Outcome::Handled
	}
}

/// Runs `f` on the open menu (without it: [`Outcome::Ignored`]).
fn with_popup(shared: &Shared, f: impl FnOnce(&mut Popup) -> Outcome) -> Outcome {
	shared
		.popup
		.borrow_mut()
		.as_mut()
		.map_or(Outcome::Ignored, f)
}

/// Carries out `outcome` of `event`, then gives the deepest open level the
/// keyboard focus.
fn apply(shared: &Shared, event: &web_sys::Event, outcome: Outcome) {
	match outcome {
		Outcome::Ignored => return,
		Outcome::Handled => {},
		Outcome::Choose(command) => shared.dismiss_popup(Some(command)),
		// Shared before the menu closes, inside the click's user gesture.
		#[cfg(feature = "share")]
		Outcome::Share(data) => {
			share::share_from_menu(shared, &data);
			shared.dismiss_popup(None);
		},
		Outcome::Dismiss => shared.dismiss_popup(None),
	}
	event.prevent_default();
	sync_focus(shared);
}

/// Focuses the deepest open level (keyboard navigation acts on it).
fn sync_focus(shared: &Shared) {
	let deepest = shared
		.popup
		.borrow()
		.as_ref()
		.and_then(|popup| popup.panels.last())
		.map(|panel| panel.element.clone());
	if let Some(panel) = deepest
		&& !shared.is_active(&panel)
	{
		focus(&panel);
	}
}

/// The panel level and row index under the event's target; `None` outside
/// every panel.
fn hit(event: &web_sys::Event) -> Option<(usize, Option<usize>)> {
	let target = event.target()?.dyn_into::<Element>().ok()?;
	let panel = target.closest(PANEL_SELECTOR).ok()??;
	let level = panel.get_attribute("data-level")?.parse().ok()?;
	let index = target
		.closest("[data-index]")
		.ok()
		.flatten()
		.and_then(|row| row.get_attribute("data-index")?.parse().ok());
	Some((level, index))
}

/// The hover delay passed: closes the levels below the hovered one and
/// opens the hovered submenu.
fn hover_fired(shared: &Shared) {
	with_popup(shared, |popup| {
		if let Some(Hover { level, index, .. }) = popup.hover.take() {
			match index.filter(|&index| popup.is_branch(level, index)) {
				Some(index) => popup.open_submenu(level, index, false),
				None => popup.close_above(level),
			}
		}
		Outcome::Handled
	});
	sync_focus(shared);
}

/// Keeps the browser's default action (focus and selection on press, its
/// own context menu) off the overlay.
fn prevent_default(_shared: &Shared, event: &web_sys::Event) {
	event.prevent_default();
}

/// A press outside the panels dismisses the menu (and the canvas sees none
/// of it, like a click closing a native menu); inside, its release is a
/// click.
fn layer_pointer_down(shared: &Shared, event: &web_sys::Event) {
	let outcome = with_popup(shared, |popup| {
		if hit(event).is_none() {
			let pointer = event.unchecked_ref::<web_sys::PointerEvent>().pointer_id();
			shared.dismissed_press.set(Some(pointer));
			return Outcome::Dismiss;
		}
		popup.pressed = true;
		Outcome::Ignored
	});
	apply(shared, event, outcome);
}

/// Highlights the row under the pointer; submenus follow after a delay.
fn layer_pointer_move(shared: &Shared, event: &web_sys::Event) {
	with_popup(shared, |popup| {
		popup.hover(hit(event));
		Outcome::Ignored
	});
	sync_focus(shared);
}

/// Releasing over an item chooses it (after a click inside the menu, or a
/// drag from the press that opened it); over a submenu row, opens it.
fn layer_pointer_up(shared: &Shared, event: &web_sys::Event) {
	let now = shared.now();
	let outcome = with_popup(shared, |popup| {
		let clicked = std::mem::take(&mut popup.pressed);
		let Some((level, Some(index))) = hit(event) else {
			return Outcome::Ignored;
		};
		if let Some(choice) = popup.choice(level, index) {
			if clicked || now - popup.opened >= RELEASE_DELAY {
				return choice;
			}
		} else if popup.is_branch(level, index) {
			popup.cancel_hover();
			popup.open_submenu(level, index, false);
			return Outcome::Handled;
		}
		Outcome::Ignored
	});
	apply(shared, event, outcome);
}

/// Wheel outside the panels dismisses the menu; a panel that cannot scroll
/// keeps it from scrolling the page behind.
fn layer_wheel(shared: &Shared, event: &web_sys::Event) {
	let outcome = with_popup(shared, |popup| {
		let Some((level, _)) = hit(event) else {
			return Outcome::Dismiss;
		};
		let Some(panel) = popup.panels.get(level) else {
			return Outcome::Ignored;
		};
		if panel.element.scroll_height() <= panel.element.client_height() {
			event.prevent_default();
		}
		Outcome::Ignored
	});
	apply(shared, event, outcome);
}

/// Keyboard navigation: arrows, Home/End, Enter/Space, Escape and
/// type-ahead.
fn layer_key_down(shared: &Shared, event: &web_sys::Event) {
	let key_event: &KeyboardEvent = event.unchecked_ref();
	if key_event.is_composing() {
		return;
	}
	let key = key_event.key();
	let plain = !(key_event.ctrl_key() || key_event.meta_key() || key_event.alt_key());
	let outcome = with_popup(shared, |popup| popup.key(&key, plain));
	apply(shared, event, outcome);
}

/// The page lost focus: the menu closes, and the app learns the window
/// lost focus (the menu held it, so the canvas saw no blur).
fn window_blur(shared: &Shared, event: &web_sys::Event) {
	if event
		.target()
		.is_none_or(|target| target.dyn_ref::<Window>().is_none())
	{
		return;
	}
	shared.dismiss_popup(None);
	if shared.focused.get() && !shared.document.has_focus().unwrap_or(false) {
		shared.focused.set(false);
		shared.dispatch(Event::WindowFocus(false));
	}
}

/// The viewport resized: the menu closes.
fn dismiss(shared: &Shared, _event: &web_sys::Event) {
	shared.dismiss_popup(None);
}

/// Something outside the menu scrolled: the menu closes.
fn page_scroll(shared: &Shared, event: &web_sys::Event) {
	let inside = event
		.target()
		.and_then(|target| target.dyn_into::<Node>().ok())
		.is_some_and(|node| shared.in_popup(&node));
	if !inside {
		shared.dismiss_popup(None);
	}
}

/// A new `tag` element with class `class`.
pub fn element(document: &Document, tag: &str, class: &str) -> Option<HtmlElement> {
	let element = document
		.create_element(tag)
		.ok()?
		.unchecked_into::<HtmlElement>();
	if !class.is_empty() {
		element.set_class_name(class);
	}
	Some(element)
}

/// Adds the stylesheet `css` with element id `id` to the page once.
pub fn ensure_style(document: &Document, id: &str, css: &str) {
	if document.get_element_by_id(id).is_some() {
		return;
	}
	let Some(style) = element(document, "style", "") else {
		return;
	};
	style.set_id(id);
	style.set_text_content(Some(css));
	let parent = document
		.query_selector("head")
		.ok()
		.flatten()
		.or_else(|| document.document_element());
	if let Some(parent) = parent {
		let _ = parent.append_child(&style);
	}
}

/// The viewport's size in CSS px, without scrollbars.
fn viewport(document: &Document) -> crate::DSize {
	document.document_element().map_or_default(|root| {
		crate::DSize::new(f64::from(root.client_width()), f64::from(root.client_height()))
	})
}

/// Start of a panel of `size` along an axis of `extent`: at `preferred`
/// when it fits, else at `fallback` (the other side), kept inside the
/// viewport.
fn fit(preferred: f64, fallback: f64, size: f64, extent: f64) -> f64 {
	let start = if preferred + size <= extent - MARGIN {
		preferred
	} else {
		fallback
	};
	start.min(extent - MARGIN - size).max(MARGIN)
}

/// Places a panel's top-left corner at `x`, `y` (viewport CSS px).
fn set_position(panel: &HtmlElement, x: f64, y: f64) {
	let style = panel.style();
	let _ = style.set_property("left", &format!("{x}px"));
	let _ = style.set_property("top", &format!("{y}px"));
}

/// Scrolls `panel` just enough to show `row`.
fn scroll_into_view(panel: &HtmlElement, row: &HtmlElement) {
	let padding = PADDING as i32;
	let top = row.offset_top();
	let bottom = top + row.offset_height();
	let scrolled = panel.scroll_top();
	let height = panel.client_height();
	if top < scrolled + padding {
		panel.set_scroll_top(top - padding);
	} else if bottom > scrolled + height - padding {
		panel.set_scroll_top(bottom - height + padding);
	}
}

/// One row's content, from an item or a submenu.
struct RowContent<'a> {
	/// Main text.
	label:       &'a str,
	/// Secondary text under it.
	sublabel:    Option<&'a str>,
	/// Shortcut label.
	accelerator: Option<String>,
	/// State mark.
	check:       Option<Check>,
	/// Leading icon.
	icon:        Option<&'a Image>,
	/// Choosable (or openable).
	enabled:     bool,
	/// Opens a submenu.
	branch:      bool,
	/// Hover help.
	tooltip:     Option<&'a str>,
}

/// The panel of level `level` showing `entries`, opened by row `opener` of
/// the parent level.
fn build_panel(
	document: &Document,
	entries: &[Entry],
	keymap: Keymap,
	level: usize,
	opener: usize,
) -> Option<Panel> {
	let element = element(document, "div", PANEL_CLASS)?;
	let _ = element.set_attribute("role", "menu");
	let _ = element.set_attribute("tabindex", "-1");
	let _ = element.set_attribute("data-level", &level.to_string());
	let icons = entries
		.iter()
		.any(|entry| matches!(entry, Entry::Item(item) if item.icon.is_some()));
	let mut rows = Vec::with_capacity(entries.len());
	for (index, entry) in entries.iter().enumerate() {
		let content = match entry {
			Entry::Separator => {
				if let Some(separator) = self::element(document, "div", "aiden-menu-separator") {
					let _ = separator.set_attribute("role", "separator");
					let _ = element.append_child(&separator);
				}
				rows.push(None);
				continue;
			},
			Entry::Header(text) => {
				if let Some(header) = self::element(document, "div", "aiden-menu-header") {
					let _ = header.set_attribute("role", "presentation");
					header.set_text_content(Some(text));
					let _ = element.append_child(&header);
				}
				rows.push(None);
				continue;
			},
			Entry::Item(item) => RowContent {
				label:       &item.label,
				sublabel:    item.sublabel.as_deref(),
				accelerator: item
					.accelerator
					.map(|accelerator| accelerator.label(keymap)),
				check:       item.check,
				icon:        item.icon.as_ref(),
				enabled:     item.enabled,
				branch:      false,
				tooltip:     item.tooltip.as_deref(),
			},
			#[cfg(feature = "share")]
			Entry::Share(share) => RowContent {
				label:       &share.label,
				sublabel:    None,
				accelerator: None,
				check:       None,
				icon:        None,
				enabled:     true,
				branch:      false,
				tooltip:     None,
			},
			Entry::Branch(branch) => RowContent {
				label:       &branch.label,
				sublabel:    None,
				accelerator: None,
				check:       None,
				icon:        None,
				enabled:     branch.enabled,
				branch:      true,
				tooltip:     None,
			},
		};
		let row = build_row(document, &content, level, index, icons);
		if let Some(row) = &row {
			let _ = element.append_child(row);
		}
		rows.push(row);
	}
	Some(Panel { element, opener, rows, active: None })
}

/// Row `index` of level `level`: check mark, icon (with an empty slot when
/// `icons` and it has none), label and sublabel, then the shortcut or the
/// submenu arrow.
fn build_row(
	document: &Document,
	content: &RowContent<'_>,
	level: usize,
	index: usize,
	icons: bool,
) -> Option<HtmlElement> {
	let row = element(document, "div", "aiden-menu-row")?;
	row.set_id(&format!("aiden-menu-{level}-{index}"));
	let _ = row.set_attribute("data-index", &index.to_string());
	let role = match content.check {
		Some(Check::Box(_)) => "menuitemcheckbox",
		Some(Check::Radio(_)) => "menuitemradio",
		None => "menuitem",
	};
	let _ = row.set_attribute("role", role);
	if let Some(check) = content.check {
		let _ = row.set_attribute("aria-checked", if check.is_on() { "true" } else { "false" });
	}
	if !content.enabled {
		let _ = row.set_attribute("aria-disabled", "true");
	}
	if content.branch {
		let _ = row.set_attribute("aria-haspopup", "menu");
		let _ = row.set_attribute("aria-expanded", "false");
	}
	if let Some(tooltip) = content.tooltip {
		row.set_title(tooltip);
	}
	let append = |class: &str, text: Option<&str>| {
		let part = element(document, "span", class)?;
		part.set_text_content(text);
		let _ = row.append_child(&part);
		Some(part)
	};
	let mark = match content.check {
		Some(Check::Box(true)) => Some("✓"),
		Some(Check::Radio(true)) => Some("•"),
		_ => None,
	};
	if let Some(check) = append("aiden-menu-check", mark) {
		let _ = check.set_attribute("aria-hidden", "true");
	}
	if icons
		&& let Some(slot) = append("aiden-menu-icon", None)
		&& let Some(icon) = content.icon.and_then(|image| icon(document, image))
	{
		let _ = slot.append_child(&icon);
	}
	if let Some(label) = append("aiden-menu-label", None) {
		for (class, text) in
			[("aiden-menu-text", Some(content.label)), ("aiden-menu-sublabel", content.sublabel)]
		{
			if let Some(text) = text
				&& let Some(part) = element(document, "span", class)
			{
				part.set_text_content(Some(text));
				let _ = label.append_child(&part);
			}
		}
	}
	if let Some(accelerator) = &content.accelerator {
		append("aiden-menu-accel", Some(accelerator));
	}
	if content.branch {
		append("aiden-menu-arrow", None);
	}
	Some(row)
}

/// `image` as an element: its pixels put into a `<canvas>` through
/// `ImageData`; a template image becomes a mask filled with the row's text
/// color (so it follows highlight, disabled state and color scheme). Sized
/// in points, scaled down to fit [`ICON_SIZE`]. `None` when the pixel data
/// does not match the size.
fn icon(document: &Document, image: &Image) -> Option<HtmlElement> {
	let (width, height) = (image.width, image.height);
	let len = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
	if width == 0 || height == 0 || image.pixels.len() != len {
		return None;
	}
	let canvas = document
		.create_element("canvas")
		.ok()?
		.dyn_into::<HtmlCanvasElement>()
		.ok()?;
	canvas.set_width(width);
	canvas.set_height(height);
	let context = canvas
		.get_context("2d")
		.ok()??
		.dyn_into::<CanvasRenderingContext2d>()
		.ok()?;
	let bytes: &[u8] = bytemuck::cast_slice(&image.pixels);
	let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(bytes), width, height).ok()?;
	context.put_image_data(&data, 0.0, 0.0).ok()?;
	let scale = if image.scale > 0.0 { image.scale } else { 1.0 };
	let (points_width, points_height) = (f64::from(width) / scale, f64::from(height) / scale);
	let shrink = (ICON_SIZE / points_width.max(points_height)).min(1.0);
	let icon: HtmlElement = if image.template {
		let mask = element(document, "span", "")?;
		let url = format!("url(\"{}\")", canvas.to_data_url().ok()?);
		let style = mask.style();
		for (property, value) in [
			("display", "block"),
			("background-color", "currentColor"),
			("mask-image", url.as_str()),
			("-webkit-mask-image", url.as_str()),
			("mask-size", "100% 100%"),
			("-webkit-mask-size", "100% 100%"),
		] {
			let _ = style.set_property(property, value);
		}
		mask
	} else {
		canvas.unchecked_into()
	};
	let style = icon.style();
	let _ = style.set_property("width", &format!("{}px", points_width * shrink));
	let _ = style.set_property("height", &format!("{}px", points_height * shrink));
	Some(icon)
}
