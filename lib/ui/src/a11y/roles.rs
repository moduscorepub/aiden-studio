//! Roles: HTML-AAM tag mappings, WAI-ARIA 1.2 `role` tokens and the role
//! properties the builder consults (name from content, presentational
//! children, clickability).

use accesskit::Role;

use super::Names;
use crate::{Atom, AttrValue, Node, Tag};

/// A recognized `role` attribute token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Explicit {
	/// A concrete role.
	Role(Role),
	/// `presentation` / `none`: the element itself is not exposed (its
	/// content is), unless it is focusable.
	Presentation,
}

/// The first recognized token of a `role` attribute (ARIA's fallback list).
pub(super) fn explicit(value: &str) -> Option<Explicit> {
	value.split_ascii_whitespace().find_map(token)
}

/// One `role` token.
fn token(token: &str) -> Option<Explicit> {
	let role = match token {
		"presentation" | "none" => return Some(Explicit::Presentation),
		"alert" => Role::Alert,
		"alertdialog" => Role::AlertDialog,
		"application" => Role::Application,
		"article" => Role::Article,
		"banner" => Role::Banner,
		"blockquote" => Role::Blockquote,
		"button" => Role::Button,
		"caption" => Role::Caption,
		"cell" => Role::Cell,
		"checkbox" => Role::CheckBox,
		"code" => Role::Code,
		"columnheader" => Role::ColumnHeader,
		"combobox" => Role::ComboBox,
		"complementary" => Role::Complementary,
		"contentinfo" => Role::ContentInfo,
		"definition" => Role::Definition,
		"deletion" => Role::ContentDeletion,
		"dialog" => Role::Dialog,
		"document" => Role::Document,
		"emphasis" => Role::Emphasis,
		"feed" => Role::Feed,
		"figure" => Role::Figure,
		"form" => Role::Form,
		"generic" => Role::GenericContainer,
		"grid" => Role::Grid,
		"gridcell" => Role::GridCell,
		"group" => Role::Group,
		"heading" => Role::Heading,
		"img" | "image" => Role::Image,
		"insertion" => Role::ContentInsertion,
		"link" => Role::Link,
		"list" => Role::List,
		"listbox" => Role::ListBox,
		"listitem" => Role::ListItem,
		"log" => Role::Log,
		"main" => Role::Main,
		"mark" => Role::Mark,
		"marquee" => Role::Marquee,
		"math" => Role::Math,
		"menu" => Role::Menu,
		"menubar" => Role::MenuBar,
		"menuitem" => Role::MenuItem,
		"menuitemcheckbox" => Role::MenuItemCheckBox,
		"menuitemradio" => Role::MenuItemRadio,
		"meter" => Role::Meter,
		"navigation" => Role::Navigation,
		"note" => Role::Note,
		"option" => Role::ListBoxOption,
		"paragraph" => Role::Paragraph,
		"progressbar" => Role::ProgressIndicator,
		"radio" => Role::RadioButton,
		"radiogroup" => Role::RadioGroup,
		"region" => Role::Region,
		"row" => Role::Row,
		"rowgroup" => Role::RowGroup,
		"rowheader" => Role::RowHeader,
		"scrollbar" => Role::ScrollBar,
		"search" => Role::Search,
		"searchbox" => Role::SearchInput,
		"separator" => Role::Splitter,
		"slider" => Role::Slider,
		"spinbutton" => Role::SpinButton,
		"status" => Role::Status,
		"strong" => Role::Strong,
		"switch" => Role::Switch,
		"tab" => Role::Tab,
		"table" => Role::Table,
		"tablist" => Role::TabList,
		"tabpanel" => Role::TabPanel,
		"term" => Role::Term,
		"textbox" => Role::TextInput,
		"timer" => Role::Timer,
		"toolbar" => Role::Toolbar,
		"tooltip" => Role::Tooltip,
		"tree" => Role::Tree,
		"treegrid" => Role::TreeGrid,
		"treeitem" => Role::TreeItem,
		_ => return None,
	};
	Some(Explicit::Role(role))
}

