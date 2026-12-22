//! The Layers panel.
//!
//! The layer tree (indented by depth, with why each is a layer and its
//! size), a minimap of every layer's viewport rect and the selected layer's
//! details. Hovering a row highlights the layer in the inspected window;
//! ↑↓ move the selection.

use std::{cell::RefCell, rc::Rc};

use aiden_i18n::tr;
use aiden_icons::Icon;
use aiden_kit::{
	Empty, Selection, TreeDriver, TreeNav, TreeNavAction, TreeNavRow, TreeNodes, TreeSelectMode,
};
use aiden_ui::{
	Document, Event, EventKind, NodeId, PaintCx, Painted, Tag, VarColor,
	color::Rgba,
	gfx::{Paint, Radii, Rect, Size, Vec2},
	ui,
};

use super::{Layer, Request};
use crate::{
	link::{Highlight, Request as Top, Tab},
	perf::view::{el, set_hidden},
	view::{FrontState, Hosts, with_front},
};

/// What the minimap painter draws.
#[derive(Default)]
struct Map {
	/// The viewport in CSS px.
	viewport: Size,
	/// Every layer's viewport rect.
	rects:    Vec<Rect>,
	/// The selected layer.
	selected: Option<usize>,
	/// The hovered layer.
	hovered:  Option<usize>,
	/// Viewport, outline and selection colors.
	colors:   [VarColor; 3],
}

/// One pooled tree row.
struct Row {
	/// The row.
	row:   NodeId,
	/// Name, reasons, size.
	cells: [NodeId; 3],
}

/// The mounted Layers panel.
pub struct Panel {
	/// Its root element.
	pub root:  NodeId,
	/// The toolbar's count.
	count:     NodeId,
	/// The empty state.
	empty:     NodeId,
	/// The layers' split.
	body:      NodeId,
	/// The tree.
	tree:      NodeId,
	/// Pooled rows.
	rows:      Vec<Row>,
	/// The minimap element.
	map:       NodeId,
	/// Its data.
	map_data:  Rc<RefCell<Map>>,
	/// The detail pane's list.
	detail:    NodeId,
	/// The detail pane's title.
	title:     NodeId,
	/// The selected layer.
	selected:  Option<usize>,
	/// Shared keyboard and selection state.
	nav:       TreeNav,
	selection: Selection<usize>,
	/// The hovered layer.
	hovered:   Option<usize>,
	/// The model version last rendered.
	seen:      u64,
}

impl Panel {
	/// Mounts the panel into its host.
	pub fn mount(ui: &mut Document, hosts: &Hosts) -> Self {
		let host = hosts.panel(Tab::Layers);
		let (mut count, mut empty, mut body, mut tree, mut map, mut title, mut detail) =
			Default::default();
		let root = ui!(retain ui, host =>
			<div class="dt-layers">
				<div class="dt-toolbar lyr-bar" role="toolbar" aria-label={tr!("layers.layers")}>
					<button class="dt-tool" title={tr!("layers.refresh_layers")} aria-label={tr!("layers.refresh_layers")}
						on:click={|doc, _| with_front(doc, |_, dt| dt.send(Top::Layers(Request::Refresh)))}><i:repeat/></button>
					<span class="dt-sep" aria-hidden="true"/>
					<span ref={&mut count} class="lyr-count" role="status"/>
				</div>
				<div ref={&mut empty}/>
				<div ref={&mut body} class="lyr-body" hidden="true">
					<div ref={&mut tree} class="lyr-tree" role="tree" aria-label={tr!("layers.layers")} tabindex="0"/>
					<aside class="lyr-side">
						<div ref={&mut map} class="lyr-map" role="img" aria-label={tr!("layers.layer_rects_over_the_viewport")}/>
						<h3 ref={&mut title} class="lyr-title">{tr!("layers.no_layer_selected")}</h3>
						<dl ref={&mut detail} class="lyr-detail"/>
					</aside>
				</div>
			</div>
		);
		Empty::default()
			.body(tr!("layers.empty"))
			.skin(aiden_kit::EmptySkin { root: "dt-empty", ..Default::default() })
			.mount_into(ui, empty);
		let map_data = Rc::new(RefCell::new(Map::default()));
		ui.set_painted(map, MapPainted(Rc::clone(&map_data)));
		ui.on(tree, EventKind::PointerLeave, |doc, _| {
			with_front(doc, |doc, dt| hover(doc, dt, None));
		});
		ui.on(tree, EventKind::KeyDown, |doc, ev| {
			with_front(doc, |doc, dt| key(doc, dt, ev));
		});
		Self {
			root,
			count,
			empty,
			body,
			tree,
			rows: Vec::new(),
			map,
			map_data,
			detail,
			title,
			selected: None,
			nav: TreeNav::default(),
			selection: Selection::new(),
			hovered: None,
			seen: u64::MAX,
		}
	}

