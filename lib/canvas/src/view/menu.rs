//! The object menu as data: hosts render [`menu_items`] with their own menu
//! system (native popups, kit popovers) and hand the chosen
//! [`MenuCommand`] back to [`super::CanvasView::menu_command`].

use aiden_i18n::tr;
use aiden_kit::MenuData;

use super::ImageFormat;
use crate::editor::{Command, MenuFacts};

/// What an object menu item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuCommand {
	/// Cut the selection to the pasteboard.
	Cut,
	/// Copy the selection to the pasteboard.
	Copy,
	/// Paste the pasteboard at the menu's point (the host reads it).
	Paste,
	/// Run an editor command.
	Run(Command),
	/// Put the selection (else every shape) on the pasteboard as a picture.
	CopyAs(ImageFormat),
	/// Save the selection (else every shape) as a picture file.
	ExportAs(ImageFormat),
}

impl MenuCommand {
	/// A stable id for native menu actions: `cut`, `copy`, `paste`,
	/// `copy_as_svg`, `copy_as_png`, `export_as_svg`, `export_as_png` or the
	/// command's [`Command::id`].
	#[must_use]
	pub const fn id(self) -> &'static str {
		match self {
			Self::Cut => "cut",
			Self::Copy => "copy",
			Self::Paste => "paste",
			Self::CopyAs(ImageFormat::Svg) => "copy_as_svg",
			Self::CopyAs(ImageFormat::Png) => "copy_as_png",
			Self::ExportAs(ImageFormat::Svg) => "export_as_svg",
			Self::ExportAs(ImageFormat::Png) => "export_as_png",
			Self::Run(command) => command.id(),
		}
	}

	/// The command [`MenuCommand::id`] names.
	#[must_use]
	pub fn from_id(id: &str) -> Option<Self> {
		match id {
			"cut" => Some(Self::Cut),
			"copy" => Some(Self::Copy),
			"paste" => Some(Self::Paste),
			"copy_as_svg" => Some(Self::CopyAs(ImageFormat::Svg)),
			"copy_as_png" => Some(Self::CopyAs(ImageFormat::Png)),
			"export_as_svg" => Some(Self::ExportAs(ImageFormat::Svg)),
			"export_as_png" => Some(Self::ExportAs(ImageFormat::Png)),
			_ => Command::from_id(id).map(Self::Run),
		}
	}
}

/// An item running `command`.
fn item(command: MenuCommand, label: impl Into<String>, enabled: bool) -> MenuData<MenuCommand> {
	let keys = match command {
		MenuCommand::Cut => Some(accel('X')),
		MenuCommand::Copy => Some(accel('C')),
		MenuCommand::Paste => Some(accel('V')),
		MenuCommand::CopyAs(ImageFormat::Png) => Some(shift_accel('C')),
		MenuCommand::CopyAs(ImageFormat::Svg) | MenuCommand::ExportAs(_) => None,
		MenuCommand::Run(c) => c.hint(),
	};
	MenuData::new(command, label).keys(keys).enabled(enabled)
}

/// An item running editor command `command`.
fn run(command: Command, label: impl Into<String>, enabled: bool) -> MenuData<MenuCommand> {
	item(MenuCommand::Run(command), label, enabled)
}

/// A submenu over nonempty groups, absent if there are no rows.
fn submenu(
	label: impl Into<String>,
	groups: Vec<Vec<MenuData<MenuCommand>>>,
) -> Option<MenuData<MenuCommand>> {
	let rows = join(groups);
	(!rows.is_empty()).then(|| MenuData::submenu(label, rows))
}

/// `groups` as one list, empty groups dropped and a separator before each
/// group after the first.
fn join(groups: Vec<Vec<MenuData<MenuCommand>>>) -> Vec<MenuData<MenuCommand>> {
	let mut out = Vec::new();
	for mut group in groups.into_iter().filter(|g| !g.is_empty()) {
		group[0].separator = !out.is_empty();
		out.append(&mut group);
	}
	out
}

