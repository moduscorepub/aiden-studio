//! The Accessibility panel (the full tree, virtualized, as a `role=tree`)
//! and the Elements sidebar's Accessibility pane (the selected element's
//! node and its ancestors).
//!
//! Rows: click selects the element (`$0`), the disclosure folds, hovering
//! highlights the element in the inspected window; ↑↓ move, ←→ fold and
//! unfold (← on a leaf goes to the parent), ⏎ reveals the element in the
//! Elements panel.

use std::{cell::RefCell, rc::Rc};

use aiden_kit::{
	Empty, Selection, TreeDriver, TreeNav, TreeNavAction, TreeNavRow, TreeNodes, TreeSelectMode,
	rows::VirtualList,
};
use aiden_ui::{Document, EventKind, Key, NodeId, Tag, css::Property, ui};

use super::{Detail, Request, Row};
use crate::{
	link::{Highlight, Request as Top, SideTab, Tab},
	view::{FrontState, Hosts, with_front},
};

/// Row pitch in CSS px.
const STRIDE: f32 = 20.0;

/// Indent per level in CSS px.
const INDENT: f32 = 12.0;

/// Shared row data for virtual accessibility rows.
struct RowSource {
	tree:     NodeId,
	rows:     Vec<Row>,
	selected: Option<usize>,
}

/// A mounted row's elements and what they show.
pub struct Slot {
	/// The disclosure triangle.
	tw:     NodeId,
	/// The role.
	role:   NodeId,
	/// The name.
	name:   NodeId,
	/// The states.
	state:  NodeId,
	/// The row and selection shown (`None`: never filled).
	shown:  Option<(Row, bool)>,
	/// Shared row data.
	source: Rc<RefCell<RowSource>>,
}

/// Builds a row's children.
fn create_row(ui: &mut Document, node: NodeId, source: Rc<RefCell<RowSource>>) -> Slot {
	ui.add_class(node, "dt-ax-row");
	ui.set_attr(node, "role", "treeitem");
	let span = |ui: &mut Document, class: &str| {
		let s = ui.create(Tag::Span);
		ui.add_class(s, class);
		ui.append(node, s);
		s
	};
	let tw = span(ui, "dt-tw");
	ui.set_attr(tw, "aria-hidden", "true");
	let role = span(ui, "dt-ax-role");
	let name = span(ui, "dt-ax-name");
	let state = span(ui, "dt-ax-states");
	Slot { tw, role, name, state, shown: None, source }
}

/// Shows published row `row` in `node`.
fn fill_row(ui: &mut Document, node: NodeId, slot: &mut Slot, row: usize) {
	let source = slot.source.borrow();
	let Some(r) = source.rows.get(row) else {
		return;
	};
	let sel = source.selected == Some(row);
	ui.set_attr(node, "id", format!("tree-{:?}-{row}", source.tree));
	if slot
		.shown
		.as_ref()
		.is_some_and(|(s, on)| s == r && *on == sel)
	{
		return;
	}
	ui.toggle_class(node, "sel", sel);
	ui.set_attr(node, "aria-selected", if sel { "true" } else { "false" });
	ui.set_attr(node, "aria-level", (r.depth + 1).to_string());
	if r.kids {
		ui.set_attr(node, "aria-expanded", if r.open { "true" } else { "false" });
	} else {
		ui.remove_attr(node, "aria-expanded");
	}
	ui.toggle_class(slot.tw, "kids", r.kids);
	ui.toggle_class(slot.tw, "open", r.open);
	ui.style(slot.tw)
		.set(Property::MarginLeft, f32::from(r.depth) * INDENT);
	ui.set_text(slot.role, &r.role);
	ui.toggle_class(slot.name, "none", r.name.is_empty());
	ui.set_text(slot.name, if r.name.is_empty() { "" } else { &r.name });
	ui.set_text(slot.state, &r.states);
	ui.set_attr(
		node,
		"aria-label",
		aiden_i18n::tr!("inspect.a11y.row_label", role = &r.role, name = &r.name)
			.trim()
			.to_owned(),
	);
	slot.shown = Some((r.clone(), sel));
}

/// The mounted Accessibility panel and pane.
pub struct Panel {
	/// Its root element.
	pub root:  NodeId,
	/// The row count label.
	count:     NodeId,
	/// The tree's rows.
	list:      VirtualList,
	/// Focusable tree.
	tree:      NodeId,
	/// Shared keyboard and selection state.
	nav:       TreeNav,
	selection: Selection<u64>,
	/// The rows shown.
	rows:      Vec<Row>,
	/// The selected row.
	selected:  Option<usize>,
	/// The row under the pointer.
	hover:     Option<usize>,
	/// The pane's body.
	pane:      NodeId,
	/// The detail the pane shows.
	detail:    Option<Detail>,
	/// The pane was rendered once.
	drawn:     bool,
	/// The model version rendered.
	seen:      u64,
	/// Shared row data read by virtual row fillers.
	source:    Rc<RefCell<RowSource>>,
}