	/// Renders what the agent published.
	pub(crate) fn render(ui: &mut Document, dt: &mut FrontState) {
		if dt.view().tab != Tab::Layers {
			return;
		}
		let version = dt.model().layers.version;
		if dt.panels.layers.seen == version {
			return;
		}
		dt.panels.layers.seen = version;
		let link = Rc::clone(&dt.link);
		let link = link.borrow();
		let model = &link.model.layers;
		let p = &mut dt.panels.layers;
		let n = model.layers.len();
		let label = tr!("layers.count", layers = n);
		ui.set_text(p.count, &label);
		set_hidden(ui, p.empty, n > 0);
		set_hidden(ui, p.body, n == 0);
		p.selected = p.selected.filter(|i| *i < n);
		p.selection.retain(|i| *i < n);
		p.hovered = p.hovered.filter(|i| *i < n);
		while p.rows.len() < n {
			let row = el(ui, p.tree, Tag::Div, "lyr-row");
			ui.set_attr(row, "role", "treeitem");
			let i = p.rows.len();
			let cells = [
				el(ui, row, Tag::Span, "lyr-name"),
				el(ui, row, Tag::Span, "lyr-why"),
				el(ui, row, Tag::Span, "lyr-size"),
			];
			ui.on(row, EventKind::PointerEnter, move |doc, _| {
				with_front(doc, |doc, dt| hover(doc, dt, Some(i)));
			});
			ui.on(row, EventKind::Click, move |doc, _| {
				with_front(doc, |doc, dt| select(doc, dt, i));
			});
			p.rows.push(Row { row, cells });
		}
		for (i, row) in p.rows.iter().enumerate() {
			let Some(layer) = model.layers.get(i) else {
				set_hidden(ui, row.row, true);
				continue;
			};
			set_hidden(ui, row.row, false);
			ui.set_attr(row.row, "id", format!("tree-{:?}-{i}", p.tree));
			ui.set_attr(row.row, "aria-level", (layer.depth + 1).to_string());
			ui.style(row.row).var("--d", layer.depth);
			ui.set_text(row.cells[0], &tr!("layers.number", number = i + 1));
			ui.set_text(row.cells[1], &layer.reasons());
			let (w, h) = (layer.rect.w, layer.rect.h);
			ui.set_text(row.cells[2], &format!("{} × {}", w.round(), h.round()));
			ui.set_attr(
				row.row,
				"aria-label",
				tr!(
					"layers.accessible_layer",
					layer = layer.label(i),
					width = w.round().to_string(),
					height = h.round().to_string()
				),
			);
		}
		{
			let mut map = p.map_data.borrow_mut();
			map.viewport = model.viewport;
			map.rects.clear();
			map.rects.extend(model.layers.iter().map(|l| l.rect));
		}
		p.show_selection(ui, &model.layers);
	}

