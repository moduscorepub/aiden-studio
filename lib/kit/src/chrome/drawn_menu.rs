//! [`DrawnMenu`]: the context menu [`Chrome`](super::Chrome) draws in a
//! window's document where the host has no native ones (Linux: neither
//! Wayland nor X11 has them; Android): the document's
//! [`Menus::popup`](aiden_window::Menus::popup) request as a kit popover
//! ([`Popover`], the `.pop` every app styles) of the rows
//! [`menu::resolve`](aiden_platform::menu::resolve) gives for Linux, with
//! their check marks, shortcuts (`Ctrl+Shift+N`),
//! icons, section titles, separators and submenus. Sublabels and hover help
//! are left out, as on Windows.
//!
//! [`DocWindow`](aiden_window::DocWindow) keeps it modal like a native
//! menu ([`DrawnMenu::route`]): pointer
//! input outside it never reaches the document (a press there closes it, and
//! that button's release goes no further either), the window losing focus
//! closes it, and while it holds the focus the keys are its own (arrows,
//! Home/End, Enter, Esc, type-ahead). However it ends (a row chosen, Esc, a
//! press outside, focus moving away, or the document closing or replacing
//! it), the window ends it through the host
//! ([`Host::end_drawn_menu`](aiden_platform::Host::end_drawn_menu)), which
//! delivers the chosen row's action or performs its role, then
//! `MenuClosed`, as the native menus elsewhere do.

use std::{
	cell::{Cell, RefCell},
	rc::Rc,
};

use aiden_platform::{
	Check, Event, Image, Keymap, PointerButton, Vec2,
	menu::{Command, Entry, Item},
};
use aiden_ui::{Document, ImageKey, NodeId, PaintCx, Painted, Tag, css::Property, gfx};
use aiden_window::{PopupEnded, Route};

use crate::{Menu as Popover, MenuData, MenuHandle};

/// Largest icon edge in CSS px: the kit's `.ico`.
const ICON: f32 = 16.0;

/// How a shown menu ended, written by its rows and its close callback.
#[derive(Debug, Default)]
struct Ending {
	/// The popover closed itself (a row chosen, Esc, focus left it).
	closed: Cell<bool>,
	/// The row chosen.
	chosen: RefCell<Option<Command>>,
}

/// A menu on screen.
#[derive(Debug)]
struct Shown {
	/// The popover.
	handle: MenuHandle,
	/// How it ended, once it closed itself.
	ending: Rc<Ending>,
}

/// The context menu a window draws in its document (see the module docs).
#[derive(Debug, Default)]
pub struct DrawnMenu {
	/// The menu on screen.
	shown:     Option<Shown>,
	/// The button whose press outside closed the menu, until its release.
	swallowed: Option<PointerButton>,
}

impl DrawnMenu {
	/// Shows `rows` with the top-left corner at viewport `at`, kept on
	/// screen ([`crate::place_at`]); it takes the focus. The caller
	/// ends any shown menu first.
	pub fn open(&mut self, doc: &mut Document, rows: Vec<Entry>, at: Vec2) {
		let ending = Rc::new(Ending::default());
		let rows = items(doc, rows);
		let chosen = Rc::clone(&ending);
		let items = crate::menu_items(rows, move |_, command| {
			chosen.chosen.replace(Some(command));
		});
		let closed = Rc::clone(&ending);
		let handle = Popover::default()
			.items(items)
			.on_close(move |_| closed.closed.set(true))
			.open_at(doc, at.x, at.y);
		self.shown = Some(Shown { handle, ending });
	}

	/// Removes the shown menu without ending it (the caller does); returns
	/// whether one was shown.
	pub fn close(&mut self, doc: &mut Document) -> bool {
		let Some(shown) = self.shown.take() else {
			return false;
		};
		shown.handle.close(doc);
		true
	}

