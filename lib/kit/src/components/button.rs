//! Buttons: text buttons (`.btn`) and icon buttons (`.icon-btn`).

use aiden_icons::{AnyIcon, IconHandle, IconSet};
use aiden_ui::{Document, Handle, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`Button`]/[`IconButton`] component sheet (`:host`/`::part`).
pub const BUTTON_SHEET: Sheet = sheet!("kit-button.css", "../../styles/button.css");

/// A text button: `<button class="btn [sm] [quiet] [accent] [danger]
/// [on]">[icon][label][keys]</button>`.
///
/// The leading icon is `aria-hidden`; a button without label text is named by
/// its title (`aria-label`, the action without its keys, see [`title_name`]).
/// Setting [`Button::on`] makes it a toggle button (`aria-pressed`).
///
/// [`Button::label_slot`] and [`Button::keys_slot`] give a host a
/// `span[part=label]` (rich content) and an empty `span[part=keys]` to
/// render into; [`Button::bare`] drops the kit `.btn` skin.
#[derive(Clone, Debug)]
pub struct Button {
	/// Label text.
	label:      String,
	/// Leading icon.
	icon:       Option<AnyIcon>,
	/// Small variant.
	sm:         bool,
	/// Quiet variant.
	quiet:      bool,
	/// Accent variant.
	accent:     bool,
	/// Pressed state; `Some` for toggle buttons.
	on:         Option<bool>,
	/// Tooltip.
	title:      Option<String>,
	/// Puts the label in `span[part=label]` for rich host content.
	label_slot: bool,
	/// Adds an empty `span[part=keys]` after the label.
	keys_slot:  bool,
	/// Danger variant (`.danger`).
	danger:     bool,
	/// Disabled (`.dis`, `disabled`, `aria-disabled`).
	disabled:   bool,
	/// Applies the kit `.btn` skin (off for [`Button::bare`]).
	skin:       bool,
	/// Busy (`.busy`, `aria-busy`).
	busy:       bool,
}

impl Default for Button {
	fn default() -> Self {
		Self {
			label:      String::new(),
			icon:       None,
			sm:         false,
			quiet:      false,
			accent:     false,
			on:         None,
			title:      None,
			label_slot: false,
			keys_slot:  false,
			danger:     false,
			disabled:   false,
			skin:       true,
			busy:       false,
		}
	}
}

impl Button {
	/// Sets the label.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Sets the leading icon.
	#[must_use]
	pub fn icon(mut self, icon: Option<impl IconSet>) -> Self {
		self.icon = icon.map(IconSet::any);
		self
	}

	/// Small variant (`.sm`).
	#[must_use]
	pub const fn sm(mut self, sm: bool) -> Self {
		self.sm = sm;
		self
	}

	/// Quiet variant (`.quiet`).
	#[must_use]
	pub const fn quiet(mut self, quiet: bool) -> Self {
		self.quiet = quiet;
		self
	}

	/// Accent variant (`.accent`).
	#[must_use]
	pub const fn accent(mut self, accent: bool) -> Self {
		self.accent = accent;
		self
	}

	/// Pressed state (`.on`, `aria-pressed`): makes this a toggle button.
	#[must_use]
	pub const fn on(mut self, on: bool) -> Self {
		self.on = Some(on);
		self
	}

	/// Sets the tooltip.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Puts the label in `span[part=label]` a host renders rich content into.
	#[must_use]
	pub const fn label_slot(mut self, label_slot: bool) -> Self {
		self.label_slot = label_slot;
		self
	}

	/// Adds an empty `span[part=keys]` after the label a host renders keycaps
	/// into.
	#[must_use]
	pub const fn keys_slot(mut self, keys_slot: bool) -> Self {
		self.keys_slot = keys_slot;
		self
	}

	/// Danger variant (`.danger`).
	#[must_use]
	pub const fn danger(mut self, danger: bool) -> Self {
		self.danger = danger;
		self
	}

	/// Disabled (`.dis`, `disabled`, `aria-disabled`).
	#[must_use]
	pub const fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// Busy (`.busy`, `aria-busy`).
	#[must_use]
	pub const fn busy(mut self, busy: bool) -> Self {
		self.busy = busy;
		self
	}