	/// Marks the selected row and fills the detail pane.
	fn show_selection(&self, ui: &mut Document, layers: &[Layer]) {
		if let Some(i) = self.selected {
			ui.set_attr(self.tree, "aria-activedescendant", format!("tree-{:?}-{i}", self.tree));
		} else {
			ui.remove_attr(self.tree, "aria-activedescendant");
		}
		for (i, row) in self.rows.iter().enumerate() {
			let on = self.selected == Some(i);
			ui.toggle_class(row.row, "on", on);
			ui.set_attr(row.row, "aria-selected", if on { "true" } else { "false" });
			ui.toggle_class(row.row, "hover", self.hovered == Some(i));
		}
		{
			let mut map = self.map_data.borrow_mut();
			map.selected = self.selected;
			map.hovered = self.hovered;
		}
		ui.mark_paint(self.map);
		let Some((i, layer)) = self.selected.and_then(|i| layers.get(i).map(|l| (i, l))) else {
			ui.reconcile_children(
				self.detail,
				std::iter::empty::<(NodeId, usize, ())>(),
				|_, _, _, _| unreachable!(),
				|_, _, _, _| {},
			);
			ui.set_text(self.title, &tr!("layers.select_layer"));
			return;
		};
		ui.set_text(self.title, &layer.label(i));
		let rect =
			|r: Rect| tr!("layers.rect", width = n(r.w), height = n(r.h), x = n(r.x), y = n(r.y));
		let children = layers.iter().filter(|l| l.parent == Some(i)).count();
		let none_label = tr!("layers.none");
		let none = || none_label.to_string();
		let rows = [
			(tr!("layers.size"), rect(layer.rect)),
			(tr!("layers.local_bounds"), rect(layer.bounds)),
			(tr!("layers.depth"), layer.depth.to_string()),
			(
				tr!("layers.parent"),
				layer.parent.map_or_else(
					|| tr!("layers.the_window").into_owned(),
					|p| tr!("layers.number", number = p + 1),
				),
			),
			(tr!("layers.children"), children.to_string()),
			(tr!("layers.opacity"), n(layer.opacity)),
			(tr!("layers.transform"), layer.transform.clone().unwrap_or_else(none)),
			(
				tr!("layers.clip"),
				layer.clip.map_or_else(
					|| {
						if layer.shape {
							tr!("layers.shape").into_owned()
						} else {
							none()
						}
					},
					|(r, radius)| tr!("layers.clip_radius", rect = rect(r), radius = n(radius)),
				),
			),
			(tr!("layers.mask"), layer.mask.clone().unwrap_or_else(none)),
			(tr!("layers.filters"), list(&layer.filters)),
			(tr!("layers.backdrop"), list(&layer.backdrop)),
			(tr!("layers.blend"), layer.blend.clone()),
			(
				tr!("layers.raster_scale"),
				layer
					.raster_scale
					.map_or_else(|| tr!("layers.inherited").into_owned(), n),
			),
		];
		let detail = self.detail;
		let items: Vec<_> = rows
			.into_iter()
			.enumerate()
			.flat_map(|(idx, (label, value))| {
				let dim = value == none_label;
				[
					(detail, idx * 2, ("lyr-dt", label, false)),
					(detail, idx * 2 + 1, ("lyr-dd", value.into(), dim)),
				]
			})
			.collect();
		ui.reconcile_children(
			detail,
			items,
			|doc, parent, _, (class, val, dim)| {
				let node = doc.create(Tag::Span);
				doc.add_class(node, class);
				doc.toggle_class(node, "dim", *dim);
				doc.append_text(node, val);
				doc.append(parent, node);
				node
			},
			|doc, node, _, (_, val, dim)| {
				doc.toggle_class(node, "dim", *dim);
				doc.set_text(node, val);
			},
		);
	}
}

/// Highlights layer `i` in the inspected window (or nothing).
fn hover(ui: &mut Document, dt: &mut FrontState, i: Option<usize>) {
	if dt.panels.layers.hovered == i {
		return;
	}
	dt.panels.layers.hovered = i;
	let highlight = {
		let model = dt.model();
		i.and_then(|i| {
			model
				.layers
				.layers
				.get(i)
				.map(|l| Highlight::Rect { rect: l.rect, label: l.label(i) })
		})
	};
	dt.send(Top::Highlight(highlight));
	refresh_selection(ui, dt);
}

/// Selects layer `i`.
fn select(ui: &mut Document, dt: &mut FrontState, i: usize) {
	dt.panels.layers.selected = Some(i);
	dt.panels.layers.selection.select_only(i);
	refresh_selection(ui, dt);
}

/// Shows the selection and the hover after they changed.
fn refresh_selection(ui: &mut Document, dt: &mut FrontState) {
	let link = Rc::clone(&dt.link);
	let link = link.borrow();
	dt.panels
		.layers
		.show_selection(ui, &link.model.layers.layers);
}

