//! [`PageMenu`]: the context menu a web page asks for
//! ([`WebViewEvent::ContextMenu`](aiden_platform::WebViewEvent::ContextMenu))
//! where its engine shows none (Linux's engines, ABKit's on macOS and
//! Windows): the window shows it like its document's own
//! ([`Extension::menu`](aiden_window::Extension::menu)), with the rows
//! WebKit's would have for
//! what is under the pointer (a link, an image, a text field, a selection,
//! else the page's history), and carries the chosen row out on the page
//! ([`PageAction`]). Every row is an action, not a role, so the chosen one
//! comes back to the page on every host rather than going to whatever has
//! the keyboard.

use aiden_platform::{
	Action, EditCommand, Menu, WebContextMenu, WebNav, WebViewId, menu::Command,
};

/// Open Link.
const OPEN_LINK: &str = "page.open-link";
/// Open Link in New Window.
const OPEN_LINK_WINDOW: &str = "page.open-link-window";
/// Copy Link.
const COPY_LINK: &str = "page.copy-link";
/// Open Image in New Window.
const OPEN_IMAGE_WINDOW: &str = "page.open-image-window";
/// Copy Image Address.
const COPY_IMAGE: &str = "page.copy-image";
/// Back.
const BACK: &str = "page.back";
/// Forward.
const FORWARD: &str = "page.forward";
/// Reload.
const RELOAD: &str = "page.reload";
/// Inspect Element.
const INSPECT: &str = "page.inspect";
/// The Edit rows: their ids, message keys and commands.
const EDITS: [(&str, &str, EditCommand); 6] = [
	("page.undo", "menu.undo", EditCommand::Undo),
	("page.redo", "menu.redo", EditCommand::Redo),
	("page.cut", "menu.cut", EditCommand::Cut),
	("page.copy", "menu.copy", EditCommand::Copy),
	("page.paste", "menu.paste", EditCommand::Paste),
	("page.select-all", "menu.select_all", EditCommand::SelectAll),
];

/// The Edit row of `command`.
fn edit(command: EditCommand) -> Action {
	let (id, key, _) = EDITS
		.into_iter()
		.find(|&(.., of)| of == command)
		.expect("every Edit row is listed");
	Action::new(id, aiden_i18n::tr!(key))
}

/// A page's context menu: the view that asked and what is under the
/// pointer.
#[derive(Debug)]
pub struct PageMenu {
	/// The page's web view.
	pub view: WebViewId,
	/// What it asked for the menu about.
	pub what: WebContextMenu,
}

/// What a chosen row of a [`PageMenu`] does to its page.
#[derive(Debug, PartialEq, Eq)]
pub enum PageAction {
	/// An Edit command, as its key would.
	Edit(EditCommand),
	/// Back, Forward or Reload.
	Go(WebNav),
	/// Load this address in the page.
	Load(String),
	/// Open this address as the page's new window would.
	NewWindow(String),
	/// Put this address on the clipboard.
	Copy(String),
	/// Open the page's Web Inspector.
	Inspect,
}

impl PageMenu {
	/// The rows: the link's and the image's, then the field's editing (or
	/// Copy for a selection), else the history's; Inspect Element last.
	pub fn menu(&self) -> Menu {
		let what = &self.what;
		let mut menu = Menu::new();
		if what.link.is_some() {
			menu = menu
				.item(Action::new(OPEN_LINK, aiden_i18n::tr!("menu.open_link")))
				.item(Action::new(OPEN_LINK_WINDOW, aiden_i18n::tr!("menu.open_link_window")))
				.item(Action::new(COPY_LINK, aiden_i18n::tr!("menu.copy_link")))
				.separator();
		}
		if what.image.is_some() {
			menu = menu
				.item(Action::new(OPEN_IMAGE_WINDOW, aiden_i18n::tr!("menu.open_image_window")))
				.item(Action::new(COPY_IMAGE, aiden_i18n::tr!("menu.copy_image")))
				.separator();
		}
		if what.editable {
			menu = menu
				.item(edit(EditCommand::Undo))
				.item(edit(EditCommand::Redo))
				.separator();
			if what.selection {
				menu = menu
					.item(edit(EditCommand::Cut))
					.item(edit(EditCommand::Copy));
			}
			menu = menu
				.item(edit(EditCommand::Paste))
				.separator()
				.item(edit(EditCommand::SelectAll))
				.separator();
		} else if what.selection {
			menu = menu.item(edit(EditCommand::Copy)).separator();
		} else if what.link.is_none() && what.image.is_none() {
			menu = menu
				.item(Action::new(BACK, aiden_i18n::tr!("menu.back")).enabled(what.back))
				.item(Action::new(FORWARD, aiden_i18n::tr!("menu.forward")).enabled(what.forward))
				.item(Action::new(RELOAD, aiden_i18n::tr!("menu.reload")))
				.separator();
		}
		menu.item(Action::new(INSPECT, aiden_i18n::tr!("menu.inspect")))
	}

