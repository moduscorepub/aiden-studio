//! Breadcrumb navigation with optional middle folding.

use std::{marker::PhantomData, ops::Range};

use aiden_ui::{
	Document, EventKind, Handle, NodeId, RetainedComponent, Sheet, Tag,
	placement::Side,
	sheet,
	top_layer::{Anchor, AnchorPlacement, InputTrap, LayerTier},
};

use super::popup::{self, MenuItemSpec, MenuRow, MenuSpec, PopupAction, PopupPlace};

/// The [`Breadcrumbs`] component sheet (`:host`/`::part`).
pub const BREADCRUMBS_SHEET: Sheet = sheet!("kit-breadcrumbs.css", "../../styles/breadcrumbs.css");

/// What a [`Breadcrumbs`] reports: the crumb chosen, by its original index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreadcrumbsAction {
	/// The crumb with this original index was chosen.
	Select(usize),
}

/// Selects a breadcrumb by its original index.
/// A crumb's label and navigation state.
#[derive(Clone, Debug)]
pub struct Breadcrumb {
	/// Text shown in the trail and overflow menu.
	pub label:      String,
	/// Whether this item can be selected.
	pub selectable: bool,
	/// Whether this is the current location.
	pub current:    bool,
	/// Whether the item receives the arrival animation class.
	pub arrive:     bool,
}

/// One step of a trail's layout, in order, as [`crumb_plan`] yields it.
///
/// The plan is the trail's canonical composition: kit's retained
/// [`Breadcrumbs`] and the surface `breadcrumb` kind both draw from it, each
/// in its own markup (kit's sibling separators and `part`-exported crumbs;
/// the kind's `ol > li.bc-it` with the separator inside the item and its
/// `bc-*` wire classes), its own overflow menu (the canonical menu here, the
/// `menu` kind there) and its own `max` convention ([`crumb_fold`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrumbSlot {
	/// The crumb at this trail index.
	Crumb(usize),
	/// The overflow button replacing the folded middle.
	Overflow,
}

/// Counts either all visible slots or only the visible crumbs in a folded
/// trail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrumbLimit {
	/// The overflow button takes one of the visible slots.
	Slots(usize),
	/// The overflow button does not count against the visible crumb limit.
	Crumbs(usize),
}

/// Finds the middle to fold, or `0..0` when the trail fits or has no limit.
pub fn crumb_fold(len: usize, limit: CrumbLimit) -> Range<usize> {
	let (max, button) = match limit {
		CrumbLimit::Slots(max) => (max, 1),
		CrumbLimit::Crumbs(max) => (max, 0),
	};
	if max == 0 || len <= max {
		return 0..0;
	}
	let head = usize::from(max > 1);
	let tail = (max - head).saturating_sub(button);
	head..len - tail
}

/// Yields visible crumbs, with one overflow button in place of the range
/// from [`crumb_fold`].
pub fn crumb_plan(len: usize, hidden: Range<usize>) -> impl Iterator<Item = CrumbSlot> {
	(0..hidden.start)
		.map(CrumbSlot::Crumb)
		.chain((!hidden.is_empty()).then_some(CrumbSlot::Overflow))
		.chain((hidden.end..len).map(CrumbSlot::Crumb))
}

/// A breadcrumb trail; selecting an item reports its original index.
///
/// The retained trail is [`Breadcrumbs<()>`], whose [`BreadcrumbsAction`]
/// reports selections; the generic builder keeps the legacy callbacks for
/// imperative callers. The fold plan is [`crumb_fold`]/[`crumb_plan`], shared
/// with the surface `breadcrumb` kind.
pub struct Breadcrumbs<A: 'static = ()> {
	items:          Vec<Breadcrumb>,
	max:            usize,
	separator:      String,
	overflow_label: String,
	label:          String,
	menu_label:     Option<String>,
	_marker:        PhantomData<fn() -> A>,
}

impl<A: 'static> Default for Breadcrumbs<A> {
	fn default() -> Self {
		Self {
			items:          Vec::new(),
			max:            usize::MAX,
			separator:      "/".into(),
			overflow_label: aiden_i18n::tr!("breadcrumbs.overflow").into(),
			label:          aiden_i18n::tr!("breadcrumbs.label").into(),
			menu_label:     None,
			_marker:        PhantomData,
		}
	}
}

