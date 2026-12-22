//! Paging controls with range, numbered-page and dot presentations.

use std::marker::PhantomData;

use aiden_icons::{AnyIcon, IconSet};
use aiden_ui::{Document, EventKind, Handle, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`Pager`] component sheet (`:host`/`::part`).
pub const PAGER_SHEET: Sheet = sheet!("kit-pager.css", "../../styles/pager.css");

/// The page navigation requested by a pager button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAction {
	/// Jump to the first page.
	First,
	/// Move to the previous page.
	Previous,
	/// Move to the next page.
	Next,
	/// Jump to the last page.
	Last,
	/// Select a zero-based page index.
	Page(usize),
	/// Load the next page of a "show more" row.
	More,
}

/// The pager's central presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PagerKind {
	/// A live record range.
	#[default]
	Range,
	/// Numbered page buttons.
	Pages,
	/// Dot buttons named by page number.
	Dots,
}

/// Accessible labels for pager controls.
#[derive(Clone, Debug)]
pub struct PagerLabels {
	/// First page button.
	pub first:    String,
	/// Previous page button.
	pub previous: String,
	/// Next page button.
	pub next:     String,
	/// Last page button.
	pub last:     String,
	/// Prefix used to name a page button.
	pub page:     String,
}
impl Default for PagerLabels {
	fn default() -> Self {
		Self {
			first:    aiden_i18n::tr!("pager.first").into(),
			previous: aiden_i18n::tr!("pager.previous").into(),
			next:     aiden_i18n::tr!("pager.next").into(),
			last:     aiden_i18n::tr!("pager.last").into(),
			page:     aiden_i18n::tr!("pager.page").into(),
		}
	}
}

/// One slot of a [`PagerFace`]'s page strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PagerSlot {
	/// A page number (`n`, 1-based) with its formatted text and accessible
	/// label.
	Page {
		/// The page it goes to.
		n:     usize,
		/// Its drawn text (digits grouped).
		text:  String,
		/// Its accessible label.
		label: String,
	},
	/// An ellipsis gap.
	Gap,
}

/// A [`PagerFace`]'s ‹ or › step.
#[derive(Clone, PartialEq, Eq)]
pub struct PagerStep {
	/// Its accessible label.
	pub label: String,
	/// The page it goes to; `None` at a bound (drawn dim and inert).
	pub go:    Option<usize>,
	/// The chevron it draws.
	pub icon:  AnyIcon,
}

/// The more row of a [`PagerFace`].
#[derive(Clone, PartialEq, Eq)]
pub enum PagerMore {
	/// Nothing left: the "all shown" text.
	Done(String),
	/// A "show more" row: its text, the trailing "left" text, whether it is
	/// loading (a spinner, and it sends nothing) and its chevron.
	More {
		/// The button's text.
		text:    String,
		/// The dim text after it, when pages or items are left.
		left:    Option<String>,
		/// Loading: a spinner in place of the chevron.
		loading: bool,
		/// The chevron it draws.
		icon:    AnyIcon,
	},
}

/// The pager's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PagerVariant {
	/// "12–24 of 312" with a ‹ › capsule.
	#[default]
	Range,
	/// Numbered pages with gaps.
	Pages,
	/// A "Show 50 more" row.
	More,
}

/// A pager strip's model: its variant, its range/window/more data and the
/// classes its parts stamp. A host that computes one mounts the same retained
/// renderer ([`Pager::face`]) rather than drawing its own steps and pages.
#[derive(Clone, PartialEq, Eq)]
pub struct PagerFace {
	/// Range, numbered pages or a more row.
	pub variant: PagerVariant,
	/// The classes its parts stamp.
	pub skin:    PagerSkin,
	/// `range`: the dim lead, the strong range and the dim tail.
	pub range:   (String, String, String),
	/// `range`/`pages`: the ‹ step.
	pub prev:    Option<PagerStep>,
	/// `range`/`pages`: the › step.
	pub next:    Option<PagerStep>,
	/// `pages`: the shown window.
	pub slots:   Vec<PagerSlot>,
	/// `pages`: the `data-w` slot width (the widest number's digit count).
	pub width:   usize,
	/// `pages`: the current page.
	pub page:    usize,
	/// Loading: a spinner after the range and in the current pill.
	pub loading: bool,
	/// `more`: the row.
	pub more:    Option<PagerMore>,
}

