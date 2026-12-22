//! `aiden.ui`: the TSP node builders of [`aiden_lens::build`] for Lua. Every
//! function converts its Lua arguments into the builder's Rust types, calls
//! the builder and hands back the wire node as a Lua table, so a plugin's
//! views are exactly what a Rust lens builds.

use std::path::Path;

use mlua::{FromLuaMulti, Lua, MaybeSend, Table, Value};
use serde_json::{Map, Value as Json};
use aiden_lens::build::{
	self, Align, Cell, Col, Diag, Item, Node, NodeExt, Row, Severity, Span, Stat, TreeNode, Truncate,
};

use crate::api::json::{from_json, to_json};

/// Sets `aiden.ui` to the builder functions.
pub(super) fn install(lua: &Lua, aiden: &Table) -> mlua::Result<()> {
	let ui = lua.create_table()?;
	add(lua, &ui, "span", |(t, s): (Value, Value)| {
		Ok(build::span(string("span", "t", &t)?, &opt_string("span", "s", &s)?.unwrap_or_default()))
	})?;
	add(lua, &ui, "link", |(t, href, s): (Value, Value, Value)| {
		Ok(build::link(
			string("link", "t", &t)?,
			string("link", "href", &href)?,
			&opt_string("link", "s", &s)?.unwrap_or_default(),
		))
	})?;
	add(lua, &ui, "path", |(p, cwd): (Value, Value)| {
		let cwd = opt_string("path", "cwd", &cwd)?;
		Ok(build::path(string("path", "p", &p)?, cwd.as_deref().map(Path::new)))
	})?;
	add(lua, &ui, "text", |s: Value| Ok(build::text(spans("text", "spans", &s)?)))?;
	add(lua, &ui, "col", |c: Value| Ok(build::col(nodes("col", "children", &c)?)))?;
	add(lua, &ui, "lines", |c: Value| Ok(build::lines(nodes("lines", "children", &c)?)))?;
	add(lua, &ui, "row", |c: Value| Ok(build::row(nodes("row", "children", &c)?)))?;
	add(lua, &ui, "card", |(head, c, props): (Value, Value, Value)| {
		let mut out = build::card(spans("card", "head", &head)?, nodes("card", "children", &c)?);
		let meta = if props.is_nil() {
			Vec::new()
		} else {
			let p = Fields::new("card", "props", &props)?;
			p.get("icon", opt_string)?;
			p.get("end", opt_string)?;
			p.get("meta", spans)?
		};
		for (k, v) in props_arg("card", "props", &props)? {
			out = out.prop(&k, v);
		}
		if !meta.is_empty() {
			// One span or a string reads as a span list, as `head` does.
			out = out.prop("meta", Json::Array(meta));
		}
		Ok(out)
	})?;
	add(lua, &ui, "section", |(head, c): (Value, Value)| {
		Ok(build::section(spans("section", "head", &head)?, nodes("section", "children", &c)?))
	})?;
	add(lua, &ui, "rule", |label: Value| Ok(build::rule(spans("rule", "label", &label)?)))?;
	add(lua, &ui, "badge", |(t, tone): (Value, Value)| {
		Ok(build::badge(
			string("badge", "t", &t)?,
			&opt_string("badge", "tone", &tone)?.unwrap_or_default(),
		))
	})?;
	add(lua, &ui, "button", |(text, props): (Value, Value)| {
		let mut out = build::button(opt_string("button", "text", &text)?.unwrap_or_default());
		if !props.is_nil() {
			let p = Fields::new("button", "props", &props)?;
			p.get("icon", opt_string)?;
			p.get("keys", strings)?;
			p.get("variant", |f, arg, v| {
				one_of(f, arg, v, &["default", "primary", "quiet", "danger"])
			})?;
			p.get("size", |f, arg, v| one_of(f, arg, v, &["md", "sm"]))?;
			p.get("on", flag)?;
			p.get("busy", flag)?;
			p.get("disabled", |f, arg, v| match v {
				Value::Nil | Value::Boolean(_) | Value::String(_) => Ok(()),
				_ => Err(bad(f, arg, "ui.boolean_or_reason", v)),
			})?;
		}
		for (k, v) in props_arg("button", "props", &props)? {
			out = out.prop(&k, v);
		}
		Ok(out)
	})?;
	add(lua, &ui, "stats", |items: Value| {
		Ok(build::stats(seq("stats", "items", &items, |arg, v| stat("stats", arg, v))?))
	})?;
	add(lua, &ui, "kv", |items: Value| {
		let items = seq("kv", "items", &items, |arg, item| pair("kv", arg, item, spans, spans))?;
		Ok(build::kv(items))
	})?;
	add(lua, &ui, "meter_cell", |(value, thresholds): (Value, Value)| {
		let thresholds =
			opt("meter_cell", "thresholds", &thresholds, |f, arg, v| pair(f, arg, v, number, number))?;
		Ok(cell_json(build::meter_cell(number("meter_cell", "value", &value)?, thresholds)))
	})?;
	add(lua, &ui, "meter_parts_cell", |parts: Value| {
		let parts = seq("meter_parts_cell", "parts", &parts, |arg, p| {
			pair("meter_parts_cell", arg, p, number, string)
		})?;
		Ok(cell_json(meter_parts_cell(&parts)))
	})?;
	add(lua, &ui, "table", |(cols, rows, opts): (Value, Value, Value)| {
		let cols = seq("table", "cols", &cols, |arg, c| col("table", arg, c))?;
		let mut index = 0;
		let rows = seq("table", "rows", &rows, |arg, r| {
			index += 1;
			row("table", arg, index - 1, r)
		})?;
		let mut out = table(cols, rows);
		if !opts.is_nil() {
			let o = Fields::new("table", "opts", &opts)?;
			if o.get("selectable", flag)? {
				out = out.prop("selectable", true);
			}
			if let Some(selected) = o.get("selected", opt_string)? {
				out = out.prop("selected", selected);
			}
			let empty = o.get("empty", spans)?;
			if !empty.is_empty() {
				out = out.prop("empty", empty);
			}
		}
		Ok(out)
	})?;
	add(lua, &ui, "tree", |nodes: Value| {
		Ok(build::tree(seq("tree", "nodes", &nodes, |arg, n| tree_node("tree", arg, n))?))
	})?;
	add(lua, &ui, "list", |items: Value| {
		let (items, tones): (Vec<Item>, Vec<Option<String>>) =
			seq("list", "items", &items, |arg, i| item("list", arg, i))?
				.into_iter()
				.unzip();
		let mut out = build::list(items);
		if let Some(children) = out.get_mut("c").and_then(Json::as_array_mut) {
			for (child, tone) in children.iter_mut().zip(tones) {
				if let Some(tone) = tone {
					*child = std::mem::take(child).tone(&tone);
				}
			}
		}
		Ok(out)
	})?;
	add(lua, &ui, "code", |(text, lang, start): (Value, Value, Value)| {
		Ok(build::code(
			string("code", "text", &text)?,
			opt_string("code", "lang", &lang)?.as_deref(),
			opt("code", "start", &start, uint)?,
		))
	})?;
	add(lua, &ui, "diff", |(text, path): (Value, Value)| {
		Ok(build::diff(string("diff", "text", &text)?, opt_string("diff", "path", &path)?.as_deref()))
	})?;
	add(lua, &ui, "md", |(text, opts): (Value, Value)| {
		let mut out = build::md(string("md", "text", &text)?);
		if !opts.is_nil() {
			let o = Fields::new("md", "opts", &opts)?;
			if let Some(cwd) = o.get("cwd", opt_string)? {
				if cwd.trim().is_empty() || cwd.contains('\0') {
					return Err(err("md", aiden_i18n::tr!("ui.cwd", cwd = format!("{cwd:?}"))));
				}
				out = out.prop("cwd", cwd);
			}
			// Run is on unless turned off.
			if o.get("run", |f, arg, v| opt(f, arg, v, flag))? == Some(false) {
				out = out.prop("run", false);
			}
			if o.get("icons", flag)? {
				out = out.prop("icons", true);
			}
			if let Some(head) = o.get("head", |f, arg, v| one_of(f, arg, v, &["hover", "always"]))? {
				out = out.prop("head", head);
			}
		}
		Ok(out)
	})?;
	add(lua, &ui, "meter", |(value, label): (Value, Value)| {
		Ok(build::meter(number("meter", "value", &value)?, spans("meter", "label", &label)?))
	})?;
	add(lua, &ui, "progress", |(value, label): (Value, Value)| {
		Ok(build::progress(
			opt("progress", "value", &value, number)?,
			spans("progress", "label", &label)?,
		))
	})?;
	add(lua, &ui, "bars", |series: Value| Ok(build::bars(series_arg("bars", &series)?)))?;
	add(lua, &ui, "spark", |series: Value| Ok(build::spark(series_arg("spark", &series)?)))?;
	add(lua, &ui, "ansi", |text: Value| Ok(build::ansi(string("ansi", "text", &text)?)))?;
	add(lua, &ui, "diagnostic", |(d, cwd): (Value, Value)| {
		let cwd = opt_string("diagnostic", "cwd", &cwd)?;
		Ok(build::diagnostic(&diag("diagnostic", "d", &d)?, cwd.as_deref().map(Path::new)))
	})?;
	add(
		lua,
		&ui,
		"test_summary",
		|(passed, failed, skipped, took): (Value, Value, Value, Value)| {
			Ok(build::test_summary(
				uint("test_summary", "passed", &passed)?,
				uint("test_summary", "failed", &failed)?,
				uint("test_summary", "skipped", &skipped)?,
				opt_string("test_summary", "took", &took)?.as_deref(),
			))
		},
	)?;
	add(lua, &ui, "overflow", |hidden: Value| {
		Ok(build::overflow(uint("overflow", "hidden", &hidden)? as usize))
	})?;
	add(lua, &ui, "node", |(kind, props, children): (Value, Value, Value)| {
		Ok(node(
			string("node", "kind", &kind)?,
			props_arg("node", "props", &props)?,
			nodes("node", "children", &children)?,
		))
	})?;
	add(lua, &ui, "el", |(tag, props, children): (Value, Value, Value)| {
		let tag = string("el", "tag", &tag)?;
		let props = props_arg("el", "props", &props)?;
		let mut out = build::el(&tag, nodes("el", "children", &children)?);
		for (k, v) in props.into_iter().filter(|(k, _)| k != "tag") {
			out = out.prop(&k, v);
		}
		Ok(out)
	})?;
	aiden.set("ui", ui)
}