/// `entries` when `on`, else none (tldraw hides what does not apply).
fn when(on: bool, entries: Vec<MenuData<MenuCommand>>) -> Vec<MenuData<MenuCommand>> {
	if on { entries } else { Vec::new() }
}

/// `⌘K` on Apple platforms, `Ctrl+K` elsewhere.
fn accel(key: char) -> String {
	if cfg!(any(target_os = "macos", target_os = "ios")) {
		format!("⌘{key}")
	} else {
		tr!("shortcut.control_key", control = tr!("shortcut.control"), key = key.to_string())
	}
}

/// `⇧⌘K` on Apple platforms, `Ctrl+Shift+K` elsewhere.
fn shift_accel(key: char) -> String {
	if cfg!(any(target_os = "macos", target_os = "ios")) {
		format!("⇧⌘{key}")
	} else {
		tr!(
			"shortcut.control_shift_key",
			control = tr!("shortcut.control"),
			shift = tr!("shortcut.shift"),
			key = key.to_string(),
		)
	}
}

/// The object menu for `facts`, grouped as tldraw groups it, with the
/// clipboard first as Mac context menus put it.
///
/// Clipboard (cut, copy, paste, duplicate, delete) · style clipboard ·
/// Crop and Reset Crop (a lone image, cropped for the reset) with the
/// Arrange ▸ (align, distribute, stretch, flip, pack and stack) and
/// Reorder ▸ submenus with group/ungroup · lock and unlock all · Copy As ▸
/// and Export As ▸ (SVG, PNG: the selection, else the whole canvas, offered
/// while the canvas holds a shape) · select all. What does not apply is
/// left out rather than greyed (a submenu with
/// nothing in it goes too), except the clipboard and style rows, whose
/// state says what a press would do. Paste is always offered: only the
/// host knows what the pasteboard holds.
#[must_use]
pub fn menu_items(facts: &MenuFacts) -> Vec<MenuData<MenuCommand>> {
	let sel = facts.selected;
	// Locked shapes stay put: nothing to arrange or reorder.
	let free = sel && !facts.locked;
	let several = free && facts.several;
	let arrange = submenu(tr!("menu.arrange"), vec![
		when(several, vec![
			run(Command::AlignLeft, tr!("menu.align_left"), true),
			run(Command::AlignCenter, tr!("menu.align_center"), true),
			run(Command::AlignRight, tr!("menu.align_right"), true),
			run(Command::AlignTop, tr!("menu.align_top"), true).after_separator(),
			run(Command::AlignMiddle, tr!("menu.align_middle"), true),
			run(Command::AlignBottom, tr!("menu.align_bottom"), true),
		]),
		when(several && facts.many, vec![
			run(Command::DistributeH, tr!("menu.distribute_horizontally"), true),
			run(Command::DistributeV, tr!("menu.distribute_vertically"), true),
		]),
		when(several, vec![
			run(Command::StretchH, tr!("menu.stretch_horizontally"), true),
			run(Command::StretchV, tr!("menu.stretch_vertically"), true),
		]),
		when(free, vec![
			run(Command::FlipH, tr!("menu.flip_horizontal"), true),
			run(Command::FlipV, tr!("menu.flip_vertical"), true),
		]),
		when(several, vec![
			run(Command::Pack, tr!("menu.pack"), true),
			run(Command::StackH, tr!("menu.stack_horizontally"), true),
			run(Command::StackV, tr!("menu.stack_vertically"), true),
		]),
	]);
	let reorder = submenu(tr!("menu.reorder"), vec![when(free, vec![
		run(Command::BringToFront, tr!("menu.bring_to_front"), true),
		run(Command::BringForward, tr!("menu.bring_forward"), true),
		run(Command::SendBackward, tr!("menu.send_backward"), true),
		run(Command::SendToBack, tr!("menu.send_to_back"), true),
	])]);
	let mut modify = when(facts.image, vec![run(Command::Crop, tr!("menu.crop"), true)]);
	if facts.cropped {
		modify.push(run(Command::ResetCrop, tr!("menu.reset_crop"), true));
	}
	modify.extend(arrange.into_iter().chain(reorder));
	if several {
		modify.push(run(Command::Group, tr!("menu.group"), true));
	}
	if free && facts.group {
		modify.push(run(Command::Ungroup, tr!("menu.ungroup"), true));
	}
	let lock_label = if facts.locked {
		tr!("menu.unlock")
	} else {
		tr!("menu.lock")
	};
	let mut lock = when(sel, vec![run(Command::ToggleLock, lock_label, true)]);
	if facts.unlockable {
		lock.push(run(Command::UnlockAll, tr!("menu.unlock_all"), true));
	}
	let picture = |command: fn(ImageFormat) -> MenuCommand, svg, png| {
		vec![item(command(ImageFormat::Svg), svg, true), item(command(ImageFormat::Png), png, true)]
	};
	let conversions = when(
		facts.shapes,
		submenu(tr!("menu.copy_as"), vec![picture(
			MenuCommand::CopyAs,
			tr!("menu.svg"),
			tr!("menu.png"),
		)])
		.into_iter()
		.chain(submenu(tr!("menu.export_as"), vec![picture(
			MenuCommand::ExportAs,
			tr!("menu.svg_alt"),
			tr!("menu.png_alt"),
		)]))
		.collect(),
	);
	join(vec![
		vec![
			item(MenuCommand::Cut, tr!("menu.cut"), sel),
			item(MenuCommand::Copy, tr!("menu.copy"), sel),
			item(MenuCommand::Paste, tr!("menu.paste"), true),
		]
		.into_iter()
		.chain(when(sel, vec![
			run(Command::Duplicate, tr!("menu.duplicate"), true),
			run(Command::Delete, tr!("menu.delete"), true),
		]))
		.collect(),
		when(sel, vec![
			run(Command::CopyStyle, tr!("menu.copy_style"), true),
			run(Command::PasteStyle, tr!("menu.paste_style"), facts.style),
		]),
		modify,
		lock,
		conversions,
		vec![run(Command::SelectAll, tr!("menu.select_all"), true)],
	])
}