/// The classes a [`PagerFace`] stamps; the caller supplies them, so a host
/// keeps its own stylesheet instead of the kit's `.kit-pager`. The default
/// stamps nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PagerSkin {
	/// The `range` row.
	pub range: &'static str,
	/// The range's dim lead.
	pub pre:   &'static str,
	/// The range's strong count.
	pub cur:   &'static str,
	/// The range's dim tail.
	pub of:    &'static str,
	/// The `range` steps' capsule.
	pub steps: &'static str,
	/// A ‹ or › step.
	pub step:  &'static str,
	/// The ‹ step's own class.
	pub prev:  &'static str,
	/// The › step's own class.
	pub next:  &'static str,
	/// The capsule's hairline.
	pub sep:   &'static str,
	/// The `pages` slot row.
	pub list:  &'static str,
	/// A `pages` slot.
	pub slot:  &'static str,
	/// A slot's number.
	pub num:   &'static str,
	/// A gap slot.
	pub gap:   &'static str,
	/// The current slot.
	pub on:    &'static str,
	/// The busy current slot.
	pub busy:  &'static str,
	/// A step at a bound.
	pub off:   &'static str,
	/// The spinner ring.
	pub orbit: &'static str,
	/// The `more` row's button.
	pub more:  &'static str,
	/// The more button's icon.
	pub ic:    &'static str,
	/// The more button's text.
	pub t:     &'static str,
	/// The text after the more button.
	pub left:  &'static str,
	/// The "all shown" text.
	pub done:  &'static str,
	/// The dot before the "left" text.
	pub dot:   &'static str,
}
/// The retained pager is [`Pager<()>`], whose [`PageAction`] is emitted on
/// navigation.
pub struct Pager<A: 'static = ()> {
	icons:   [Option<AnyIcon>; 4],
	kind:    PagerKind,
	class:   String,
	labels:  PagerLabels,
	pages:   Vec<usize>,
	current: usize,
	/// The strip presentation, when a wire kind computes one ([`PagerFace`]).
	face:    Option<PagerFace>,
	_marker: PhantomData<fn() -> A>,
}
impl<A: 'static> Default for Pager<A> {
	fn default() -> Self {
		Self {
			icons:   [None, None, None, None],
			kind:    PagerKind::Range,
			class:   String::new(),
			labels:  PagerLabels::default(),
			pages:   Vec::new(),
			current: 0,
			face:    None,
			_marker: PhantomData,
		}
	}
}
impl<A: 'static> Pager<A> {
	/// Sets icons for first, previous, next and last, in that order.
	#[must_use]
	pub fn icons(
		mut self,
		first: impl IconSet,
		previous: impl IconSet,
		next: impl IconSet,
		last: impl IconSet,
	) -> Self {
		self.icons = [Some(first.any()), Some(previous.any()), Some(next.any()), Some(last.any())];
		self
	}

	/// Chooses range, numbered pages or dot navigation.
	#[must_use]
	pub const fn kind(mut self, kind: PagerKind) -> Self {
		self.kind = kind;
		self
	}

	/// Sets the zero-based page indices shown in a numbered or dot pager.
	#[must_use]
	pub fn pages(mut self, pages: Vec<usize>, current: usize) -> Self {
		self.pages = pages;
		self.current = current;
		self
	}

	/// Adds an application styling class.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = class.into();
		self
	}

	/// Sets accessible control labels.
	#[must_use]
	pub fn labels(mut self, labels: PagerLabels) -> Self {
		self.labels = labels;
		self
	}

	/// Draws a [`PagerFace`] strip instead of the navigation footer: the
	/// canonical pager renders the wire pager's steps, page window and more
	/// row from this model.
	#[must_use]
	pub fn face(mut self, face: Option<PagerFace>) -> Self {
		self.face = face;
		self
	}
}

/// Pager nodes exposed for dynamic labels, disabled states and go-to controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagerHandle {
	/// The containing footer slot.
	pub root:  NodeId,
	/// First, previous, next and last buttons.
	pub nav:   [NodeId; 4],
	/// Live range label or page buttons container.
	pub label: NodeId,
	/// Slot for a go-to field.
	pub goto:  NodeId,
	/// Slot for trailing selection statistics.
	pub stats: NodeId,
}
impl Handle for PagerHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}
impl PagerHandle {
	/// Updates the live range label using one-based record numbers.
	pub fn set_range(self, doc: &mut Document, first: u64, last: u64, total: u64) {
		doc.set_text(
			self.label,
			&aiden_i18n::tr!("pager.range", first = first, last = last, total = total),
		);
	}