/// Sets `ui[name]` to a Lua function running `f` on its arguments and
/// returning the node as a Lua table.
fn add<A, F>(lua: &Lua, ui: &Table, name: &str, f: F) -> mlua::Result<()>
where
	A: FromLuaMulti,
	F: Fn(A) -> mlua::Result<Node> + MaybeSend + 'static,
{
	ui.set(name, lua.create_function(move |lua, args: A| from_json(lua, &f(args)?))?)
}

/// A node of `kind` with `props` (dropped when empty) and `children`
/// (dropped when empty), as `build`'s own node constructor makes them.
fn node(kind: String, props: Map<String, Json>, children: Vec<Node>) -> Node {
	let mut out = Map::new();
	out.insert("k".into(), Json::String(kind));
	if !props.is_empty() {
		out.insert("p".into(), Json::Object(props));
	}
	if !children.is_empty() {
		out.insert("c".into(), Json::Array(children));
	}
	Json::Object(out)
}

/// Static id a column goes into [`build::table`] under before its own id
/// replaces it.
const COL: &str = "c";

/// [`build::table_rows`] over columns with runtime ids. `Col::id` is
/// `&'static str`, so each column is built alone under [`COL`] and its
/// header and cells are put into the frame of a column-less table of the
/// rows (their ids and fields) under its own id (a later column with the
/// same id wins, as in `build::table`).
fn table(cols: Vec<(String, Col)>, mut rows: Vec<Row>) -> Node {
	let mut by_row: Vec<_> = rows
		.iter_mut()
		.map(|r| std::mem::take(&mut r.cells).into_iter())
		.collect();
	let mut out = build::table_rows(Vec::new(), rows);
	let mut heads = Vec::with_capacity(cols.len());
	let mut cells = vec![Map::new(); by_row.len()];
	for (id, col) in cols {
		let column: Vec<Vec<Cell>> = by_row
			.iter_mut()
			.map(|r| r.next().into_iter().collect())
			.collect();
		let mut one = build::table(vec![Col { id: COL, ..col }], column);
		let p = &mut one["p"];
		let mut head = p["cols"][0].take();
		head["id"] = Json::String(id.clone());
		heads.push(head);
		if let Some(built) = p["rows"].as_array_mut() {
			for (cells, row) in cells.iter_mut().zip(built) {
				if let Some(cell) = row["cells"].get_mut(COL) {
					cells.insert(id.clone(), cell.take());
				}
			}
		}
	}
	let p = &mut out["p"];
	p["cols"] = Json::Array(heads);
	if let Some(frame) = p["rows"].as_array_mut() {
		for (row, cells) in frame.iter_mut().zip(cells) {
			row["cells"] = Json::Object(cells);
		}
	}
	out
}

