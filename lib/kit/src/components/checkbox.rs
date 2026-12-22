//! Checkbox (`.cbx`): a small square with an accent fill and a check (or a
//! dash when mixed) beside its label.

use std::marker::PhantomData;

use aiden_ui::{Document, EventKind, Handle, Key, NodeId, Props, RetainedComponent, Tag};

use crate::Glyphs;

/// What a retained [`Checkbox`] bubbles ([`Document::emit`]) when a click or
/// Space toggles it: the new checked state (never mixed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckAction {
	/// The state after the toggle.
	Changed(bool),
}

/// The class names a [`Checkbox`] stamps, so a host can mount the canonical
/// checkbox into its own element with its own skin ([`Checkbox::mount_into`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckboxSkin {
	/// The root control's own class (`"cbx"`; set empty when the host element
	/// already carries its own).
	pub root:  String,
	/// The box (`.cbx-box`) class.
	pub mark:  String,
	/// The mixed dash (`.cbx-dash`) class.
	pub dash:  String,
	/// The label span (`.lbl`) class.
	pub label: String,
}

impl Default for CheckboxSkin {
	fn default() -> Self {
		Self {
			root:  "cbx".to_owned(),
			mark:  "cbx-box".to_owned(),
			dash:  "cbx-dash".to_owned(),
			label: "lbl".to_owned(),
		}
	}
}

/// A checkbox's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckState {
	/// Unchecked.
	#[default]
	Off,
	/// Checked.
	On,
	/// Some of what it stands for is checked (`aria-checked="mixed"`): a
	/// "select all" over a partial selection. A click checks it.
	Mixed,
}

impl CheckState {
	/// The `aria-checked` value.
	pub const fn aria(self) -> &'static str {
		match self {
			Self::Off => "false",
			Self::On => "true",
			Self::Mixed => "mixed",
		}
	}

	/// The state a click moves to: on from off or mixed, off from on.
	pub const fn toggled(self) -> Self {
		match self {
			Self::On => Self::Off,
			Self::Off | Self::Mixed => Self::On,
		}
	}
}

impl From<bool> for CheckState {
	fn from(on: bool) -> Self {
		if on { Self::On } else { Self::Off }
	}
}

/// `<button class="cbx" role="checkbox" aria-checked="…"><span class="cbx-box"
/// aria-hidden="true"><svg check/><i class="cbx-dash"/></span><span
/// class="lbl">Label</span></button>`.
///
/// Space (and a click) toggles it; ⏎ is left to the form (a dialog's
/// primary action). A checkbox without a label is named by
/// [`Checkbox::aria_label`].
#[derive(Props)]
pub struct Checkbox<A: 'static = ()> {
	/// Sets the label shown beside the box.
	#[prop(into)]
	label:        String,
	/// Accessible name when there is no visible label.
	#[prop(skip)]
	aria:         Option<String>,
	/// Sets the initial state, mixed included.
	#[prop(default = CheckState::Off)]
	state:        CheckState,
	/// Disables it (dimmed, not focusable, clicks ignored).
	disabled:     bool,
	/// Pointer-only: out of the Tab order and never stealing focus on a press
	/// (`tabindex="-1"` + `data-preserve-focus`) for an embedded host.
	pointer_only: bool,
	/// Draw the box/check/dash/label children (`mount_into`). Set `false` for
	/// a host element that draws its glyph in CSS (the TSP `span.sf-el`), so
	/// no child nodes are added.
	#[prop(default = true)]
	decorative:   bool,
	/// Sets the tooltip.
	#[prop(into)]
	title:        Option<String>,
	/// The class names it stamps ([`CheckboxSkin`]); a host mounts it into its
	/// own element with its own skin ([`Checkbox::mount_into`]).
	skin:         CheckboxSkin,
	#[prop(skip)]
	_marker:      PhantomData<fn() -> A>,
}

impl<A: 'static> Checkbox<A> {
	/// Names a checkbox without a visible label (a grid's row checkbox).
	#[must_use]
	pub fn aria_label(mut self, label: impl Into<String>) -> Self {
		self.aria = Some(label.into());
		self
	}

	/// Sets the initial checked state.
	#[must_use]
	pub const fn checked(mut self, on: bool) -> Self {
		self.state = if on { CheckState::On } else { CheckState::Off };
		self
	}
}

/// A mounted [`Checkbox`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckboxHandle {
	/// The `.cbx` button.
	pub root: NodeId,
}

#[derive(Clone, Copy)]
struct CheckboxParts {
	mark:  NodeId,
	dash:  NodeId,
	label: NodeId,
}

fn change_class(doc: &mut Document, node: NodeId, old: &str, new: &str) {
	if old == new {
		return;
	}
	if !old.is_empty() {
		doc.remove_class(node, old);
	}
	if !new.is_empty() {
		doc.add_class(node, new);
	}
}