/// The implicit role of `tag` (HTML-AAM), `None` when the element is not
/// exposed itself (`img alt=""`, an unnamed `svg`). `sectioned`: inside
/// `article`, `aside`, `main`, `nav` or `section` (where `header` / `footer`
/// are not landmarks). `named`: has an author name (`aria-label`,
/// `aria-labelledby`, `title`), which makes `section` a region and an `svg`
/// an image.
pub(super) fn native(
	n: &Node,
	tag: Tag,
	names: &Names,
	sectioned: bool,
	named: bool,
) -> Option<Role> {
	let role = match tag {
		Tag::A if n.attr(names.href).is_some() => Role::Link,
		Tag::Button => Role::Button,
		Tag::Input => input_role(n, names.type_),
		Tag::Textarea => Role::MultilineTextInput,
		Tag::H1 | Tag::H2 | Tag::H3 | Tag::H4 => Role::Heading,
		Tag::P => Role::Paragraph,
		Tag::Ul | Tag::Ol => Role::List,
		Tag::Li => Role::ListItem,
		Tag::Dl => Role::DescriptionList,
		Tag::Dt => Role::Term,
		Tag::Dd => Role::Definition,
		Tag::Table => Role::Table,
		Tag::Thead | Tag::Tbody => Role::RowGroup,
		Tag::Tr => Role::Row,
		Tag::Th => match n.attr(names.scope).and_then(AttrValue::text).as_deref() {
			Some("row" | "rowgroup") => Role::RowHeader,
			_ => Role::ColumnHeader,
		},
		Tag::Td => Role::Cell,
		Tag::Nav => Role::Navigation,
		Tag::Main => Role::Main,
		Tag::Aside => Role::Complementary,
		Tag::Header if sectioned => Role::SectionHeader,
		Tag::Header => Role::Banner,
		Tag::Footer if sectioned => Role::SectionFooter,
		Tag::Footer => Role::ContentInfo,
		Tag::Section if named => Role::Region,
		Tag::Article => Role::Article,
		Tag::Figure => Role::Figure,
		Tag::Blockquote => Role::Blockquote,
		Tag::Hr => Role::Splitter,
		Tag::Code => Role::Code,
		Tag::Mark => Role::Mark,
		Tag::Del => Role::ContentDeletion,
		Tag::Img => match n.attr(names.alt).and_then(AttrValue::text) {
			// `alt=""` marks a decorative image.
			Some(alt) if alt.trim().is_empty() && !named => return None,
			_ => Role::Image,
		},
		Tag::Svg if named => Role::Image,
		// An unnamed `svg` is an icon: decoration.
		Tag::Svg => return None,
		_ => Role::GenericContainer,
	};
	Some(role)
}

/// The role of an `<input>` by its `type` attribute (`type_`, the atom of
/// `"type"`).
pub fn input_role(n: &Node, type_: Atom) -> Role {
	match n.attr(type_).and_then(AttrValue::text).as_deref() {
		Some("search") => Role::SearchInput,
		Some("password") => Role::PasswordInput,
		Some("email") => Role::EmailInput,
		Some("number") => Role::NumberInput,
		Some("tel") => Role::PhoneNumberInput,
		Some("url") => Role::UrlInput,
		_ => Role::TextInput,
	}
}

/// Roles whose name comes from their content when the author gives none
/// (WAI-ARIA 1.2 "name from: contents").
pub(super) const fn from_content(role: Role) -> bool {
	matches!(
		role,
		Role::Button
			| Role::Cell
			| Role::CheckBox
			| Role::ColumnHeader
			| Role::GridCell
			| Role::Heading
			| Role::Link
			| Role::MenuItem
			| Role::MenuItemCheckBox
			| Role::MenuItemRadio
			| Role::ListBoxOption
			| Role::RadioButton
			| Role::Row
			| Role::RowHeader
			| Role::Switch
			| Role::Tab
			| Role::Tooltip
			| Role::TreeItem
	)
}

/// Roles whose children are presentational (WAI-ARIA 1.2, as Chromium
/// applies it): their content only feeds their name, so it is not exposed
/// as separate nodes.
pub(super) const fn leaf(role: Role) -> bool {
	matches!(
		role,
		Role::Button
			| Role::CheckBox
			| Role::Image
			| Role::ListBoxOption
			| Role::MenuItemCheckBox
			| Role::MenuItemRadio
			| Role::Meter
			| Role::ProgressIndicator
			| Role::RadioButton
			| Role::ScrollBar
			| Role::Slider
			| Role::Splitter
			| Role::Switch
			| Role::Tab
	)
}

/// Roles a press activates (the Click action).
pub(super) const fn clickable(role: Role) -> bool {
	matches!(
		role,
		Role::Button
			| Role::CheckBox
			| Role::ComboBox
			| Role::Link
			| Role::ListBoxOption
			| Role::MenuItem
			| Role::MenuItemCheckBox
			| Role::MenuItemRadio
			| Role::RadioButton
			| Role::Switch
			| Role::Tab
			| Role::TreeItem
	)
}

/// Roles whose state is `aria-checked` (unset means unchecked).
pub(super) const fn checkable(role: Role) -> bool {
	matches!(
		role,
		Role::CheckBox
			| Role::MenuItemCheckBox
			| Role::MenuItemRadio
			| Role::RadioButton
			| Role::Switch
	)
}

/// Roles with a numeric value (`aria-valuenow` / `min` / `max` / `text`).
pub(super) const fn ranged(role: Role) -> bool {
	matches!(
		role,
		Role::Meter | Role::ProgressIndicator | Role::ScrollBar | Role::Slider | Role::SpinButton
	)
}

/// Roles Increment / Decrement adjust (arrow keys).
pub(super) const fn adjustable(role: Role) -> bool {
	matches!(role, Role::ScrollBar | Role::Slider | Role::SpinButton)
}