/// [`build::meter_parts_cell`] over owned tokens.
fn meter_parts_cell(parts: &[(f64, String)]) -> Cell {
	let parts: Vec<(f64, &str)> = parts.iter().map(|(v, t)| (*v, t.as_str())).collect();
	build::meter_parts_cell(&parts)
}

/// The wire value of `cell`: a one-cell table carries it verbatim.
fn cell_json(cell: Cell) -> Json {
	let mut out = build::table(vec![Col::new(COL, "")], vec![vec![cell]]);
	out["p"]["rows"][0]["cells"][COL].take()
}

/// A `aiden.ui.<f>` error.
fn err(f: &str, msg: impl std::fmt::Display) -> mlua::Error {
	mlua::Error::runtime(aiden_i18n::tr!("ui.error", function = f, message = msg.to_string()))
}

/// Argument `arg` of `f` isn't what it should be.
fn bad(f: &str, arg: &str, want: &str, v: &Value) -> mlua::Error {
	err(
		f,
		aiden_i18n::tr!(
			"ui.expected",
			arg = arg,
			want = aiden_i18n::tr!(want),
			kind = v.type_name()
		),
	)
}

/// `v` as JSON.
fn lua_json(f: &str, arg: &str, v: &Value) -> mlua::Result<Json> {
	to_json(v).map_err(|e| err(f, format!("{arg}: {e}")))
}

/// A table argument whose fields convert with errors naming them.
struct Fields<'a> {
	f:   &'a str,
	arg: &'a str,
	t:   &'a Table,
}

impl<'a> Fields<'a> {
	/// The fields of table `v`.
	fn new(f: &'a str, arg: &'a str, v: &'a Value) -> mlua::Result<Self> {
		match v {
			Value::Table(t) => Ok(Self { f, arg, t }),
			_ => Err(bad(f, arg, "ui.table", v)),
		}
	}

	/// Field `k` through `conv`.
	fn get<T>(
		&self,
		k: &str,
		conv: impl FnOnce(&str, &str, &Value) -> mlua::Result<T>,
	) -> mlua::Result<T> {
		let v: Value = self.t.get(k)?;
		conv(self.f, &format!("{}.{k}", self.arg), &v)
	}
}

/// `conv` of `v`, `None` when nil.
fn opt<T>(
	f: &str,
	arg: &str,
	v: &Value,
	conv: impl FnOnce(&str, &str, &Value) -> mlua::Result<T>,
) -> mlua::Result<Option<T>> {
	if v.is_nil() {
		Ok(None)
	} else {
		conv(f, arg, v).map(Some)
	}
}

/// The items of sequence `v` through `each` (nil is empty).
fn seq<T>(
	f: &str,
	arg: &str,
	v: &Value,
	mut each: impl FnMut(&str, &Value) -> mlua::Result<T>,
) -> mlua::Result<Vec<T>> {
	match v {
		Value::Nil => Ok(Vec::new()),
		Value::Table(t) => t
			.sequence_values::<Value>()
			.enumerate()
			.map(|(i, item)| each(&format!("{arg}[{}]", i + 1), &item?))
			.collect(),
		_ => Err(bad(f, arg, "ui.list", v)),
	}
}

/// A two-item array `{a, b}`.
fn pair<A, B>(
	f: &str,
	arg: &str,
	v: &Value,
	a: impl FnOnce(&str, &str, &Value) -> mlua::Result<A>,
	b: impl FnOnce(&str, &str, &Value) -> mlua::Result<B>,
) -> mlua::Result<(A, B)> {
	let Value::Table(t) = v else {
		return Err(err(f, aiden_i18n::tr!("ui.pair", arg = arg, kind = v.type_name())));
	};
	Ok((
		a(f, &format!("{arg}[1]"), &t.get::<Value>(1)?)?,
		b(f, &format!("{arg}[2]"), &t.get::<Value>(2)?)?,
	))
}

/// A string (numbers read as their text).
fn string(f: &str, arg: &str, v: &Value) -> mlua::Result<String> {
	match v {
		Value::String(s) => Ok(s.to_string_lossy()),
		Value::Integer(i) => Ok(i.to_string()),
		Value::Number(n) => Ok(n.to_string()),
		_ => Err(bad(f, arg, "ui.string", v)),
	}
}

/// A string, `None` when nil.
fn opt_string(f: &str, arg: &str, v: &Value) -> mlua::Result<Option<String>> {
	opt(f, arg, v, string)
}

/// A number.
fn number(f: &str, arg: &str, v: &Value) -> mlua::Result<f64> {
	match v {
		Value::Integer(i) => Ok(*i as f64),
		Value::Number(n) => Ok(*n),
		_ => Err(bad(f, arg, "ui.number", v)),
	}
}

/// A whole number in `min..=max`.
fn whole(f: &str, arg: &str, v: &Value, min: f64, max: f64) -> mlua::Result<f64> {
	let n = number(f, arg, v)?;
	if n.fract() == 0.0 && (min..=max).contains(&n) {
		Ok(n)
	} else {
		Err(err(
			f,
			aiden_i18n::tr!(
				"ui.whole",
				arg = arg,
				min = min.to_string(),
				max = max.to_string(),
				n = n.to_string()
			),
		))
	}
}

/// A non-negative integer.
fn uint(f: &str, arg: &str, v: &Value) -> mlua::Result<u32> {
	whole(f, arg, v, 0.0, f64::from(u32::MAX)).map(|n| n as u32)
}

/// A signed integer.
fn int(f: &str, arg: &str, v: &Value) -> mlua::Result<i32> {
	whole(f, arg, v, f64::from(i32::MIN), f64::from(i32::MAX)).map(|n| n as i32)
}