	/// Drops the kit `.btn` skin so a host owns the look (markup `class`
	/// still applies); the button keeps `type`, its parts and its semantics.
	#[must_use]
	pub const fn bare(mut self, bare: bool) -> Self {
		self.skin = !bare;
		self
	}
}

/// A mounted [`Button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonHandle {
	/// The `<button>`.
	pub root:  NodeId,
	/// The label text node.
	pub label: NodeId,
}

impl Handle for ButtonHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl ButtonHandle {
	/// Replaces the label text.
	pub fn set_label(self, doc: &mut Document, label: &str) {
		doc.set_text(self.label, label);
	}
}

/// Opaque retained state of a mounted [`Button`]: the label node, the
/// decorative icon with its identity, and the keys slot. Public so
/// [`RetainedComponent::State`] is nameable; its fields stay private.
#[derive(Clone, Copy, Debug)]
pub struct ButtonState {
	/// The label node (a text node, or a span with [`Button::label_slot`]).
	label: NodeId,
	/// The decorative icon and its identity, once mounted.
	icon:  Option<(AnyIcon, NodeId)>,
	/// The empty keys slot, with [`Button::keys_slot`].
	keys:  Option<NodeId>,
}

impl Button {
	/// Writes `props` into `root`, creating the label, icon and keys nodes
	/// when absent. The one body mount and patch share.
	fn sync(doc: &mut Document, root: NodeId, state: &mut ButtonState, props: &Button) {
		let pressed = props.on.unwrap_or(false);
		for (on, class) in [
			(props.skin, "btn"),
			(props.sm, "sm"),
			(props.quiet, "quiet"),
			(props.accent, "accent"),
			(pressed, "on"),
			(props.danger, "danger"),
			(props.disabled, "dis"),
			(props.busy, "busy"),
		] {
			doc.toggle_class(root, class, on);
		}
		match props.on {
			Some(on) => doc.set_attr(root, "aria-pressed", if on { "true" } else { "false" }),
			None => doc.remove_attr(root, "aria-pressed"),
		}
		if props.disabled {
			doc.set_attr(root, "disabled", "");
			doc.set_attr(root, "aria-disabled", "true");
		} else {
			doc.remove_attr(root, "disabled");
			doc.remove_attr(root, "aria-disabled");
		}
		if props.busy {
			doc.set_attr(root, "aria-busy", "true");
		} else {
			doc.remove_attr(root, "aria-busy");
		}
		match &props.title {
			Some(title) => {
				if props.label.is_empty() {
					doc.set_attr(root, "aria-label", title_name(title).to_owned());
				}
				doc.set_attr(root, "title", title.clone());
			},
			None => {
				doc.remove_attr(root, "title");
				if props.label.is_empty() {
					doc.remove_attr(root, "aria-label");
				}
			},
		}
		match (props.icon, state.icon) {
			(Some(icon), Some((old, _))) if icon == old => {},
			(Some(icon), existing) => {
				if let Some((_, node)) = existing {
					doc.remove(node);
				}
				let node = super::decorative_icon(doc, icon, root);
				doc.set_attr(node, "part", "icon");
				doc.insert_before(root, node, Some(state.label));
				state.icon = Some((icon, node));
			},
			(None, Some((_, node))) => {
				doc.remove(node);
				state.icon = None;
			},
			(None, None) => {},
		}
		if !doc.contains(state.label) {
			state.label = doc.append_text(root, "");
		}
		if !props.label_slot {
			doc.set_text(state.label, &props.label);
		}
		match (props.keys_slot, state.keys) {
			(true, None) => {
				let node = doc.create(Tag::Span);
				doc.set_attr(node, "part", "keys");
				doc.append(root, node);
				state.keys = Some(node);
			},
			(false, Some(node)) => {
				doc.remove(node);
				state.keys = None;
			},
			_ => {},
		}
	}
}

impl Button {
	/// Attaches the retained [`Button`] to an existing element `root` (a
	/// caller's own `<button>`) instead of creating one: stamps the kit
	/// classes, its `::part()` names and its semantics on `root`, builds the
	/// label/icon/keys slots inside it and installs the component state, so
	/// later patches render into `root` without a nested button.
	///
	/// With [`Button::bare`] no `.btn` skin is stamped; the caller's own
	/// classes (markup `class`) stay.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> ButtonHandle {
		let label = if self.label_slot {
			let span = doc.create(Tag::Span);
			doc.set_attr(span, "part", "label");
			doc.append_text(span, &self.label);
			doc.append(root, span);
			span
		} else {
			doc.append_text(root, "")
		};
		let mut state = ButtonState { label, icon: None, keys: None };
		Self::sync(doc, root, &mut state, &self);
		let handle = ButtonHandle { root, label };
		doc.attach_component::<Button>(root, state);
		handle
	}
}