impl CheckboxParts {
	fn mount(doc: &mut Document, root: NodeId, skin: &CheckboxSkin) {
		let mark = doc.create(Tag::Span);
		change_class(doc, mark, "", &skin.mark);
		doc.set_attr(mark, "aria-hidden", "true");
		doc.append(root, mark);
		let check = Glyphs::of(doc).check;
		super::decorative_icon(doc, check, mark);
		let dash = doc.create(Tag::I);
		change_class(doc, dash, "", &skin.dash);
		doc.append(mark, dash);
		let label = doc.create(Tag::Span);
		change_class(doc, label, "", &skin.label);
		doc.append(root, label);
		doc.set_state(root, Self { mark, dash, label });
	}
}

impl Handle for CheckboxHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl CheckboxHandle {
	/// The current state.
	pub fn state(self, ui: &Document) -> CheckState {
		match ui
			.attr(self.root, "aria-checked")
			.and_then(|v| v.text())
			.as_deref()
		{
			Some("true") => CheckState::On,
			Some("mixed") => CheckState::Mixed,
			_ => CheckState::Off,
		}
	}

	/// Whether it is checked (mixed is not).
	pub fn checked(self, ui: &Document) -> bool {
		self.state(ui) == CheckState::On
	}

	/// Sets the state without calling `on_change`.
	pub fn set_state(self, ui: &mut Document, state: impl Into<CheckState>) {
		let state = state.into();
		ui.set_attr(self.root, "aria-checked", state.aria());
		ui.toggle_class(self.root, "on", state == CheckState::On);
		ui.toggle_class(self.root, "mixed", state == CheckState::Mixed);
	}

	/// Enables or disables it.
	pub fn set_disabled(self, ui: &mut Document, disabled: bool) {
		if disabled {
			ui.set_attr(self.root, "disabled", true);
		} else {
			ui.remove_attr(self.root, "disabled");
		}
		ui.toggle_class(self.root, "dis", disabled);
	}

	/// Replaces the label text when the checkbox owns its decorations.
	pub fn set_label(self, ui: &mut Document, label: &str) {
		if let Some(parts) = ui.state::<CheckboxParts>(self.root).copied() {
			ui.set_text(parts.label, label);
			ui.set_attr(parts.label, "hidden", label.is_empty());
		}
	}
}

impl<A: 'static> Checkbox<A> {
	/// Builds the checkbox into an existing `root` (the host's own element),
	/// stamping its [`CheckboxSkin`] classes and bubbling
	/// [`CheckAction::Changed`] on a click or Space (⏎ is left to the form).
	fn bind(self, ui: &mut Document, root: NodeId) -> CheckboxState {
		change_class(ui, root, "", &self.skin.root);
		ui.set_attr(root, "role", "checkbox");
		if self.decorative {
			CheckboxParts::mount(ui, root, &self.skin);
		}
		let handle = CheckboxHandle { root };
		handle.set_state(ui, self.state);
		handle.set_disabled(ui, self.disabled);
		handle.set_label(ui, &self.label);
		ui.on_event(root, EventKind::Click, move |doc, _| {
			if doc.has_class(root, "dis") {
				return;
			}
			let next = if doc.has_class(root, "on") {
				CheckState::Off
			} else {
				CheckState::On
			};
			handle.set_state(doc, next);
			doc.emit(root, CheckAction::Changed(next == CheckState::On));
		});
		// ⏎ does not toggle the box (a button's default action would).
		ui.on_event(root, EventKind::KeyDown, |_, ev| {
			if ev.key == Some(Key::Enter) && !ev.mods.primary && !ev.mods.secondary {
				ev.prevent();
			}
		});
		CheckboxState {
			handle,
			aria: self.aria,
			title: self.title,
			pointer_only: self.pointer_only,
			decorative: self.decorative,
			skin: self.skin,
		}
	}

	/// The checkbox's canonical Document mount: a fresh button root (kit
	/// `.cbx` unless a [`CheckboxSkin`] names another class).
	pub fn render(self, ui: &mut Document, parent: NodeId) -> CheckboxHandle {
		let root = ui.create(Tag::Button);
		ui.append(parent, root);
		let mut state = self.bind(ui, root);
		<Self as RetainedComponent>::render(ui, root, &mut state);
		state.handle
	}

	/// Mounts the canonical checkbox into an existing `root` (the host's own
	/// element) as a retained component, so the host skins it with its own
	/// [`CheckboxSkin`] and patches it like any other component.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> CheckboxHandle {
		let state = self.bind(doc, root);
		let handle = state.handle;
		doc.attach_component::<Self>(root, state);
		handle
	}
}

/// Persistent state of a retained [`Checkbox`].
pub struct CheckboxState {
	handle:       CheckboxHandle,
	aria:         Option<String>,
	title:        Option<String>,
	pointer_only: bool,
	decorative:   bool,
	skin:         CheckboxSkin,
}

