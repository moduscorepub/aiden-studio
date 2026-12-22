//! Accessible on/off switch.

use std::marker::PhantomData;

use aiden_ui::{Document, EventKind, Handle, NodeId, Props, RetainedComponent, Tag};

/// What a retained [`Switch`] bubbles ([`Document::emit`]) when a click (or
/// Space) flips it: the new on/off state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchAction {
	/// The state after the toggle.
	Changed(bool),
}

/// A switch with an optional visible label and a change callback.
#[derive(Props)]
pub struct Switch<A: 'static = ()> {
	/// Initial checked state.
	checked:      bool,
	/// Visible label text.
	#[prop(into)]
	label:        String,
	/// Accessible name when the visible label is elsewhere.
	#[prop(into)]
	aria_label:   Option<String>,
	/// Tooltip.
	#[prop(into)]
	title:        Option<String>,
	/// Whether interaction is disabled.
	disabled:     bool,
	/// The layout of the label and track ([`SwitchLayout`]).
	#[prop(default = SwitchLayout::Compact)]
	layout:       SwitchLayout,
	/// A secondary hint line under the label.
	#[prop(into)]
	hint:         String,
	/// The two words a [`SwitchLayout::Segment`] shows (off, on).
	#[prop(default = [String::new(), String::new()])]
	words:        [String; 2],
	/// Pointer-only: out of the Tab order and never stealing focus on a
	/// press (`tabindex="-1"` + `data-preserve-focus`) for an embedded host.
	pointer_only: bool,
	/// The class names it stamps ([`SwitchSkin`]); a host mounts it into its
	/// own element with its own skin ([`Switch::mount_into`]).
	skin:         SwitchSkin,
	#[prop(skip)]
	_marker:      PhantomData<fn() -> A>,
}

/// Layout of a labeled switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchLayout {
	/// Label before a track.
	Row,
	/// Track before the label.
	Compact,
	/// Two selectable words.
	Segment,
}

/// Nodes of a skinnable switch, including optional segment targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchParts {
	/// Off and on segment targets, when present.
	pub options: Option<[NodeId; 2]>,
}

impl SwitchParts {
	/// Builds a switch into an existing root.
	///
	/// Classes name text, label, hint, track, knob, segment, thumb and option.
	pub fn mount_into(
		ui: &mut Document,
		root: NodeId,
		layout: SwitchLayout,
		label: &str,
		hint: &str,
		words: [&str; 2],
		classes: [&str; 8],
	) -> Self {
		fn span(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
			let node = ui.create(Tag::Span);
			ui.add_class(node, class);
			ui.append(parent, node);
			node
		}
		fn text(ui: &mut Document, root: NodeId, label: &str, hint: &str, classes: [&str; 8]) {
			if label.is_empty() && hint.is_empty() {
				return;
			}
			let node = span(ui, root, classes[0]);
			if !label.is_empty() {
				let part = span(ui, node, classes[1]);
				ui.append_text(part, label);
			}
			if !hint.is_empty() {
				let part = span(ui, node, classes[2]);
				ui.append_text(part, hint);
			}
		}
		fn track(ui: &mut Document, root: NodeId, classes: [&str; 8]) {
			let node = span(ui, root, classes[3]);
			ui.set_attr(node, "aria-hidden", "true");
			span(ui, node, classes[4]);
		}
		for child in ui.children(root).to_vec() {
			ui.remove(child);
		}
		let options = match layout {
			SwitchLayout::Compact => {
				track(ui, root, classes);
				text(ui, root, label, hint, classes);
				None
			},
			SwitchLayout::Segment => {
				text(ui, root, label, hint, classes);
				let segment = span(ui, root, classes[5]);
				ui.set_attr(segment, "aria-hidden", "true");
				span(ui, segment, classes[6]);
				let options = words.map(|word| {
					let node = span(ui, segment, classes[7]);
					ui.append_text(node, word);
					node
				});
				ui.add_class(options[0], "off");
				ui.add_class(options[1], "on");
				Some(options)
			},
			SwitchLayout::Row => {
				text(ui, root, label, hint, classes);
				track(ui, root, classes);
				None
			},
		};
		Self { options }
	}
}

/// The mounted switch and its label slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchHandle {
	/// The switch button.
	pub root:  NodeId,
	/// The slot for a visible label or other label children.
	pub label: NodeId,
}
impl Handle for SwitchHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}
impl SwitchHandle {
	/// Reads the checked state.
	pub fn checked(self, ui: &Document) -> bool {
		ui.has_class(self.root, "on")
	}

	/// Updates the checked state without invoking the callback.
	pub fn set_checked(self, ui: &mut Document, checked: bool) {
		ui.toggle_class(self.root, "on", checked);
		ui.set_attr(self.root, "aria-checked", if checked { "true" } else { "false" });
	}

