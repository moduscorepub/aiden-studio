//! Canvas blocks (whiteboards) by script: what Companion's canvas tools and
//! `cx.whiteboard` read and edit.
//!
//! Coordinates are page units, the canvas's own (one view px at 100%).
//! Shapes go by their ids (16 hex digits); a shape an edit adds, groups or
//! copies may take a `ref` name that later edits of the same call use. One
//! [`edit`] call is one undo step ([`Batch`]); none of it lands when one of
//! its edits fails, and an edit fails on a field its op doesn't take
//! ([`takes`]). Undo is the block's own: this window's edits to it, the
//! user's and scripts' alike.
//!
//! Not `cx.canvas`: that is a panel of UI nodes (`aiden.canvas` blocks), and
//! [`block`] says so when one is named.

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use aiden_canvas::{
	doc::Doc,
	editor::{Batch, Command, Editor, End, Inspect, Make, Style, StyleEdit},
	geom::DRect,
	model::{Color, Dash, Form, Head, Id, Kind, Look, Paper, Pen, Route, Shape, Swatch},
};
use aiden_hash::HashSet;
use aiden_i18n::tr;
use aiden_math::DVec2;
use aiden_extensions::catalog::CANVAS;

use super::Phase;
#[cfg(native)]
use crate::files::hub::expand_home;
use crate::view::{Aiden, read::kind as block_kind};

/// Shapes [`read`] lists unless told otherwise.
const SHAPES: u64 = 200;
/// The most shapes [`read`] lists.
pub const MAX_SHAPES: u64 = 2000;
/// Room around shapes `show` frames, page units.
pub const MARGIN: f64 = 24.0;
/// Space `layout` leaves between shapes unless told, page units.
const GAP: f64 = 40.0;
/// What opens a canvas block, for refusals.
const OPEN: &str = "cx.whiteboard:open() or run_command new_canvas_block opens one";

/// Every edit's `op`.
pub const OPS: [&str; 20] = [
	"add",
	"move",
	"resize",
	"rotate",
	"text",
	"style",
	"delete",
	"lock",
	"unlock",
	"group",
	"ungroup",
	"duplicate",
	"order",
	"align",
	"distribute",
	"layout",
	"flip",
	"look",
	"paper",
	"show",
];
/// What `add` makes: its `type`.
pub const TYPES: [&str; 20] = [
	"rect",
	"ellipse",
	"diamond",
	"triangle",
	"hexagon",
	"parallelogram",
	"star",
	"cylinder",
	"pill",
	"bracket",
	"brace",
	"note",
	"text",
	"arrow",
	"line",
	"polygon",
	"curve",
	"ink",
	"highlight",
	"image",
];
/// The style fields `add` and `style` take.
const STYLE: [&str; 15] = [
	"color",
	"fill",
	"width",
	"dash",
	"opacity",
	"font_size",
	"align",
	"valign",
	"bold",
	"italic",
	"underline",
	"size",
	"start_head",
	"end_head",
	"route",
];
/// Every field an edit may have besides `op` and the style fields, in the
/// order refusals list them.
const FIELDS: [&str; 27] = [
	"type",
	"ref",
	"id",
	"ids",
	"groups",
	"x",
	"y",
	"w",
	"h",
	"dx",
	"dy",
	"degrees",
	"text",
	"path",
	"from_shape",
	"to_shape",
	"from_point",
	"to_point",
	"points",
	"closed",
	"to",
	"edge",
	"axis",
	"gap",
	"cols",
	"look",
	"paper",
];

/// What `order` takes.
const ORDERS: [(&str, Command); 4] = [
	("front", Command::BringToFront),
	("forward", Command::BringForward),
	("backward", Command::SendBackward),
	("back", Command::SendToBack),
];
/// What `align` takes.
const EDGES: [(&str, Command); 6] = [
	("left", Command::AlignLeft),
	("center", Command::AlignCenter),
	("right", Command::AlignRight),
	("top", Command::AlignTop),
	("middle", Command::AlignMiddle),
	("bottom", Command::AlignBottom),
];
/// What `distribute` takes.
const SPREADS: [(&str, Command); 2] =
	[("horizontal", Command::DistributeH), ("vertical", Command::DistributeV)];
/// What `flip` takes.
const FLIPS: [(&str, Command); 2] = [("horizontal", Command::FlipH), ("vertical", Command::FlipV)];

/// Canvas block `pane`; with `None` the focused canvas block, else the only
/// one open.
///
/// # Errors
/// No such pane; a pane of another kind (a `cx.canvas` panel is named as
/// such: it is no whiteboard); a block still opening; none or several open.
pub fn block(app: &Aiden, pane: Option<u64>) -> Result<u64, String> {
	let open: Vec<u64> = app
		.stage
		.registered_views::<crate::view::canvas::CanvasBlockView>()
		.map(|v| v.id)
		.collect();
	let Some(id) = pane else {
		if let Some(id) = super::focused(app) {
			return Ok(id);
		}
		return match open.as_slice() {
			[only] => Ok(*only),
			[] => {
				Err(tr!("blocks.canvas.no_canvas_block_is_open_open_beside_the_focused", OPEN = OPEN))
			},
			many => Err(tr!(
				"blocks.canvas.canvas_blocks_many_are_open_name_one",
				many = format!("{many:?}")
			)),
		};
	};
	if open.contains(&id) {
		return Ok(id);
	}
	let p = app
		.session
		.pane(id)
		.ok_or_else(|| tr!("blocks.canvas.no_block_id", id = id))?;
	if p.canvas().is_some() {
		return Err(tr!("blocks.canvas.canvas_block_id_is_still_opening_2", id = id));
	}
	let what = if p.plugin.as_ref().is_some_and(|b| b.kind == CANVAS) {
		String::from(
			"a `cx.canvas` panel (UI nodes set with cx.canvas:set), not a whiteboard: it has no \
			 shapes",
		)
	} else {
		format!("a {} block, not a canvas block", block_kind(p))
	};
	Err(tr!(
		"blocks.canvas.block_id_is_what_canvas_blocks_whiteboards_open_open",
		id = id,
		what = aiden_i18n::Arg::display(&what),
		open = format!("{open:?}"),
		OPEN = OPEN
	))
}