	/// Marks the current zero-based page in a numbered or dot pager.
	pub fn set_page(self, doc: &mut Document, current: usize) {
		let children = doc.children(self.label).to_vec();
		for node in children {
			let selected = doc
				.attr(node, "data-page")
				.and_then(|value| value.text())
				.and_then(|value| value.parse::<usize>().ok())
				== Some(current);
			if selected {
				doc.set_attr(node, "aria-current", "page");
			} else {
				doc.remove_attr(node, "aria-current");
			}
		}
	}

	/// Mounts a numeric go-to field with the caller's accessible label.
	pub fn goto_field(self, doc: &mut Document, label: &str) -> crate::NumberHandle {
		let root = doc.mount_component::<crate::NumberField<()>>(
			self.goto,
			crate::NumberField::default()
				.empty()
				.placeholder(label)
				.label(label)
				.sm(true),
		);
		doc.component_state::<crate::NumberField<()>>(root)
			.expect("a just-mounted number field has state")
			.handle()
	}
}
/// The current payload of a pager node's one stable click listener: the
/// typed action it emits (`None` when inert) and whether the click stops
/// here (a strip) or bubbles (a footer).
struct PagerHit {
	action: Option<PageAction>,
	stop:   bool,
}

/// Appends a pager node: `tag` with its non-empty `classes`.
fn pager_node(doc: &mut Document, parent: NodeId, tag: Tag, classes: &[&str]) -> NodeId {
	let el = doc.create(tag);
	for &class in classes {
		if !class.is_empty() {
			doc.add_class(el, class);
		}
	}
	doc.append(parent, el);
	el
}

/// Sets pager node `el`'s payload and installs its one stable click listener
/// on the first call; later calls overwrite the payload in place, so a node
/// disabled in a later patch emits nothing.
fn pager_action(doc: &mut Document, el: NodeId, action: Option<PageAction>, stop: bool) {
	if let Some(hit) = doc.state_mut::<PagerHit>(el) {
		hit.action = action;
		hit.stop = stop;
		return;
	}
	if !doc.contains(el) {
		return;
	}
	doc.set_state(el, PagerHit { action, stop });
	doc.on_event(el, EventKind::Click, move |doc, ev| {
		let Some((action, stop)) = doc.state::<PagerHit>(el).map(|hit| (hit.action, hit.stop)) else {
			return;
		};
		let Some(action) = action else {
			return;
		};
		doc.emit(el, action);
		if stop {
			ev.stop();
		}
	});
}

/// Opaque retained state of a mounted [`Pager`]: its footer handle and page
/// row, or its strip [`PagerFace`], the face last drawn and the nodes of
/// its skeleton. Public so [`RetainedComponent::State`] is nameable; its
/// fields stay private.
pub struct PagerState {
	handle: PagerHandle,
	kind:   PagerKind,
	pages:  Vec<usize>,
	/// The strip presentation, when this pager wears a [`PagerFace`].
	face:   Option<PagerFace>,
	/// The [`PagerFace`] last drawn: an unchanged patch stays idle.
	drawn:  Option<PagerFace>,
	/// The strip's drawn skeleton.
	dom:    FaceDom,
}

/// A page strip slot's semantic key: a page or the nth gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotKey {
	Page(usize),
	Gap(usize),
}

/// One drawn strip slot.
struct SlotDom {
	key:   SlotKey,
	node:  NodeId,
	num:   Option<NodeId>,
	orbit: Option<NodeId>,
}

/// The nodes of a strip pager's skeleton, kept between patch passes.
#[derive(Default)]
struct FaceDom {
	built:      Option<PagerVariant>,
	range:      Option<NodeId>,
	separator:  Option<NodeId>,
	prev:       Option<NodeId>,
	next:       Option<NodeId>,
	list:       Option<NodeId>,
	slots:      Vec<SlotDom>,
	/// The more row's shape: `Some(true)` the "all shown" text, `Some(false)`
	/// the button.
	more_shape: Option<bool>,
	done:       Option<NodeId>,
	more:       Option<NodeId>,
	ic:         Option<NodeId>,
	icon:       Option<NodeId>,
	orbit:      Option<NodeId>,
	text:       Option<NodeId>,
	left:       Option<NodeId>,
	left_n:     Option<NodeId>,
}