	/// Enables or disables the switch.
	pub fn set_disabled(self, ui: &mut Document, disabled: bool) {
		if disabled {
			ui.set_attr(self.root, "disabled", true);
		} else {
			ui.remove_attr(self.root, "disabled");
		}
		ui.toggle_class(self.root, "dis", disabled);
	}
}
/// The classes [`SwitchParts::mount_into`] stamps for the retained switch.
const SWITCH_CLASSES: [&str; 8] = [
	"pf-sw-text",
	"pf-sw-label",
	"pf-sw-hint",
	"pf-sw-track",
	"pf-sw-knob",
	"pf-sw-seg",
	"pf-sw-thumb",
	"pf-sw-opt",
];

/// The class names a [`Switch`] stamps, so a host can mount the canonical
/// switch into its own element with its own skin ([`Switch::mount_into`]),
/// keeping its own stylesheet instead of the kit's `.pf-sw`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchSkin {
	/// The root button's own class (`"pf-sw"` by default).
	pub root:  String,
	/// A class for the compact label span (empty by default).
	pub label: String,
	/// A class for the compact knob (`"knob"` by default).
	pub knob:  String,
	/// The eight [`SwitchParts`] classes (text, label, hint, track, knob,
	/// segment, thumb, option).
	pub parts: [String; 8],
}

impl Default for SwitchSkin {
	fn default() -> Self {
		Self {
			root:  "pf-sw".to_owned(),
			label: String::new(),
			knob:  "knob".to_owned(),
			parts: SWITCH_CLASSES.map(str::to_owned),
		}
	}
}

impl SwitchSkin {
	/// The eight part classes as borrowed strings.
	pub fn part_refs(&self) -> [&str; 8] {
		[
			&self.parts[0],
			&self.parts[1],
			&self.parts[2],
			&self.parts[3],
			&self.parts[4],
			&self.parts[5],
			&self.parts[6],
			&self.parts[7],
		]
	}
}

impl<A: 'static> Switch<A> {
	/// Whether the switch draws [`SwitchParts`] (a row/segment layout, a hint
	/// or segment words) rather than the compact knob-and-label shape.
	fn uses_parts(layout: SwitchLayout, hint: &str, words: [&str; 2]) -> bool {
		layout != SwitchLayout::Compact
			|| !hint.is_empty()
			|| !words[0].is_empty()
			|| !words[1].is_empty()
	}

	/// Rebuilds the switch's inner parts (a row/segment layout, a hint or
	/// segment words) into `root` and wires each segment option to set its
	/// own state. `root`'s click handler still toggles the whole switch.
	fn build_parts(
		doc: &mut Document,
		root: NodeId,
		layout: SwitchLayout,
		label: &str,
		hint: &str,
		words: [&str; 2],
		skin: &SwitchSkin,
	) {
		let parts = SwitchParts::mount_into(doc, root, layout, label, hint, words, skin.part_refs());
		doc.toggle_class(root, "labeled", !label.is_empty() || !hint.is_empty());
		if let Some([off, on]) = parts.options {
			for (node, want) in [(off, false), (on, true)] {
				doc.on_event(node, EventKind::Click, move |doc, ev| {
					ev.stop();
					if doc.has_class(root, "dis") {
						return;
					}
					doc.toggle_class(root, "on", want);
					doc.set_attr(root, "aria-checked", if want { "true" } else { "false" });
					doc.update_component::<Switch<A>, _>(root, |_, state| state.checked = want);
					doc.emit(root, SwitchAction::Changed(want));
				});
			}
		}
	}

	/// (Re)builds the switch's inner parts into `root`, compact or
	/// [`SwitchParts`], returning the label node (`root` when the parts own
	/// the text).
	fn build_inner(
		doc: &mut Document,
		root: NodeId,
		layout: SwitchLayout,
		label: &str,
		hint: &str,
		words: [&str; 2],
		skin: &SwitchSkin,
	) -> NodeId {
		if Self::uses_parts(layout, hint, words) {
			Self::build_parts(doc, root, layout, label, hint, words, skin);
			return root;
		}
		for child in doc.children(root).to_vec() {
			doc.remove(child);
		}
		doc.toggle_class(root, "labeled", !label.is_empty());
		let knob = doc.create(Tag::I);
		if !skin.knob.is_empty() {
			doc.add_class(knob, &skin.knob);
		}
		doc.set_attr(knob, "aria-hidden", "true");
		doc.append(root, knob);
		let node = doc.create(Tag::Span);
		if !skin.label.is_empty() {
			doc.add_class(node, &skin.label);
		}
		if !label.is_empty() {
			doc.append_text(node, label);
		}
		doc.append(root, node);
		node
	}

	/// Builds the switch into an existing `root` (the host's own element),
	/// stamping its [`SwitchSkin`] classes and bubbling
	/// [`SwitchAction::Changed`] on a click or Space.
	fn render_into(self, ui: &mut Document, root: NodeId) -> SwitchHandle {
		ui.add_class(root, &self.skin.root);
		ui.set_attr(root, "role", "switch");
		if let Some(label) = &self.aria_label {
			ui.set_attr(root, "aria-label", label.clone());
		}
		if let Some(title) = &self.title {
			ui.set_attr(root, "title", title.clone());
		}
		if self.pointer_only {
			ui.set_attr(root, "tabindex", "-1");
			ui.set_attr(root, "data-preserve-focus", "");
		}
		let label = Self::build_inner(
			ui,
			root,
			self.layout,
			&self.label,
			&self.hint,
			[&self.words[0], &self.words[1]],
			&self.skin,
		);
		let handle = SwitchHandle { root, label };
		handle.set_checked(ui, self.checked);
		handle.set_disabled(ui, self.disabled);
		ui.on_event(root, EventKind::Click, move |doc, _| {
			if doc.has_class(root, "dis") {
				return;
			}
			let next = !handle.checked(doc);
			handle.set_checked(doc, next);
			doc.update_component::<Switch<A>, _>(root, |_, state| state.checked = next);
			doc.emit(root, SwitchAction::Changed(next));
		});
		handle
	}

	/// The switch's canonical Document mount: a fresh button root (kit
	/// `.pf-sw` unless a [`SwitchSkin`] names another class).
	pub fn render(self, ui: &mut Document, parent: NodeId) -> SwitchHandle {
		let root = ui.create(Tag::Button);
		ui.append(parent, root);
		self.render_into(ui, root)
	}

	/// Mounts the canonical switch into an existing `root` (the host's own
	/// element) as a retained component, so the host skins it with its own
	/// [`SwitchSkin`] and patches it like any other component. One renderer
	/// serves markup and host-mounted switches.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> SwitchHandle {
		let (checked, disabled, pointer_only) = (self.checked, self.disabled, self.pointer_only);
		let (label, hint) = (self.label.clone(), self.hint.clone());
		let words = self.words.clone();
		let (aria, title) = (self.aria_label.clone(), self.title.clone());
		let (layout, skin) = (self.layout, self.skin.clone());
		let handle = self.render_into(doc, root);
		let applied = Some((layout, label.clone(), hint.clone(), words.clone()));
		doc.attach_component::<Switch<A>>(root, SwitchState {
			handle,
			checked,
			disabled,
			label,
			hint,
			words,
			layout,
			aria,
			title,
			pointer_only,
			applied,
			skin,
		});
		handle
	}
}