	/// What row `chosen` of [`Self::menu`] does.
	pub fn action(&self, chosen: &Command) -> Option<PageAction> {
		let what = &self.what;
		let Command::Id(id) = chosen else {
			return None;
		};
		let id = id.as_str();
		if let Some((.., command)) = EDITS.into_iter().find(|&(of, ..)| of == id) {
			return Some(PageAction::Edit(command));
		}
		let link = || what.link.clone();
		let image = || what.image.clone();
		match id {
			OPEN_LINK => link().map(PageAction::Load),
			OPEN_LINK_WINDOW => link().map(PageAction::NewWindow),
			COPY_LINK => link().map(PageAction::Copy),
			OPEN_IMAGE_WINDOW => image().map(PageAction::NewWindow),
			COPY_IMAGE => image().map(PageAction::Copy),
			BACK => Some(PageAction::Go(WebNav::Back)),
			FORWARD => Some(PageAction::Go(WebNav::Forward)),
			RELOAD => Some(PageAction::Go(WebNav::Reload)),
			INSPECT => Some(PageAction::Inspect),
			_ => None,
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_platform::MenuItem;

	use super::*;

	/// The menu's rows as labels, separators as `-`.
	fn rows(what: WebContextMenu) -> Vec<String> {
		let menu = PageMenu { view: WebViewId(1), what }.menu();
		menu
			.items
			.iter()
			.map(|item| match item {
				MenuItem::Action(action) => action.label.clone(),
				MenuItem::Separator => String::from("-"),
				other => format!("{other:?}"),
			})
			.collect()
	}

	#[test]
	fn a_page_offers_its_history_and_the_inspector() {
		assert_eq!(rows(WebContextMenu::default()), [
			"Back",
			"Forward",
			"Reload",
			"-",
			"Inspect Element"
		]);
	}

	#[test]
	fn a_text_field_offers_editing_with_cut_and_copy_only_for_a_selection() {
		let field = WebContextMenu { editable: true, ..WebContextMenu::default() };
		assert_eq!(rows(field.clone()), [
			"Undo",
			"Redo",
			"-",
			"Paste",
			"-",
			"Select All",
			"-",
			"Inspect Element"
		]);
		let selected = WebContextMenu { selection: true, ..field };
		assert!(rows(selected).iter().any(|row| row == "Cut"));
	}

	#[test]
	fn a_link_opens_copies_and_opens_beside() {
		let url = String::from("https://example.com/");
		let menu = PageMenu {
			view: WebViewId(1),
			what: WebContextMenu { link: Some(url.clone()), ..WebContextMenu::default() },
		};
		let id = |id: &str| Command::Id(String::from(id));
		assert_eq!(menu.action(&id(OPEN_LINK)), Some(PageAction::Load(url.clone())));
		assert_eq!(menu.action(&id(OPEN_LINK_WINDOW)), Some(PageAction::NewWindow(url.clone())));
		assert_eq!(menu.action(&id(COPY_LINK)), Some(PageAction::Copy(url)));
		assert_eq!(menu.action(&id(COPY_IMAGE)), None, "no image there");
		assert_eq!(menu.action(&id("page.paste")), Some(PageAction::Edit(EditCommand::Paste)));
	}
}