impl PagerState {
	/// Builds a pager's state under `root` (its host element): a [`PagerFace`]
	/// strip, else the footer's navigation, label, go-to and trailing slots.
	fn build(doc: &mut Document, root: NodeId, props: Pager<()>) -> Self {
		if props.face.is_some() {
			return Self {
				handle: PagerHandle { root, nav: [root; 4], label: root, goto: root, stats: root },
				kind:   PagerKind::Range,
				pages:  Vec::new(),
				face:   props.face,
				drawn:  None,
				dom:    FaceDom::default(),
			};
		}
		let mut nodes: Vec<NodeId> = Vec::with_capacity(4);
		let mut label = None;
		for (i, (action, name)) in [
			(PageAction::First, &props.labels.first),
			(PageAction::Previous, &props.labels.previous),
			(PageAction::Next, &props.labels.next),
			(PageAction::Last, &props.labels.last),
		]
		.into_iter()
		.enumerate()
		{
			if i == 2 {
				let node = doc.create(Tag::Span);
				doc.add_class(node, "kit-pager-label");
				doc.set_attr(node, "aria-live", "polite");
				doc.append(root, node);
				Pager::<()>::build_pages(doc, node, &props);
				label = Some(node);
			}
			let button = pager_node(doc, root, Tag::Button, &["kit-pager-nav", "icon-btn"]);
			pager_action(doc, button, Some(action), false);
			doc.set_attr(button, "part", "nav");
			doc.set_attr(button, "aria-label", name.clone());
			if let Some(icon) = props.icons[i] {
				super::decorative_icon(doc, icon, button);
			} else {
				doc.append_text(button, name);
			}
			nodes.push(button);
		}
		let goto = doc.create(Tag::Span);
		doc.add_class(goto, "kit-pager-goto");
		doc.append(root, goto);
		let spacer = doc.create(Tag::Span);
		doc.add_class(spacer, "kit-pager-spacer");
		doc.append(root, spacer);
		let stats = doc.create(Tag::Span);
		doc.add_class(stats, "kit-pager-stats");
		doc.append(root, stats);
		Self {
			handle: PagerHandle {
				root,
				nav: [nodes[0], nodes[1], nodes[2], nodes[3]],
				label: label.expect("pager label"),
				goto,
				stats,
			},
			kind:   props.kind,
			pages:  props.pages.clone(),
			face:   None,
			drawn:  None,
			dom:    FaceDom::default(),
		}
	}
}

impl Pager<()> {
	/// The handle of a mounted retained pager (its slots and nav buttons),
	/// read without a DOM scan.
	pub fn handle(doc: &Document, root: NodeId) -> Option<PagerHandle> {
		doc.component_state::<Pager<()>>(root)
			.map(|state| state.handle)
	}

	/// Mounts the canonical pager into an existing `root` (the host's own
	/// element) as a retained component, so a wire kind mounts it into its
	/// own element and skins it, drawing no pager of its own.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> PagerHandle {
		if self.face.is_none() {
			doc.add_class(root, "kit-pager");
			for name in self.class.split_whitespace() {
				doc.add_class(root, name);
			}
		}
		let state = PagerState::build(doc, root, self);
		let handle = state.handle;
		doc.attach_component::<Pager<()>>(root, state);
		handle
	}

	/// Rebuilds the page buttons under the label slot for a numbered or dot
	/// pager (a range pager's label holds the caller's text).
	fn build_pages(doc: &mut Document, label: NodeId, props: &Pager<()>) {
		if props.kind == PagerKind::Range {
			doc.reconcile_children::<usize, ()>(
				label,
				std::iter::empty(),
				|_, _, _, _| unreachable!(),
				|_, _, _, _| {},
			);
			return;
		}
		let kind = props.kind;
		let current = props.current;
		let page_label = props.labels.page.clone();
		doc.reconcile_children(
			label,
			props.pages.iter().copied().map(|index| (label, index, ())),
			move |doc, parent, &index, _| {
				let classes: &[&str] = if kind == PagerKind::Dots {
					&["kit-pager-page", "kit-pager-dot"]
				} else {
					&["kit-pager-page"]
				};
				let page = pager_node(doc, parent, Tag::Button, classes);
				pager_action(doc, page, Some(PageAction::Page(index)), false);
				doc.set_attr(page, "data-page", index.to_string());
				doc.set_attr(
					page,
					"aria-label",
					aiden_i18n::tr!(
						"pager.numbered",
						label = page_label.as_str(),
						number = index.saturating_add(1)
					),
				);
				if index == current {
					doc.set_attr(page, "aria-current", "page");
				} else {
					doc.remove_attr(page, "aria-current");
				}
				let text = if kind == PagerKind::Dots {
					"•".to_owned()
				} else {
					index.saturating_add(1).to_string()
				};
				doc.append_text(page, &text);
				page
			},
			move |doc, page, &index, _| {
				doc.toggle_class(page, "kit-pager-dot", kind == PagerKind::Dots);
				if index == current {
					doc.set_attr(page, "aria-current", "page");
				} else {
					doc.remove_attr(page, "aria-current");
				}
				let text = if kind == PagerKind::Dots {
					"•".to_owned()
				} else {
					index.saturating_add(1).to_string()
				};
				if doc.text_content(page) != text {
					doc.set_text(page, &text);
				}
			},
		);
	}
}