impl<A: 'static> Breadcrumbs<A> {
	/// Sets the items in path order.
	#[must_use]
	pub fn items(mut self, items: Vec<Breadcrumb>) -> Self {
		self.items = items;
		self
	}

	/// Sets the maximum number of visible items including the overflow button.
	#[must_use]
	pub fn max(mut self, max: usize) -> Self {
		self.max = max.max(3);
		self
	}

	/// Sets the visible separator between crumbs.
	#[must_use]
	pub fn separator(mut self, separator: impl Into<String>) -> Self {
		self.separator = separator.into();
		self
	}

	/// Names the folded-crumb menu button.
	#[must_use]
	pub fn overflow_label(mut self, label: impl Into<String>) -> Self {
		self.overflow_label = label.into();
		self
	}

	/// Names the breadcrumb navigation.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Sets the prefix for per-crumb menu button names.
	#[must_use]
	pub fn menu_label(mut self, label: impl Into<String>) -> Self {
		self.menu_label = Some(label.into());
		self
	}
}

impl<A: 'static> Breadcrumbs<A> {
	/// Replaces a trail's contents, letting the caller render each indexed
	/// crumb.
	pub fn render_with(
		self,
		doc: &mut Document,
		root: NodeId,
		mut item: impl FnMut(&mut Document, NodeId, usize, &Breadcrumb),
	) {
		doc.add_class(root, "kit-breadcrumbs");
		for child in doc.children(root).to_vec() {
			doc.remove(child);
		}
		for (index, crumb) in self.items.iter().enumerate() {
			item(doc, root, index, crumb);
		}
	}

	/// Replaces the contents of an existing navigation element.
	pub fn render(self, doc: &mut Document, root: NodeId) {
		doc.add_class(root, "kit-breadcrumbs");
		if !self.label.is_empty() {
			doc.set_attr(root, "aria-label", self.label.clone());
		}
		let props = Breadcrumbs::<()> {
			items:          self.items,
			max:            self.max,
			separator:      self.separator,
			overflow_label: self.overflow_label,
			label:          self.label,
			menu_label:     self.menu_label,
			_marker:        PhantomData,
		};
		Breadcrumbs::<()>::build(doc, root, &props);
		doc.receive_action::<PopupAction>(root, breadcrumbs_popup);
	}
}

/// Appends the glyph between two crumbs, exported as `::part(separator)`.
fn separator(ui: &mut Document, root: NodeId, text: &str) {
	let node = ui.create(Tag::Span);
	ui.add_class(node, "kit-crumb-separator");
	ui.set_attr(node, "part", "separator");
	ui.set_attr(node, "aria-hidden", "true");
	ui.append_text(node, text);
	ui.append(root, node);
}

/// A mounted breadcrumb navigation element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreadcrumbsHandle {
	/// The navigation element.
	pub root: NodeId,
}
impl Handle for BreadcrumbsHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}
/// The private binding sites of a breadcrumb trail.
struct CrumbSelect;
struct CrumbOverflow;

/// A crumb's overflow row chosen from the folded menu: reports its original
/// index as a [`BreadcrumbsAction::Select`].
fn breadcrumbs_popup(doc: &mut Document, node: NodeId, action: &PopupAction) -> bool {
	if let PopupAction::Menu(key) = action
		&& let Ok(index) = key.parse::<usize>()
	{
		doc.emit(node, BreadcrumbsAction::Select(index));
		return true;
	}
	false
}

/// Opens the folded crumbs as the canonical kit menu under `anchor`, its
/// choice reported through the trail's [`PopupAction`] receiver at `root`.
fn open_fold(
	doc: &mut Document,
	root: NodeId,
	anchor: NodeId,
	items: &[MenuItemSpec],
	label: &str,
) {
	let spec =
		MenuSpec { items: items.to_vec(), label: Some(label.to_owned()), ..MenuSpec::default() };
	popup::open_menu(
		doc,
		PopupPlace {
			owner:   root,
			home:    root,
			tier:    LayerTier::Menu,
			trap:    InputTrap::None,
			place:   Some(AnchorPlacement {
				anchor: Anchor::Node(anchor),
				prefer: Side::Below,
				gap:    4.0,
				margin: 8.0,
			}),
			invoker: Some(anchor),
			confine: None,
		},
		&spec,
	);
}

/// A crumb's comparable shape (forces a rebuild).
#[derive(PartialEq)]
struct CrumbShape {
	label:      String,
	selectable: bool,
	current:    bool,
	arrive:     bool,
}

/// What a mounted [`Breadcrumbs`] keeps: the trail shape built, so a patch
/// rebuilds the crumbs, their separators and the folded overflow button only
/// when one of them changes. Read from a live root with
/// [`Document::component_state`].
pub struct BreadcrumbsState {
	items:     Vec<CrumbShape>,
	max:       usize,
	separator: String,
	overflow:  String,
	label:     String,
}