	/// How the shown menu ended, once it closed itself or left the
	/// document; `None` while it shows (or none does).
	pub fn ended(&mut self, doc: &mut Document) -> Option<PopupEnded> {
		let shown = self.shown.as_ref()?;
		if !shown.ending.closed.get() && shown.handle.is_open(doc) {
			return None;
		}
		let chosen = shown.ending.chosen.take();
		self.close(doc);
		Some(PopupEnded { chosen })
	}

	/// Where `event` goes while a menu shows, as under a native menu: pointer
	/// input outside it goes nowhere, and a press there dismisses it (its
	/// release goes nowhere either); the window losing focus dismisses it.
	/// Releases pass, so the document never keeps a button down.
	pub fn route(&mut self, doc: &Document, event: &Event) -> Route {
		if let Event::PointerUp { button, .. } = *event
			&& self.swallowed == Some(button)
		{
			self.swallowed = None;
			return Route::Swallow;
		}
		let Some(shown) = &self.shown else {
			return Route::Pass;
		};
		let pos = match *event {
			Event::WindowFocus(false) => return Route::Dismiss { deliver: true },
			Event::PointerDown { pos, .. }
			| Event::PointerMove { pos, .. }
			| Event::Scroll { pos, .. }
			| Event::Magnify { pos, .. }
			| Event::Rotate { pos, .. }
			| Event::SmartMagnify { pos }
			| Event::Swipe { pos, .. }
			| Event::FingerSwipe { pos, .. }
			| Event::Pressure { pos, .. } => pos,
			_ => return Route::Pass,
		};
		if over(doc, shown.handle.root, pos) {
			return Route::Pass;
		}
		match *event {
			Event::PointerDown { button, .. } => {
				self.swallowed = Some(button);
				Route::Dismiss { deliver: false }
			},
			_ => Route::Swallow,
		}
	}
}

/// Whether viewport point `pos` is over popover `root` or one of its open
/// submenus (which hang outside its box).
fn over(doc: &Document, root: NodeId, pos: Vec2) -> bool {
	doc.hit_test(pos.x, pos.y)
		.is_some_and(|hit| doc.inclusive_ancestors(hit).any(|a| a == root))
}

/// Converts platform entries to shared menu data, registering their icons
/// on the nodes that draw them.
fn items(doc: &mut Document, rows: Vec<Entry>) -> Vec<MenuData<Command>> {
	let mut out = Vec::with_capacity(rows.len());
	for row in rows {
		out.push(match row {
			Entry::Item(item) => item_row(doc, item),
			Entry::Branch(branch) => {
				let sub = items(doc, branch.entries);
				MenuData::submenu(branch.label, sub).enabled(branch.enabled)
			},
			Entry::Separator => MenuData::separator(),
			Entry::Header(text) => MenuData::section(text),
			// Share rows: Linux resolves none, it has no share sheet.
			_ => continue,
		});
	}
	out
}

/// Shared menu data for a platform item.
fn item_row(doc: &mut Document, item: Item) -> MenuData<Command> {
	let Item { command, label, accelerator, enabled, check, icon, .. } = item;
	let mut row = MenuData::new(command, label).enabled(enabled);
	row.keys = accelerator.map(|accelerator| accelerator.label(Keymap::Pc));
	match check {
		Some(Check::Box(on)) => row.checked = Some(on),
		Some(Check::Radio(on)) => {
			row.checked = Some(on);
			row.radio = true;
		},
		None => {},
	}
	row.lead = icon.map(|image| icon_node(doc, &image));
	row
}