/// Whether canvas block `id` can be read and edited yet: `None` while it
/// opens, an error once it can't open or is gone.
pub fn opened(app: &Aiden, id: u64) -> Option<Result<(), String>> {
	match app
		.stage
		.registered::<crate::view::canvas::CanvasBlockView>(id)
		.map(|v| &v.phase)
	{
		Some(Phase::Ready) => Some(Ok(())),
		Some(Phase::Failed(why)) => Some(Err(tr!(
			"blocks.canvas.canvas_block_id_can_t_open_why",
			id = id,
			why = aiden_i18n::Arg::display(&why)
		))),
		Some(Phase::Loading) => None,
		None if app.session.pane(id).is_some_and(|p| p.canvas().is_some()) => None,
		None => Some(Err(tr!("blocks.canvas.canvas_block_id_closed", id = id))),
	}
}

/// Canvas block `id` as scripts read it.
///
/// Its shapes back to front with id, type, page box (x, y, w, h), text and
/// style; the page area the user sees now (`view`, with its zoom), the
/// selection, the look, the paper, the style new shapes take and the steps
/// undo and redo can take. `query` filters: `ids` (with what is inside
/// them), `area` (a page box the shapes meet), `max_shapes` (default 200,
/// at most 2000).
///
/// # Errors
/// A block not ready, a field `query` doesn't take, a malformed filter or
/// an id with no shape.
pub fn read(app: &mut Aiden, id: u64, query: &Map<String, Value>) -> Result<Value, String> {
	if let Some(key) = query
		.keys()
		.find(|k| !matches!(k.as_str(), "ids" | "area" | "max_shapes"))
	{
		return Err(tr!(
			"blocks.canvas.key_is_no_field_of_a_read_it_takes",
			key = aiden_i18n::Arg::display(&key)
		));
	}
	drop(super::editor(app, id)?);
	if let Some(v) = super::view_cloned(app, id) {
		v.sync_view(&mut app.ui);
	}
	let editor = super::editor(app, id)?;
	let doc = editor.doc();
	let max = number(query, "max_shapes")?.map_or(SHAPES, |n| (n.max(1.0) as u64).min(MAX_SHAPES));
	let area = query.get("area").map(rect).transpose()?;
	let picked: Vec<Id> = match query.get("ids") {
		Some(ids) => {
			let roots = shape_ids(ids, &[])?;
			if let Some(&gone) = roots.iter().find(|&&id| doc.shape(id).is_none()) {
				return Err(tr!(
					"blocks.canvas.no_shape_gone",
					gone = aiden_i18n::Arg::display(&gone)
				));
			}
			tree(doc, &roots)
		},
		None => tree(doc, doc.children(None)),
	};
	let met = |id: &Id| {
		area.is_none_or(|a| {
			editor
				.frame(*id)
				.unwrap_or_else(|| doc.bounds(*id))
				.touches(&a)
		})
	};
	let total = picked.iter().filter(|id| met(id)).count();
	let shapes: Vec<Value> = picked
		.iter()
		.filter(|id| met(id))
		.take(max as usize)
		.filter_map(|&id| doc.shape(id))
		.map(|shape| shape_json(&editor, shape))
		.collect();
	let seen = view(&editor);
	let meta = doc.meta();
	Ok(json!({
		"block": id,
		"look": name(meta.look),
		"paper": name(meta.paper),
		"view": {
			"x": round(seen.x), "y": round(seen.y), "w": round(seen.w), "h": round(seen.h),
			"zoom": (editor.landing().zoom * 100.0).round() / 100.0,
		},
		"selection": editor.selection().iter().map(Id::to_string).collect::<Vec<_>>(),
		"new_shapes": style_json(editor.style()),
		"undo": editor.history().undoable().count(),
		"redo": editor.history().redoable().count(),
		"total": total,
		"more": total - shapes.len(),
		"shapes": shapes,
	}))
}

/// Applies `edits` to canvas block `id` in order as one undo step.
///
/// Answers the refs given, the shapes touched as [`read`] lists them, those
/// removed, and notes (style fields no shape took, arrows between shapes
/// that touch).
///
/// # Errors
/// A block not ready or no edits; else the first failing edit, by number
/// and op, and nothing changes.
pub fn edit(app: &mut Aiden, id: u64, edits: &[Value]) -> Result<Value, String> {
	drop(super::editor(app, id)?);
	if edits.is_empty() {
		return Err(tr!("blocks.canvas.no_edits").into_owned());
	}
	super::view_edit(app, id, |editor, measure| {
		let mut script = Script::default();
		let mut batch = editor.batch(measure);
		for (at, edit) in edits.iter().enumerate() {
			let applied = edit
				.as_object()
				.ok_or_else(|| tr!("blocks.canvas.an_edit_is_an_object").into_owned())
				.and_then(|edit| script.apply(&mut batch, edit));
			if let Err(why) = applied {
				batch.abandon();
				let op = edit.get("op").and_then(Value::as_str).unwrap_or("?");
				return Err(format!("Nothing changed: edit {} ({op}): {why}", at + 1));
			}
		}
		drop(batch);
		if let Some(area) = script.show {
			editor.show(area);
		}
		Ok(script.report(editor))
	})
	.ok_or_else(|| tr!("blocks.canvas.canvas_block_id_is_gone", id = id))?
}

/// The page area the user sees, where the camera lands when it flies (as
/// after `show`).
pub fn view(editor: &Editor) -> DRect {
	editor.landing().visible(editor.view())
}

/// `roots` and everything inside them, each before its children, siblings
/// back to front.
fn tree(doc: &Doc, roots: &[Id]) -> Vec<Id> {
	let mut out = Vec::new();
	let mut stack: Vec<Id> = roots.iter().rev().copied().collect();
	while let Some(id) = stack.pop() {
		out.push(id);
		stack.extend(doc.children(Some(id)).iter().rev());
	}
	out
}