impl RetainedComponent for Pager<()> {
	type Action = PageAction;
	type Props<'a> = Pager<()>;
	type State = PagerState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("pager", &PAGER_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Pager<()>) -> (NodeId, PagerState) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		if props.face.is_none() {
			doc.add_class(root, "kit-pager");
			for name in props.class.split_whitespace() {
				doc.add_class(root, name);
			}
		}
		let state = PagerState::build(doc, root, props);
		(root, state)
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut PagerState, props: Pager<()>) {
		if props.face.is_some() {
			state.face = props.face;
			return;
		}
		if props.kind != state.kind || props.pages != state.pages {
			Self::build_pages(doc, state.handle.label, &props);
			state.kind = props.kind;
			state.pages = props.pages.clone();
		}
		state.handle.set_page(doc, props.current);
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut PagerState) {
		if state.face.is_some() {
			render_face(doc, root, state);
		}
	}
}

/// Draws a strip [`PagerFace`] into its host `root`, building the skeleton
/// for its variant once and patching it in place after (an unchanged face
/// stays idle).
fn render_face(doc: &mut Document, root: NodeId, state: &mut PagerState) {
	let Some(face) = state.face.as_ref() else {
		return;
	};
	if state.drawn.as_ref() == Some(face) {
		return;
	}
	let skin = &face.skin;
	if state.dom.built != Some(face.variant) {
		for child in doc.children(root).to_vec() {
			doc.remove(child);
		}
		state.dom = FaceDom { built: Some(face.variant), ..FaceDom::default() };
		match face.variant {
			PagerVariant::Range => {
				state.dom.range = Some(face_span(doc, root, skin.range));
				let steps = face_span(doc, root, skin.steps);
				let sep = face_span(doc, steps, skin.sep);
				doc.set_attr(sep, "aria-hidden", "true");
				state.dom.separator = Some(sep);
			},
			PagerVariant::Pages => {
				state.dom.list = Some(face_span(doc, root, skin.list));
			},
			PagerVariant::More => {},
		}
	}
	if let Some(range) = state.dom.range {
		face_draw_range(doc, range, skin, face);
	}
	if let Some(middle) = state.dom.separator.or(state.dom.list) {
		let parent = doc.parent(middle).expect("mounted pager strip");
		for (slot, step, class, before) in [
			(&mut state.dom.prev, face.prev.as_ref(), skin.prev, Some(middle)),
			(&mut state.dom.next, face.next.as_ref(), skin.next, None),
		] {
			if let Some(step) = step {
				let node = *slot.get_or_insert_with(|| {
					let node = face_step(doc, parent, skin, class, step.icon);
					if before.is_some() {
						doc.insert_before(parent, node, before);
					}
					node
				});
				face_step_patch(doc, node, skin, step);
			} else if let Some(node) = slot.take() {
				doc.remove(node);
			}
		}
	}
	if let Some(list) = state.dom.list {
		face_patch_pages(doc, list, skin, face, &mut state.dom.slots);
	}
	if face.variant == PagerVariant::More {
		face_patch_more(doc, root, skin, face, &mut state.dom);
	}
	state.drawn = state.face.clone();
}