impl<A: 'static> RetainedComponent for Checkbox<A> {
	type Action = CheckAction;
	type Props<'a> = Self;
	type State = CheckboxState;

	// The `.cbx` scope in controls.css is shared with surface's table glyphs.
	// An embedded host keeps its own component boundary and skin.
	const SHEET: Option<(&'static str, &'static aiden_ui::Sheet)> = None;

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, CheckboxState) {
		let root = doc.create(Tag::Button);
		doc.append(parent, root);
		(root, props.bind(doc, root))
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut CheckboxState, props: Self) {
		let old = &state.skin;
		let new = &props.skin;
		change_class(doc, root, &old.root, &new.root);
		match (state.decorative, props.decorative) {
			(false, true) => CheckboxParts::mount(doc, root, new),
			(true, false) => {
				let parts = doc
					.take_state::<CheckboxParts>(root)
					.expect("mounted decorations");
				doc.remove(parts.mark);
				doc.remove(parts.label);
			},
			(true, true) if old != new => {
				let parts = *doc
					.state::<CheckboxParts>(root)
					.expect("mounted decorations");
				change_class(doc, parts.mark, &old.mark, &new.mark);
				change_class(doc, parts.dash, &old.dash, &new.dash);
				change_class(doc, parts.label, &old.label, &new.label);
			},
			_ => {},
		}
		// The handle and user input also write these live values. Only fresh
		// props override them, never a later render of the same props.
		state.handle.set_state(doc, props.state);
		state.handle.set_disabled(doc, props.disabled);
		state.handle.set_label(doc, &props.label);
		state.aria = props.aria;
		state.title = props.title;
		state.pointer_only = props.pointer_only;
		state.decorative = props.decorative;
		state.skin = props.skin;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut CheckboxState) {
		if state.pointer_only {
			doc.set_attr(root, "tabindex", "-1");
			doc.set_attr(root, "data-preserve-focus", "");
		} else {
			doc.remove_attr(root, "tabindex");
			doc.remove_attr(root, "data-preserve-focus");
		}
		match &state.aria {
			Some(aria) => doc.set_attr(root, "aria-label", aria.clone()),
			None => doc.remove_attr(root, "aria-label"),
		}
		match &state.title {
			Some(title) => doc.set_attr(root, "title", title.clone()),
			None => doc.remove_attr(root, "title"),
		}
	}
}

#[cfg(test)]
mod tests {
	use std::{cell::RefCell, rc::Rc};

	use aiden_ui::{Document, InputEvent, Key, Modifiers};

	use super::{CheckAction, CheckState, Checkbox, CheckboxHandle};

	#[test]
	fn retained_checkbox_reflects_patched_state() {
		let mut doc = Document::new();
		let body = doc.body();
		let root =
			doc.mount_component::<Checkbox>(body, Checkbox::default().label("Row").checked(true));
		assert_eq!(
			doc.attr(root, "aria-checked")
				.and_then(|v| v.text())
				.as_deref(),
			Some("true")
		);
		assert!(doc.has_class(root, "on"));
		assert_eq!(doc.text_content(root).trim(), "Row");
		doc.patch_component::<Checkbox>(
			root,
			Checkbox::default()
				.label("Row")
				.state(CheckState::Mixed)
				.disabled(true),
		);
		assert_eq!(
			doc.attr(root, "aria-checked")
				.and_then(|v| v.text())
				.as_deref(),
			Some("mixed")
		);
		assert!(doc.has_class(root, "mixed"), "a mixed patched state shows its dash");
		assert!(doc.has_class(root, "dis"), "a patched disable dims it");
	}

	fn key(doc: &mut Document, key: Key, up: bool) {
		let mods = Modifiers::default();
		let event = if up {
			InputEvent::KeyUp { key, mods, physical: Default::default() }
		} else {
			InputEvent::KeyDown { key, mods, repeat: false, physical: Default::default() }
		};
		doc.handle_input(event);
	}

	#[test]
	fn space_toggles_and_mixed_checks() {
		let mut doc = Document::new();
		let got: Rc<RefCell<Vec<bool>>> = Rc::default();
		let body = doc.body();
		let root = doc.mount_component::<Checkbox>(
			body,
			Checkbox::default()
				.label("Not null")
				.state(CheckState::Mixed),
		);
		let log = Rc::clone(&got);
		doc.on_action::<CheckAction>(root, move |_, action| {
			let CheckAction::Changed(on) = action;
			log.borrow_mut().push(*on);
			true
		});
		let cb = CheckboxHandle { root };
		assert_eq!(cb.state(&doc), CheckState::Mixed);
		doc.focus(cb.root);
		key(&mut doc, Key::Space, false);
		key(&mut doc, Key::Space, true);
		assert_eq!(cb.state(&doc), CheckState::On);
		key(&mut doc, Key::Space, false);
		key(&mut doc, Key::Space, true);
		assert_eq!(*got.borrow(), [true, false]);

		cb.set_disabled(&mut doc, true);
		cb.set_state(&mut doc, true);
		key(&mut doc, Key::Space, false);
		key(&mut doc, Key::Space, true);
		assert_eq!(*got.borrow(), [true, false], "disabled ignores keys");
		assert!(cb.checked(&doc));
	}
}