/// `shape` as a read lists it: id, type, page box, text, style, ends, group
/// and lock (defaults left out).
fn shape_json(editor: &Editor, shape: &Shape) -> Value {
	let doc = editor.doc();
	let mut out = Map::new();
	let mut put = |key: &str, value: Value| {
		out.insert(key.to_owned(), value);
	};
	put("id", json!(shape.id.to_string()));
	put("type", json!(type_name(shape)));
	if let Some(f) = editor.frame(shape.id) {
		put("x", json!(round(f.x)));
		put("y", json!(round(f.y)));
		put("w", json!(round(f.w)));
		put("h", json!(round(f.h)));
	}
	let m = doc.transform(shape.id);
	let degrees = m.matrix2.x_axis.y.atan2(m.matrix2.x_axis.x).to_degrees();
	if degrees.abs() >= 0.05 {
		put("rotation", json!(round(degrees)));
	}
	if let Some(text) = shape.kind.text().filter(|t| !t.is_empty()) {
		put("text", json!(text));
	}
	let style = Inspect::of(shape);
	if let Some(color) = style.color {
		put("color", json!(color_name(color)));
	}
	if style.has.fill {
		put(
			"fill",
			json!(
				style
					.fill
					.flatten()
					.map_or_else(|| String::from("none"), color_name)
			),
		);
	}
	if style.has.stroke {
		put("width", json!(style.width));
		if let Some(dash) = style.dash.filter(|&d| d != Dash::Solid) {
			put("dash", json!(name(dash)));
		}
	}
	if style.has.text {
		put("font_size", json!(style.size));
	}
	if style.has.ink {
		put("size", json!(style.ink));
	}
	if let Some(heads) = style.heads {
		for (key, head) in [("start_head", heads.start), ("end_head", heads.end)] {
			if head != Head::None {
				put(key, json!(name(head)));
			}
		}
	}
	if let Some(route) = style.route.filter(|&r| r != Route::Straight) {
		put("route", json!(name(route)));
	}
	if shape.opacity < 1.0 {
		put("opacity", json!(shape.opacity));
	}
	let page = |p: DVec2| {
		let p = m.transform_point2(p);
		json!([round(p.x), round(p.y)])
	};
	match &shape.kind {
		Kind::Arrow(a) => {
			for (end, shape_key, point_key) in
				[(&a.start, "from_shape", "from_point"), (&a.end, "to_shape", "to_point")]
			{
				match &end.bind {
					Some(b) => put(shape_key, json!(b.target.to_string())),
					None => put(point_key, page(end.point)),
				}
			}
		},
		Kind::Line(l) => {
			put("from_point", page(l.start));
			put("to_point", page(l.end));
		},
		Kind::Polygon(p) => put("points", json!(p.points.len())),
		Kind::Curve(c) => {
			put("points", json!(c.points.len()));
			if c.closed {
				put("closed", json!(true));
			}
		},
		Kind::Ink(i) => put("points", json!(i.points.len())),
		Kind::Group => put("children", json!(doc.children(Some(shape.id)).len())),
		Kind::Geo(_) | Kind::Text(_) | Kind::Image(_) => {},
	}
	if let Some(group) = doc.parent(shape.id) {
		put("group", json!(group.to_string()));
	}
	if shape.locked {
		put("locked", json!(true));
	}
	Value::Object(out)
}

/// The style new shapes take.
fn style_json(style: &Style) -> Value {
	json!({
		"color": color_name(style.color),
		"fill": style.fill.map_or_else(|| String::from("none"), color_name),
		"width": style.width,
		"dash": name(style.dash),
		"opacity": style.opacity,
		"font_size": style.text.size,
		"size": style.ink,
	})
}

/// What a read calls `shape`'s kind (`add` makes the same).
pub const fn type_name(shape: &Shape) -> &'static str {
	match &shape.kind {
		Kind::Geo(g) => match g.form {
			Form::Rect => "rect",
			Form::Ellipse => "ellipse",
			Form::Diamond => "diamond",
			Form::Triangle => "triangle",
			Form::Hexagon => "hexagon",
			Form::Parallelogram => "parallelogram",
			Form::Star => "star",
			Form::Cylinder => "cylinder",
			Form::Pill => "pill",
			Form::Bracket => "bracket",
			Form::Brace => "brace",
			Form::Note => "note",
		},
		Kind::Line(_) => "line",
		Kind::Arrow(_) => "arrow",
		Kind::Polygon(_) => "polygon",
		Kind::Curve(_) => "curve",
		Kind::Ink(i) => match i.pen {
			Pen::Ink => "ink",
			Pen::Highlighter => "highlight",
		},
		Kind::Text(_) => "text",
		Kind::Image(_) => "image",
		Kind::Group => "group",
	}
}

/// `color` by its palette name (lowercase), else as `#rrggbb[aa]`.
fn color_name(color: Color) -> String {
	match color {
		Color::Swatch(s) => s.name().to_lowercase(),
		Color::Rgba(_) => color.to_string(),
	}
}

/// A model enum's JSON name (`dashed`, `sketch`, …).
pub fn name(value: impl Serialize) -> String {
	match serde_json::to_value(value) {
		Ok(Value::String(name)) => name,
		_ => String::new(),
	}
}

/// A page coordinate to a tenth.
pub fn round(v: f64) -> f64 {
	(v * 10.0).round() / 10.0
}

/// One [`edit`] call under way.
#[derive(Default)]
struct Script {
	/// The `ref` names given so far, with their shapes.
	refs:    Vec<(String, Id)>,
	/// The shapes added, changed or removed, in order.
	touched: Vec<Id>,
	/// Style fields no shape took.
	notes:   Vec<String>,
	/// Where the user's view goes once the edits are in.
	show:    Option<DRect>,
}

