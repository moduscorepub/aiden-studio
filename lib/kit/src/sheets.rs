//! The widgets' stylesheets (`styles/*.css`) and how apps add theirs: the
//! cascade orders sheets as they are added, so a later sheet's rule beats
//! an earlier one's of equal specificity.
//!
//! The sheets style kit's widgets through a theme's tokens (`var(--…)`,
//! [`crate::tokens`], [`crate::ThemePack`]). Each is a constant so an app
//! whose own sheets sit between them can list its whole cascade
//! ([`crate::install_with`]). Content crates own their sheets
//! (`aiden_markdown_view::SHEETS`, `aiden_diagram_view::SHEET`,
//! `aiden_highlight::SHEET`): an app adds them after [`crate::install`].

use aiden_ui::{Sheet, sheet};

/// The widgets' base skins (buttons, keycaps, segmented controls, menus,
/// navigation, badges, status dots) and the accessibility media policy,
/// between a theme's tokens and its skins ([`crate::install`]).
pub const BASE: Sheet = sheet!("../styles/base.css", rail);
/// Trees and the docked tree pane.
pub const TREE: Sheet = sheet!("../styles/tree.css");
/// The preferences page.
pub const PREFS: Sheet = sheet!("../styles/prefs.css");
/// Browser views.
pub const BROWSER: Sheet = sheet!("../styles/browser.css");
/// The data grid.
pub const GRID: Sheet = sheet!("../styles/grid.css");
/// Form controls.
pub const CONTROLS: Sheet = sheet!("../styles/controls.css");
/// Scoped dialogs and forms.
pub const DIALOG: Sheet = sheet!("../styles/dialog.css");
/// Split views.
pub const SPLIT: Sheet = sheet!("../styles/split.css");
/// Caret-anchored completion lists.
pub const COMPLETION: Sheet = sheet!("../styles/completion.css");
/// Tabs, toolbars, breadcrumbs, pagers and status bars.
pub const CHROME_CONTROLS: Sheet = sheet!("../styles/chrome-controls.css");
/// Sortable virtual tables.
pub const TABLE: Sheet = sheet!("../styles/table.css");
/// Meters.
pub const METER: Sheet = sheet!("../styles/meter.css");
/// JSON value trees.
pub const JSON_TREE: Sheet = sheet!("../styles/json-tree.css");
/// Decks of cards stacked in depth.
pub const CARD_STACK: Sheet = sheet!("../styles/card-stack.css");

/// The widget sheets in cascade order, after a theme's skins
/// ([`crate::install`]).
pub const SHEETS: &[Sheet] = &[
	TREE,
	PREFS,
	BROWSER,
	GRID,
	CONTROLS,
	DIALOG,
	SPLIT,
	COMPLETION,
	CHROME_CONTROLS,
	TABLE,
	METER,
	JSON_TREE,
	CARD_STACK,
];

/// Adds `sheets` to `doc` in order, after every sheet so far, kit's
/// longhands registered first ([`crate::Kit`]).
///
/// # Panics
/// In debug builds, if a sheet's live override has parse errors.
pub fn add_sheets(doc: &mut aiden_ui::Document, sheets: &[Sheet]) {
	let _span = tracing::debug_span!("add_sheets", count = sheets.len()).entered();
	<crate::Kit as aiden_ui::Plugin>::register();
	doc.add_styles(sheets);
}

#[cfg(test)]
mod tests {
	use aiden_ui::css::parse_stylesheet;

	use super::{BASE, SHEETS};

	#[test]
	fn every_sheet_parses() {
		<crate::Kit as aiden_ui::Plugin>::register();
		for sheet in SHEETS.iter().chain([&BASE]) {
			let (loaded, errors) = parse_stylesheet(sheet.css, sheet.name);
			assert!(errors.is_empty(), "{}: {errors:?}", sheet.name);
			let mut compiled = sheet.compiled.clone();
			for rule in &mut compiled.rules {
				rule.declarations.bind_extensions();
			}
			for keyframes in &mut compiled.keyframes {
				for frame in &mut keyframes.frames {
					frame.declarations.bind_extensions();
				}
			}
			assert_eq!(compiled, loaded, "{}", sheet.name);
		}
	}
}