/// Appends a `span.<class>` to `parent`.
fn face_span(doc: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = doc.create(Tag::Span);
	if !class.is_empty() {
		doc.add_class(el, class);
	}
	doc.append(parent, el);
	el
}

/// Appends a pager step (`role=button`, its chevron).
fn face_step(
	doc: &mut Document,
	parent: NodeId,
	skin: &PagerSkin,
	own: &str,
	icon: AnyIcon,
) -> NodeId {
	let el = pager_node(doc, parent, Tag::Span, &[skin.step, own]);
	doc.set_attr(el, "role", "button");
	super::decorative_icon(doc, icon, el);
	el
}

/// Points step `el` at the page `step` now goes to: its one stable listener
/// takes the latest payload, so a step disabled in a later patch is inert.
fn face_step_patch(doc: &mut Document, el: NodeId, skin: &PagerSkin, step: &PagerStep) {
	let icon = aiden_icons::IconHandle { root: doc.children(el)[0] };
	if icon.current(doc) != Some(step.icon) {
		icon.show(doc, step.icon);
	}
	doc.patch_attr(el, "aria-label", &step.label);
	pager_action(doc, el, step.go.map(PageAction::Page), true);
	face_arm(doc, el, skin.off, step.go);
}

/// Enables step `el` to go to page `to`, or disables it at a bound.
fn face_arm(doc: &mut Document, el: NodeId, off: &str, to: Option<usize>) {
	if !off.is_empty() {
		doc.toggle_class(el, off, to.is_none());
	}
	if let Some(to) = to {
		doc.set_attr(el, "data-go", to.to_string());
		doc.remove_attr(el, "aria-disabled");
	} else {
		doc.remove_attr(el, "data-go");
		doc.set_attr(el, "aria-disabled", "true");
	}
}

/// Appends the turning ring (`span.<orbit> > i`) to `parent`, returning it.
fn face_orbit(doc: &mut Document, parent: NodeId, orbit: &str) -> NodeId {
	let ring = face_span(doc, parent, orbit);
	doc.set_attr(ring, "aria-hidden", "true");
	let dot = doc.create(Tag::I);
	doc.append(ring, dot);
	ring
}

