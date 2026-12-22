//! What the tray's status notifier item tells its host, as plain data: the
//! tray menu as a dbusmenu layout ([`Layout`]: numbered rows with the
//! properties dbusmenu defines) and the icon as the pixmaps a panel picks
//! from ([`pixmaps`]). Nothing here touches the bus, so it is tested on
//! every OS.
//!
//! A row shows what dbusmenu has a property for: its label, whether it can
//! be chosen, a check mark or radio dot, an icon, a submenu. Shortcuts are
//! not shown (the tray menu belongs to no focused window, so none would
//! work), and neither are sublabels and tooltips, which dbusmenu lacks.

use std::{borrow::Cow, collections::HashMap};

use aiden_color::{PremulRgba, Rgb8, Rgba, Rgba8};

use crate::{
	Check, Image, Menu, MenuItem, Role, RoleItem, SubmenuKind,
	menu::{Command, Entry, Target, resolve},
};

/// The property naming a row's kind; unset for a standard row.
const TYPE: &str = "type";
/// The [`TYPE`] of a separator.
const SEPARATOR: &str = "separator";
/// The property holding a row's text.
const LABEL: &str = "label";
/// The property saying whether a row can be chosen; unset when it can.
const ENABLED: &str = "enabled";
/// The property naming a row's state mark: [`CHECKMARK`] or [`RADIO`].
const TOGGLE_TYPE: &str = "toggle-type";
/// The [`TOGGLE_TYPE`] of an independent on/off row.
const CHECKMARK: &str = "checkmark";
/// The [`TOGGLE_TYPE`] of one row of an exclusive group.
const RADIO: &str = "radio";
/// The property holding the mark's state: 1 on, 0 off.
const TOGGLE_STATE: &str = "toggle-state";
/// The property saying how a row's children show.
const CHILDREN_DISPLAY: &str = "children-display";
/// The [`CHILDREN_DISPLAY`] of a row that opens a submenu.
const SUBMENU: &str = "submenu";
/// The property holding a row's icon as a PNG file.
const ICON_DATA: &str = "icon-data";

/// Sides of the square pixmaps an icon is sent in, in pixels: Plasma draws
/// tray icons 16 px (thin panels) or 22 px (its default panel) to a side,
/// twice that on a 2× display, and scales the nearest pixmap for anything
/// else (a panel set to grow its icons, 3×), which 64 px keeps sharp.
pub const SIDES: [u32; 5] = [16, 22, 32, 44, 64];

/// `text`, a label with `&` access-key marks, as dbusmenu writes it: `&x`
/// becomes `_x`, `&&` a literal `&`, and a literal `_` is doubled.
pub fn label(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut chars = text.chars();
	while let Some(ch) = chars.next() {
		match ch {
			'_' => out.push_str("__"),
			'&' => match chars.next() {
				Some('&') => out.push('&'),
				Some('_') => out.push_str("__"),
				Some(marked) => {
					out.push('_');
					out.push(marked);
				},
				None => {},
			},
			_ => out.push(ch),
		}
	}
	out
}

/// The label of `item` in a tray menu; `None` for a role the menu leaves
/// out.
///
/// Kept are the roles that act on the app or on the window that set the
/// tray (Quit, Close, Minimize, Toggle Full Screen), labeled as the window's
/// own menus label them. The Edit roles (Undo to Select All) are left out:
/// they act on the focused text field, and none of the app's has the
/// keyboard while a panel's menu is open. The roles only macOS has (About,
/// Services, Hide and its kin, Zoom, Bring All to Front) are left out as
/// from every Linux menu.
fn role_label(item: &RoleItem, app: &str) -> Option<String> {
	if !matches!(item.role, Role::Quit | Role::Close | Role::Minimize | Role::ToggleFullScreen) {
		return None;
	}
	if let Some(custom) = &item.label {
		return Some(label(custom));
	}
	let menu = Menu { items: vec![MenuItem::Role(item.clone())] };
	match resolve(&menu, Target::Linux, app).pop() {
		Some(Entry::Item(resolved)) => Some(resolved.label.replace('_', "__")),
		_ => None,
	}
}

/// A dbusmenu property's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
	/// Text (`s`).
	Text(Cow<'static, str>),
	/// A switch (`b`).
	Flag(bool),
	/// A number (`i`).
	Number(i32),
	/// A file's bytes (`ay`).
	Bytes(Vec<u8>),
}

