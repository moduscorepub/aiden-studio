//! Pill badges (`.badge`): "new" / "updated" artifact markers.

use std::marker::PhantomData;

use aiden_icons::{AnyIcon, IconSet};
use aiden_ui::{Document, EventKind, Handle, NodeId, RetainedComponent, Sheet, Tag, sheet, ui};

/// The [`Chip`] component sheet (`:host`/`::part`).
pub const CHIP_SHEET: Sheet = sheet!("kit-chip.css", "../../styles/chip.css");

/// `<span class="badge">text</span>`.
#[derive(Clone, Debug, Default)]
pub struct Badge {
	/// The badge text.
	text: String,
}

impl Badge {
	/// A plain badge reading `text`.
	pub fn new(text: &str) -> Self {
		Self::default().text(text)
	}

	/// Sets the text.
	#[must_use]
	pub fn text(mut self, text: &str) -> Self {
		text.clone_into(&mut self.text);
		self
	}

	/// Builds a badge in an existing element.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> BadgeHandle {
		doc.attach_component::<Badge>(root, ());
		let handle = BadgeHandle { root };
		handle.set_text(doc, &self.text);
		handle
	}
}

/// A mounted [`Badge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadgeHandle {
	/// The `span.badge`.
	pub root: NodeId,
}

impl BadgeHandle {
	/// Replaces the text.
	pub fn set_text(self, doc: &mut Document, text: &str) {
		doc.patch_component::<Badge>(self.root, text);
	}
}

impl Handle for BadgeHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl RetainedComponent for Badge {
	type Action = std::convert::Infallible;
	type Props<'a> = &'a str;
	type State = ();

	fn mount(doc: &mut Document, parent: NodeId, text: &str) -> (NodeId, ()) {
		let root = doc.create(Tag::Span);
		doc.add_class(root, "badge");
		doc.append(parent, root);
		Self::patch(doc, root, &mut (), text);
		(root, ())
	}

	fn patch(doc: &mut Document, root: NodeId, _state: &mut (), text: &str) {
		ui!(patch doc, root => <span>{text}</span>);
	}
}

/// Semantic color of a chip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipTone {
	/// Ordinary metadata.
	#[default]
	Neutral,
	/// Accent or selection.
	Accent,
	/// Successful state.
	Success,
	/// Warning state.
	Warning,
	/// Error state.
	Danger,
}

/// What a [`Chip`] reports: its dismiss button was activated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipAction {
	/// The dismiss button was activated.
	Dismiss,
}

/// The `(data-tone, class)` a chip tone maps to.
fn tone_of(tone: ChipTone) -> (&'static str, &'static str) {
	match tone {
		ChipTone::Neutral => ("neutral", "kit-chip-neutral"),
		ChipTone::Accent => ("accent", "kit-chip-accent"),
		ChipTone::Success => ("success", "kit-chip-success"),
		ChipTone::Warning => ("warning", "kit-chip-warning"),
		ChipTone::Danger => ("danger", "kit-chip-danger"),
	}
}

/// An inline label with optional icon and dismiss action.
///
/// The retained chip is [`Chip`], whose [`ChipAction::Dismiss`] is
/// emitted when its dismiss button is activated.
pub struct Chip<A: 'static = ()> {
	text:       String,
	icon:       Option<AnyIcon>,
	tone:       ChipTone,
	class:      String,
	title:      Option<String>,
	/// The dismiss button's accessible label, when the chip has one.
	dismiss:    Option<String>,
	label_slot: bool,
	_marker:    PhantomData<fn() -> A>,
}

impl<A: 'static> Default for Chip<A> {
	fn default() -> Self {
		Self {
			text:       String::new(),
			icon:       None,
			tone:       ChipTone::Neutral,
			class:      String::new(),
			title:      None,
			dismiss:    None,
			label_slot: false,
			_marker:    PhantomData,
		}
	}
}

impl<A: 'static> Chip<A> {
	/// Sets the chip label.
	pub fn label(mut self, text: impl Into<String>) -> Self {
		self.text = text.into();
		self
	}

	/// Sets the decorative leading icon.
	pub fn icon(mut self, icon: impl IconSet) -> Self {
		self.icon = Some(icon.any());
		self
	}

	/// Selects the semantic tone.
	pub const fn tone(mut self, tone: ChipTone) -> Self {
		self.tone = tone;
		self
	}

	/// Adds a skin class.
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = class.into();
		self
	}

	/// Sets the tooltip.
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Uses an element for the label so callers can mount styled children into
	/// it.
	pub const fn label_slot(mut self, label_slot: bool) -> Self {
		self.label_slot = label_slot;
		self
	}

	/// Adds a dismiss button named `label` that emits [`ChipAction::Dismiss`].
	pub fn dismissable(mut self, label: impl Into<String>) -> Self {
		self.dismiss = Some(label.into());
		self
	}
}