impl Script {
	/// Applies `edit` to `batch`.
	fn apply(&mut self, batch: &mut Batch<'_>, edit: &Map<String, Value>) -> Result<(), String> {
		let op = op(edit)?;
		let kind = edit.get("type").and_then(Value::as_str).unwrap_or_default();
		if op == "add" {
			check_type(kind)?;
		}
		if let Some(key) = edit.keys().find(|k| *k != "op" && !takes(op, kind, k)) {
			return Err(stray(op, kind, key));
		}
		let ids = || {
			shape_ids(
				edit
					.get("ids")
					.or_else(|| edit.get("id"))
					.unwrap_or(&Value::Null),
				&self.refs,
			)
		};
		let arrange = |table: &[(&str, Command)], key: &str| {
			let word = edit.get(key).and_then(Value::as_str).unwrap_or_default();
			table
				.iter()
				.find(|(name, _)| name.eq_ignore_ascii_case(word))
				.map(|&(_, command)| command)
				.ok_or_else(|| {
					let names: Vec<&str> = table.iter().map(|(name, _)| *name).collect();
					format!("`{key}` takes {}", names.join(", "))
				})
		};
		match op {
			"add" => {
				let make = self.make(edit)?;
				let id = batch
					.add(
						make,
						&style_edits(edit)?
							.into_iter()
							.map(|(_, e)| e)
							.collect::<Vec<_>>(),
					)
					.map_err(|e| e.to_string())?;
				self.name(edit, &[id])?;
				self.touched.push(id);
			},
			"move" => {
				let ids = ids()?;
				let at = frame_of(batch.editor(), &ids)?;
				let (dx, dy) = (number(edit, "dx")?, number(edit, "dy")?);
				let (x, y) = (number(edit, "x")?, number(edit, "y")?);
				if [dx, dy, x, y].iter().all(Option::is_none) {
					return Err(tr!("blocks.canvas.move_takes_dx_dy_or_x_y").into_owned());
				}
				let by = DVec2::new(
					dx.or_else(|| x.map(|x| x - at.x)).unwrap_or(0.0),
					dy.or_else(|| y.map(|y| y - at.y)).unwrap_or(0.0),
				);
				batch.translate(&ids, by).map_err(|e| e.to_string())?;
				self.touched.extend(ids);
			},
			"resize" => {
				let ids = ids()?;
				let at = frame_of(batch.editor(), &ids)?;
				let (w, h) = (number(edit, "w")?, number(edit, "h")?);
				if w.is_none() && h.is_none() {
					return Err(tr!("blocks.canvas.resize_takes_w_or_h").into_owned());
				}
				let (w, h) = (w.unwrap_or(at.w), h.unwrap_or(at.h));
				if w <= 0.0 || h <= 0.0 {
					return Err(tr!("blocks.canvas.w_and_h_must_be_positive").into_owned());
				}
				let x = number(edit, "x")?.unwrap_or(at.x);
				let y = number(edit, "y")?.unwrap_or(at.y);
				batch
					.reframe(&ids, DRect::new(x, y, w, h))
					.map_err(|e| e.to_string())?;
				self.touched.extend(ids);
			},
			"rotate" => {
				let ids = ids()?;
				let degrees = need(edit, "degrees")?;
				batch
					.rotate(&ids, degrees.to_radians())
					.map_err(|e| e.to_string())?;
				self.touched.extend(ids);
			},
			"text" => {
				let ids = ids()?;
				let &[id] = ids.as_slice() else {
					return Err(tr!("blocks.canvas.text_takes_one_id").into_owned());
				};
				let text = edit
					.get("text")
					.and_then(Value::as_str)
					.ok_or_else(|| tr!("blocks.canvas.text_takes_text"))?;
				batch.retext(id, text).map_err(|e| e.to_string())?;
				self.touched.push(id);
			},
			"style" => {
				let ids = ids()?;
				let edits = style_edits(edit)?;
				if edits.is_empty() {
					return Err(tr!("blocks.canvas.style_takes_style_fields").into_owned());
				}
				for (key, style) in edits {
					if batch.restyle(&ids, style).map_err(|e| e.to_string())? == 0 {
						self.notes.push(tr!(
							"blocks.canvas.key_none_of_these_shapes_has_it_or_it",
							key = aiden_i18n::Arg::display(&key)
						));
					}
				}
				self.touched.extend(ids);
			},
			"delete" => {
				let ids = ids()?;
				batch.delete(&ids).map_err(|e| e.to_string())?;
				self.touched.extend(ids);
			},
			"lock" | "unlock" => {
				let ids = ids()?;
				batch.lock(&ids, op == "lock").map_err(|e| e.to_string())?;
				self.touched.extend(ids);
			},
			"distribute" if edit.contains_key("gap") => {
				let horizontal = arrange(&SPREADS, "axis")? == Command::DistributeH;
				let ids = ids()?;
				self.spread(batch, &ids, horizontal, gap(edit)?)?;
			},
			"group" | "ungroup" | "duplicate" | "order" | "align" | "distribute" | "flip" => {
				let command = match op {
					"group" => Command::Group,
					"ungroup" => Command::Ungroup,
					"duplicate" => Command::Duplicate,
					"order" => arrange(&ORDERS, "to")?,
					"align" => arrange(&EDGES, "edge")?,
					"distribute" => arrange(&SPREADS, "axis")?,
					_ => arrange(&FLIPS, "axis")?,
				};
				let ids = ids()?;
				let made = batch.run(&ids, command).map_err(|e| e.to_string())?;
				if matches!(command, Command::Group | Command::Duplicate) {
					self.name(edit, &made)?;
				}
				self.touched.extend(ids);
				self.touched.extend(made);
			},
			"layout" => self.layout(batch, edit)?,
			"look" => {
				let look: Look =
					field(edit, "look")?.ok_or_else(|| tr!("blocks.canvas.look_takes_look"))?;
				batch
					.run(&[], Command::Look(look))
					.map_err(|e| e.to_string())?;
			},
			"paper" => {
				let paper: Paper =
					field(edit, "paper")?.ok_or_else(|| tr!("blocks.canvas.paper_takes_paper"))?;
				batch
					.run(&[], Command::Paper(paper))
					.map_err(|e| e.to_string())?;
			},
			_ => {
				self.show = Some(if edit.contains_key("ids") || edit.contains_key("id") {
					frame_of(batch.editor(), &ids()?)?.outset(MARGIN)
				} else {
					area(edit)?
				});
			},
		}
		Ok(())
	}

