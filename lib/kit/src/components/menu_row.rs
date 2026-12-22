//! A host-skinned menu row renderer for controlled menus.

use aiden_ui::{
	Document, InlineStyle, NodeId, RetainedComponent, Sheet, Tag, css::Property, sheet,
};

use super::{MenuData, MenuTextClasses, menu_row_text};

/// The `menu-row` component sheet (`:host`/`::part`).
pub const MENU_ROW_SHEET: Sheet = sheet!("kit-menu-row.css", "../../styles/menu-row.css");

/// Retained menu row host providing `:host`/`::part()` layout rules.
pub struct MenuRowHost;

impl RetainedComponent for MenuRowHost {
	type Action = std::convert::Infallible;
	type Props<'a> = ();
	type State = ();

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("menu-row", &MENU_ROW_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, (): ()) -> (NodeId, ()) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		(root, ())
	}

	fn patch(_doc: &mut Document, _root: NodeId, _state: &mut (), (): ()) {}
}

/// CSS classes for a controlled menu row and its slots.
pub struct MenuRowClasses<'a> {
	/// Row container.
	pub row:   &'a str,
	/// Leading mark or icon container.
	pub lead:  &'a str,
	/// Checkbox mark.
	pub check: &'a str,
	/// Radio mark.
	pub dot:   &'a str,
	/// Icon beside a mark.
	pub icon:  &'a str,
	/// Text slot classes.
	pub text:  MenuTextClasses<'a>,
	/// Shortcut slot.
	pub keys:  &'a str,
	/// Submenu indicator slot.
	pub more:  &'a str,
}

/// Layout context for a controlled menu row.
pub struct MenuRowOptions {
	/// Whether the level reserves a leading visual column.
	pub lead:        bool,
	/// Whether this row opens a nested menu.
	pub has_submenu: bool,
}

fn element(ui: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let node = ui.create(tag);
	ui.add_class(node, class);
	ui.append(parent, node);
	node
}

/// Creates the common command container; each skin supplies its child slots.
pub(super) fn command_row<C>(
	ui: &mut Document,
	parent: NodeId,
	tag: Tag,
	class: &str,
	item: &MenuData<C>,
	command: Option<&str>,
	content: impl FnOnce(&mut Document, NodeId),
) -> NodeId {
	let row = element(ui, parent, tag, class);
	if let Some(command) = command {
		ui.set_attr(row, "data-act", command.to_owned());
	}
	let role = match (item.checked, item.radio_group.as_deref()) {
		(Some(_), Some(group)) => {
			ui.set_attr(row, "data-radio", group.to_owned());
			"menuitemradio"
		},
		(Some(_), None) if item.radio => "menuitemradio",
		(Some(_), None) => "menuitemcheckbox",
		_ => "menuitem",
	};
	ui.set_attr(row, "role", role);
	if let Some(on) = item.checked {
		ui.toggle_class(row, "on", on);
		ui.set_attr(row, "aria-checked", if on { "true" } else { "false" });
	}
	if !item.enabled {
		ui.add_class(row, "dis");
		ui.set_attr(row, "aria-disabled", "true");
		if let Some(reason) = item.disabled_reason.as_ref().filter(|s| !s.is_empty()) {
			ui.set_attr(row, "title", reason.clone());
		}
	}
	ui.toggle_class(row, "danger", item.danger);
	ui.toggle_class(row, "rich", item.detail.is_some());
	content(ui, row);
	row
}

/// Classes for an inline menu level and its structural rows.
pub struct MenuLevelClasses<'a> {
	/// Menu container.
	pub menu:      &'a str,
	/// Nested menu class.
	pub submenu:   &'a str,
	/// Separator class.
	pub separator: &'a str,
	/// Section heading class.
	pub section:   &'a str,
	/// Command row classes.
	pub row:       MenuRowClasses<'a>,
}

/// Opens a row's submenu, closing its siblings' submenus.
pub fn menu_show_submenu(ui: &mut Document, row: NodeId) {
	let Some(parent) = ui.parent(row) else {
		return;
	};
	for sibling in ui.children(parent).to_vec() {
		if ui.has_class(sibling, "sub") {
			let open = sibling == row;
			ui.toggle_class(sibling, "open", open);
			ui.set_attr(sibling, "aria-expanded", if open { "true" } else { "false" });
		}
	}
}

/// Draws nested controlled menu levels and returns their command rows.
///
/// The host owns selection, event mapping and popup visibility.
pub fn menu_inline_levels(
	ui: &mut Document,
	parent: NodeId,
	items: &[MenuData<String>],
	active: Option<&str>,
	classes: &MenuLevelClasses<'_>,
	icon: &impl Fn(&mut Document, NodeId, &str) -> bool,
) -> (NodeId, Vec<NodeId>) {
	fn holds(item: &MenuData<String>, active: &str) -> bool {
		item.command.as_deref() == Some(active)
			|| item.submenu.iter().any(|child| holds(child, active))
	}
	fn level(
		ui: &mut Document,
		parent: NodeId,
		items: &[MenuData<String>],
		active: Option<&str>,
		classes: &MenuLevelClasses<'_>,
		icon: &impl Fn(&mut Document, NodeId, &str) -> bool,
		nested: bool,
		rows: &mut Vec<NodeId>,
	) -> NodeId {
		let pop = element(ui, parent, Tag::Div, classes.menu);
		ui.set_attr(pop, "role", "menu");
		if nested {
			ui.add_class(pop, classes.submenu);
		}
		let lead = items.iter().any(|item| {
			item.kind == super::MenuDataKind::Item && (item.icon.is_some() || item.checked.is_some())
		});
		ui.toggle_class(pop, "marks", lead);
		for item in items {
			match item.kind {
				super::MenuDataKind::Separator => {
					let sep = element(ui, pop, Tag::Div, classes.separator);
					ui.set_attr(sep, "role", "separator");
				},
				super::MenuDataKind::Section => {
					let head = element(ui, pop, Tag::Div, classes.section);
					ui.set_attr(head, "role", "presentation");
					ui.append_text(head, &item.label);
				},
				super::MenuDataKind::Item => {
					let row = menu_inline_row(
						ui,
						pop,
						item,
						item.command.as_deref().unwrap_or(""),
						MenuRowOptions { lead, has_submenu: !item.submenu.is_empty() },
						&classes.row,
						icon,
					);
					ui.set_attr(row, "data-menu-label", item.label.clone());
					let on_path = active.is_some_and(|a| holds(item, a));
					ui.toggle_class(row, "active", on_path);
					if !item.submenu.is_empty() {
						ui.add_class(row, "sub");
						ui.set_attr(row, "aria-haspopup", "menu");
						ui.set_attr(row, "aria-expanded", if on_path { "true" } else { "false" });
						ui.toggle_class(row, "open", on_path);
						level(ui, row, &item.submenu, active, classes, icon, true, rows);
					}
					rows.push(row);
				},
			}
		}
		pop
	}
	let mut rows = Vec::new();
	let pop = level(ui, parent, items, active, classes, icon, false, &mut rows);
	(pop, rows)
}