/// One row of a [`Layout`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
	/// Its dbusmenu id: 0 for the root, else what [`Ids`] gave it.
	pub id:       i32,
	/// Its properties that differ from dbusmenu's defaults (a standard,
	/// enabled, visible row without text, mark or children).
	pub props:    Vec<(&'static str, Value)>,
	/// The rows of its submenu.
	pub children: Vec<Self>,
	/// What choosing it does; `None` for a row that cannot be chosen (a
	/// disabled one, one in a disabled submenu, a separator, header or
	/// submenu).
	command:      Option<Command>,
}

impl Row {
	/// The value of its property `name`, if it differs from the default.
	pub fn prop(&self, name: &str) -> Option<&Value> {
		self
			.props
			.iter()
			.find_map(|(prop, value)| (*prop == name).then_some(value))
	}

	/// Whether it is a separator line.
	fn is_separator(&self) -> bool {
		matches!(self.prop(TYPE), Some(Value::Text(kind)) if kind == SEPARATOR)
	}

	/// The row `id` among it and the rows below it.
	fn find(&self, id: i32) -> Option<&Self> {
		if self.id == id {
			return Some(self);
		}
		self.children.iter().find_map(|row| row.find(id))
	}

	/// Appends it and the rows below it to `out`, parents first.
	fn collect<'a>(&'a self, out: &mut Vec<&'a Self>) {
		out.push(self);
		for row in &self.children {
			row.collect(out);
		}
	}
}

/// A row's part in a menu that is neither an action nor a role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
	/// A submenu.
	Submenu,
	/// A separator.
	Separator,
	/// A section title.
	Header,
}

/// What identifies a row from one layout to the next; the last field tells
/// rows that are otherwise the same apart, in menu order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
	/// An app action, by its id, wherever it is in the menu.
	Action(String, u32),
	/// A role row, wherever it is in the menu.
	Role(Role, u32),
	/// Another row, by its place: the id of the row it is under and which of
	/// that row's parts of its kind it is.
	Part(i32, Part, u32),
}

impl Key {
	/// The key of the next row that is otherwise the same.
	const fn next(mut self) -> Self {
		match &mut self {
			Self::Action(_, nth) | Self::Role(_, nth) | Self::Part(_, _, nth) => *nth += 1,
		}
		self
	}
}

/// The dbusmenu ids of a menu's rows, kept from one [`Layout`] to the next
/// so a row keeps its id while the menu around it changes: a host that
/// reports a click on a menu it fetched a moment ago names the row the user
/// saw. An action is known by its id, any other row by its place.
#[derive(Debug, Default)]
pub struct Ids {
	/// The rows of the latest layout.
	known: HashMap<Key, i32>,
	/// The id given out last.
	last:  i32,
}

impl Ids {
	/// An id no row of the latest layout or of `kept` has.
	fn fresh(&mut self, kept: &HashMap<Key, i32>) -> i32 {
		loop {
			self.last = if self.last == i32::MAX {
				1
			} else {
				self.last + 1
			};
			let id = self.last;
			if !self
				.known
				.values()
				.chain(kept.values())
				.any(|&used| used == id)
			{
				return id;
			}
		}
	}
}

/// A menu being laid out.
struct Walk<'a> {
	/// The ids of the previous layout.
	ids:  &'a mut Ids,
	/// The ids of the rows laid out so far.
	kept: HashMap<Key, i32>,
	/// The app's name, for role labels and the application menu's title.
	app:  &'a str,
	/// Encodes a row's icon as a PNG file.
	icon: &'a dyn Fn(&Image) -> Option<Vec<u8>>,
}

