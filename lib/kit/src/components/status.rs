//! Status dots and status bars with composable fact, action and separator
//! segments.

use aiden_icons::{AnyIcon, IconSet};
use aiden_ui::{Document, Handle, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`StatusBar`]/[`StatusSegment`] component sheet (`:host`/`::part`).
pub const STATUS_SHEET: Sheet = sheet!("kit-status.css", "../../styles/status.css");

/// What a status dot shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DotState {
	/// Plain gray dot (`.sdot`).
	#[default]
	Idle,
	/// Live dot, pinging a few times as it goes live (`.sdot.live`).
	Live,
	/// Green done dot (`.sdot.done`).
	Done,
}

impl DotState {
	/// The accessible name of an untitled dot.
	fn name(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Idle => aiden_i18n::tr!("status.idle"),
			Self::Live => aiden_i18n::tr!("status.live"),
			Self::Done => aiden_i18n::tr!("status.done"),
		}
	}
}

/// `<i class="sdot [live|done]" role="img" aria-label="…" [title]></i>`.
///
/// The dot shows its state by color alone, so it is an image named by its
/// title, else its state (`Idle`, `Live`, `Done`).
#[derive(Clone, Debug, Default)]
pub struct StatusDot {
	/// The dot state.
	state: DotState,
	/// Tooltip (`title`).
	title: Option<String>,
}

impl StatusDot {
	/// A dot in `state`.
	pub fn new(state: DotState) -> Self {
		Self::default().state(state)
	}

	/// Sets the state.
	#[must_use]
	pub const fn state(mut self, state: DotState) -> Self {
		self.state = state;
		self
	}

	/// Sets the tooltip.
	#[must_use]
	pub fn title(mut self, title: &str) -> Self {
		self.title = Some(title.to_owned());
		self
	}
}

/// A mounted [`StatusDot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusDotHandle {
	/// The `i.sdot`.
	pub root: NodeId,
}

impl StatusDotHandle {
	/// Switches the state classes (and the name of an untitled dot).
	pub fn set_state(self, doc: &mut Document, state: DotState) {
		doc.toggle_class(self.root, "live", state == DotState::Live);
		doc.toggle_class(self.root, "done", state == DotState::Done);
		if doc.attr(self.root, "title").is_none() {
			doc.set_attr(self.root, "aria-label", state.name());
		}
	}
}

impl Handle for StatusDotHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl StatusDot {
	/// Writes `props` into `root`: state classes, the image role and the name
	/// (the title, else the state's). The one body mount and patch share.
	fn sync(doc: &mut Document, root: NodeId, props: &StatusDot) {
		doc.toggle_class(root, "live", props.state == DotState::Live);
		doc.toggle_class(root, "done", props.state == DotState::Done);
		doc.set_attr(root, "role", "img");
		match &props.title {
			Some(title) => {
				doc.set_attr(root, "aria-label", title.clone());
				doc.set_attr(root, "title", title.clone());
			},
			None => {
				doc.remove_attr(root, "title");
				doc.set_attr(root, "aria-label", props.state.name());
			},
		}
	}
}

impl RetainedComponent for StatusDot {
	type Action = std::convert::Infallible;
	type Props<'a> = StatusDot;
	type State = ();

	fn mount(doc: &mut Document, parent: NodeId, props: StatusDot) -> (NodeId, ()) {
		let root = doc.create(Tag::I);
		doc.add_class(root, "sdot");
		doc.append(parent, root);
		Self::sync(doc, root, &props);
		(root, ())
	}

	fn patch(doc: &mut Document, root: NodeId, _state: &mut (), props: StatusDot) {
		Self::sync(doc, root, &props);
	}
}

/// A status segment's shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusSegmentKind {
	/// Read-only status fact.
	#[default]
	Fact,
	/// Clickable status action.
	Action,
	/// Decorative separator.
	Separator,
}