/// Navigates the visible layer tree.
fn key(ui: &mut Document, dt: &mut FrontState, ev: &mut Event) {
	let Some(key) = ev.key else { return };
	let action = {
		let link = Rc::clone(&dt.link);
		let link = link.borrow();
		let layers = &link.model.layers.layers;
		let p = &mut dt.panels.layers;
		let keys: Vec<_> = (0..layers.len()).collect();
		let labels: Vec<_> = layers.iter().enumerate().map(|(i, l)| l.label(i)).collect();
		let rows: Vec<_> = layers
			.iter()
			.zip(&labels)
			.map(|(layer, label)| TreeNavRow {
				depth: layer.depth,
				has_children: false,
				open: true,
				label,
			})
			.collect();
		let nodes: Vec<_> = p
			.rows
			.iter()
			.take(layers.len())
			.map(|row| row.row)
			.collect();
		let driver = TreeDriver {
			root:     p.tree,
			scroller: p.tree,
			stride:   20.0,
			nodes:    TreeNodes::Active(&nodes),
			keys:     &keys,
			rows:     &rows,
			mode:     TreeSelectMode::Replace,
		};
		let action = p.nav.key(key, &rows, p.selected, driver.page(ui), ev.time);
		driver.apply(ui, &mut p.selection, action)
	};
	match action {
		TreeNavAction::Move(next) => {
			select(ui, dt, next);
			let rect = dt
				.model()
				.layers
				.layers
				.get(next)
				.map(|l| (l.rect, l.label(next)));
			if let Some((rect, label)) = rect {
				dt.send(Top::Highlight(Some(Highlight::Rect { rect, label })));
			}
		},
		TreeNavAction::Ignored => return,
		_ => {},
	}
	ev.prevent();
	ev.stop();
}

/// The minimap's painted content: the viewport scaled into the element,
/// every layer's outline, the hovered and selected ones filled.
struct MapPainted(Rc<RefCell<Map>>);

impl Painted for MapPainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let mut map = self.0.borrow_mut();
		let map = &mut *map;
		for (color, var) in map
			.colors
			.iter_mut()
			.zip(["--lyr-vp", "--lyr-line", "--lyr-sel"])
		{
			color.sync(cx.style, var);
		}
		let r = cx.content.raw();
		let Size { w: vw, h: vh } = map.viewport;
		if vw <= 0.0 || vh <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
			return;
		}
		let s = (r.w / vw).min(r.h / vh);
		let size = Size::new(vw * s, vh * s);
		let o = r.origin() + Vec2::from(r.size() - size) * 0.5;
		let gray = Rgba::new(0.5, 0.5, 0.5, 1.0);
		let [vp, line, sel] = [0, 1, 2].map(|i| map.colors[i].get(gray));
		let frame = Rect::from_origin_size(o, size);
		cx.scene.fill(frame, Radii::all(2.0), &Paint::Solid(vp));
		cx.scene.push_clip(frame, Radii::all(2.0));
		let scaled = |q: &Rect| {
			Rect::new(q.x.mul_add(s, o.x), q.y.mul_add(s, o.y), (q.w * s).max(1.0), (q.h * s).max(1.0))
		};
		let line = Paint::Solid(line);
		for q in &map.rects {
			cx.scene.ring(scaled(q), Radii::ZERO, 1.0, &line);
		}
		for (i, alpha) in [(map.hovered, 0.18), (map.selected, 0.32)] {
			if let Some(q) = i.and_then(|i| map.rects.get(i)) {
				let rect = scaled(q);
				cx.scene
					.fill(rect, Radii::ZERO, &Paint::Solid(sel.with_alpha(sel.a() * alpha)));
				cx.scene.ring(rect, Radii::ZERO, 1.5, &Paint::Solid(sel));
			}
		}
		cx.scene.pop_clip();
	}
}

/// `v` rounded to two decimals, without trailing zeros.
fn n(v: f32) -> String {
	let s = format!("{v:.2}");
	s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A list's items, comma-separated (`none` when empty).
fn list(items: &[String]) -> String {
	if items.is_empty() {
		tr!("layers.none").into_owned()
	} else {
		items.join(", ")
	}
}