impl Walk<'_> {
	/// The id of the row `key` identifies: the one it had in the previous
	/// layout, else a fresh one.
	fn id(&mut self, mut key: Key) -> i32 {
		while self.kept.contains_key(&key) {
			key = key.next();
		}
		let id = match self.ids.known.get(&key) {
			Some(&id) => id,
			None => self.ids.fresh(&self.kept),
		};
		self.kept.insert(key, id);
		id
	}

	/// The rows of `menu`, which is under row `parent`; `open` unless a
	/// disabled submenu keeps the user from reaching it. Separators never
	/// lead, trail or double, and a submenu left empty is dropped, as in
	/// every resolved menu.
	fn rows(&mut self, menu: &Menu, parent: i32, open: bool) -> Vec<Row> {
		let mut rows: Vec<Row> = Vec::with_capacity(menu.items.len());
		for item in &menu.items {
			let row = match item {
				MenuItem::Action(action) => {
					let mut props = vec![(LABEL, Value::Text(label(&action.label).into()))];
					if !action.enabled {
						props.push((ENABLED, Value::Flag(false)));
					}
					if let Some(check) = action.check {
						let kind = match check {
							Check::Box(_) => CHECKMARK,
							Check::Radio(_) => RADIO,
						};
						props.push((TOGGLE_TYPE, Value::Text(kind.into())));
						props.push((TOGGLE_STATE, Value::Number(i32::from(check.is_on()))));
					}
					if let Some(png) = action.icon.as_ref().and_then(self.icon) {
						props.push((ICON_DATA, Value::Bytes(png)));
					}
					Row {
						id: self.id(Key::Action(action.id.clone(), 0)),
						props,
						children: Vec::new(),
						command: (open && action.enabled).then(|| Command::Id(action.id.clone())),
					}
				},
				MenuItem::Submenu(sub) => {
					let id = self.id(Key::Part(parent, Part::Submenu, 0));
					let children = self.rows(&sub.menu, id, open && sub.enabled);
					if children.is_empty() {
						continue;
					}
					let title = if sub.kind == SubmenuKind::App {
						self.app
					} else {
						&sub.label
					};
					let mut props = vec![(LABEL, Value::Text(label(title).into()))];
					if !sub.enabled {
						props.push((ENABLED, Value::Flag(false)));
					}
					props.push((CHILDREN_DISPLAY, Value::Text(SUBMENU.into())));
					Row { id, props, children, command: None }
				},
				MenuItem::Role(item) => {
					let Some(text) = role_label(item, self.app) else {
						continue;
					};
					Row {
						id:       self.id(Key::Role(item.role, 0)),
						props:    vec![(LABEL, Value::Text(text.into()))],
						children: Vec::new(),
						command:  open.then_some(Command::Role(item.role)),
					}
				},
				MenuItem::Separator => {
					if rows.last().is_none_or(Row::is_separator) {
						continue;
					}
					Row {
						id:       self.id(Key::Part(parent, Part::Separator, 0)),
						props:    vec![(TYPE, Value::Text(SEPARATOR.into()))],
						children: Vec::new(),
						command:  None,
					}
				},
				MenuItem::Header(title) => Row {
					id:       self.id(Key::Part(parent, Part::Header, 0)),
					props:    vec![
						(LABEL, Value::Text(label(title).into())),
						(ENABLED, Value::Flag(false)),
					],
					children: Vec::new(),
					command:  None,
				},
				// A panel's menu has no share sheet to open.
				#[cfg(feature = "share")]
				MenuItem::Share(_) => continue,
			};
			rows.push(row);
		}
		rows.pop_if(|row| row.is_separator());
		rows
	}
}

/// The properties of one row that changed between two layouts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update<'a> {
	/// The row.
	pub id:      i32,
	/// The properties that are new or have a new value.
	pub set:     Vec<&'a (&'static str, Value)>,
	/// The properties back at their defaults.
	pub removed: Vec<&'static str>,
}

/// A tray menu as dbusmenu describes it: a tree of numbered rows under the
/// root row 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
	/// Row 0, whose children are the menu's rows.
	root: Row,
}

impl Layout {
	/// Lays out `menu` (no rows without one), giving each row the id `ids`
	/// has for it; `app` names the app in labels and `icon` encodes a row's
	/// icon as a PNG file.
	pub fn new(
		menu: Option<&Menu>,
		app: &str,
		ids: &mut Ids,
		icon: &dyn Fn(&Image) -> Option<Vec<u8>>,
	) -> Self {
		let mut walk = Walk { ids, kept: HashMap::new(), app, icon };
		let children = menu.map_or_default(|menu| walk.rows(menu, 0, true));
		let Walk { ids, kept, .. } = walk;
		ids.known = kept;
		Self {
			root: Row {
				id: 0,
				props: vec![(CHILDREN_DISPLAY, Value::Text(SUBMENU.into()))],
				children,
				command: None,
			},
		}
	}

	/// The row `id` (0: the root).
	pub fn row(&self, id: i32) -> Option<&Row> {
		self.root.find(id)
	}