	/// `layout`: places its items (each of `ids` alone, or each list of
	/// `groups` as one) in a row or column along `axis`, or row by row in a
	/// grid of `cols` columns, `gap` apart from the top-left `x`, `y` (else
	/// where their box starts).
	fn layout(&mut self, batch: &mut Batch<'_>, edit: &Map<String, Value>) -> Result<(), String> {
		let items: Vec<Vec<Id>> = match (edit.get("ids"), edit.get("groups")) {
			(Some(ids), None) => shape_ids(ids, &self.refs)?
				.into_iter()
				.map(|id| vec![id])
				.collect(),
			(None, Some(Value::Array(groups))) if !groups.is_empty() => groups
				.iter()
				.map(|group| shape_ids(group, &self.refs))
				.collect::<Result<_, _>>()?,
			(None, Some(_)) => {
				return Err(tr!("blocks.canvas.groups_is_a_list_of_id_lists").into_owned());
			},
			(Some(_), Some(_)) => {
				return Err(tr!("blocks.canvas.layout_takes_ids_or_groups_not_both").into_owned());
			},
			(None, None) => {
				return Err(String::from(
					"layout takes `ids` (each placed alone) or `groups` (each list placed as one)",
				));
			},
		};
		let mut seen = HashSet::default();
		if let Some(twice) = items.iter().flatten().find(|&&id| !seen.insert(id)) {
			return Err(tr!(
				"blocks.canvas.shape_twice_is_in_the_layout_twice",
				twice = aiden_i18n::Arg::display(&twice)
			));
		}
		let frames = items
			.iter()
			.map(|ids| frame_of(batch.editor(), ids))
			.collect::<Result<Vec<_>, _>>()?;
		let all = frames
			.iter()
			.copied()
			.reduce(|a, b| a.union(&b))
			.unwrap_or_default();
		let start =
			DVec2::new(number(edit, "x")?.unwrap_or(all.x), number(edit, "y")?.unwrap_or(all.y));
		let gap = gap(edit)?;
		let edge = edit.get("edge").and_then(Value::as_str);
		let places = match (number(edit, "cols")?, edit.get("axis").and_then(Value::as_str)) {
			(Some(cols), None) => {
				if edge.is_some() {
					return Err(String::from(
						"a grid centers each shape in its cell; `edge` lines up rows and columns",
					));
				}
				if cols < 1.0 || cols.fract() != 0.0 {
					return Err(tr!("blocks.canvas.cols_is_a_whole_number_1_or_more").into_owned());
				}
				grid(&frames, cols as usize, gap, start)
			},
			(None, Some(axis)) => {
				let horizontal = match axis {
					"horizontal" => true,
					"vertical" => false,
					_ => return Err(tr!("blocks.canvas.axis_takes_horizontal_vertical").into_owned()),
				};
				line(&frames, horizontal, gap, start, edge)?
			},
			(Some(_), Some(_)) => {
				return Err(String::from(
					"layout takes `axis` (a row or column) or `cols` (a grid), not both",
				));
			},
			(None, None) => {
				return Err(
					tr!("blocks.canvas.layout_takes_axis_a_row_or_column_or_cols").into_owned(),
				);
			},
		};
		for ((ids, frame), to) in items.iter().zip(&frames).zip(places) {
			let by = to - frame.origin();
			if by != DVec2::ZERO {
				batch.translate(ids, by).map_err(|e| e.to_string())?;
			}
			self.touched.extend(ids);
		}
		Ok(())
	}

	/// `distribute` with a `gap`: keeps the first of `ids` along the axis
	/// where it is and puts the others after it in their order, exactly
	/// `gap` apart, leaving where they sit across the axis.
	fn spread(
		&mut self,
		batch: &mut Batch<'_>,
		ids: &[Id],
		horizontal: bool,
		gap: f64,
	) -> Result<(), String> {
		if ids.len() < 2 {
			return Err(
				tr!("blocks.canvas.distribute_with_a_gap_takes_two_or_more_shapes").into_owned(),
			);
		}
		let mut boxes = ids
			.iter()
			.map(|&id| Ok((id, frame_of(batch.editor(), &[id])?)))
			.collect::<Result<Vec<_>, String>>()?;
		let start = |r: &DRect| if horizontal { r.x } else { r.y };
		boxes.sort_by(|a, b| start(&a.1).total_cmp(&start(&b.1)));
		let mut at = start(&boxes[0].1);
		for (id, r) in boxes {
			let by = at - start(&r);
			if by != 0.0 {
				let by = if horizontal {
					DVec2::new(by, 0.0)
				} else {
					DVec2::new(0.0, by)
				};
				batch.translate(&[id], by).map_err(|e| e.to_string())?;
			}
			at += if horizontal { r.w } else { r.h } + gap;
			self.touched.push(id);
		}
		Ok(())
	}

	/// What an `add` edit makes.
	fn make(&self, edit: &Map<String, Value>) -> Result<Make, String> {
		let kind = edit.get("type").and_then(Value::as_str).unwrap_or_default();
		let text = edit
			.get("text")
			.and_then(Value::as_str)
			.unwrap_or_default()
			.to_owned();
		let at = || Ok::<_, String>(DVec2::new(need(edit, "x")?, need(edit, "y")?));
		let points = || {
			edit
				.get("points")
				.and_then(Value::as_array)
				.ok_or_else(|| {
					tr!("blocks.canvas.kind_takes_points", kind = aiden_i18n::Arg::display(&kind))
				})?
				.iter()
				.map(|p| point(p).ok_or_else(|| tr!("blocks.canvas.a_point_is_x_y").into_owned()))
				.collect::<Result<Vec<_>, _>>()
		};
		let place = |key: &str| {
			edit.get(key).and_then(point).ok_or_else(|| {
				tr!(
					"blocks.canvas.a_line_takes_key_x_y_arrows_attach_to",
					key = aiden_i18n::Arg::display(&key)
				)
			})
		};
		Ok(match kind {
			"rect" | "ellipse" | "diamond" | "triangle" | "hexagon" | "parallelogram" | "star"
			| "cylinder" | "pill" | "bracket" | "brace" | "note" => {
				let form: Form = serde_json::from_value(json!(kind)).map_err(|e| e.to_string())?;
				let corner = at()?;
				let size = DVec2::new(need(edit, "w")?, need(edit, "h")?);
				let rect = DRect::from_corners(corner, corner + size);
				Make::Geo { form, rect, label: text }
			},
			"text" => Make::Text { at: at()?, text, width: number(edit, "w")? },
			"arrow" => Make::Arrow {
				from:  self.end(edit, "from_shape", "from_point")?,
				to:    self.end(edit, "to_shape", "to_point")?,
				label: text,
			},
			"line" => Make::Line { from: place("from_point")?, to: place("to_point")? },
			"polygon" => Make::Polygon { points: points()?, label: text },
			"curve" => Make::Curve {
				points: points()?,
				closed: field(edit, &tr!("blocks.canvas.closed"))?.unwrap_or(false),
			},
			"ink" => Make::Ink { points: points()?, pen: Pen::Ink },
			"highlight" => Make::Ink { points: points()?, pen: Pen::Highlighter },
			_ => {
				let path = edit
					.get("path")
					.and_then(Value::as_str)
					.ok_or_else(|| tr!("blocks.canvas.image_takes_a_path"))?;
				#[cfg(native)]
				{
					let bytes = std::fs::read(expand_home(path)).map_err(|e| {
						tr!(
							"blocks.canvas.can_t_read_path_e",
							path = aiden_i18n::Arg::display(&path),
							e = aiden_i18n::Arg::display(&e)
						)
					})?;
					Make::Image { bytes, at: at()?, width: number(edit, "w")? }
				}
				// A browser tab reads no files of its own.
				#[cfg(wasm)]
				return Err(tr!(
					"blocks.canvas.can_t_read_path_a_browser_tab_has_no",
					path = aiden_i18n::Arg::display(&path)
				));
			},
		})
	}