/// A status fact, action or separator with optional text and icon.
///
/// A segment of kind [`StatusSegmentKind::Action`] is a `<button>`; the app
/// subscribes to its click through markup (`on:click={action}` on the
/// `<StatusSegment>` tag) or [`Document::on`](aiden_ui::Document::on).
///
/// [`StatusSegment::slots`] makes the segment a stable *slot owner* instead:
/// it builds `span[part=icon]`, `span[part=content]` and `span[part=text]`
/// for a host to render a segment's actual icon, rich children and rich text
/// into (the host keeps parsing its own text), exposed through
/// [`StatusSegmentHandle`]. [`StatusSegment::mount_into`] then adopts an
/// existing element so the host's own skin classes alias generically
/// alongside the kit's `sb-it`.
#[derive(Clone, Debug, Default)]
pub struct StatusSegment {
	kind:  StatusSegmentKind,
	text:  String,
	icon:  Option<AnyIcon>,
	/// Builds the `part=icon`/`part=content`/`part=text` slots instead of
	/// the plain icon and text.
	slots: bool,
}

impl StatusSegment {
	/// Creates a read-only fact.
	pub fn fact() -> Self {
		Self::new(StatusSegmentKind::Fact)
	}

	/// Creates a clickable action.
	pub fn action() -> Self {
		Self::new(StatusSegmentKind::Action)
	}

	/// Creates a decorative separator.
	pub fn separator() -> Self {
		Self::new(StatusSegmentKind::Separator)
	}

	fn new(kind: StatusSegmentKind) -> Self {
		Self { kind, text: String::new(), icon: None, slots: false }
	}

	/// Sets the visible segment text.
	#[must_use]
	pub fn text(mut self, text: impl Into<String>) -> Self {
		self.text = text.into();
		self
	}

	/// Adds a decorative leading icon.
	#[must_use]
	pub fn icon(mut self, icon: impl IconSet) -> Self {
		self.icon = Some(icon.any());
		self
	}

	/// Builds `part=icon`, `part=content` and `part=text` slots for a host
	/// to render the segment's actual icon, rich children and rich text
	/// into, instead of the plain icon and text.
	#[must_use]
	pub const fn slots(mut self, slots: bool) -> Self {
		self.slots = slots;
		self
	}

	/// The element a segment of this kind mounts.
	fn tag(&self) -> Tag {
		match self.kind {
			StatusSegmentKind::Action => Tag::Button,
			StatusSegmentKind::Fact | StatusSegmentKind::Separator => Tag::Span,
		}
	}

	/// Creates the `part=name` slot under `root`.
	fn slot(doc: &mut Document, root: NodeId, part: &'static str) -> NodeId {
		let node = doc.create(Tag::Span);
		doc.set_attr(node, "part", part);
		doc.append(root, node);
		node
	}

	/// Adopts an existing element as the segment root (the component body
	/// mount creates one), adding the kit's `sb-it` skin class and, with
	/// [`Self::slots`], the slot spans, while leaving the host's own classes,
	/// attributes and handlers alone. The returned handle exposes the slots.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> StatusSegmentHandle {
		let mut state = SegmentState::default();
		Self::sync(doc, root, &mut state, &self);
		let handle =
			StatusSegmentHandle { root, icon: state.icon, content: state.content, text: state.text };
		doc.attach_component::<StatusSegment>(root, state);
		handle
	}

	/// Writes `props` into `root`: the skin classes, then either the host
	/// slots (kept stable across patches) or the plain icon and text. The one
	/// body mount, patch and [`Self::mount_into`] share.
	fn sync(doc: &mut Document, root: NodeId, state: &mut SegmentState, props: &StatusSegment) {
		let separator = props.kind == StatusSegmentKind::Separator;
		doc.toggle_class(root, "sb-sep", separator);
		doc.toggle_class(root, "sb-it", !separator);
		if separator {
			doc.set_attr(root, "aria-hidden", "true");
			return;
		}
		doc.remove_attr(root, "aria-hidden");
		if props.slots {
			if !state.icon.is_some_and(|n| doc.contains(n)) {
				state.icon = Some(Self::slot(doc, root, "icon"));
			}
			if !state.content.is_some_and(|n| doc.contains(n)) {
				state.content = Some(Self::slot(doc, root, "content"));
			}
			if !state.text.is_some_and(|n| doc.contains(n)) {
				state.text = Some(Self::slot(doc, root, "text"));
			}
			return;
		}
		state.icon = None;
		state.content = None;
		state.text = None;
		for child in doc.children(root).to_vec() {
			doc.remove(child);
		}
		if let Some(icon) = &props.icon {
			let node = super::decorative_icon(doc, icon.clone(), root);
			doc.set_attr(node, "part", "icon");
		}
		if !props.text.is_empty() {
			doc.append_text(root, &props.text);
		}
	}
}