impl Panel {
	/// Mounts the panel and the Elements sidebar pane into their hosts.
	pub fn mount(ui: &mut Document, hosts: &Hosts) -> Self {
		let host = hosts.panel(Tab::Accessibility);
		let (mut count, mut tree) = Default::default();
		let root = ui!(retain ui, host =>
			<div class="dt-ax">
				<div class="dt-toolbar">
					<span class="dt-ax-title">{aiden_i18n::tr!("inspect.a11y.accessibility_tree")}</span>
					<span class="dt-fill"/>
					<span ref={&mut count} class="dt-ax-count"/>
				</div>
				<div ref={&mut tree} class="dt-ax-tree dt-code" role="tree" tabindex="0"
					aria-label={aiden_i18n::tr!("inspect.a11y.accessibility_tree")}/>
			</div>
		);
		let source = Rc::new(RefCell::new(RowSource { tree, rows: Vec::new(), selected: None }));
		let list_source = Rc::clone(&source);
		let list = VirtualList::mount(
			ui,
			tree,
			STRIDE,
			"dt-rows",
			"tree-row",
			move |doc, node| create_row(doc, node, Rc::clone(&list_source)),
			fill_row,
		);
		ui.on(tree, EventKind::Click, |doc, ev| {
			let target = ev.target;
			with_front(doc, |doc, dt| {
				let p = &dt.panels.a11y;
				let Some(row) = p.list.row_at(doc, target) else {
					return;
				};
				let Some(r) = p.rows.get(row) else { return };
				let key = r.key;
				let toggle = doc.closest(target, ".dt-tw").is_some() && r.kids;
				let open = !r.open;
				if toggle {
					dt.send(Top::A11y(Request::Toggle { key, open }));
				} else {
					dt.send(Top::A11y(Request::Select(key)));
				}
			});
		});
		ui.on(tree, EventKind::DblClick, |doc, ev| {
			let target = ev.target;
			with_front(doc, |doc, dt| {
				let p = &dt.panels.a11y;
				let Some(row) = p.list.row_at(doc, target) else {
					return;
				};
				if let Some(node) = p.rows.get(row).and_then(|r| r.node) {
					dt.reveal_node(doc, node);
				}
			});
		});
		ui.on(tree, EventKind::PointerMove, |doc, ev| {
			let target = ev.target;
			with_front(doc, |doc, dt| {
				let p = &dt.panels.a11y;
				let row = p.list.row_at(doc, target);
				if row == p.hover {
					return;
				}
				let node = row.and_then(|i| p.rows.get(i)).and_then(|r| r.node);
				dt.panels.a11y.hover = row;
				dt.send(Top::Highlight(node.map(Highlight::Node)));
			});
		});
		ui.on(tree, EventKind::PointerLeave, |doc, _| {
			with_front(doc, |_, dt| {
				dt.panels.a11y.hover = None;
				dt.send(Top::Highlight(None));
			});
		});
		ui.on(tree, EventKind::KeyDown, |doc, ev| {
			if !ev.mods.primary
				&& !ev.mods.secondary
				&& !ev.mods.alt
				&& let Some(key) = ev.key
			{
				let now = ev.time;
				let mut handled = false;
				with_front(doc, |doc, dt| handled = step(doc, dt, key, now));
				if handled {
					ev.prevent();
					ev.stop();
				}
			}
		});
		let side = hosts.side(SideTab::Accessibility);
		let pane = ui.create(Tag::Div);
		ui.add_class(pane, "dt-ax-pane");
		ui.append(side, pane);
		ui.on(pane, EventKind::Click, |doc, ev| {
			let target = ev.target;
			with_front(doc, |doc, dt| {
				let Some(link) = doc.closest(target, "[data-crumb]") else {
					return;
				};
				let at = doc
					.attr(link, "data-crumb")
					.and_then(|v| v.text())
					.and_then(|t| t.parse().ok());
				let node = at.and_then(|i: usize| {
					dt.model()
						.a11y
						.detail
						.as_ref()
						.and_then(|d| d.path.get(i))
						.and_then(|c| c.node)
				});
				if let Some(node) = node {
					dt.send(Top::Select(Some(node)));
				}
			});
		});
		Self {
			root,
			count,
			list,
			tree,
			nav: TreeNav::default(),
			selection: Selection::new(),
			rows: Vec::new(),
			selected: None,
			hover: None,
			pane,
			detail: None,
			drawn: false,
			seen: u64::MAX,
			source,
		}
	}