/// Draws the `range` text, then the spinner while loading.
fn face_draw_range(doc: &mut Document, range: NodeId, skin: &PagerSkin, face: &PagerFace) {
	let mut items: Vec<(NodeId, u8, (&'static str, &str))> = Vec::with_capacity(4);
	for (key, (class, text)) in [
		(0u8, (skin.pre, face.range.0.as_str())),
		(1u8, (skin.cur, face.range.1.as_str())),
		(2u8, (skin.of, face.range.2.as_str())),
	] {
		if !text.is_empty() {
			items.push((range, key, (class, text)));
		}
	}
	if face.loading {
		items.push((range, 3u8, (skin.orbit, "")));
	}
	doc.reconcile_children(
		range,
		items,
		|doc, parent, &key, &(class, text)| {
			if key == 3 {
				face_orbit(doc, parent, class)
			} else {
				let s = face_span(doc, parent, class);
				doc.append_text(s, text);
				s
			}
		},
		|doc, node, &key, &(class, text)| {
			if key != 3 {
				if !class.is_empty() {
					doc.add_class(node, class);
				}
				if doc.text_content(node) != text {
					doc.set_text(node, text);
				}
			}
		},
	);
}

/// Patches the `pages` strip in place, keyed by semantic slot (a page, or the
/// nth gap), so existing pills and gaps keep their nodes.
fn face_patch_pages(
	doc: &mut Document,
	list: NodeId,
	skin: &PagerSkin,
	face: &PagerFace,
	slots: &mut Vec<SlotDom>,
) {
	doc.set_attr(list, "data-w", face.width.to_string());
	let mut old = std::mem::take(slots);
	let mut next = Vec::with_capacity(face.slots.len());
	let mut gap = 0usize;
	let mut cursor = 0usize;
	for slot in &face.slots {
		let key = match slot {
			PagerSlot::Page { n, .. } => SlotKey::Page(*n),
			PagerSlot::Gap => {
				let key = SlotKey::Gap(gap);
				gap += 1;
				key
			},
		};
		let mut dom = match old.iter().position(|s| s.key == key) {
			Some(i) => old.remove(i),
			None => slot_new(doc, list, skin, key, slot),
		};
		slot_patch(doc, list, skin, face, key, slot, &mut dom, &mut cursor);
		next.push(dom);
	}
	for dom in old {
		if doc.contains(dom.node) {
			doc.remove(dom.node);
		}
	}
	*slots = next;
}

/// Creates a strip slot node for `key`.
fn slot_new(
	doc: &mut Document,
	list: NodeId,
	skin: &PagerSkin,
	key: SlotKey,
	slot: &PagerSlot,
) -> SlotDom {
	match (key, slot) {
		(SlotKey::Page(_), PagerSlot::Page { text, label, .. }) => {
			let node = pager_node(doc, list, Tag::Span, &[skin.slot]);
			doc.set_attr(node, "role", "button");
			doc.set_attr(node, "aria-label", label.clone());
			let num = face_span(doc, node, skin.num);
			doc.append_text(num, text);
			SlotDom { key, node, num: Some(num), orbit: None }
		},
		_ => {
			let node = pager_node(doc, list, Tag::Span, &[skin.slot, skin.gap]);
			doc.set_attr(node, "aria-hidden", "true");
			doc.append_text(node, "…");
			SlotDom { key, node, num: None, orbit: None }
		},
	}
}

/// Patches slot `dom`'s order in `list` and its state at `face.page`.
fn slot_patch(
	doc: &mut Document,
	list: NodeId,
	skin: &PagerSkin,
	face: &PagerFace,
	key: SlotKey,
	slot: &PagerSlot,
	dom: &mut SlotDom,
	cursor: &mut usize,
) {
	let node = dom.node;
	let before = doc.children(list).get(*cursor).copied();
	if before != Some(node) {
		doc.insert_before(list, node, before);
	}
	*cursor += 1;
	let (SlotKey::Page(n), PagerSlot::Page { text, label, .. }) = (key, slot) else {
		return;
	};
	doc.set_attr(node, "aria-label", label.clone());
	if let Some(num) = dom.num {
		doc.set_text(num, text);
	}
	let on = n == face.page;
	let busy = on && face.loading;
	doc.toggle_class(node, skin.on, on);
	doc.toggle_class(node, skin.busy, busy);
	pager_action(doc, node, (!on).then(|| PageAction::Page(n)), true);
	if on {
		doc.set_attr(node, "aria-current", "page");
		doc.remove_attr(node, "data-go");
	} else {
		doc.remove_attr(node, "aria-current");
		doc.set_attr(node, "data-go", n.to_string());
	}
	if busy {
		if dom.orbit.is_none() {
			dom.orbit = Some(face_orbit(doc, node, skin.orbit));
		}
	} else if let Some(orbit) = dom.orbit.take() {
		doc.remove(orbit);
	}
}

/// Patches the `more` row in place, rebuilding only when its shape flips
/// between the "all shown" text and the button.
fn face_patch_more(
	doc: &mut Document,
	root: NodeId,
	skin: &PagerSkin,
	face: &PagerFace,
	dom: &mut FaceDom,
) {
	match face.more.as_ref() {
		Some(PagerMore::Done(text)) => {
			if dom.more_shape != Some(true) {
				for child in doc.children(root).to_vec() {
					doc.remove(child);
				}
				*dom = FaceDom { built: Some(PagerVariant::More), ..FaceDom::default() };
				dom.more_shape = Some(true);
				dom.done = Some(face_span(doc, root, skin.done));
			}
			if let Some(done) = dom.done {
				doc.set_text(done, text);
			}
		},
		Some(PagerMore::More { text, left, loading, icon }) => {
			if dom.more_shape != Some(false) {
				for child in doc.children(root).to_vec() {
					doc.remove(child);
				}
				*dom = FaceDom { built: Some(PagerVariant::More), ..FaceDom::default() };
				let btn = pager_node(doc, root, Tag::Span, &[skin.more]);
				doc.set_attr(btn, "role", "button");
				let ic = face_span(doc, btn, skin.ic);
				doc.set_attr(ic, "aria-hidden", "true");
				dom.more = Some(btn);
				dom.ic = Some(ic);
				dom.text = Some(face_span(doc, btn, skin.t));
				dom.more_shape = Some(false);
			}
			let btn = dom.more.expect("more button");
			let ic = dom.ic.expect("more icon");
			pager_action(doc, btn, (!*loading).then_some(PageAction::More), true);
			doc.toggle_class(btn, skin.busy, *loading);
			if *loading {
				doc.remove_attr(btn, "data-act");
				doc.set_attr(btn, "aria-disabled", "true");
				if let Some(icon) = dom.icon.take() {
					doc.remove(icon);
				}
				if dom.orbit.is_none() {
					dom.orbit = Some(face_orbit(doc, ic, skin.orbit));
				}
			} else {
				doc.remove_attr(btn, "aria-disabled");
				doc.set_attr(btn, "data-act", "more");
				if let Some(orbit) = dom.orbit.take() {
					doc.remove(orbit);
				}
				if dom.icon.is_none() {
					dom.icon = Some(super::decorative_icon(doc, *icon, ic));
				}
			}
			if let Some(t) = dom.text {
				doc.set_text(t, text);
			}
			match left {
				Some(left) => {
					if dom.left.is_none() {
						let row = face_span(doc, root, skin.left);
						let dot = face_span(doc, row, skin.dot);
						doc.set_attr(dot, "aria-hidden", "true");
						doc.append_text(dot, "·");
						dom.left = Some(row);
						dom.left_n = Some(doc.append_text(row, left));
					} else if let Some(n) = dom.left_n {
						doc.set_text(n, left);
					}
				},
				None => {
					if let Some(row) = dom.left.take() {
						doc.remove(row);
					}
					dom.left_n = None;
				},
			}
		},
		None => {},
	}
}

#[cfg(test)]
mod tests {
	use std::{cell::RefCell, rc::Rc};

	use aiden_icons::AnyIcon;
	use aiden_ui::{Document, InputEvent, Modifiers, Pointer, PointerButton};

	use super::*;

	/// A range face whose ‹ step goes to `go`.
	fn face(go: Option<usize>) -> PagerFace {
		PagerFace {
			variant: PagerVariant::Range,
			skin:    PagerSkin::default(),
			range:   (String::new(), "1–12".to_owned(), "of 312".to_owned()),
			prev:    Some(PagerStep { label: "Previous".to_owned(), go, icon: AnyIcon::default() }),
			next:    None,
			slots:   Vec::new(),
			width:   0,
			page:    1,
			loading: false,
			more:    None,
		}
	}

	/// Mounts `face` in a themed document logging the actions it reports, and
	/// returns the document with its root, log, and ‹ step.
	fn mount(face: PagerFace) -> (Document, Rc<RefCell<Vec<PageAction>>>, NodeId, NodeId) {
		let log = Rc::new(RefCell::new(Vec::new()));
		let mut doc = Document::new();
		crate::install(&mut doc, &[&crate::testing::GEIST]);
		doc.set_viewport(800.0, 600.0, 1.0);
		let body = doc.body();
		let root = doc.mount_component::<Pager<()>>(body, Pager::default().face(Some(face)));
		let actions = Rc::clone(&log);
		doc.on_action::<PageAction>(root, move |_, action| {
			actions.borrow_mut().push(*action);
			true
		});
		let steps = doc.children(root)[1];
		let prev = doc.children(steps)[0];
		doc.update(0.0);
		(doc, log, root, prev)
	}

	/// Presses and releases the pointer on `el`'s centre (a click).
	fn click(doc: &mut Document, el: NodeId) {
		let r = doc.rect(el).raw();
		let (x, y) = (r.center().x, r.center().y);
		let (pointer, mods) = (Pointer::MOUSE, Modifiers::default());
		let button = PointerButton::Primary;
		doc.handle_input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
		doc.handle_input(InputEvent::PointerUp { x, y, button, pointer, mods });
	}

	#[test]
	fn a_clicked_step_reports_its_latest_target_on_the_owner() {
		let (mut doc, log, root, prev) = mount(face(None));
		click(&mut doc, prev);
		assert!(log.borrow().is_empty(), "a bound step is inert");

		doc.patch_component::<Pager<()>>(root, Pager::default().face(Some(face(Some(5)))));
		doc.update(0.0);
		let steps = doc.children(root)[1];
		assert_eq!(doc.children(steps)[0], prev, "the same step node is patched");
		click(&mut doc, prev);
		assert_eq!(*log.borrow(), [PageAction::Page(5)], "the stable listener reports the target");

		doc.patch_component::<Pager<()>>(root, Pager::default().face(Some(face(None))));
		doc.update(0.0);
		click(&mut doc, prev);
		assert_eq!(*log.borrow(), [PageAction::Page(5)], "disabled again is inert");
	}
}