/// What a mounted [`StatusSegment`] keeps: the slot nodes a patch reuses.
#[derive(Clone, Copy, Debug, Default)]
pub struct SegmentState {
	/// The `part=icon` slot.
	icon:    Option<NodeId>,
	/// The `part=content` slot.
	content: Option<NodeId>,
	/// The `part=text` slot.
	text:    Option<NodeId>,
}

impl RetainedComponent for StatusSegment {
	type Action = std::convert::Infallible;
	type Props<'a> = StatusSegment;
	type State = SegmentState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("statussegment", &STATUS_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: StatusSegment) -> (NodeId, SegmentState) {
		let root = doc.create(props.tag());
		doc.append(parent, root);
		let mut state = SegmentState::default();
		Self::sync(doc, root, &mut state, &props);
		(root, state)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut SegmentState, props: StatusSegment) {
		Self::sync(doc, root, state, &props);
	}
}

/// A mounted status segment: its root and, with [`StatusSegment::slots`], the
/// icon, content and text slots for a host to render into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusSegmentHandle {
	/// The segment element.
	pub root:    NodeId,
	/// The `part=icon` slot, when the segment owns slots.
	pub icon:    Option<NodeId>,
	/// The `part=content` slot.
	pub content: Option<NodeId>,
	/// The `part=text` slot.
	pub text:    Option<NodeId>,
}
impl Handle for StatusSegmentHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

/// A status bar with leading, center and trailing slots for facts and actions.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatusBar;

/// The mounted status bar and its three segment slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusBarHandle {
	/// The footer element.
	pub root:   NodeId,
	/// The leading segment group.
	pub lead:   NodeId,
	/// The center segment group.
	pub center: NodeId,
	/// The trailing segment group.
	pub trail:  NodeId,
}

impl Handle for StatusBarHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl RetainedComponent for StatusBar {
	type Action = std::convert::Infallible;
	type Props<'a> = ();
	type State = StatusBarHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("statusbar", &STATUS_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, (): ()) -> (NodeId, StatusBarHandle) {
		let root = doc.create(Tag::Footer);
		doc.add_class(root, "kit-statusbar");
		doc.set_attr(root, "aria-label", aiden_i18n::tr!("status.status"));
		let group = |doc: &mut Document, part: &'static str| {
			let node = doc.create(Tag::Div);
			doc.add_class(node, "sb-grp");
			doc.set_attr(node, "part", part);
			doc.append(root, node);
			node
		};
		let lead = group(doc, "lead");
		let spacer = doc.create(Tag::Span);
		doc.add_class(spacer, "sb-sp");
		doc.append(root, spacer);
		let center = group(doc, "center");
		let trail = group(doc, "trail");
		doc.append(parent, root);
		(root, StatusBarHandle { root, lead, center, trail })
	}

	fn patch(_doc: &mut Document, _root: NodeId, _state: &mut StatusBarHandle, (): ()) {}
}