	/// Every row, parents first.
	pub fn rows(&self) -> Vec<&Row> {
		let mut rows = Vec::new();
		self.root.collect(&mut rows);
		rows
	}

	/// What choosing row `id` does; `None` when there is no such row or the
	/// user could not have chosen it.
	pub fn chosen(&self, id: i32) -> Option<&Command> {
		self.row(id)?.command.as_ref()
	}

	/// The properties that differ from `old`'s, row by row, when both have
	/// the same rows in the same places; `None` when rows came, went or
	/// moved.
	pub fn updates(&self, old: &Self) -> Option<Vec<Update<'_>>> {
		/// Compares `new` with `old` and the rows below them.
		fn compare<'a>(new: &'a Row, old: &Row, out: &mut Vec<Update<'a>>) -> bool {
			if new.id != old.id || new.children.len() != old.children.len() {
				return false;
			}
			let set: Vec<_> = new
				.props
				.iter()
				.filter(|prop| !old.props.contains(prop))
				.collect();
			let removed: Vec<_> = old
				.props
				.iter()
				.map(|&(name, _)| name)
				.filter(|name| new.prop(name).is_none())
				.collect();
			if !set.is_empty() || !removed.is_empty() {
				out.push(Update { id: new.id, set, removed });
			}
			new.children
				.iter()
				.zip(&old.children)
				.all(|(new, old)| compare(new, old, out))
		}
		let mut updates = Vec::new();
		compare(&self.root, &old.root, &mut updates).then_some(updates)
	}
}

/// One size of an icon as a status notifier item sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixmap {
	/// Its width and height in pixels.
	pub side: i32,
	/// Its pixels, rows from the top: four bytes each, alpha, red, green,
	/// blue (a 32-bit ARGB word in network byte order), the color not
	/// premultiplied by alpha, as Plasma (`QImage::Format_ARGB32`) and the
	/// other hosts decode it.
	pub argb: Vec<u8>,
}

/// The color a template image is drawn in on a `dark` or light desktop:
/// Breeze's icon and text color of that scheme. Hosts draw pixmaps as they
/// come (only named theme icons are recolored), so the item tints its own.
pub const fn ink(dark: bool) -> Rgb8 {
	if dark {
		Rgb8::new(0xfc, 0xfc, 0xfc)
	} else {
		Rgb8::new(0x23, 0x26, 0x29)
	}
}

/// `image` at each of [`SIDES`] it is not smaller than, and at its own size
/// where that is none of them, template pixels in `ink`; none when it has
/// no pixels. A side past the image's would only be blown up: a host
/// wanting one scales the largest pixmap itself, and one scaling down to
/// its slot (33 px at 150%) takes the closest larger pixmap, sharper drawn
/// from the image than from a blown-up copy.
pub fn pixmaps(image: &Image, ink: Rgb8) -> Vec<Pixmap> {
	let own = image.width.max(image.height);
	SIDES
		.iter()
		.copied()
		.filter(|&side| side <= own)
		.chain((!SIDES.contains(&own) && own < SIDES[SIDES.len() - 1]).then_some(own))
		.filter_map(|side| pixmap(image, side, ink))
		.collect()
}

/// `image` fitted into a transparent square of `side` pixels and centered
/// (resampled by coverage, on premultiplied color so transparent pixels
/// bleed no color), template pixels in `ink`. `None` when it has no pixels
/// or fewer than its size says.
pub fn pixmap(image: &Image, side: u32, ink: Rgb8) -> Option<Pixmap> {
	let count = image.width as usize * image.height as usize;
	if side == 0 || count == 0 || image.pixels.len() < count {
		return None;
	}
	let fit = f64::from(side) / f64::from(image.width.max(image.height));
	let fitted = |px: u32| ((f64::from(px) * fit).round() as u32).clamp(1, side);
	let (width, height) = (fitted(image.width), fitted(image.height));
	let (left, top) = ((side - width) / 2, (side - height) / 2);
	let step_x = f64::from(image.width) / f64::from(width);
	let step_y = f64::from(image.height) / f64::from(height);
	let mut argb = vec![0; side as usize * side as usize * 4];
	for y in 0..height {
		let rows = (f64::from(y) * step_y, f64::from(y + 1) * step_y);
		for x in 0..width {
			let columns = (f64::from(x) * step_x, f64::from(x + 1) * step_x);
			let color = average(image, ink, columns, rows);
			let [r, g, b, a] = color.unpremultiply().to_rgba8().0;
			let at = ((top + y) * side + left + x) as usize * 4;
			argb[at..at + 4].copy_from_slice(&[a, r, g, b]);
		}
	}
	Some(Pixmap { side: side as i32, argb })
}