impl Breadcrumbs<()> {
	/// Builds the trail's children into `root` (the one body mount and patch
	/// share): visible crumbs, separators and the folded overflow button,
	/// which opens the canonical menu.
	fn build(doc: &mut Document, root: NodeId, props: &Breadcrumbs<()>) {
		for child in doc.children(root).to_vec() {
			doc.remove(child);
		}
		let len = props.items.len();
		let hidden = crumb_fold(len, CrumbLimit::Slots(props.max));
		for slot in crumb_plan(len, hidden.clone()) {
			let CrumbSlot::Crumb(i) = slot else {
				separator(doc, root, &props.separator);
				let button = doc.create(Tag::Button);
				doc.add_class(button, "kit-crumb");
				doc.set_attr(button, "part", "crumb");
				doc.set_attr(button, "aria-label", props.overflow_label.clone());
				doc.set_attr(button, "aria-haspopup", "menu");
				doc.append_text(button, "…");
				doc.append(root, button);
				let items: Vec<MenuItemSpec> = props.items[hidden.clone()]
					.iter()
					.enumerate()
					.map(|(j, item)| {
						MenuItemSpec::Row(MenuRow {
							key: (j + hidden.start).to_string(),
							label: item.label.clone(),
							disabled: !item.selectable,
							..MenuRow::default()
						})
					})
					.collect();
				let label = props.overflow_label.clone();
				doc.bind_event::<CrumbOverflow, _>(button, EventKind::Click, move |doc, _| {
					open_fold(doc, root, button, &items, &label);
				});
				continue;
			};
			let item = &props.items[i];
			if i > 0 {
				separator(doc, root, &props.separator);
			}
			let node = doc.create(if item.selectable && !item.current {
				Tag::Button
			} else {
				Tag::Span
			});
			doc.add_class(node, "kit-crumb");
			doc.set_attr(node, "part", "crumb");
			if item.current {
				doc.add_class(node, "kit-crumb-current");
				doc.set_attr(node, "aria-current", "page");
			}
			if item.arrive {
				doc.add_class(node, "kit-crumb-arrive");
			}
			let text = doc.create(Tag::Span);
			doc.append_text(text, &item.label);
			doc.append(node, text);
			doc.append(root, node);
			if item.selectable && !item.current {
				doc.bind_event::<CrumbSelect, _>(node, EventKind::Click, move |doc, _| {
					doc.emit(node, BreadcrumbsAction::Select(i));
				});
			}
		}
	}
}

/// The trail's comparable shape.
fn shape(props: &Breadcrumbs<()>) -> Vec<CrumbShape> {
	props
		.items
		.iter()
		.map(|item| CrumbShape {
			label:      item.label.clone(),
			selectable: item.selectable,
			current:    item.current,
			arrive:     item.arrive,
		})
		.collect()
}

impl RetainedComponent for Breadcrumbs<()> {
	type Action = BreadcrumbsAction;
	type Props<'a> = Breadcrumbs<()>;
	type State = BreadcrumbsState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("breadcrumbs", &BREADCRUMBS_SHEET));

	fn mount(
		doc: &mut Document,
		parent: NodeId,
		props: Breadcrumbs<()>,
	) -> (NodeId, BreadcrumbsState) {
		let root = doc.create(Tag::Nav);
		doc.add_class(root, "kit-breadcrumbs");
		doc.set_attr(root, "aria-label", props.label.clone());
		doc.append(parent, root);
		Self::build(doc, root, &props);
		doc.receive_action::<PopupAction>(root, breadcrumbs_popup);
		let state = BreadcrumbsState {
			items:     shape(&props),
			max:       props.max,
			separator: props.separator.clone(),
			overflow:  props.overflow_label.clone(),
			label:     props.label.clone(),
		};
		(root, state)
	}

	fn patch(
		doc: &mut Document,
		root: NodeId,
		state: &mut BreadcrumbsState,
		props: Breadcrumbs<()>,
	) {
		let items = shape(&props);
		if items != state.items
			|| props.max != state.max
			|| props.separator != state.separator
			|| props.overflow_label != state.overflow
			|| props.label != state.label
		{
			Self::build(doc, root, &props);
			state.items = items;
			state.max = props.max;
			state.separator = props.separator.clone();
			state.overflow = props.overflow_label.clone();
			state.label = props.label.clone();
		}
	}
}