	/// An arrow end: field `shape_key` (a shape id or ref it attaches to) or
	/// `point_key` (a page point), exactly one of them.
	fn end(
		&self,
		edit: &Map<String, Value>,
		shape_key: &str,
		point_key: &str,
	) -> Result<End, String> {
		let given = |key| edit.get(key).filter(|v| !v.is_null());
		match (given(shape_key), given(point_key)) {
			(Some(shape @ Value::String(_)), None) => Ok(End::Shape(shape_ids(shape, &self.refs)?[0])),
			(Some(_), None) => Err(tr!(
				"blocks.canvas.shape_key_is_a_shape_id_or_ref",
				shape_key = aiden_i18n::Arg::display(&shape_key)
			)),
			(None, Some(value)) => point(value).map(End::Point).ok_or_else(|| {
				tr!(
					"blocks.canvas.point_key_is_a_point_x_y",
					point_key = aiden_i18n::Arg::display(&point_key)
				)
			}),
			(Some(_), Some(_)) => Err(tr!(
				"blocks.canvas.an_arrow_end_takes_shape_key_or_point_key",
				shape_key = aiden_i18n::Arg::display(&shape_key),
				point_key = aiden_i18n::Arg::display(&point_key)
			)),
			(None, None) => Err(tr!(
				"blocks.canvas.an_arrow_takes_shape_key_or_point_key",
				shape_key = aiden_i18n::Arg::display(&shape_key),
				point_key = aiden_i18n::Arg::display(&point_key)
			)),
		}
	}

	/// Gives the edit's `ref` to the one shape it made.
	fn name(&mut self, edit: &Map<String, Value>, made: &[Id]) -> Result<(), String> {
		let Some(name) = edit.get("ref").and_then(Value::as_str) else {
			return Ok(());
		};
		let [id] = made else {
			return Err(format!("`ref` names one shape; this made {}", made.len()));
		};
		self.refs.retain(|(n, _)| n != name);
		self.refs.push((name.to_owned(), *id));
		Ok(())
	}

	/// The answer: the refs, the touched shapes as they are now, those gone,
	/// the notes.
	fn report(self, editor: &Editor) -> Value {
		let doc = editor.doc();
		let mut seen = HashSet::default();
		let touched: Vec<Id> = self
			.touched
			.into_iter()
			.filter(|&id| seen.insert(id))
			.collect();
		let shapes: Vec<Value> = touched
			.iter()
			.filter_map(|&id| doc.shape(id))
			.map(|shape| shape_json(editor, shape))
			.collect();
		let removed: Vec<String> = touched
			.iter()
			.filter(|&&id| doc.shape(id).is_none())
			.map(Id::to_string)
			.collect();
		let refs: Map<String, Value> = self
			.refs
			.into_iter()
			.map(|(name, id)| (name, json!(id.to_string())))
			.collect();
		let mut notes = self.notes;
		notes.extend(cramped(editor, &seen));
		let mut out = json!({ "refs": refs, "shapes": shapes });
		if !removed.is_empty() {
			out["removed"] = json!(removed);
		}
		if !notes.is_empty() {
			out["notes"] = json!(notes);
		}
		out
	}
}

/// The edit's `op`, known.
fn op(edit: &Map<String, Value>) -> Result<&str, String> {
	let ops = OPS.join(", ");
	match (edit.get("op").and_then(Value::as_str), edit.get("type").and_then(Value::as_str)) {
		(Some(op), _) if OPS.contains(&op) => Ok(op),
		(Some(op), _) => Err(tr!(
			"blocks.canvas.unknown_op_op_ops_ops",
			op = aiden_i18n::Arg::display(&op),
			ops = aiden_i18n::Arg::display(&ops)
		)),
		(None, Some(kind)) if TYPES.contains(&kind) => Err(format!(
			"an edit needs an `op`; to make a {kind}: {{\"op\": \"add\", \"type\": \"{kind}\", …}}"
		)),
		(None, Some(kind)) if OPS.contains(&kind) => {
			Err(format!("`{kind}` is an op, not a type: {{\"op\": \"{kind}\", …}}"))
		},
		(None, _) => {
			Err(tr!("blocks.canvas.an_edit_needs_an_op_ops", ops = aiden_i18n::Arg::display(&ops)))
		},
	}
}

/// Refuses an `add` `type` that is missing or unknown.
fn check_type(kind: &str) -> Result<(), String> {
	if TYPES.contains(&kind) {
		return Ok(());
	}
	let types = TYPES.join(", ");
	Err(match kind {
		"" => tr!("blocks.canvas.add_takes_a_type_types", types = aiden_i18n::Arg::display(&types)),
		op if OPS.contains(&op) => format!("`{op}` is an op, not a type: {{\"op\": \"{op}\", …}}"),
		other => tr!(
			"blocks.canvas.unknown_type_other_types_types",
			other = aiden_i18n::Arg::display(&other),
			types = aiden_i18n::Arg::display(&types)
		),
	})
}