#[cfg(test)]
mod tests {
	use super::*;

	fn find<'a>(items: &'a [MenuData<MenuCommand>], label: &str) -> &'a MenuData<MenuCommand> {
		items
			.iter()
			.chain(items.iter().flat_map(|e| &e.submenu))
			.find(|e| e.label == label)
			.unwrap_or_else(|| panic!("no {label}"))
	}

	/// The labels shown at the top level, with `|` for each separator.
	fn rows(items: &[MenuData<MenuCommand>]) -> String {
		let mut out = String::new();
		for e in items {
			if e.separator {
				out.push_str("| ");
			}
			out.push_str(&e.label);
			out.push(' ');
		}
		out.trim_end().to_owned()
	}

	fn has(items: &[MenuData<MenuCommand>], label: &str) -> bool {
		items
			.iter()
			.chain(items.iter().flat_map(|e| &e.submenu))
			.any(|e| e.label == label)
	}

	#[test]
	fn nothing_selected_offers_paste_select_all_and_unlock_all() {
		let items = menu_items(&MenuFacts::default());
		assert_eq!(rows(&items), "Cut Copy Paste | Select All");
		assert!(!find(&items, "Cut").enabled && find(&items, "Paste").enabled);
		let locked = menu_items(&MenuFacts { unlockable: true, ..MenuFacts::default() });
		assert_eq!(rows(&locked), "Cut Copy Paste | Unlock All | Select All");
	}

	#[test]
	fn arrangement_shows_only_what_the_selection_allows() {
		let one = MenuFacts { selected: true, ..MenuFacts::default() };
		let items = menu_items(&one);
		assert_eq!(
			rows(&items),
			"Cut Copy Paste Duplicate Delete | Copy Style Paste Style | Arrange Reorder | Lock | \
			 Select All"
		);
		assert_eq!(rows(&find(&items, "Arrange").submenu), "Flip Horizontal Flip Vertical");
		assert!(!find(&items, "Paste Style").enabled, "nothing copied yet");
		let two = MenuFacts { selected: true, several: true, style: true, ..MenuFacts::default() };
		let items = menu_items(&two);
		assert!(find(&items, "Group").enabled && find(&items, "Paste Style").enabled);
		assert_eq!(
			rows(&find(&items, "Arrange").submenu),
			"Align Left Align Center Align Right | Align Top Align Middle Align Bottom | Stretch \
			 Horizontally Stretch Vertically | Flip Horizontal Flip Vertical | Pack Stack \
			 Horizontally Stack Vertically"
		);
		let three = MenuFacts { many: true, ..two };
		assert!(has(&menu_items(&three), "Distribute Vertically"), "three can be distributed");
	}

	#[test]
	fn locked_selections_offer_unlock_but_nothing_to_arrange() {
		let facts = MenuFacts { selected: true, locked: true, group: true, ..MenuFacts::default() };
		let items = menu_items(&facts);
		let lock = find(&items, "Unlock");
		assert_eq!(lock.command, Some(MenuCommand::Run(Command::ToggleLock)));
		assert!(!has(&items, "Arrange") && !has(&items, "Reorder") && !has(&items, "Ungroup"));
		let grouped = MenuFacts { locked: false, ..facts };
		assert!(find(&menu_items(&grouped), "Ungroup").enabled);
	}

	#[test]
	fn copy_and_export_as_offer_svg_and_png_with_or_without_a_selection() {
		let whole = menu_items(&MenuFacts { shapes: true, ..MenuFacts::default() });
		assert_eq!(rows(&whole), "Cut Copy Paste | Copy As Export As | Select All");
		assert_eq!(rows(&find(&whole, "Copy As").submenu), "SVG PNG");
		assert_eq!(rows(&find(&whole, "Export As").submenu), "SVG… PNG…");
		let png = find(&whole, "PNG");
		assert_eq!(png.command, Some(MenuCommand::CopyAs(ImageFormat::Png)));
		assert!(
			png.keys
				.as_deref()
				.is_some_and(|k| k.ends_with('C') && k != accel('C'))
		);
		let svg = find(&whole, "SVG…");
		assert_eq!(svg.command, Some(MenuCommand::ExportAs(ImageFormat::Svg)));
		let one = menu_items(&MenuFacts { selected: true, shapes: true, ..MenuFacts::default() });
		assert_eq!(
			rows(&one),
			"Cut Copy Paste Duplicate Delete | Copy Style Paste Style | Arrange Reorder | Lock | \
			 Copy As Export As | Select All"
		);
		assert!(!has(&menu_items(&MenuFacts::default()), "Copy As"), "an empty canvas has none");
	}

	#[test]
	fn an_image_offers_crop_and_a_cropped_one_its_reset_with_the_arrangement() {
		let image = MenuFacts { selected: true, image: true, ..MenuFacts::default() };
		let items = menu_items(&image);
		assert_eq!(
			rows(&items),
			"Cut Copy Paste Duplicate Delete | Copy Style Paste Style | Crop Arrange Reorder | Lock \
			 | Select All"
		);
		assert!(!has(&items, "Reset Crop"), "nothing to reset");
		let cropped = menu_items(&MenuFacts { cropped: true, ..image });
		let reset = find(&cropped, "Reset Crop");
		assert_eq!(reset.command, Some(MenuCommand::Run(Command::ResetCrop)));
	}

	#[test]
	fn ids_round_trip_and_clipboard_items_show_keys() {
		let facts = MenuFacts { selected: true, shapes: true, ..MenuFacts::default() };
		let items = menu_items(&facts);
		for entry in items.iter().chain(items.iter().flat_map(|e| &e.submenu)) {
			if let Some(command) = entry.command {
				assert_eq!(MenuCommand::from_id(command.id()), Some(command), "{}", entry.label);
			}
		}
		assert!(
			find(&items, "Copy")
				.keys
				.as_deref()
				.is_some_and(|k| k.ends_with('C'))
		);
		assert_eq!(MenuCommand::from_id("nonsense"), None);
	}
}