/// A boolean, `false` when nil.
fn flag(f: &str, arg: &str, v: &Value) -> mlua::Result<bool> {
	match v {
		Value::Nil => Ok(false),
		Value::Boolean(b) => Ok(*b),
		_ => Err(bad(f, arg, "ui.boolean", v)),
	}
}

/// A list of strings.
fn strings(f: &str, arg: &str, v: &Value) -> mlua::Result<Vec<String>> {
	seq(f, arg, v, |arg, s| string(f, arg, s))
}

/// One span: a span table, or a string as a plain span.
fn span_item(f: &str, arg: &str, v: &Value) -> mlua::Result<Span> {
	match v {
		Value::Table(_) => {
			let span = lua_json(f, arg, v)?;
			if span.get("t").is_some_and(Json::is_string) {
				Ok(span)
			} else {
				Err(err(f, aiden_i18n::tr!("ui.span", arg = arg)))
			}
		},
		Value::String(_) | Value::Integer(_) | Value::Number(_) => {
			Ok(build::span(string(f, arg, v)?, ""))
		},
		_ => Err(bad(f, arg, "ui.span_or_string", v)),
	}
}

/// A span list: a list of spans and strings, or one span or string (nil is
/// empty).
fn spans(f: &str, arg: &str, v: &Value) -> mlua::Result<Vec<Span>> {
	if let Value::Table(t) = v
		&& t.raw_len() == 0
		&& !t.raw_get::<Value>("t")?.is_nil()
	{
		return Ok(vec![span_item(f, arg, v)?]);
	}
	match v {
		Value::Table(_) | Value::Nil => seq(f, arg, v, |arg, s| span_item(f, arg, s)),
		_ => Ok(vec![span_item(f, arg, v)?]),
	}
}

/// A list of nodes (nil is empty).
fn nodes(f: &str, arg: &str, v: &Value) -> mlua::Result<Vec<Node>> {
	if let Value::Table(t) = v
		&& t.raw_len() == 0
		&& !t.raw_get::<Value>("k")?.is_nil()
	{
		return Err(err(f, aiden_i18n::tr!("ui.node_list", arg = arg)));
	}
	seq(f, arg, v, |arg, n| {
		let node = lua_json(f, arg, n)?;
		if node.get("k").is_some_and(Json::is_string) {
			Ok(node)
		} else {
			Err(err(f, aiden_i18n::tr!("ui.node", arg = arg)))
		}
	})
}

/// A props table (nil and `{}` are empty).
fn props_arg(f: &str, arg: &str, v: &Value) -> mlua::Result<Map<String, Json>> {
	if v.is_nil() {
		return Ok(Map::new());
	}
	match lua_json(f, arg, v)? {
		Json::Object(p) => Ok(p),
		Json::Array(a) if a.is_empty() => Ok(Map::new()),
		_ => Err(bad(f, arg, "ui.props", v)),
	}
}

/// String `v` when it is one of `names`, `None` when nil.
fn one_of(f: &str, arg: &str, v: &Value, names: &[&str]) -> mlua::Result<Option<String>> {
	let Some(s) = opt_string(f, arg, v)? else {
		return Ok(None);
	};
	if names.contains(&s.as_str()) {
		Ok(Some(s))
	} else {
		Err(err(
			f,
			aiden_i18n::tr!(
				"ui.one_of",
				arg = arg,
				names = names.join(", "),
				value = format!("{s:?}")
			),
		))
	}
}

/// A stat tile `{label, value, sub?, tone?, title?}`.
fn stat(f: &str, arg: &str, v: &Value) -> mlua::Result<Stat> {
	let s = Fields::new(f, arg, v)?;
	Ok(Stat {
		label: s.get("label", spans)?,
		value: s.get("value", spans)?,
		sub:   s.get("sub", spans)?,
		tone:  s.get("tone", opt_string)?.unwrap_or_default(),
		title: s.get("title", opt_string)?.unwrap_or_default(),
	})
}

/// Labeled values `{{label, value}, …}`.
fn series_arg(f: &str, v: &Value) -> mlua::Result<Vec<(String, f64)>> {
	seq(f, "series", v, |arg, p| pair(f, arg, p, string, number))
}

/// A table row: a list of cells (its id is `r<index>`, from 0), or `{id,
/// cells, disabled?, menu?, title?}`.
fn row(f: &str, arg: &str, index: usize, v: &Value) -> mlua::Result<Row> {
	let cells = |f: &str, arg: &str, v: &Value| seq(f, arg, v, |arg, c| cell(f, arg, c));
	if let Value::Table(t) = v
		&& !t.raw_get::<Value>("cells")?.is_nil()
	{
		let r = Fields::new(f, arg, v)?;
		return Ok(Row {
			id:       r.get("id", string)?,
			cells:    r.get("cells", cells)?,
			disabled: r.get("disabled", disabled)?,
			menu:     r.get("menu", strings)?,
			title:    r.get("title", opt_string)?,
		});
	}
	Ok(Row::new(format!("r{index}"), cells(f, arg, v)?))
}

/// A `disabled` field: `Some("")` for true, `Some(reason)` for a reason
/// string, `None` when nil or false.
fn disabled(f: &str, arg: &str, v: &Value) -> mlua::Result<Option<String>> {
	match v {
		Value::Nil | Value::Boolean(false) => Ok(None),
		Value::Boolean(true) => Ok(Some(String::new())),
		Value::String(_) => string(f, arg, v).map(Some),
		_ => Err(bad(f, arg, "ui.boolean_or_reason", v)),
	}
}

/// `cell` with tooltip `title`, when given.
fn titled(cell: Cell, title: Option<String>) -> Cell {
	match title {
		Some(title) => cell.title(title),
		None => cell,
	}
}

/// `cell` in tone `tone`, when given.
fn toned(cell: Cell, tone: Option<String>) -> Cell {
	match tone {
		Some(tone) => cell.tone(&tone),
		None => cell,
	}
}

