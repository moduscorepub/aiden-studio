//! Segmented control with a sliding thumb (`.seg` + `.mthumb`): a radio
//! group, one Tab stop whose arrow keys choose the previous or next segment
//! ([`crate::focus::roving`]). Segments are words ([`Segmented::option`]) or
//! icons named by their tooltip ([`Segmented::icon_option`]).

use std::marker::PhantomData;

use aiden_icons::{AnyIcon, IconSet};
use aiden_ui::{Document, EventKind, Flip, Handle, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`Segmented`] component sheet (`:host`/`::part`).
pub const SEGMENTED_SHEET: Sheet = sheet!("kit-segmented.css", "../../styles/segmented.css");

/// What a [`Segmented`] reports: the value of the segment the user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SegmentedAction {
	/// A segment with this value was chosen.
	Select(String),
}

/// A segmented control.
///
/// `<div class="seg" role="radiogroup"><i class="mthumb"
/// aria-hidden="true"></i><button data-m="…" role="radio"
/// aria-checked="…">…</button>…</div>`; an icon segment's button is
/// `.ico-seg` holding the `<svg>`, with `title` and `aria-label`.
///
/// The retained control is [`Segmented`], whose [`SegmentedAction`] is
/// emitted when the user chooses a segment.
pub struct Segmented<A: 'static = ()> {
	/// The segments, in order.
	options:  Vec<Segment>,
	/// Selected value.
	value:    String,
	/// Application-specific classes (whitespace-separated) on the track.
	class:    String,
	/// Stacks the segments (`aria-orientation="vertical"`, ↑↓ roving).
	vertical: bool,
	_marker:  PhantomData<fn() -> A>,
}

/// One segment of a [`Segmented`].
struct Segment {
	/// What selecting it reports.
	value:    String,
	/// Its text; with an icon, its tooltip in the house form `"Action  ⌘K"`
	/// (the accessible name drops the keys, [`super::title_name`]).
	label:    String,
	/// Shown instead of the text.
	icon:     Option<AnyIcon>,
	/// Kept in the track but not choosable (`.dis`, `disabled`).
	disabled: bool,
}

impl<A: 'static> Default for Segmented<A> {
	fn default() -> Self {
		Self {
			options:  Vec::new(),
			value:    String::new(),
			class:    String::new(),
			vertical: false,
			_marker:  PhantomData,
		}
	}
}

impl<A: 'static> Segmented<A> {
	/// Replaces the options (`(value, label)` pairs).
	#[must_use]
	pub fn options(mut self, options: Vec<(String, String)>) -> Self {
		self.options = options
			.into_iter()
			.map(|(value, label)| Segment { value, label, icon: None, disabled: false })
			.collect();
		self
	}

	/// Appends one option.
	#[must_use]
	pub fn option(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
		self.options.push(Segment {
			value:    value.into(),
			label:    label.into(),
			icon:     None,
			disabled: false,
		});
		self
	}

	/// Appends one option kept in the track but not choosable (`.dis`,
	/// `disabled`, `aria-disabled`).
	#[must_use]
	pub fn disabled_option(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
		self.options.push(Segment {
			value:    value.into(),
			label:    label.into(),
			icon:     None,
			disabled: true,
		});
		self
	}

	/// Appends one option shown as `icon`: `title` is its tooltip in the
	/// house form (`"Source  ⌘E"`) and, without the keys, its accessible
	/// name.
	#[must_use]
	pub fn icon_option(
		mut self,
		value: impl Into<String>,
		icon: impl IconSet,
		title: impl Into<String>,
	) -> Self {
		self.options.push(Segment {
			value:    value.into(),
			label:    title.into(),
			icon:     Some(icon.any()),
			disabled: false,
		});
		self
	}

	/// Sets the selected value.
	#[must_use]
	pub fn value(mut self, value: impl Into<String>) -> Self {
		self.value = value.into();
		self
	}

	/// Adds application-specific classes (whitespace-separated) on the track.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = class.into();
		self
	}

	/// Stacks the segments (`aria-orientation="vertical"`, ↑↓ roving) for a
	/// sidebar or rail; `role=radiogroup` is unchanged.
	#[must_use]
	pub const fn vertical(mut self, vertical: bool) -> Self {
		self.vertical = vertical;
		self
	}
}

/// A mounted [`Segmented`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentedHandle {
	/// The `.seg` container.
	pub root:  NodeId,
	/// The `.mthumb`.
	pub thumb: NodeId,
}

impl Handle for SegmentedHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl SegmentedHandle {
	/// Selects `value`: toggles `.on` and `aria-checked` on the buttons and
	/// slides the thumb to the selected segment.
	pub fn set_value(self, doc: &mut Document, value: &str) {
		let buttons = doc.children(self.root).len();
		for i in 1..buttons {
			let button = doc.children(self.root)[i];
			let on = doc
				.attr(button, "data-m")
				.and_then(|v| v.text())
				.is_some_and(|v| v == value);
			doc.toggle_class(button, "on", on);
			doc.set_attr(button, "aria-checked", if on { "true" } else { "false" });
			if on {
				place_thumb(doc, self.thumb, button);
			}
		}
		crate::focus::rove(doc, self.root);
	}