/// Fits a visible inline popup inside `bounds` (viewport px: the viewport,
/// or the part of it a clipping card leaves) after layout, below `anchor`
/// or above it when there is more room there.
///
/// The popup remains inside `anchor`; positioning is expressed in the
/// anchor's local coordinates, including its zoom.
pub fn menu_place_inline(
	ui: &mut Document,
	anchor: NodeId,
	pop: NodeId,
	end: bool,
	bounds: aiden_ui::gfx::Rect,
) {
	let anchor_rect = ui.rect_now(anchor).raw();
	let size = ui.box_size(pop);
	if size.w <= 0.0 || size.h <= 0.0 {
		return;
	}
	let zoom = ui.current_zoom(pop);
	let zoom = if zoom > 0.0 { zoom } else { 1.0 };
	let mut target = anchor_rect;
	if end {
		target.x = anchor_rect.right() - size.w;
	}
	let natural = size.h - ui.client_size(pop).h + ui.scroll_size(pop).h;
	let at = aiden_ui::placement::place(
		target,
		[size.w, natural].into(),
		bounds,
		4.0 * zoom,
		8.0,
		aiden_ui::placement::Side::Below,
	);
	let has_submenus = ui.children(pop).iter().any(|&row| ui.has_class(row, "sub"));
	let scroll = !has_submenus && natural > at.max_h;
	let at = if has_submenus && natural > at.max_h {
		aiden_ui::placement::place_fixed(
			target,
			[size.w, natural].into(),
			bounds,
			4.0 * zoom,
			8.0,
			aiden_ui::placement::Side::Below,
			aiden_ui::placement::Overflow::Prefer,
		)
	} else {
		at
	};
	let aiden_ui::gfx::Vec2 { x: left, y: top } = at.local(anchor_rect, zoom);
	ui.add_class(pop, "menu-placed");
	ui.toggle_class(pop, "menu-placed-scroll", scroll);
	let mut style = InlineStyle::new()
		.with(Property::Left, left)
		.with(Property::Top, top);
	if scroll {
		style = style.with(Property::MaxHeight, at.max_h / zoom);
	}
	ui.set_style(pop, style);
}

/// Draws one controlled command row. `icon` fills a named visual slot.
///
/// Hosts retain ownership of interaction, marks and submenu visibility.
pub fn menu_inline_row<C>(
	ui: &mut Document,
	parent: NodeId,
	item: &MenuData<C>,
	command: &str,
	options: MenuRowOptions,
	classes: &MenuRowClasses<'_>,
	icon: &impl Fn(&mut Document, NodeId, &str) -> bool,
) -> NodeId {
	let row = command_row(ui, parent, Tag::Div, classes.row, item, Some(command), |ui, row| {
		if options.lead || item.detail.is_some() {
			let slot = element(ui, row, Tag::Span, classes.lead);
			ui.set_attr(slot, "part", "lead");
			ui.set_attr(slot, "aria-hidden", "true");
			let has_icon = item.icon.is_some();
			if item.checked.is_some() && (!has_icon || item.detail.is_none()) {
				let mark = element(
					ui,
					slot,
					Tag::I,
					if item.radio || item.radio_group.is_some() {
						classes.dot
					} else {
						classes.check
					},
				);
				if !item.radio && item.radio_group.is_none() {
					icon(ui, mark, "check");
				}
				if let Some(name) = &item.icon {
					ui.add_class(row, "iconed");
					let visual = element(ui, slot, Tag::Span, classes.icon);
					icon(ui, visual, name);
				}
			} else if let Some(name) = &item.icon {
				icon(ui, slot, name);
			}
		}
		menu_row_text(ui, row, &item.label, item.detail.as_deref(), &classes.text);
		if let Some(keys) = item.keys.as_ref().filter(|keys| !keys.is_empty()) {
			let slot = element(ui, row, Tag::Span, classes.keys);
			ui.set_attr(slot, "part", "keys");
			ui.set_attr(slot, "aria-hidden", "true");
			ui.append_text(slot, keys);
		}
		if options.has_submenu {
			let slot = element(ui, row, Tag::Span, classes.more);
			ui.set_attr(slot, "part", "more");
			ui.set_attr(slot, "aria-hidden", "true");
			icon(ui, slot, "chev-r");
		}
	});
	ui.attach_component::<MenuRowHost>(row, ());
	row
}