/// The coverage-weighted premultiplied color of the pixels of `image` under
/// `[x0, x1) × [y0, y1)`, template pixels in `ink`.
fn average(image: &Image, ink: Rgb8, (x0, x1): (f64, f64), (y0, y1): (f64, f64)) -> PremulRgba {
	let width = image.width as usize;
	let last_x = f64::from(image.width - 1);
	let last_y = f64::from(image.height - 1);
	let mut sum = [0.0; 4];
	let mut total = 0.0;
	let mut y = y0.floor().min(last_y);
	while y < y1 && y <= last_y {
		let rows = (y + 1.0).min(y1) - y.max(y0);
		let mut x = x0.floor().min(last_x);
		while x < x1 && x <= last_x {
			let weight = rows * ((x + 1.0).min(x1) - x.max(x0));
			let pixel = image.pixels[y as usize * width + x as usize];
			let color = if image.template {
				ink.with_alpha(pixel.a())
			} else {
				pixel
			};
			let color = Rgba::from(color).premultiply();
			for (channel, value) in sum.iter_mut().zip(color.0) {
				*channel += weight * f64::from(value);
			}
			total += weight;
			x += 1.0;
		}
		y += 1.0;
	}
	if total > 0.0 {
		sum = sum.map(|channel| channel / total);
	}
	PremulRgba(sum.map(|channel| channel as f32))
}