	/// Renders what the agent published (the tree while the panel shows,
	/// the pane while it shows).
	pub(crate) fn render(ui: &mut Document, dt: &mut FrontState) {
		let view = dt.view();
		let tree = view.tab == Tab::Accessibility;
		let side = view.side_shows(SideTab::Accessibility);
		if !tree && !side {
			return;
		}
		let version = dt.model().a11y.version;
		if dt.panels.a11y.seen == version {
			return;
		}
		dt.panels.a11y.seen = version;
		let (rows, selected, detail) = {
			let m = dt.model();
			(m.a11y.rows.clone(), m.a11y.selected, m.a11y.detail.clone())
		};
		let moved = selected != dt.panels.a11y.selected;
		let p = &mut dt.panels.a11y;
		p.rows = rows;
		p.selected = selected;
		{
			let mut src = p.source.borrow_mut();
			src.rows.clone_from(&p.rows);
			src.selected = selected;
		}
		if let Some(key) = selected.and_then(|i| p.rows.get(i)).map(|r| r.key) {
			p.selection.select_only(key);
		} else {
			p.selection.clear();
		}
		let count = aiden_i18n::tr!("inspect.a11y.node_count", count = p.rows.len());
		ui.set_text(p.count, &count);
		p.list.set_len(ui, p.rows.len());
		p.list.pin(ui, selected);
		if let Some(row) = selected {
			ui.set_attr(p.tree, "aria-activedescendant", format!("tree-{:?}-{row}", p.tree));
		} else {
			ui.remove_attr(p.tree, "aria-activedescendant");
		}
		if moved && let Some(row) = selected {
			p.list.reveal(ui, row, aiden_ui::ScrollBlock::Nearest);
		}
		p.list.refill(ui, fill_row);
		if !p.drawn || p.detail != detail {
			render_pane(ui, p.pane, detail.as_ref());
			p.detail = detail;
			p.drawn = true;
		}
	}
}

/// The tree's keys; returns whether `key` was one.
fn step(ui: &mut Document, dt: &mut FrontState, key: Key, now: f64) -> bool {
	let p = &mut dt.panels.a11y;
	let keys: Vec<_> = p.rows.iter().map(|r| r.key).collect();
	let rows: Vec<_> = p
		.rows
		.iter()
		.map(|r| TreeNavRow {
			depth:        usize::from(r.depth),
			has_children: r.kids,
			open:         r.open,
			label:        if r.name.is_empty() { &r.role } else { &r.name },
		})
		.collect();
	let driver = TreeDriver {
		root:     p.tree,
		scroller: p.tree,
		stride:   STRIDE,
		nodes:    TreeNodes::Virtual(p.list.el),
		keys:     &keys,
		rows:     &rows,
		mode:     TreeSelectMode::Replace,
	};
	let action = p.nav.key(key, &rows, p.selected, driver.page(ui), now);
	let action = driver.apply(ui, &mut p.selection, action);
	let at = p.selected.unwrap_or(0);
	match action {
		TreeNavAction::Move(target) => dt.send(Top::A11y(Request::Select(keys[target]))),
		TreeNavAction::Fold(open) => {
			dt.send(Top::A11y(Request::Toggle { key: keys[at], open }));
		},
		TreeNavAction::Activate => {
			if let Some(node) = p.rows.get(at).and_then(|row| row.node) {
				dt.reveal_node(ui, node);
			}
		},
		TreeNavAction::Handled => {},
		TreeNavAction::Ignored => return false,
	}
	true
}