	/// The selected value.
	pub fn value(self, doc: &Document) -> Option<String> {
		doc.children(self.root)
			.iter()
			.find(|&&n| n != self.thumb && doc.has_class(n, "on"))
			.and_then(|&n| {
				doc.attr(n, "data-m")
					.and_then(|v| v.text())
					.map(|v| v.into_owned())
			})
	}
}

/// Gives a hand-built radio group `seg` the [`Segmented`] look.
///
/// `seg` holds buttons with `.on` on the chosen one, as the prefs'
/// `.pf-seg` rows build it. The look: `.seg.mode-seg`, `--n` and a sliding
/// `.mthumb` (appended last, so a caller's walk over the buttons by index still
/// starts at them), moved to the `.on` button. Call it after building the group
/// and after every change of `.on`; with no `.on` button the thumb hides.
pub fn slide_thumb(doc: &mut Document, seg: NodeId) {
	doc.add_class(seg, "seg");
	doc.add_class(seg, "mode-seg");
	let thumb = if let Some(thumb) = doc
		.children(seg)
		.iter()
		.copied()
		.find(|&n| doc.has_class(n, "mthumb"))
	{
		thumb
	} else {
		let thumb = doc.create(Tag::I);
		doc.add_class(thumb, "mthumb");
		doc.set_attr(thumb, "aria-hidden", "true");
		doc.append(seg, thumb);
		thumb
	};
	let buttons: Vec<NodeId> = doc
		.children(seg)
		.iter()
		.copied()
		.filter(|&n| n != thumb)
		.collect();
	doc.style(seg).var("--n", buttons.len());
	let on = buttons.iter().copied().find(|&b| doc.has_class(b, "on"));
	doc.toggle_class(thumb, "none", on.is_none());
	if let Some(on) = on {
		place_thumb(doc, thumb, on);
	}
}

/// Lays `thumb` (absolute in the track, its skin's insets as a clip) over the
/// chosen `segment`'s box in the final layout pass ([`Document::glide_to`]):
/// the first placement lands, each later choice travels there from where the
/// thumb is drawn, so a choice made mid-flight turns from wherever it is, and
/// a segment resized by its label or the row is followed without measuring.
fn place_thumb(doc: &mut Document, thumb: NodeId, segment: NodeId) {
	// The snappy spring (.5 s, bounce .15).
	doc.glide_to(thumb, Some(segment), Flip::spring(500.0, 0.15));
}

/// A mounted [`Segmented`]'s thumb and buttons, retained across selection
/// changes while the options stay the same.
pub struct SegmentedState {
	/// The sliding thumb.
	thumb:   NodeId,
	/// The segment buttons, in order.
	buttons: Vec<NodeId>,
	/// The `(value, label, icon, disabled)` option signature the buttons were
	/// built from.
	options: Vec<(String, String, Option<AnyIcon>, bool)>,
}

/// The private binding site of a segmented control's arrow keys.
struct SegmentedKeys;

impl Segmented<()> {
	/// Rebuilds the segment buttons when the options changed, then applies
	/// the selection. The one body mount and patch share.
	fn sync(doc: &mut Document, root: NodeId, state: &mut SegmentedState, props: &Segmented<()>) {
		let signature: Vec<(String, String, Option<AnyIcon>, bool)> = props
			.options
			.iter()
			.map(|s| (s.value.clone(), s.label.clone(), s.icon, s.disabled))
			.collect();
		if signature != state.options {
			for &button in &state.buttons {
				doc.remove(button);
			}
			state.buttons.clear();
			state.options = signature;
			for Segment { value, label, icon, disabled } in &props.options {
				let button = doc.create(Tag::Button);
				doc.set_attr(button, "data-m", value.clone());
				doc.set_attr(button, "role", "radio");
				doc.set_attr(button, "part", "segment");
				if *disabled {
					doc.add_class(button, "dis");
					doc.set_attr(button, "disabled", "");
					doc.set_attr(button, "aria-disabled", "true");
				}
				match icon {
					Some(icon) => {
						doc.add_class(button, "ico-seg");
						doc.set_attr(button, "aria-label", super::title_name(label).to_owned());
						doc.set_attr(button, "title", label.clone());
						super::decorative_icon(doc, icon.clone(), button);
					},
					None => {
						doc.append_text(button, label);
					},
				}
				doc.append(root, button);
				if !*disabled {
					Self::bind(doc, root, button);
				}
				state.buttons.push(button);
			}
			// Segments share the width equally; the thumb spans one (`--n`).
			doc.style(root).var("--n", props.options.len());
		}
		let (thumb, buttons) = (state.thumb, state.buttons.clone());
		Self::select(doc, root, &buttons, thumb, &props.value);
	}

	/// Binds one segment button: a click chooses it and reports the value.
	fn bind(doc: &mut Document, root: NodeId, button: NodeId) {
		doc.bind_event::<SegmentedKeys, _>(button, EventKind::Click, move |doc, _| {
			Self::choose(doc, root, button);
		});
	}