impl RetainedComponent for Button {
	type Action = std::convert::Infallible;
	type Props<'a> = Button;
	type State = ButtonState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("button", &BUTTON_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Button) -> (NodeId, ButtonState) {
		let root = doc.create(Tag::Button);
		doc.append(parent, root);
		let label = if props.label_slot {
			let span = doc.create(Tag::Span);
			doc.set_attr(span, "part", "label");
			doc.append_text(span, &props.label);
			doc.append(root, span);
			span
		} else {
			doc.append_text(root, "")
		};
		let mut state = ButtonState { label, icon: None, keys: None };
		Self::sync(doc, root, &mut state, &props);
		(root, state)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut ButtonState, props: Button) {
		Self::sync(doc, root, state, &props);
	}
}

/// The accessible name a tooltip `title` in the house form `"Action  ⌘K"`
/// gives: the action, without the keys after the two-space gap.
pub fn title_name(title: &str) -> &str {
	title
		.split_once("  ")
		.map_or(title, |(name, _)| name)
		.trim()
}

/// An icon-only button: `<button class="icon-btn" aria-label="…" title="…"><svg
/// class="ico" aria-hidden="true">…</svg></button>`.
///
/// Both are always set, each derived from the other when only one is given:
/// the accessible name is the label, else the title's action
/// ([`title_name`]); the tooltip is the title, else the label. Debug builds
/// panic when neither is set.
#[derive(Clone, Debug, Default)]
pub struct IconButton {
	/// The icon.
	icon:  AnyIcon,
	/// Accessible name (`aria-label`).
	label: Option<String>,
	/// Tooltip.
	title: Option<String>,
}

impl IconButton {
	/// Sets the icon.
	#[must_use]
	pub fn icon(mut self, icon: impl IconSet) -> Self {
		self.icon = icon.any();
		self
	}

	/// Sets the accessible name.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = Some(label.into());
		self
	}

	/// Sets the tooltip.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}
}

impl IconButton {
	/// Writes the accessible name (`aria-label`) and tooltip (`title`) both
	/// derived from `label`/`title`, into `root`.
	fn labels(doc: &mut Document, root: NodeId, props: &IconButton) {
		let label = props
			.label
			.clone()
			.or_else(|| props.title.as_deref().map(|t| title_name(t).to_owned()));
		debug_assert!(
			label.as_deref().is_some_and(|l| !l.is_empty()),
			"an IconButton needs a label or a title"
		);
		match props.title.as_ref().or(props.label.as_ref()) {
			Some(title) => doc.set_attr(root, "title", title.clone()),
			None => doc.remove_attr(root, "title"),
		}
		match label {
			Some(label) => doc.set_attr(root, "aria-label", label),
			None => doc.remove_attr(root, "aria-label"),
		}
	}
}

impl RetainedComponent for IconButton {
	type Action = std::convert::Infallible;
	type Props<'a> = IconButton;
	type State = IconHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("iconbutton", &BUTTON_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: IconButton) -> (NodeId, IconHandle) {
		let root = doc.create(Tag::Button);
		doc.add_class(root, "icon-btn");
		doc.append(parent, root);
		let icon = super::decorative_icon(doc, props.icon.clone(), root);
		doc.set_attr(icon, "part", "icon");
		Self::labels(doc, root, &props);
		(root, IconHandle { root: icon })
	}

	fn patch(doc: &mut Document, root: NodeId, icon: &mut IconHandle, props: IconButton) {
		if icon.current(doc) != Some(props.icon) {
			icon.show(doc, props.icon);
		}
		Self::labels(doc, root, &props);
	}
}

impl IconButton {
	/// Appends the button (`button.icon-btn`) under `parent`.
	pub fn mount_in(self, doc: &mut aiden_ui::Document, parent: NodeId) -> NodeId {
		doc.mount_component::<IconButton>(parent, self)
	}
}