/// The pixels of `image` as a menu row shows them, not premultiplied: its
/// own, or `ink` under its alpha for a template image. `None` when it has
/// fewer pixels than its size says.
pub fn tinted(image: &Image, ink: Rgb8) -> Option<Cow<'_, [Rgba8]>> {
	let pixels = image
		.pixels
		.get(..image.width as usize * image.height as usize)?;
	Some(if image.template {
		Cow::Owned(
			pixels
				.iter()
				.map(|pixel| ink.with_alpha(pixel.a()))
				.collect(),
		)
	} else {
		Cow::Borrowed(pixels)
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Action, Submenu};

	/// Lays `menu` out with `ids`, row icons encoded as their pixel count.
	fn layout(menu: &Menu, ids: &mut Ids) -> Layout {
		Layout::new(Some(menu), "App", ids, &|image: &Image| Some(vec![image.pixels.len() as u8]))
	}

	/// The id of the row labeled `text`.
	fn id_of(layout: &Layout, text: &str) -> i32 {
		layout
			.rows()
			.into_iter()
			.find(|row| matches!(row.prop(LABEL), Some(Value::Text(label)) if label == text))
			.unwrap_or_else(|| panic!("no row labeled {text}: {layout:?}"))
			.id
	}

	/// `rows` as text: each row's properties, a submenu's rows in brackets.
	fn outline(rows: &[Row]) -> Vec<String> {
		rows
			.iter()
			.map(|row| {
				let mut parts: Vec<String> = row
					.props
					.iter()
					.map(|(name, value)| match value {
						Value::Text(value) => format!("{name}={value}"),
						Value::Flag(value) => format!("{name}={value}"),
						Value::Number(value) => format!("{name}={value}"),
						Value::Bytes(value) => format!("{name}={value:?}"),
					})
					.collect();
				if !row.children.is_empty() {
					parts.push(format!("[{}]", outline(&row.children).join(", ")));
				}
				parts.join(" ")
			})
			.collect()
	}

	/// An image of `pixels` (red, green, blue, alpha), `width` to a row.
	fn image(width: u32, pixels: &[[u8; 4]], template: bool) -> Image {
		Image {
			width,
			height: pixels.len() as u32 / width,
			scale: 1.0,
			pixels: pixels.iter().map(|&pixel| Rgba8(pixel)).collect(),
			template,
		}
	}

	#[test]
	fn access_keys_become_underscores() {
		assert_eq!(label("&Save && Close"), "_Save & Close");
		assert_eq!(label("snake_case"), "snake__case");
		assert_eq!(label("E&xit_now"), "E_xit__now");
		assert_eq!(label("Trailing &"), "Trailing ");
	}

	#[test]
	fn rows_carry_the_properties_dbusmenu_shows() {
		let star = image(2, &[[0, 0, 0, 255]; 4], false);
		let menu = Menu::new()
			.header("Sessions")
			.item(Action::new("show", "&Show Window").icon(star))
			.item(Action::new("wrap", "Wrap").checked(true))
			.item(Action::new("mode", "Mode").radio(false))
			.item(Action::new("off", "Off").enabled(false))
			.separator()
			.submenu(
				"&More",
				Menu::new()
					.item(Action::new("a", "A"))
					.submenu("Deeper", Menu::new().item(Action::new("b", "B"))),
			)
			.item(Submenu::new("Closed", Menu::new().item(Action::new("c", "C"))).enabled(false))
			.submenu("Empty", Menu::new());
		let layout = layout(&menu, &mut Ids::default());
		assert_eq!(outline(&layout.root.children), [
			"label=Sessions enabled=false",
			"label=_Show Window icon-data=[4]",
			"label=Wrap toggle-type=checkmark toggle-state=1",
			"label=Mode toggle-type=radio toggle-state=0",
			"label=Off enabled=false",
			"type=separator",
			"label=_More children-display=submenu [label=A, label=Deeper children-display=submenu \
			 [label=B]]",
			"label=Closed enabled=false children-display=submenu [label=C]",
		]);
		assert_eq!(layout.root.prop(CHILDREN_DISPLAY), Some(&Value::Text(SUBMENU.into())));
	}

	#[test]
	fn roles_without_a_meaning_in_a_tray_menu_go_with_their_separators() {
		let menu = Menu::new()
			.role(Role::About)
			.separator()
			.item(Action::new("show", "Show"))
			.separator()
			.role(Role::Copy)
			.role(Role::Paste)
			.separator()
			.item(RoleItem::new(Role::Close).label("&Close Window"))
			.role(Role::Quit)
			.separator()
			.role(Role::Services);
		let layout = layout(&menu, &mut Ids::default());
		assert_eq!(outline(&layout.root.children), [
			"label=Show",
			"type=separator",
			"label=_Close Window",
			"label=Quit"
		]);
		assert_eq!(layout.chosen(id_of(&layout, "Quit")), Some(&Command::Role(Role::Quit)));
	}

	#[test]
	fn rows_keep_their_ids_while_the_menu_changes() {
		let menu = |wrap: bool, extra: bool| {
			let mut menu = Menu::new();
			if extra {
				menu = menu.item(Action::new("new", "New")).separator();
			}
			menu
				.item(Action::new("wrap", "Wrap").checked(wrap))
				.separator()
				.submenu("More", Menu::new().item(Action::new("deep", "Deep")))
		};
		let mut ids = Ids::default();
		let first = layout(&menu(false, false), &mut ids);
		let again = layout(&menu(false, false), &mut ids);
		assert_eq!(first, again);
		assert_eq!(again.updates(&first), Some(Vec::new()));

		let checked = layout(&menu(true, false), &mut ids);
		let wrap = id_of(&first, "Wrap");
		assert_eq!(id_of(&checked, "Wrap"), wrap);
		assert_eq!(
			checked.updates(&first),
			Some(vec![Update {
				id:      wrap,
				set:     vec![&(TOGGLE_STATE, Value::Number(1))],
				removed: Vec::new(),
			}])
		);

		let grown = layout(&menu(true, true), &mut ids);
		assert_eq!(grown.updates(&checked), None, "a new row is a new layout");
		assert_eq!(id_of(&grown, "Wrap"), wrap);
		assert_eq!(id_of(&grown, "Deep"), id_of(&first, "Deep"));
		let new = id_of(&grown, "New");
		assert!(first.row(new).is_none(), "a new row takes no id a row had");
		let mut all: Vec<i32> = grown.rows().iter().map(|row| row.id).collect();
		all.sort_unstable();
		all.dedup();
		assert_eq!(all.len(), grown.rows().len(), "ids are unique");
	}

	#[test]
	fn a_property_back_at_its_default_is_reported_removed() {
		let menu = |enabled: bool| Menu::new().item(Action::new("go", "Go").enabled(enabled));
		let mut ids = Ids::default();
		let off = layout(&menu(false), &mut ids);
		let on = layout(&menu(true), &mut ids);
		let go = id_of(&on, "Go");
		assert_eq!(
			on.updates(&off),
			Some(vec![Update { id: go, set: Vec::new(), removed: vec![ENABLED] }])
		);
	}

	#[test]
	fn only_rows_the_user_could_choose_are_chosen() {
		let menu = Menu::new()
			.item(Action::new("on", "On"))
			.item(Action::new("off", "Off").enabled(false))
			.header("Title")
			.item(Submenu::new("Closed", Menu::new().item(Action::new("in", "Inner"))).enabled(false))
			.submenu("Open", Menu::new().item(Action::new("deep", "Deep")));
		let layout = layout(&menu, &mut Ids::default());
		assert_eq!(layout.chosen(id_of(&layout, "On")), Some(&Command::Id("on".into())));
		assert_eq!(layout.chosen(id_of(&layout, "Deep")), Some(&Command::Id("deep".into())));
		assert_eq!(layout.chosen(id_of(&layout, "Off")), None);
		assert_eq!(layout.chosen(id_of(&layout, "Inner")), None);
		assert_eq!(layout.chosen(id_of(&layout, "Title")), None);
		assert_eq!(layout.chosen(id_of(&layout, "Open")), None);
		assert_eq!(layout.chosen(0), None);
		assert_eq!(layout.chosen(9999), None);
	}

	#[test]
	fn pixmaps_are_alpha_first_and_not_premultiplied() {
		let half_red = image(1, &[[255, 0, 0, 128]], false);
		let pixmap = pixmap(&half_red, 1, Rgb8::WHITE).unwrap();
		assert_eq!((pixmap.side, &pixmap.argb[..]), (1, &[128, 255, 0, 0][..]));
	}

	#[test]
	fn shrinking_weighs_color_by_alpha() {
		// Opaque red beside transparent green: half as opaque, still red.
		let pair = image(2, &[[255, 0, 0, 255], [0, 255, 0, 0]], false);
		assert_eq!(pixmap(&pair, 1, Rgb8::WHITE).unwrap().argb, [128, 255, 0, 0]);
	}

	#[test]
	fn an_image_that_is_not_square_is_centered() {
		let wide = image(4, &[[0, 0, 255, 255]; 4], false);
		let pixmap = pixmap(&wide, 4, Rgb8::WHITE).unwrap();
		let blue = [255_u8, 0, 0, 255];
		let clear = [0_u8; 4];
		let rows: Vec<&[u8]> = pixmap.argb.chunks(16).collect();
		assert_eq!(rows, [clear.repeat(4), blue.repeat(4), clear.repeat(4), clear.repeat(4)]);
	}

	#[test]
	fn pixmaps_are_never_larger_than_the_image() {
		let mark = image(36, &[[0, 0, 0, 255]; 36 * 36], true);
		let sides: Vec<i32> = pixmaps(&mark, Rgb8::WHITE).iter().map(|p| p.side).collect();
		assert_eq!(sides, [16, 22, 32, 36]);
		let large = image(128, &vec![[0, 0, 0, 255]; 128 * 128], false);
		let sides: Vec<i32> = pixmaps(&large, Rgb8::WHITE)
			.iter()
			.map(|p| p.side)
			.collect();
		assert_eq!(sides, SIDES.map(|side| side as i32));
	}

	#[test]
	fn an_image_with_too_few_pixels_has_no_pixmap() {
		let mut short = image(2, &[[0, 0, 0, 255]; 4], false);
		short.height = 3;
		assert_eq!(pixmap(&short, 16, Rgb8::WHITE), None);
		assert!(pixmaps(&short, Rgb8::WHITE).is_empty());
		assert!(tinted(&short, Rgb8::WHITE).is_none());
	}

	#[test]
	fn template_images_take_the_ink_under_their_alpha() {
		let ink = Rgb8::new(10, 20, 30);
		let mask = image(1, &[[200, 100, 50, 128]], true);
		assert_eq!(pixmap(&mask, 1, ink).unwrap().argb, [128, 10, 20, 30]);
		assert_eq!(tinted(&mask, ink).unwrap()[..], [Rgba8([10, 20, 30, 128])]);
		let plain = image(1, &[[200, 100, 50, 128]], false);
		assert_eq!(pixmap(&plain, 1, ink).unwrap().argb, [128, 200, 100, 50]);
		assert_eq!(tinted(&plain, ink).unwrap()[..], [Rgba8([200, 100, 50, 128])]);
	}
}