/// Whether an `op` edit (an `add` of `kind`) takes field `key`.
fn takes(op: &str, kind: &str, key: &str) -> bool {
	let ids = matches!(key, "ids" | "id");
	match op {
		"add" => {
			matches!(key, "type" | "ref")
				|| STYLE.contains(&key)
				|| match kind {
					"rect" | "ellipse" | "diamond" | "triangle" | "hexagon" | "parallelogram"
					| "star" | "cylinder" | "pill" | "note" => {
						matches!(key, "x" | "y" | "w" | "h" | "text")
					},
					"bracket" | "brace" => matches!(key, "x" | "y" | "w" | "h"),
					"text" => matches!(key, "x" | "y" | "w" | "text"),
					"arrow" => {
						matches!(key, "from_shape" | "to_shape" | "from_point" | "to_point" | "text")
					},
					"line" => matches!(key, "from_point" | "to_point"),
					"polygon" => matches!(key, "points" | "text"),
					"curve" => matches!(key, "points" | "closed"),
					"ink" | "highlight" => key == "points",
					"image" => matches!(key, "path" | "x" | "y" | "w"),
					_ => false,
				}
		},
		"move" => ids || matches!(key, "dx" | "dy" | "x" | "y"),
		"resize" => ids || matches!(key, "w" | "h" | "x" | "y"),
		"rotate" => ids || key == "degrees",
		"text" => ids || key == "text",
		"style" => ids || STYLE.contains(&key),
		"group" | "duplicate" => ids || key == "ref",
		"order" => ids || key == "to",
		"align" => ids || key == "edge",
		"distribute" => ids || matches!(key, "axis" | "gap"),
		"flip" => ids || key == "axis",
		"layout" => matches!(key, "ids" | "groups" | "axis" | "cols" | "gap" | "x" | "y" | "edge"),
		"look" => key == "look",
		"paper" => key == "paper",
		"show" => ids || matches!(key, "x" | "y" | "w" | "h"),
		_ => ids,
	}
}

/// Refuses field `key` of an `op` edit (an `add` of `kind`), naming the
/// fields it takes.
fn stray(op: &str, kind: &str, key: &str) -> String {
	let what = if op == "add" {
		format!("add {kind}")
	} else {
		op.to_owned()
	};
	let fields: Vec<&str> = FIELDS
		.iter()
		.chain(&STYLE)
		.copied()
		.filter(|f| takes(op, kind, f))
		.collect();
	format!("`{key}` is no field of {what}; it takes {}", fields.join(", "))
}

/// The edit's `gap`: zero or more, else [`GAP`].
fn gap(edit: &Map<String, Value>) -> Result<f64, String> {
	match number(edit, "gap")? {
		Some(gap) if gap < 0.0 => Err(tr!("blocks.canvas.gap_is_zero_or_more").into_owned()),
		gap => Ok(gap.unwrap_or(GAP)),
	}
}

/// Top-lefts that put boxes `frames` in a row (`horizontal`) or column from
/// `start`, `gap` apart, lined up across it at `edge` (a row: top, middle
/// or bottom; a column: left, center or right; default the middle).
fn line(
	frames: &[DRect],
	horizontal: bool,
	gap: f64,
	start: DVec2,
	edge: Option<&str>,
) -> Result<Vec<DVec2>, String> {
	let share = match (horizontal, edge) {
		(true, Some("top")) | (false, Some("left")) => 0.0,
		(true, Some("middle") | None) | (false, Some("center") | None) => 0.5,
		(true, Some("bottom")) | (false, Some("right")) => 1.0,
		(true, Some(_)) => {
			return Err(tr!("blocks.canvas.a_row_lines_up_at_edge_top_middle_or").into_owned());
		},
		(false, Some(_)) => {
			return Err(tr!("blocks.canvas.a_column_lines_up_at_edge_left_center_or").into_owned());
		},
	};
	let (along, across) = if horizontal {
		(DVec2::X, DVec2::Y)
	} else {
		(DVec2::Y, DVec2::X)
	};
	let size = |r: &DRect| DVec2::from(r.size());
	let span = frames
		.iter()
		.map(|r| size(r).dot(across))
		.fold(0.0, f64::max);
	let mut at = start.dot(along);
	Ok(frames
		.iter()
		.map(|r| {
			let cross = start.dot(across) + (span - size(r).dot(across)) * share;
			let p = along * at + across * cross;
			at += size(r).dot(along) + gap;
			p
		})
		.collect())
}

/// Top-lefts that put boxes `frames` row by row in a grid of `cols` columns
/// from `start`, each centered in a cell as big as the biggest box, cells
/// `gap` apart.
fn grid(frames: &[DRect], cols: usize, gap: f64, start: DVec2) -> Vec<DVec2> {
	let cell = frames
		.iter()
		.fold(DVec2::ZERO, |c, r| c.max(DVec2::from(r.size())));
	frames
		.iter()
		.enumerate()
		.map(|(i, r)| {
			let at = DVec2::new((i % cols) as f64, (i / cols) as f64);
			start + at * (cell + gap) + (cell - DVec2::from(r.size())) * 0.5
		})
		.collect()
}

/// Notes on the arrows among `touched` or attached to them whose two shapes
/// touch or overlap: such an arrow draws short or not at all.
fn cramped(editor: &Editor, touched: &HashSet<Id>) -> Vec<String> {
	let doc = editor.doc();
	tree(doc, doc.children(None))
		.into_iter()
		.filter_map(|id| {
			let Kind::Arrow(a) = &doc.shape(id)?.kind else {
				return None;
			};
			let (from, to) = (a.start.bind.as_ref()?.target, a.end.bind.as_ref()?.target);
			if ![id, from, to].iter().any(|id| touched.contains(id)) {
				return None;
			}
			editor.frame(from)?.touches(&editor.frame(to)?).then(|| {
				format!(
					"arrow {id}: shapes {from} and {to} touch or overlap, so it draws short or not at \
					 all; leave a gap between them"
				)
			})
		})
		.collect()
}