/// Rebuilds the pane for `detail`.
fn render_pane(ui: &mut Document, pane: NodeId, detail: Option<&Detail>) {
	let Some(d) = detail else {
		ui.reconcile_children(
			pane,
			[(pane, 0u8, ())],
			|doc, parent, _, _| {
				Empty::default()
					.body(aiden_i18n::tr!(
						"inspect.a11y.select_an_element_to_see_its_accessibility_node"
					))
					.skin(aiden_kit::EmptySkin { root: "dt-empty", ..Default::default() })
					.mount(doc, parent)
					.root
			},
			|_, _, _, _| {},
		);
		return;
	};
	let fill_detail = |doc: &mut aiden_ui::Document, wrap: NodeId| {
		let head = section(doc, wrap, &aiden_i18n::tr!("inspect.a11y.accessibility_tree"));
		let path = doc.create(Tag::Div);
		doc.add_class(path, "dt-ax-path");
		doc.set_attr(path, "role", "list");
		doc.append(head, path);
		for (i, crumb) in d.path.iter().enumerate() {
			let row = doc.create(Tag::Div);
			doc.add_class(row, "dt-ax-crumb");
			doc.add_class(row, "dt-code");
			doc.set_attr(row, "role", "listitem");
			let depth = u16::try_from(i).map_or(f32::MAX, f32::from);
			doc.style(row)
				.set(Property::PaddingLeft, INDENT.mul_add(depth, 6.0));
			let last = i + 1 == d.path.len();
			let link = doc.create(if crumb.node.is_some() && !last {
				Tag::Button
			} else {
				Tag::Span
			});
			doc.add_class(link, "dt-ax-role");
			if crumb.node.is_some() && !last {
				doc.add_class(link, "dt-link");
				doc.set_attr(link, "data-crumb", i.to_string());
				doc.set_attr(link, "title", aiden_i18n::tr!("inspect.a11y.select_this_element"));
			}
			doc.append_text(link, &crumb.role);
			doc.append(row, link);
			if !crumb.name.is_empty() {
				let name = doc.create(Tag::Span);
				doc.add_class(name, "dt-ax-name");
				doc.append_text(name, &crumb.name);
				doc.append(row, name);
			}
			doc.toggle_class(row, "cur", last && d.exposed);
			doc.append(path, row);
		}
		let props = section(doc, wrap, &aiden_i18n::tr!("inspect.a11y.computed_properties"));
		if !d.exposed {
			let note = doc.create(Tag::Div);
			doc.add_class(note, "dt-ax-note");
			doc.append_text(note, &aiden_i18n::tr!("inspect.a11y.not_exposed"));
			doc.append(props, note);
			return;
		}
		let list = doc.create(Tag::Dl);
		doc.add_class(list, "dt-ax-props");
		doc.append(props, list);
		let prop = |doc: &mut aiden_ui::Document, key: &str, value: &str, dim: bool| {
			let dt = doc.create(Tag::Dt);
			doc.append_text(dt, key);
			doc.append(list, dt);
			let dd = doc.create(Tag::Dd);
			doc.add_class(dd, "dt-code");
			doc.toggle_class(dd, "dim", dim);
			doc.append_text(dd, value);
			doc.append(list, dd);
		};
		let or_none = |s: &str| {
			if s.is_empty() {
				("—".to_owned(), true)
			} else {
				(format!("\"{s}\""), false)
			}
		};
		prop(doc, &aiden_i18n::tr!("inspect.a11y.role"), &d.role, false);
		let (name, dim) = or_none(&d.name);
		prop(doc, &aiden_i18n::tr!("inspect.a11y.name"), &name, dim);
		let (desc, dim) = or_none(&d.description);
		prop(doc, &aiden_i18n::tr!("inspect.a11y.description"), &desc, dim);
		let (value, dim) = or_none(&d.value);
		prop(doc, &aiden_i18n::tr!("inspect.a11y.value"), &value, dim);
		let states = if d.states.is_empty() {
			"—".to_owned()
		} else {
			d.states.join(", ")
		};
		prop(doc, &aiden_i18n::tr!("inspect.a11y.states"), &states, d.states.is_empty());
		let actions = if d.actions.is_empty() {
			"—".to_owned()
		} else {
			d.actions.join(", ")
		};
		prop(doc, &aiden_i18n::tr!("inspect.a11y.actions"), &actions, d.actions.is_empty());
		if let Some(b) = d.bounds {
			prop(
				doc,
				&aiden_i18n::tr!("inspect.a11y.bounds"),
				&format!("{:.0}, {:.0}  {:.0} × {:.0}", b.x, b.y, b.w, b.h),
				false,
			);
		}
	};
	ui.reconcile_children(
		pane,
		[(pane, 1u8, ())],
		|doc, parent, _, _| {
			let wrap = doc.create(Tag::Div);
			doc.append(parent, wrap);
			fill_detail(doc, wrap);
			wrap
		},
		|doc, wrap, _, _| {
			for child in doc.children(wrap).to_vec() {
				doc.remove(child);
			}
			fill_detail(doc, wrap);
		},
	);
}

/// A titled pane section under `pane`; returns its body.
fn section(ui: &mut aiden_ui::Document, pane: NodeId, title: &str) -> NodeId {
	let sec = ui.create(Tag::Section);
	ui.add_class(sec, "dt-ax-sec");
	ui.set_attr(sec, "aria-label", title.to_owned());
	let head = ui.create(Tag::H4);
	ui.append_text(head, title);
	ui.append(sec, head);
	ui.append(pane, sec);
	sec
}