/// A mounted chip whose label and tone can change without replacing its
/// children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChipHandle {
	/// The chip container.
	pub root:  NodeId,
	/// The label text node.
	pub label: NodeId,
}

impl Handle for ChipHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl ChipHandle {
	/// Replaces the label without disturbing the icon or dismiss button.
	pub fn set_label(self, doc: &mut Document, label: &str) {
		doc.set_text(self.label, label);
	}

	/// Changes the chip's semantic tone.
	pub fn set_tone(self, doc: &mut Document, tone: ChipTone) {
		let (name, class) = tone_of(tone);
		for tone_class in [
			"kit-chip-neutral",
			"kit-chip-accent",
			"kit-chip-success",
			"kit-chip-warning",
			"kit-chip-danger",
		] {
			doc.toggle_class(self.root, tone_class, tone_class == class);
		}
		doc.set_attr(self.root, "data-tone", name);
	}
}

/// Opaque retained state of a mounted [`Chip`]: its label node and its icon
/// and dismiss button, when shown. Public so [`RetainedComponent::State`]
/// is nameable; its fields stay private.
pub struct ChipState {
	/// The label (a text node, or a span with [`Chip::label_slot`]).
	label:   NodeId,
	/// The decorative icon and its identity, once mounted.
	icon:    Option<(AnyIcon, NodeId)>,
	/// The dismiss button, once mounted.
	dismiss: Option<NodeId>,
}

/// The private binding site of a chip's dismiss button.
struct ChipKeys;

impl Chip<()> {
	/// Writes `props` into `root`, creating the icon and dismiss button when
	/// they appear. The one body mount and patch share.
	fn sync(doc: &mut Document, root: NodeId, state: &mut ChipState, props: &Chip<()>) {
		doc.add_class(root, "kit-chip");
		for name in props.class.split_whitespace() {
			doc.add_class(root, name);
		}
		match &props.title {
			Some(title) => doc.set_attr(root, "title", title.clone()),
			None => doc.remove_attr(root, "title"),
		}
		let (name, class) = tone_of(props.tone);
		for tone_class in [
			"kit-chip-neutral",
			"kit-chip-accent",
			"kit-chip-success",
			"kit-chip-warning",
			"kit-chip-danger",
		] {
			doc.toggle_class(root, tone_class, tone_class == class);
		}
		doc.set_attr(root, "data-tone", name);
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
			doc.set_text(state.label, &props.text);
		}
		match (&props.dismiss, state.dismiss) {
			(Some(label), None) => {
				let button = doc.create(Tag::Button);
				doc.add_class(button, "kit-chip-dismiss");
				doc.set_attr(button, "part", "dismiss");
				doc.set_attr(button, "aria-label", label.clone());
				doc.set_attr(button, "title", label.clone());
				doc.append_text(button, "×");
				doc.append(root, button);
				doc.bind_event::<ChipKeys, _>(button, EventKind::Click, move |doc, ev| {
					ev.stop();
					doc.emit(button, ChipAction::Dismiss);
				});
				state.dismiss = Some(button);
			},
			(Some(label), Some(node)) => {
				doc.set_attr(node, "aria-label", label.clone());
				doc.set_attr(node, "title", label.clone());
			},
			(None, Some(node)) => {
				doc.remove(node);
				state.dismiss = None;
			},
			(None, None) => {},
		}
	}
}

impl RetainedComponent for Chip<()> {
	type Action = ChipAction;
	type Props<'a> = Chip<()>;
	type State = ChipState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("chip", &CHIP_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Chip<()>) -> (NodeId, ChipState) {
		let root = doc.create(Tag::Span);
		doc.append(parent, root);
		let label = if props.label_slot {
			let span = doc.create(Tag::Span);
			doc.set_attr(span, "part", "label");
			doc.append_text(span, &props.text);
			doc.append(root, span);
			span
		} else {
			doc.append_text(root, "")
		};
		let mut state = ChipState { label, icon: None, dismiss: None };
		Self::sync(doc, root, &mut state, &props);
		(root, state)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut ChipState, props: Chip<()>) {
		Self::sync(doc, root, state, &props);
	}
}