	/// Chooses `button`: selects it and emits its value as a
	/// [`SegmentedAction`].
	fn choose(doc: &mut Document, root: NodeId, node: NodeId) {
		if doc.attr(node, "disabled").is_some() {
			return;
		}
		let Some(value) = doc
			.attr(node, "data-m")
			.and_then(|v| v.text().map(|t| t.into_owned()))
		else {
			return;
		};
		let (thumb, buttons) = match doc.component_state::<Segmented<()>>(root) {
			Some(state) => (state.thumb, state.buttons.clone()),
			None => return,
		};
		Self::select(doc, root, &buttons, thumb, &value);
		doc.emit(node, SegmentedAction::Select(value));
	}

	/// Marks `value` chosen: `.on`/`aria-checked` on its button, the thumb
	/// slid there and the Tab stop made.
	fn select(doc: &mut Document, root: NodeId, buttons: &[NodeId], thumb: NodeId, value: &str) {
		for &button in buttons {
			let disabled = doc.attr(button, "disabled").is_some();
			let on = !disabled
				&& doc.attr(button, "data-m").and_then(|v| v.text()).as_deref() == Some(value);
			doc.toggle_class(button, "on", on);
			doc.set_attr(button, "aria-checked", if on { "true" } else { "false" });
			if on {
				place_thumb(doc, thumb, button);
			}
		}
		crate::focus::rove(doc, root);
	}
}

impl RetainedComponent for Segmented<()> {
	type Action = SegmentedAction;
	type Props<'a> = Segmented<()>;
	type State = SegmentedState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("segmented", &SEGMENTED_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Segmented<()>) -> (NodeId, SegmentedState) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "seg");
		for name in props.class.split_whitespace() {
			doc.add_class(root, name);
		}
		doc.set_attr(root, "role", "radiogroup");
		if props.vertical {
			doc.set_attr(root, "aria-orientation", "vertical");
		}
		let thumb = doc.create(Tag::I);
		doc.add_class(thumb, "mthumb");
		doc.set_attr(thumb, "aria-hidden", "true");
		doc.set_attr(thumb, "part", "thumb");
		doc.append(root, thumb);
		doc.append(parent, root);
		let mut state = SegmentedState { thumb, buttons: Vec::new(), options: Vec::new() };
		Self::sync(doc, root, &mut state, &props);
		let axis = if props.vertical {
			crate::focus::Axis::Column
		} else {
			crate::focus::Axis::Both
		};
		crate::focus::roving_doc::<SegmentedKeys>(doc, root, axis, move |doc, node| {
			Self::choose(doc, root, node);
		});
		(root, state)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut SegmentedState, props: Segmented<()>) {
		Self::sync(doc, root, state, &props);
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, Tag};

	use super::{Segmented, SegmentedHandle};

	/// `aria-checked` of each segment, in order.
	fn checked(doc: &Document, handle: SegmentedHandle) -> Vec<String> {
		doc.children(handle.root)
			.iter()
			.filter(|&&n| n != handle.thumb)
			.map(|&n| {
				doc.attr(n, "aria-checked")
					.and_then(|v| v.text())
					.map_or_default(|v| v.into_owned())
			})
			.collect()
	}

	#[test]
	fn aria_checked_follows_selection() {
		let mut doc = Document::new();
		let body = doc.body();
		let seg = Segmented::<()>::default()
			.option("canvas", "Canvas")
			.option("review", "Review")
			.value("canvas");
		let root = doc.mount_component::<Segmented<()>>(body, seg);
		let thumb = doc.component_state::<Segmented<()>>(root).unwrap().thumb;
		let handle = SegmentedHandle { root, thumb };
		assert_eq!(checked(&doc, handle), ["true", "false"]);

		handle.set_value(&mut doc, "review");
		assert_eq!(checked(&doc, handle), ["false", "true"]);
		assert_eq!(handle.value(&doc).as_deref(), Some("review"));

		handle.set_value(&mut doc, "none");
		assert_eq!(checked(&doc, handle), ["false", "false"]);
	}

	#[test]
	fn retained_segments_keep_their_buttons_across_a_value_patch() {
		let mut doc = Document::new();
		let body = doc.body();
		let props = |value: &str| {
			Segmented::<()>::default()
				.option("canvas", "Canvas")
				.option("review", "Review")
				.value(value)
		};
		let root = doc.mount_component::<Segmented<()>>(body, props("canvas"));
		let buttons: Vec<_> = doc
			.children(root)
			.iter()
			.copied()
			.filter(|&n| doc.node(n).tag() == Some(Tag::Button))
			.collect();
		assert_eq!(buttons.len(), 2);
		assert!(doc.has_class(buttons[0], "on") && !doc.has_class(buttons[1], "on"));

		doc.patch_component::<Segmented<()>>(root, props("review"));
		let after: Vec<_> = doc
			.children(root)
			.iter()
			.copied()
			.filter(|&n| doc.node(n).tag() == Some(Tag::Button))
			.collect();
		assert_eq!(after, buttons, "the segment buttons keep their nodes");
		assert!(!doc.has_class(buttons[0], "on") && doc.has_class(buttons[1], "on"));
	}
}
