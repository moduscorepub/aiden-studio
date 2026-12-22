//! `aiden.parse`: the shared output readers of [`aiden_lens::parse`] for Lua
//! (aligned tables, packed columns, JSON trees, locations, human sizes).

use mlua::{IntoLuaMulti, Lua, MultiValue, Table, Value};
use serde_json::json;
use aiden_lens::parse;

use crate::api::json::from_json;

/// Sets `aiden.parse` to the reader functions.
pub(super) fn install(lua: &Lua, aiden: &Table) -> mlua::Result<()> {
	let p = lua.create_table()?;
	p.set(
		"columns",
		lua.create_function(|lua, lines: Value| {
			let lines = strings("columns", &lines)?;
			let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
			match parse::columns(&lines) {
				Some(t) => from_json(lua, &json!({ "head": t.head, "rows": t.rows })),
				None => Ok(Value::Nil),
			}
		})?,
	)?;
	p.set(
		"packed",
		lua.create_function(|lua, lines: Value| {
			let lines = strings("packed", &lines)?;
			let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
			from_json(lua, &json!(parse::packed(&lines)))
		})?,
	)?;
	p.set(
		"json_tree",
		lua.create_function(|lua, text: Value| {
			match parse::json_tree(&string("json_tree", "text", &text)?) {
				Some(node) => from_json(lua, &node),
				None => Ok(Value::Nil),
			}
		})?,
	)?;
	p.set(
		"location",
		lua.create_function(|lua, s: Value| -> mlua::Result<MultiValue> {
			let s = string("location", "s", &s)?;
			match parse::location(&s) {
				Some((path, line, col)) => (path, line, col).into_lua_multi(lua),
				None => Value::Nil.into_lua_multi(lua),
			}
		})?,
	)?;
	p.set(
		"size",
		lua.create_function(|_, s: Value| {
			Ok(parse::size(&string("size", "s", &s)?).map(|n| n as f64))
		})?,
	)?;
	aiden.set("parse", p)
}

/// A `aiden.parse.<f>` error.
fn err(f: &str, msg: String) -> mlua::Error {
	mlua::Error::runtime(aiden_i18n::tr!("parse.error", function = f, message = msg))
}

/// String argument `arg` of `f`.
fn string(f: &str, arg: &str, v: &Value) -> mlua::Result<String> {
	match v {
		Value::String(s) => Ok(s.to_string_lossy()),
		_ => Err(err(f, aiden_i18n::tr!("parse.string", arg = arg, kind = v.type_name()))),
	}
}

/// The `lines` argument of `f`: a list of strings.
fn strings(f: &str, v: &Value) -> mlua::Result<Vec<String>> {
	let Value::Table(t) = v else {
		return Err(err(f, aiden_i18n::tr!("parse.lines", kind = v.type_name())));
	};
	t.sequence_values::<Value>()
		.enumerate()
		.map(|(i, line)| string(f, &format!("lines[{}]", i + 1), &line?))
		.collect()
}

#[cfg(test)]
mod tests {
	use mlua::{Lua, Value};
	use serde_json::{Value as Json, json};
	use aiden_lens::parse;

	use super::install;
	use crate::api::json::{from_json, to_json};

	/// A bare Lua with `aiden.parse` installed.
	fn lua() -> Lua {
		let lua = Lua::new();
		let aiden = lua.create_table().unwrap();
		install(&lua, &aiden).unwrap();
		lua.globals().set("aiden", aiden).unwrap();
		lua
	}

	/// What Lua chunk `src` returns (`parse` is `aiden.parse`).
	fn eval<R: mlua::FromLuaMulti>(lua: &Lua, src: &str) -> R {
		lua.load(format!("local parse = aiden.parse\n{src}"))
			.eval()
			.unwrap()
	}

	/// JSON of what `src` returns.
	fn eval_json(lua: &Lua, src: &str) -> Json {
		to_json(&eval::<Value>(lua, src)).unwrap()
	}

	/// `value` through the Lua table round trip.
	fn wire(lua: &Lua, value: &Json) -> Json {
		to_json(&from_json(lua, value).unwrap()).unwrap()
	}

	const DF: [&str; 3] = [
		"Filesystem            Size    Used   Avail Capacity iused ifree %iused  Mounted on",
		"/dev/disk3s1s1       1.8Ti    13Gi   619Gi     3%    484k  4.3G    0%   /",
		"devfs                370Ki   370Ki     0Bi   100%    1.3k     0  100%   /dev",
	];

	#[test]
	fn columns_read_aligned_tables() {
		let lua = lua();
		let t = parse::columns(&DF).unwrap();
		let src = format!("return parse.columns({{[[{}]], [[{}]], [[{}]]}})", DF[0], DF[1], DF[2]);
		assert_eq!(eval_json(&lua, &src), wire(&lua, &json!({ "head": t.head, "rows": t.rows })));
		let prose = "return parse.columns({'The quick brown fox jumps', 'over the lazy dog'})";
		assert!(eval::<Value>(&lua, prose).is_nil());
		let bad = lua
			.load("aiden.parse.columns({'a', true})")
			.exec()
			.unwrap_err()
			.to_string();
		assert!(bad.contains("aiden.parse.columns: lines[2]"), "{bad}");
	}

	#[test]
	fn packed_reads_git_columns() {
		let lua = lua();
		let lines = ["a.txt   c.txt", "b.txt   d.txt"];
		let want = parse::packed(&lines);
		assert!(!want.is_empty());
		let src = format!("return parse.packed({{'{}', '{}'}})", lines[0], lines[1]);
		assert_eq!(eval_json(&lua, &src), wire(&lua, &json!(want)));
		assert_eq!(eval_json(&lua, "return parse.packed({})"), wire(&lua, &json!([])));
	}

	#[test]
	fn json_trees() {
		let lua = lua();
		let text = r#"{"name":"aiden","n":3,"deps":{"a":[1,2]}}"#;
		let want = parse::json_tree(text).unwrap();
		let src = format!("return parse.json_tree([[{text}]])");
		assert_eq!(eval_json(&lua, &src), wire(&lua, &want));
		assert!(eval::<Value>(&lua, "return parse.json_tree('not json')").is_nil());
	}

	#[test]
	fn locations_return_path_line_and_column() {
		let lua = lua();
		let full: bool = eval(
			&lua,
			"local p, l, c = parse.location('src/main.rs:12:5: error: x')
			return p == 'src/main.rs' and l == 12 and c == 5",
		);
		assert!(full);
		let no_col: bool = eval(
			&lua,
			"local p, l, c = parse.location('Makefile:3: *** missing')
			return p == 'Makefile' and l == 3 and c == nil",
		);
		assert!(no_col);
		let none: bool = eval(
			&lua,
			"return select('#', parse.location('no location')) == 1 and parse.location('no \
			 location') == nil",
		);
		assert!(none);
	}

	#[test]
	fn sizes() {
		let lua = lua();
		let read: bool = eval(
			&lua,
			"return parse.size('4.0K') == 4096 and parse.size('1.2GB') == 1200000000
				and parse.size('-') == nil and parse.size('') == nil",
		);
		assert!(read);
	}
}