/// A detached `.ico` span painting `image` at its point size (at most
/// [`ICON`] on a side): a template tinted like the row's text, as menus
/// tint them, else as it is.
fn icon_node(doc: &mut Document, image: &Image) -> NodeId {
	let node = doc.create(Tag::Span);
	doc.add_class(node, "ico");
	doc.set_attr(node, "aria-hidden", "true");
	let (bytes, format) = if image.template {
		(image.pixels.iter().map(|p| p.0[3]).collect(), gfx::ImageFormat::A8)
	} else {
		(
			image
				.pixels
				.iter()
				.flat_map(|p| p.premultiply().0)
				.collect(),
			gfx::ImageFormat::Rgba8Premul,
		)
	};
	let key = doc.add_image_for(node, gfx::ImageData {
		width: image.width,
		height: image.height,
		format,
		bytes,
	});
	let points = [image.width, image.height].map(|px| (f64::from(px) / image.scale) as f32);
	let fit = (ICON / points[0].max(points[1])).min(1.0);
	doc.style(node)
		.set(Property::Width, points[0] * fit)
		.set(Property::Height, points[1] * fit);
	doc.set_painted(node, MenuIcon { key, template: image.template });
	node
}

/// A menu item's icon image filling its content box; a template one is a
/// mask in the item's `color`.
struct MenuIcon {
	/// The uploaded image.
	key:      ImageKey,
	/// Mask (alpha only) rather than colored pixels.
	template: bool,
}

impl Painted for MenuIcon {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let Some(id) = cx.image(self.key) else {
			return;
		};
		if self.template {
			let paint = gfx::Paint::Solid(cx.style.color(Property::Color));
			cx.scene.mask(cx.content.raw(), id, &paint);
		} else {
			let radii = gfx::Radii::all(0.0);
			cx.scene
				.image(cx.content.raw(), radii, id, 1.0, gfx::Sampling::Linear);
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_harness::dump::query;
	use aiden_platform::{
		Action, Menu, Role, Submenu,
		menu::{Target, resolve},
	};
	use aiden_ui::{InputEvent, Key, Modifiers, PointerButton};

	use super::*;

	/// The test menu: Cut (a role), a checked action with a shortcut, a
	/// disabled one, and a submenu.
	fn menu() -> Menu {
		Menu::new()
			.role(Role::Cut)
			.separator()
			.item(
				Action::new("wrap", "Wrap")
					.keys("CmdOrCtrl+Shift+W")
					.checked(true),
			)
			.item(Action::new("off", "Off").enabled(false))
			.item(Submenu::new("More", Menu::new().item(Action::new("deep", "Deep"))))
	}

	/// `menu()` drawn at (40, 30) in an 800 × 600 document.
	fn shown() -> (Document, DrawnMenu) {
		let mut doc = Document::new();
		crate::install(&mut doc, &[&crate::testing::GEIST]);
		doc.set_viewport(800.0, 600.0, 1.0);
		let mut drawn = DrawnMenu::default();
		drawn.open(&mut doc, resolve(&menu(), Target::Linux, "App"), Vec2::new(40.0, 30.0));
		doc.update(0.0);
		(doc, drawn)
	}

	fn key(doc: &mut Document, key: Key) {
		let event = InputEvent::KeyDown {
			key,
			mods: Modifiers::default(),
			repeat: false,
			physical: Default::default(),
		};
		doc.handle_input(event);
		doc.update(0.0);
	}

	/// Each row as its reader sees it: its label, and the keys its shortcut
	/// draws apart, as PCs name them (none without one).
	fn rows(doc: &mut Document) -> Vec<(String, Vec<String>)> {
		let rows = query(doc, ".mi").expect("selector");
		let caps = query(doc, ".mi > .sub .kbds.plain .kbd-cap").expect("selector");
		let ui = &*doc;
		rows
			.into_iter()
			.map(|row| {
				let label = ui
					.children(row)
					.iter()
					.filter(|&&n| ui.node(n).is_text())
					.map(|&n| ui.text_content(n))
					.collect();
				let caps = caps
					.iter()
					.filter(|&&cap| ui.closest(cap, ".mi") == Some(row))
					.map(|&cap| ui.text_content(cap))
					.collect();
				(label, caps)
			})
			.collect()
	}

	/// Center of the row labeled `label`.
	fn row(doc: &mut Document, label: &str) -> Vec2 {
		let rows = query(doc, ".mi").expect("selector");
		let node = rows
			.into_iter()
			.find(|&n| doc.text_content(n).starts_with(label))
			.unwrap_or_else(|| panic!("no row {label}"));
		let r = doc.rect(node).raw();
		r.center()
	}

	fn click(doc: &mut Document, at: Vec2) {
		let (x, y) = (at.x, at.y);
		let button = PointerButton::Primary;
		let pointer = aiden_ui::Pointer::MOUSE;
		let mods = Modifiers::default();
		for event in [
			InputEvent::PointerMove { x, y, pointer, mods },
			InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods },
			InputEvent::PointerUp { x, y, button, pointer, mods },
		] {
			doc.handle_input(event);
		}
		doc.update(0.0);
	}