/// A table cell: a span list; a `meter_cell`/`meter_parts_cell` value
/// (`{meter = {value, thresholds?, tone?}}` or `{meter = {parts, tone?}}`);
/// a text cell `{text, icon?, dot?, tone?, title?}`; a badge `{badge =
/// {text, tone?, title?}}`; a button `{button = {text, act, icon?, keys?,
/// variant?, disabled?}}`; or a sparkline `{spark = {values, tone?, min?,
/// max?, title?}}`.
fn cell(f: &str, arg: &str, v: &Value) -> mlua::Result<Cell> {
	let Value::Table(t) = v else {
		return Ok(spans(f, arg, v)?.into());
	};
	let badge = t.get::<Value>("badge")?;
	if !badge.is_nil() {
		let at = format!("{arg}.badge");
		let b = Fields::new(f, &at, &badge)?;
		let tone = b.get("tone", opt_string)?.unwrap_or_default();
		let cell = build::badge_cell(b.get("text", string)?, &tone);
		return Ok(titled(cell, b.get("title", opt_string)?));
	}
	let button = t.get::<Value>("button")?;
	if !button.is_nil() {
		let at = format!("{arg}.button");
		let b = Fields::new(f, &at, &button)?;
		let mut cell = build::button_cell(b.get("text", string)?, &b.get("act", string)?);
		if let Some(icon) = b.get("icon", opt_string)? {
			cell = cell.icon(&icon);
		}
		let keys = b.get("keys", strings)?;
		if !keys.is_empty() {
			cell = cell.keys(&keys.iter().map(String::as_str).collect::<Vec<_>>());
		}
		let variants = ["default", "primary", "quiet", "danger"];
		if let Some(variant) = b.get("variant", |f, arg, v| one_of(f, arg, v, &variants))? {
			cell = cell.variant(&variant);
		}
		if let Some(reason) = b.get("disabled", disabled)? {
			cell = cell.disabled(&reason);
		}
		return Ok(cell);
	}
	let spark = t.get::<Value>("spark")?;
	if !spark.is_nil() {
		let at = format!("{arg}.spark");
		let s = Fields::new(f, &at, &spark)?;
		let values = s.get("values", |f, arg, v| seq(f, arg, v, |arg, n| number(f, arg, n)))?;
		let range = |k| s.get(k, |f, arg, v| opt(f, arg, v, number));
		let cell = build::spark_cell(&values).range(range("min")?, range("max")?);
		let cell = toned(cell, s.get("tone", opt_string)?);
		return Ok(titled(cell, s.get("title", opt_string)?));
	}
	if !t.get::<Value>("text")?.is_nil() {
		let c = Fields::new(f, arg, v)?;
		let mut cell = build::text_cell(c.get("text", spans)?);
		if let Some(icon) = c.get("icon", opt_string)? {
			cell = cell.icon(&icon);
		}
		if let Some(dot) = c.get("dot", opt_string)? {
			cell = cell.dot(&dot);
		}
		let cell = toned(cell, c.get("tone", opt_string)?);
		return Ok(titled(cell, c.get("title", opt_string)?));
	}
	let meter = t.get::<Value>("meter")?;
	if meter.is_nil() {
		return Ok(spans(f, arg, v)?.into());
	}
	let at = format!("{arg}.meter");
	let m = Fields::new(f, &at, &meter)?;
	let cell = if m.t.get::<Value>("parts")?.is_nil() {
		let thresholds = m.get("thresholds", |f, arg, v| {
			opt(f, arg, v, |f, arg, v| {
				let t = Fields::new(f, arg, v)?;
				Ok((t.get("warn", number)?, t.get("bad", number)?))
			})
		})?;
		build::meter_cell(m.get("value", number)?, thresholds)
	} else {
		let parts = m.get("parts", |f, arg, v| {
			seq(f, arg, v, |arg, p| {
				let p = Fields::new(f, arg, p)?;
				Ok((p.get("value", number)?, p.get("token", string)?))
			})
		})?;
		meter_parts_cell(&parts)
	};
	Ok(toned(cell, m.get("tone", opt_string)?))
}

/// A table column `{id, head, align?, priority?, grow?, truncate?, mono?}`,
/// its id apart.
fn col(f: &str, arg: &str, v: &Value) -> mlua::Result<(String, Col)> {
	let c = Fields::new(f, arg, v)?;
	let col = Col {
		id:       "",
		head:     c.get("head", string)?,
		align:    c.get("align", align)?,
		priority: c
			.get("priority", |f, arg, v| opt(f, arg, v, int))?
			.unwrap_or(0),
		grow:     c
			.get("grow", |f, arg, v| opt(f, arg, v, number))?
			.unwrap_or(0.0) as f32,
		truncate: c.get("truncate", truncate)?,
		mono:     c.get("mono", flag)?,
	};
	Ok((c.get("id", string)?, col))
}

/// An [`Align`] by its wire name (nil is the default).
fn align(f: &str, arg: &str, v: &Value) -> mlua::Result<Align> {
	match opt_string(f, arg, v)?.as_deref() {
		None | Some("start") => Ok(Align::Start),
		Some("center") => Ok(Align::Center),
		Some("end") => Ok(Align::End),
		Some(other) => {
			Err(err(f, aiden_i18n::tr!("ui.align", arg = arg, value = format!("{other:?}"))))
		},
	}
}

/// A [`Truncate`] by its wire name (nil is the default).
fn truncate(f: &str, arg: &str, v: &Value) -> mlua::Result<Truncate> {
	match opt_string(f, arg, v)?.as_deref() {
		None | Some("end") => Ok(Truncate::End),
		Some("start") => Ok(Truncate::Start),
		Some("middle") => Ok(Truncate::Middle),
		Some(other) => {
			Err(err(f, aiden_i18n::tr!("ui.truncate", arg = arg, value = format!("{other:?}"))))
		},
	}
}

/// A [`Severity`] by its label (nil is the default).
fn severity(f: &str, arg: &str, v: &Value) -> mlua::Result<Severity> {
	match opt_string(f, arg, v)?.as_deref() {
		None | Some("error") => Ok(Severity::Error),
		Some("warning") => Ok(Severity::Warning),
		Some("note") => Ok(Severity::Note),
		Some("help") => Ok(Severity::Help),
		Some(other) => {
			Err(err(f, aiden_i18n::tr!("ui.severity", arg = arg, value = format!("{other:?}"))))
		},
	}
}

/// A tree node `{label, icon?, open?, children?}`.
fn tree_node(f: &str, arg: &str, v: &Value) -> mlua::Result<TreeNode> {
	let n = Fields::new(f, arg, v)?;
	Ok(TreeNode {
		label:    n.get("label", spans)?,
		icon:     n.get("icon", opt_string)?,
		open:     n.get("open", flag)?,
		children: n.get("children", |f, arg, v| seq(f, arg, v, |arg, c| tree_node(f, arg, c)))?,
	})
}