/// Persistent state of a retained [`Switch`].
pub struct SwitchState {
	handle:       SwitchHandle,
	checked:      bool,
	disabled:     bool,
	label:        String,
	hint:         String,
	words:        [String; 2],
	layout:       SwitchLayout,
	aria:         Option<String>,
	title:        Option<String>,
	pointer_only: bool,
	skin:         SwitchSkin,
	applied:      Option<(SwitchLayout, String, String, [String; 2])>,
}

impl<A: 'static> RetainedComponent for Switch<A> {
	type Action = SwitchAction;
	type Props<'a> = Self;
	type State = SwitchState;

	const SHEET: Option<(&'static str, &'static aiden_ui::Sheet)> = None;

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, SwitchState) {
		let (checked, disabled) = (props.checked, props.disabled);
		let (label, hint) = (props.label.clone(), props.hint.clone());
		let words = props.words.clone();
		let (aria, title) = (props.aria_label.clone(), props.title.clone());
		let (layout, pointer_only) = (props.layout, props.pointer_only);
		let skin = props.skin.clone();
		let handle = props.render(doc, parent);
		let applied = Some((layout, label.clone(), hint.clone(), words.clone()));
		(handle.root, SwitchState {
			handle,
			checked,
			disabled,
			label,
			hint,
			words,
			layout,
			aria,
			title,
			pointer_only,
			skin,
			applied,
		})
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut SwitchState, props: Self) {
		state.checked = props.checked;
		state.disabled = props.disabled;
		state.label = props.label;
		state.hint = props.hint;
		state.words = props.words;
		state.layout = props.layout;
		state.pointer_only = props.pointer_only;
		state.skin = props.skin;
		state.aria = props.aria_label;
		state.title = props.title;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut SwitchState) {
		let look = (state.layout, state.label.clone(), state.hint.clone(), state.words.clone());
		if state.applied.as_ref() != Some(&look) {
			state.handle.label = Switch::<A>::build_inner(
				doc,
				root,
				state.layout,
				&state.label,
				&state.hint,
				[&state.words[0], &state.words[1]],
				&state.skin,
			);
			state.applied = Some(look);
		}
		state.handle.set_checked(doc, state.checked);
		state.handle.set_disabled(doc, state.disabled);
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
	use aiden_ui::Document;

	use super::Switch;

	#[test]
	fn retained_switch_reflects_patched_state() {
		let mut doc = Document::new();
		let body = doc.body();
		let root = doc.mount_component::<Switch>(body, Switch::default().label("Dark").checked(true));
		assert!(doc.has_class(root, "on"));
		assert!(doc.has_class(root, "labeled"), "a labeled switch wears the class");
		assert_eq!(
			doc.attr(root, "aria-checked")
				.and_then(|v| v.text())
				.as_deref(),
			Some("true")
		);
		doc.patch_component::<Switch>(root, Switch::default().label("").checked(false));
		assert!(!doc.has_class(root, "on"));
		assert!(!doc.has_class(root, "labeled"), "an empty label drops the class");
		assert_eq!(
			doc.attr(root, "aria-checked")
				.and_then(|v| v.text())
				.as_deref(),
			Some("false")
		);
	}
}