	#[test]
	fn rows_carry_linux_labels_shortcuts_and_state() {
		let (mut doc, _drawn) = shown();
		let row = |label: &str, caps: &[&str]| {
			(label.to_owned(), caps.iter().map(|&cap| cap.to_owned()).collect::<Vec<_>>())
		};
		assert_eq!(rows(&mut doc), [
			row("Cut", &["Ctrl", "X"]),
			row("Wrap", &["Ctrl", "⇧", "W"]),
			row("Off", &[]),
			row("More", &[]),
			row("Deep", &[]),
		]);
	}

	#[test]
	fn a_chosen_row_ends_the_menu_with_its_command_once() {
		let (mut doc, mut drawn) = shown();
		let at = row(&mut doc, "Wrap");
		click(&mut doc, at);
		let chosen = Some(Command::Id("wrap".into()));
		assert_eq!(drawn.ended(&mut doc), Some(PopupEnded { chosen }));
		assert_eq!(drawn.ended(&mut doc), None);
		assert!(doc.top_layer().is_none(), "input returns before the chosen row blinks");
		for t in [crate::MENU_BLINK_MS + 1.0, 600.0, 616.0, 632.0] {
			doc.update(t);
			doc.run_callbacks();
		}
		assert!(rows(&mut doc).is_empty());
		assert_eq!(drawn.ended(&mut doc), None);
	}

	#[test]
	fn a_disabled_row_neither_chooses_nor_closes() {
		let (mut doc, mut drawn) = shown();
		let at = row(&mut doc, "Off");
		click(&mut doc, at);
		assert_eq!(drawn.ended(&mut doc), None);
	}

	#[test]
	fn escape_ends_the_menu_without_a_choice() {
		let (mut doc, mut drawn) = shown();
		key(&mut doc, Key::Escape);
		assert_eq!(drawn.ended(&mut doc), Some(PopupEnded { chosen: None }));
	}

	#[test]
	fn a_press_outside_dismisses_and_its_release_goes_nowhere() {
		let (mut doc, mut drawn) = shown();
		let pointer = aiden_platform::Pointer::MOUSE;
		let mods = aiden_platform::Modifiers::default();
		let button = PointerButton::Secondary;
		let inside = row(&mut doc, "Cut");
		let outside = Vec2 { x: 700.0, y: 500.0 };
		let moved = |pos| Event::PointerMove { pos, pressed: false, pointer, mods };
		assert_eq!(drawn.route(&doc, &moved(inside)), Route::Pass);
		assert_eq!(drawn.route(&doc, &moved(outside)), Route::Swallow);
		let down = Event::PointerDown { pos: outside, button, clicks: 1, pointer, mods };
		assert_eq!(drawn.route(&doc, &down), Route::Dismiss { deliver: false });
		let up = Event::PointerUp { pos: outside, button, pointer, mods };
		assert_eq!(drawn.route(&doc, &up), Route::Swallow);
		assert_eq!(drawn.route(&doc, &up), Route::Pass);
	}
}