/// The style fields of `edit` as style edits, each with its JSON protocol key.
fn style_edits(edit: &Map<String, Value>) -> Result<Vec<(&'static str, StyleEdit)>, String> {
	let fill = match edit.get("fill") {
		None => None,
		Some(Value::Null) => Some(None),
		Some(Value::String(s)) if s.trim().eq_ignore_ascii_case("none") => Some(None),
		Some(value) => Some(Some(color("fill", value)?)),
	};
	let size = |key| Ok::<_, String>(number(edit, key)?.map(|n| n as f32));
	let mut out = Vec::new();
	let mut add = |key: &'static str, made: Option<StyleEdit>| out.extend(made.map(|e| (key, e)));
	let color_field = edit.get("color").map(|v| color("color", v)).transpose()?;
	add("color", color_field.map(StyleEdit::Color));
	add("fill", fill.map(StyleEdit::Fill));
	add("width", size("width")?.map(StyleEdit::Width));
	add("dash", field(edit, "dash")?.map(StyleEdit::Dash));
	add("opacity", size("opacity")?.map(StyleEdit::Opacity));
	add("font_size", size("font_size")?.map(StyleEdit::FontSize));
	add("align", field(edit, "align")?.map(StyleEdit::Align));
	add("valign", field(edit, "valign")?.map(StyleEdit::VAlign));
	add("bold", field(edit, "bold")?.map(StyleEdit::Bold));
	add("italic", field(edit, "italic")?.map(StyleEdit::Italic));
	add("underline", field(edit, "underline")?.map(StyleEdit::Underline));
	add("size", size("size")?.map(StyleEdit::InkSize));
	add("start_head", field(edit, "start_head")?.map(StyleEdit::StartHead));
	add("end_head", field(edit, "end_head")?.map(StyleEdit::EndHead));
	add("route", field(edit, "route")?.map(StyleEdit::Route));
	Ok(out)
}

/// A color by its palette name (any case) or as `#rrggbb[aa]`.
fn color(key: &str, value: &Value) -> Result<Color, String> {
	let word = value.as_str().map_or_default(str::trim);
	if let Some(&swatch) = Swatch::ALL
		.iter()
		.find(|s| s.name().eq_ignore_ascii_case(word))
	{
		return Ok(Color::Swatch(swatch));
	}
	if word.starts_with('#') {
		return word.parse();
	}
	let names: Vec<String> = Swatch::ALL
		.iter()
		.map(|s| s.name().to_lowercase())
		.collect();
	Err(format!("`{key}` takes {} or #rrggbb", names.join(", ")))
}

/// Field `key` of `edit` as a `T` by its JSON name, when present.
fn field<T: DeserializeOwned>(edit: &Map<String, Value>, key: &str) -> Result<Option<T>, String> {
	match edit.get(key) {
		None | Some(Value::Null) => Ok(None),
		Some(value) => serde_json::from_value(value.clone())
			.map(Some)
			.map_err(|e| {
				tr!(
					"blocks.canvas.key_e",
					key = aiden_i18n::Arg::display(&key),
					e = aiden_i18n::Arg::display(&e)
				)
			}),
	}
}

/// Number field `key` of `edit`, when present.
fn number(edit: &Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
	match edit.get(key) {
		None | Some(Value::Null) => Ok(None),
		Some(value) => value
			.as_f64()
			.filter(|n| n.is_finite())
			.map(Some)
			.ok_or_else(|| {
				tr!("blocks.canvas.key_is_a_number", key = aiden_i18n::Arg::display(&key))
			}),
	}
}

/// Number field `key` of `edit`.
fn need(edit: &Map<String, Value>, key: &str) -> Result<f64, String> {
	number(edit, key)?
		.ok_or_else(|| tr!("blocks.canvas.key_is_missing", key = aiden_i18n::Arg::display(&key)))
}

/// `[x, y]` or `{"x", "y"}`.
fn point(value: &Value) -> Option<DVec2> {
	let (x, y) = match value {
		Value::Array(xy) if xy.len() == 2 => (xy[0].as_f64()?, xy[1].as_f64()?),
		Value::Object(o) => (o.get("x")?.as_f64()?, o.get("y")?.as_f64()?),
		_ => return None,
	};
	(x.is_finite() && y.is_finite()).then_some(DVec2::new(x, y))
}

/// `{"x", "y", "w", "h"}` as a page rectangle.
pub fn rect(value: &Value) -> Result<DRect, String> {
	area(
		value
			.as_object()
			.ok_or_else(|| tr!("blocks.canvas.an_area_is_x_y_w_h", shape = "{x, y, w, h}"))?,
	)
}

/// The `x`, `y`, `w` and `h` of `fields` as a page rectangle.
fn area(fields: &Map<String, Value>) -> Result<DRect, String> {
	let side = |key| need(fields, key);
	let (x, y, w, h) = (side("x")?, side("y")?, side("w")?, side("h")?);
	Ok(DRect::from_corners(DVec2::new(x, y), DVec2::new(x + w, y + h)))
}

/// Shape ids (or `refs` names): a list, or one string.
pub fn shape_ids(value: &Value, refs: &[(String, Id)]) -> Result<Vec<Id>, String> {
	let words: Vec<&str> = match value {
		Value::String(word) => vec![word.as_str()],
		Value::Array(words) => words
			.iter()
			.map(|w| {
				w.as_str()
					.ok_or_else(|| tr!("blocks.canvas.shape_ids_are_strings"))
			})
			.collect::<Result<_, _>>()?,
		_ => return Err(tr!("blocks.canvas.this_edit_takes_ids").into_owned()),
	};
	if words.is_empty() {
		return Err(tr!("blocks.canvas.ids_is_empty").into_owned());
	}
	words
		.into_iter()
		.map(|word| {
			let word = word.trim();
			refs
				.iter()
				.find(|(name, _)| name == word)
				.map(|&(_, id)| id)
				.map_or_else(|| word.parse::<Id>(), Ok)
				.map_err(|_| {
					format!(
						"`{word}` is no shape id (16 hex digits) nor a ref given earlier in this call"
					)
				})
		})
		.collect()
}

/// The page box of the frames of `ids`.
pub fn frame_of(editor: &Editor, ids: &[Id]) -> Result<DRect, String> {
	ids.iter()
		.map(|&id| {
			editor
				.frame(id)
				.ok_or_else(|| tr!("blocks.canvas.no_shape_id", id = aiden_i18n::Arg::display(&id)))
		})
		.reduce(|a, b| Ok(a?.union(&b?)))
		.unwrap_or_else(|| Err(tr!("blocks.canvas.no_shapes").into_owned()))
}