/// A list row `{label, detail?, value?, icon?, tone?}`, its tone apart
/// (`Item::tone` is `&'static str`).
fn item(f: &str, arg: &str, v: &Value) -> mlua::Result<(Item, Option<String>)> {
	let i = Fields::new(f, arg, v)?;
	let item = Item {
		label:  i.get("label", spans)?,
		detail: i.get("detail", spans)?,
		value:  i.get("value", spans)?,
		icon:   i.get("icon", opt_string)?,
		tone:   None,
	};
	Ok((item, i.get("tone", opt_string)?))
}

/// A diagnostic `{severity?, code?, message, path?, line?, col?,
/// snippet? = {start, text}, notes?, suggestions? = {{message, line, code}}}`.
fn diag(f: &str, arg: &str, v: &Value) -> mlua::Result<Diag> {
	let d = Fields::new(f, arg, v)?;
	Ok(Diag {
		severity:    d.get("severity", severity)?,
		code:        d.get("code", opt_string)?,
		message:     d.get("message", string)?,
		path:        d.get("path", opt_string)?,
		line:        d.get("line", |f, arg, v| opt(f, arg, v, uint))?,
		col:         d.get("col", |f, arg, v| opt(f, arg, v, uint))?,
		snippet:     d
			.get("snippet", |f, arg, v| opt(f, arg, v, |f, arg, v| pair(f, arg, v, uint, string)))?,
		notes:       d.get("notes", strings)?,
		suggestions: d.get("suggestions", |f, arg, v| {
			seq(f, arg, v, |arg, s| {
				let Value::Table(t) = s else {
					return Err(err(f, aiden_i18n::tr!("ui.triple", arg = arg, kind = s.type_name())));
				};
				Ok((
					string(f, &format!("{arg}[1]"), &t.get::<Value>(1)?)?,
					uint(f, &format!("{arg}[2]"), &t.get::<Value>(2)?)?,
					string(f, &format!("{arg}[3]"), &t.get::<Value>(3)?)?,
				))
			})
		})?,
	})
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use mlua::{Lua, Value};
	use serde_json::{Value as Json, json};
	use aiden_lens::build::{
		self, Align, Cell, Col, Diag, Item, NodeExt, Row, Severity, TreeNode, Truncate, link, span,
	};

	use super::install;
	use crate::api::json::{from_json, to_json};

	/// A bare Lua with `aiden.ui` installed.
	fn lua() -> Lua {
		let lua = Lua::new();
		let aiden = lua.create_table().unwrap();
		install(&lua, &aiden).unwrap();
		lua.globals().set("aiden", aiden).unwrap();
		lua
	}

	/// JSON of Lua expression `src` (`ui` is `aiden.ui`).
	fn eval(lua: &Lua, src: &str) -> Json {
		let v: Value = lua
			.load(format!("local ui = aiden.ui\nreturn {src}"))
			.eval()
			.unwrap();
		to_json(&v).unwrap()
	}

	/// The error of evaluating `src`.
	fn fail(lua: &Lua, src: &str) -> String {
		lua.load(format!("local ui = aiden.ui\nreturn {src}"))
			.eval::<Value>()
			.unwrap_err()
			.to_string()
	}

	/// Asserts `src` builds `node`, both through the Lua table round trip.
	fn same(lua: &Lua, src: &str, node: Json) {
		let want = to_json(&from_json(lua, &node).unwrap()).unwrap();
		assert_eq!(eval(lua, src), want, "{src}");
	}

	#[test]
	fn spans_links_and_paths() {
		let lua = lua();
		same(&lua, "ui.span('a')", span("a", ""));
		same(&lua, "ui.span('a', 'strong')", span("a", "strong"));
		same(&lua, "ui.link('x', 'https://e.com')", link("x", "https://e.com", ""));
		same(&lua, "ui.link('x', 'https://e.com', 'muted')", link("x", "https://e.com", "muted"));
		same(&lua, "ui.path('src/a.rs', '/work')", build::path("src/a.rs", Some(Path::new("/work"))));
		same(&lua, "ui.path('src/a.rs')", build::path("src/a.rs", None));
	}

	#[test]
	fn text_mixes_strings_and_spans() {
		let lua = lua();
		same(
			&lua,
			"ui.text({'plain', ui.span('b', 'strong'), ui.link('c', 'h')})",
			build::text(vec![span("plain", ""), span("b", "strong"), link("c", "h", "")]),
		);
		same(&lua, "ui.text('one')", build::text(vec![span("one", "")]));
		same(&lua, "ui.text(ui.span('one', 'muted'))", build::text(vec![span("one", "muted")]));
		same(&lua, "ui.text({})", build::text(Vec::new()));
		assert!(fail(&lua, "ui.text({true})").contains("aiden.ui.text: spans[1]"));
	}

	#[test]
	fn containers_take_empty_and_full_children() {
		let lua = lua();
		same(&lua, "ui.col({})", build::col(Vec::new()));
		same(
			&lua,
			"ui.col({ui.md('x'), ui.badge('ok', 'success')})",
			build::col(vec![build::md("x"), build::badge("ok", "success")]),
		);
		same(&lua, "ui.lines({ui.ansi('a')})", build::lines(vec![build::ansi("a")]));
		same(&lua, "ui.row({})", build::row(Vec::new()));
		same(&lua, "ui.card('head', {})", build::card(vec![span("head", "")], Vec::new()));
		same(
			&lua,
			"ui.section({'h', ui.span('2', 'num')}, {ui.md('a')})",
			build::section(vec![span("h", ""), span("2", "num")], vec![build::md("a")]),
		);
		same(&lua, "ui.rule()", build::rule(Vec::new()));
		same(&lua, "ui.rule('label')", build::rule(vec![span("label", "")]));
		assert!(fail(&lua, "ui.col(ui.md('x'))").contains("aiden.ui.col: children"));
	}

	#[test]
	fn badges() {
		let lua = lua();
		same(&lua, "ui.badge('ok', 'success')", build::badge("ok", "success"));
		same(&lua, "ui.badge('plain')", build::badge("plain", ""));
	}

	#[test]
	fn kv_pairs_of_span_lists() {
		let lua = lua();
		same(
			&lua,
			"ui.kv({{'name', {ui.span('aiden', 'strong')}}, {{'a', 'b'}, 'c'}})",
			build::kv(vec![
				(vec![span("name", "")], vec![span("aiden", "strong")]),
				(vec![span("a", ""), span("b", "")], vec![span("c", "")]),
			]),
		);
		same(&lua, "ui.kv({})", build::kv(Vec::new()));
	}

	#[test]
	fn tables_with_columns_and_meter_cells() {
		let lua = lua();
		let src = "ui.table({
			{id = 'name', head = 'Name', grow = 1},
			{id = 'use', head = 'Use', align = 'end', priority = 2, truncate = 'middle'},
		}, {
			{'a', ui.meter_cell(0.5, {0.7, 0.9})},
			{{ui.span('b', 'muted')}, ui.meter_parts_cell({{0.25, 'success'}, {0.5, 'error'}})},
			{'c', (function() local c = ui.meter_cell(0.95); c.meter.tone = 'bad'; return c end)()},
		})";
		let cols = vec![Col { grow: 1.0, ..Col::new("name", "Name") }, Col {
			align: Align::End,
			priority: 2,
			truncate: Truncate::Middle,
			..Col::new("use", "Use")
		}];
		let rows: Vec<Vec<Cell>> = vec![
			vec![vec![span("a", "")].into(), build::meter_cell(0.5, Some((0.7, 0.9)))],
			vec![
				vec![span("b", "muted")].into(),
				build::meter_parts_cell(&[(0.25, "success"), (0.5, "error")]),
			],
			vec![vec![span("c", "")].into(), build::meter_cell(0.95, None).tone("bad")],
		];
		same(&lua, src, build::table(cols, rows));
		assert!(
			fail(&lua, "ui.table({{id = 'a', head = 'A', align = 'left'}}, {})")
				.contains("aiden.ui.table: cols[1].align")
		);
	}

	#[test]
	fn interactive_tables_with_row_ids_and_rich_cells() {
		let lua = lua();
		let src = "ui.table({
			{id = 'name', head = 'Name', grow = 1},
			{id = 'sha', head = 'Commit'},
			{id = 'go', head = ''},
		}, {
			{id = 'a', cells = {
				{text = 'api', dot = 'success', title = 'up'},
				{badge = {text = 'ok', tone = 'success'}},
				{button = {text = 'Deploy', act = 'deploy', variant = 'primary', keys = {'d'}}},
			}, menu = {'restart'}, title = 'the API'},
			{id = 'b', cells = {
				{text = {ui.span('db', 'muted')}, icon = 'folder', tone = 'warning'},
				{spark = {values = {1, 3, 2}, max = 4, tone = 'accent'}},
				{button = {text = 'Wait', act = 'x', disabled = 'busy deploying'}},
			}, disabled = true},
			{'plain', 'x', 'y'},
		}, {selectable = true, selected = 'a', empty = 'Nothing'})";
		let cols = vec![
			Col { grow: 1.0, ..Col::new("name", "Name") },
			Col::new("sha", "Commit"),
			Col::new("go", ""),
		];
		let rows = vec![
			Row {
				menu: vec!["restart".into()],
				title: Some("the API".into()),
				..Row::new("a", vec![
					build::text_cell(vec![span("api", "")])
						.dot("success")
						.title("up"),
					build::badge_cell("ok", "success"),
					build::button_cell("Deploy", "deploy")
						.keys(&["d"])
						.variant("primary"),
				])
			},
			Row {
				disabled: Some(String::new()),
				..Row::new("b", vec![
					build::text_cell(vec![span("db", "muted")])
						.icon("folder")
						.tone("warning"),
					build::spark_cell(&[1.0, 3.0, 2.0])
						.range(None, Some(4.0))
						.tone("accent"),
					build::button_cell("Wait", "x").disabled("busy deploying"),
				])
			},
			Row::new("r2", vec![
				Cell::from(vec![span("plain", "")]),
				vec![span("x", "")].into(),
				vec![span("y", "")].into(),
			]),
		];
		let want = build::table_rows(cols, rows)
			.prop("selectable", true)
			.prop("selected", "a")
			.prop("empty", vec![span("Nothing", "")]);
		same(&lua, src, want);
		assert!(
			fail(&lua, "ui.table({{id = 'a', head = 'A'}}, {{id = 'r', cells = {}, disabled = 1}})")
				.contains("aiden.ui.table: rows[1].disabled")
		);
	}

	#[test]
	fn trees_nest() {
		let lua = lua();
		let src = "ui.tree({
			{label = 'root', icon = 'folder', open = true, children = {
				{label = {ui.span('leaf', 'muted')}},
				{label = 'sub', children = {{label = 'deep'}}},
			}},
			{label = 'solo'},
		})";
		let node = build::tree(vec![
			TreeNode {
				label:    vec![span("root", "")],
				icon:     Some("folder".into()),
				open:     true,
				children: vec![
					TreeNode { label: vec![span("leaf", "muted")], ..TreeNode::default() },
					TreeNode {
						label: vec![span("sub", "")],
						children: vec![TreeNode { label: vec![span("deep", "")], ..TreeNode::default() }],
						..TreeNode::default()
					},
				],
			},
			TreeNode { label: vec![span("solo", "")], ..TreeNode::default() },
		]);
		same(&lua, src, node);
	}

	#[test]
	fn lists_with_toned_items() {
		let lua = lua();
		let src = "ui.list({
			{label = 'a', detail = 'd', value = {ui.span('3', 'num')}, icon = 'file', tone = 'warning'},
			{label = 'b'},
		})";
		let node = build::list(vec![
			Item {
				label:  vec![span("a", "")],
				detail: vec![span("d", "")],
				value:  vec![span("3", "num")],
				icon:   Some("file".into()),
				tone:   Some("warning"),
			},
			Item { label: vec![span("b", "")], ..Item::default() },
		]);
		same(&lua, src, node);
		same(&lua, "ui.list({})", build::list(Vec::new()));
	}

	#[test]
	fn diagnostics() {
		let lua = lua();
		let src = "ui.diagnostic({
			severity = 'warning', code = 'E0308', message = 'mismatched', path = 'src/a.rs',
			line = 3, col = 5, snippet = {2, 'let a = 1;\\nlet b = a;'}, notes = {'expected u32'},
			suggestions = {{'try this', 3, 'let b = a as u32;'}},
		}, '/work')";
		let d = Diag {
			severity:    Severity::Warning,
			code:        Some("E0308".into()),
			message:     "mismatched".into(),
			path:        Some("src/a.rs".into()),
			line:        Some(3),
			col:         Some(5),
			snippet:     Some((2, "let a = 1;\nlet b = a;".into())),
			notes:       vec!["expected u32".into()],
			suggestions: vec![("try this".into(), 3, "let b = a as u32;".into())],
		};
		same(&lua, src, build::diagnostic(&d, Some(Path::new("/work"))));
		same(
			&lua,
			"ui.diagnostic({message = 'boom'})",
			build::diagnostic(&Diag { message: "boom".into(), ..Diag::default() }, None),
		);
		assert!(
			fail(&lua, "ui.diagnostic({message = 'x', severity = 'fatal'})")
				.contains("aiden.ui.diagnostic: d.severity")
		);
	}

	#[test]
	fn test_summaries() {
		let lua = lua();
		same(&lua, "ui.test_summary(3, 1, 0, '1.2s')", build::test_summary(3, 1, 0, Some("1.2s")));
		same(&lua, "ui.test_summary(0, 0, 0)", build::test_summary(0, 0, 0, None));
		assert!(fail(&lua, "ui.test_summary(-1, 0, 0)").contains("aiden.ui.test_summary: passed"));
	}

	#[test]
	fn leaf_builders() {
		let lua = lua();
		same(&lua, "ui.code('fn x() {}', 'rs', 4)", build::code("fn x() {}", Some("rs"), Some(4)));
		same(&lua, "ui.code('x')", build::code("x", None, None));
		same(&lua, "ui.diff('@@ -1 +1 @@', 'a.rs')", build::diff("@@ -1 +1 @@", Some("a.rs")));
		same(&lua, "ui.md('# hi')", build::md("# hi"));
		same(
			&lua,
			"ui.md('x', {cwd = '~/p', run = false, icons = true, head = 'always'})",
			build::md("x")
				.prop("cwd", "~/p")
				.prop("run", false)
				.prop("icons", true)
				.prop("head", "always"),
		);
		same(&lua, "ui.md('x', {run = true})", build::md("x"));
		assert!(fail(&lua, "ui.md('x', {cwd = ''})").contains("opts.cwd"));
		assert!(fail(&lua, "ui.md('x', {head = 'never'})").contains("opts.head"));
		same(&lua, "ui.meter(1.5, 'full')", build::meter(1.5, vec![span("full", "")]));
		same(&lua, "ui.progress(0.25)", build::progress(Some(0.25), Vec::new()));
		same(&lua, "ui.progress(nil, 'wait')", build::progress(None, vec![span("wait", "")]));
		same(
			&lua,
			"ui.bars({{'a', 1}, {'b', 2.5}})",
			build::bars(vec![("a".into(), 1.0), ("b".into(), 2.5)]),
		);
		same(&lua, "ui.spark({{'x', 3}})", build::spark(vec![("x".into(), 3.0)]));
		same(&lua, "ui.ansi('\\27[31mred')", build::ansi("\x1b[31mred"));
		same(&lua, "ui.overflow(7)", build::overflow(7));
	}

	#[test]
	fn buttons_stats_and_card_props() {
		let lua = lua();
		same(&lua, "ui.button('Save')", json!({ "k": "button", "p": { "text": "Save" } }));
		same(
			&lua,
			"ui.button('Run', {variant = 'primary', keys = {'r'}, actions = {click = 'run'}})",
			json!({ "k": "button", "p": {
				"text": "Run", "variant": "primary", "keys": ["r"], "actions": { "click": "run" },
			} }),
		);
		same(
			&lua,
			"ui.button(nil, {icon = 'x', title = 'Close'})",
			json!({
				"k": "button", "p": { "text": "", "icon": "x", "title": "Close" },
			}),
		);
		assert!(
			fail(&lua, "ui.button('a', {variant = 'big'})")
				.contains("aiden.ui.button: props.variant: expected one of")
		);
		assert!(fail(&lua, "ui.button('a', {disabled = 1})").contains("props.disabled"));
		same(
			&lua,
			"ui.stats({{label = 'Hits', value = 42, tone = 'success'}, {label = 'Miss', value = '3', \
			 sub = 'today'}})",
			json!({ "k": "stats", "p": { "items": [
				{ "label": [span("Hits", "")], "value": [span("42", "")], "tone": "success" },
				{ "label": [span("Miss", "")], "value": [span("3", "")], "sub": [span("today", "")] },
			] } }),
		);
		assert!(fail(&lua, "ui.stats({{label = true}})").contains("aiden.ui.stats: items[1].label"));
		same(
			&lua,
			"ui.card('Jobs', {ui.button('Go')}, {icon = 'job', meta = '3 running', ['end'] = 'go'})",
			build::card(vec![span("Jobs", "")], vec![build::button("Go")])
				.prop("icon", "job")
				.prop("end", "go")
				.prop("meta", json!([span("3 running", "")])),
		);
	}

	#[test]
	fn raw_nodes() {
		let lua = lua();
		same(&lua, "ui.node('spacer')", json!({ "k": "spacer" }));
		same(&lua, "ui.node('x', {}, {})", json!({ "k": "x" }));
		same(
			&lua,
			"ui.node('box', {gap = 'md'}, {ui.md('x')})",
			json!({ "k": "box", "p": { "gap": "md" }, "c": [build::md("x")] }),
		);
		assert!(fail(&lua, "ui.node('x', {1, 2})").contains("aiden.ui.node: props"));
	}

	#[test]
	fn elements_and_controls() {
		let lua = lua();
		same(&lua, "ui.el('hr')", json!({ "k": "el", "p": { "tag": "hr" } }));
		same(
			&lua,
			"ui.el('input', {type = 'radio', name = 'size', value = 'lg', checked = true})",
			build::radio("size", "lg", true),
		);
		same(
			&lua,
			"ui.el('form', {class = 'f', tag = 'div', attrs = {['data-x'] = 1}}, {ui.md('x')})",
			build::el("form", vec![build::md("x")])
				.prop("class", "f")
				.prop("attrs", json!({"data-x": 1})),
		);
		assert!(fail(&lua, "ui.el(nil)").contains("aiden.ui.el: tag"));
	}
}
