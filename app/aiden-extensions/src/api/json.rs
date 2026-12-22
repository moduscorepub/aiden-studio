//! `aiden.json` and the one Lua ↔ JSON conversion every context uses (view
//! trees, kv values, block state, events).

use std::collections::HashSet;

use mlua::{Lua, LuaSerdeExt, Table, Value};
use serde_json::{Map, Number, Value as Json};

/// Deepest table nesting [`to_json`] follows (cycles hit it too).
const MAX_DEPTH: usize = 128;

/// `value` as JSON.
///
/// Empty table → `{}` unless array-tagged (`aiden.json.array(t)` or decoded
/// from a JSON array) → `[]`; a table whose keys are exactly 1..n (n > 0) →
/// array; integers stay integers.
///
/// # Errors
/// For functions, userdata, threads, non-finite numbers, keys that are not
/// strings or numbers, and nesting deeper than 128 (cycles).
pub fn to_json(value: &Value) -> mlua::Result<Json> {
	convert(value, 0, None, &mut HashSet::new())
}

/// Converts a value with path-bearing errors, rejecting cycles at their first
/// back edge.
pub fn to_json_at(value: &Value, path: &str) -> mlua::Result<Json> {
	convert(value, 0, Some(path), &mut HashSet::new())
}

/// `value` as a Lua value: arrays get the array tag, `null` in arrays is
/// `aiden.json.null`, `null` object members are left out.
///
/// Converts with `lua`'s memory limit lifted: under a limit mlua guards every
/// string and table write with a protected call, which cost more than the
/// conversion itself (a task manager's snapshot of every process). The limit
/// holds again for whatever Lua allocates next.
///
/// # Errors
/// When Lua runs out of memory.
pub fn from_json(lua: &Lua, value: &Json) -> mlua::Result<Value> {
	let limit = lua.set_memory_limit(0).ok();
	let converted = lua_value(lua, value);
	if let Some(limit) = limit {
		lua.set_memory_limit(limit)?;
	}
	converted
}

/// [`from_json`] under whatever memory limit `lua` has.
fn lua_value(lua: &Lua, value: &Json) -> mlua::Result<Value> {
	Ok(match value {
		Json::Null => Value::NULL,
		Json::Bool(b) => Value::Boolean(*b),
		Json::Number(n) => match n.as_i64() {
			Some(i) => Value::Integer(i),
			None => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
		},
		Json::String(s) => Value::String(lua.create_string(s)?),
		Json::Array(items) => {
			let t = lua.create_table_with_capacity(items.len(), 0)?;
			for item in items {
				t.raw_push(lua_value(lua, item)?)?;
			}
			t.set_metatable(Some(lua.array_metatable()))?;
			Value::Table(t)
		},
		Json::Object(map) => {
			let t = lua.create_table_with_capacity(0, map.len())?;
			for (key, item) in map {
				if !item.is_null() {
					t.raw_set(key.as_str(), lua_value(lua, item)?)?;
				}
			}
			Value::Table(t)
		},
	})
}

fn convert(
	value: &Value,
	depth: usize,
	path: Option<&str>,
	active: &mut HashSet<usize>,
) -> mlua::Result<Json> {
	Ok(match value {
		Value::Nil => Json::Null,
		Value::LightUserData(p) if p.0.is_null() => Json::Null,
		Value::Boolean(b) => Json::Bool(*b),
		Value::Integer(i) => Json::from(*i),
		Value::Number(n) => number(*n).map_err(|error| match path {
			Some(path) => mlua::Error::runtime(aiden_i18n::tr!(
				"json.at_path",
				path = path,
				error = error.to_string()
			)),
			None => error,
		})?,
		Value::String(s) => Json::String(s.to_string_lossy()),
		Value::Table(t) => {
			let id = if path.is_some() {
				t.to_pointer().addr()
			} else {
				0
			};
			if let Some(path) = path
				&& !active.insert(id)
			{
				return Err(mlua::Error::runtime(aiden_i18n::tr!("json.cyclic", path = path)));
			}
			let result = table(t, depth, path, active);
			if path.is_some() {
				active.remove(&id);
			}
			result?
		},
		other => {
			let message = aiden_i18n::tr!("json.value_kind", kind = other.type_name());
			return Err(mlua::Error::runtime(match path {
				Some(path) => aiden_i18n::tr!("json.at_path", path = path, error = message),
				None => message,
			}));
		},
	})
}

/// A float as JSON: integral values in the safe range as integers.
fn number(n: f64) -> mlua::Result<Json> {
	const SAFE: f64 = 9_007_199_254_740_992.0;
	if n.fract() == 0.0 && n.abs() <= SAFE {
		return Ok(Json::from(n as i64));
	}
	Number::from_f64(n)
		.map(Json::Number)
		.ok_or_else(|| mlua::Error::runtime(aiden_i18n::tr!("json.number", number = n.to_string())))
}

fn table(
	t: &Table,
	depth: usize,
	path: Option<&str>,
	active: &mut HashSet<usize>,
) -> mlua::Result<Json> {
	if depth >= MAX_DEPTH {
		return Err(mlua::Error::runtime(match path {
			Some(path) => aiden_i18n::tr!("json.nested_at_path", path = path),
			None => aiden_i18n::tr!("json.nested").into_owned(),
		}));
	}
	let pairs: Vec<(Value, Value)> = t.pairs::<Value, Value>().collect::<mlua::Result<_>>()?;
	if pairs.is_empty() {
		// The array tag only matters for empty tables; mlua's serializer
		// reads it (`[]` when tagged, `{}` otherwise).
		return serde_json::to_value(Value::Table(t.clone())).map_err(mlua::Error::external);
	}
	let n = pairs.len() as i64;
	if pairs
		.iter()
		.all(|(k, _)| matches!(k, Value::Integer(i) if (1..=n).contains(i)))
	{
		let mut items = vec![Json::Null; pairs.len()];
		for (k, v) in &pairs {
			if let Value::Integer(i) = k {
				let child = path.map(|path| format!("{path}[{i}]"));
				items[(*i - 1) as usize] = convert(v, depth + 1, child.as_deref(), active)?;
			}
		}
		return Ok(Json::Array(items));
	}
	let mut entries = Vec::with_capacity(pairs.len());
	for (k, v) in &pairs {
		let key = match k {
			Value::String(s) => s.to_string_lossy(),
			Value::Integer(i) => i.to_string(),
			Value::Number(n) => n.to_string(),
			other => {
				let message = aiden_i18n::tr!("json.key_kind", kind = other.type_name());
				return Err(mlua::Error::runtime(match path {
					Some(path) => aiden_i18n::tr!("json.at_path", path = path, error = message),
					None => message,
				}));
			},
		};
		entries.push((key, v));
	}
	// Lua's iteration order is arbitrary; sorted keys keep output stable.
	entries.sort_by(|a, b| a.0.cmp(&b.0));
	let mut map = Map::with_capacity(entries.len());
	for (key, v) in entries {
		let child = path.map(|path| format!("{path}.{key}"));
		let value = convert(v, depth + 1, child.as_deref(), active)?;
		map.insert(key, value);
	}
	Ok(Json::Object(map))
}

/// Installs `aiden.json`: `encode(value, pretty?)`, `decode(text)`,
/// `array(t?)` and `null`.
pub(super) fn install(lua: &Lua, aiden: &Table) -> mlua::Result<()> {
	let json = lua.create_table()?;
	json.set(
		"encode",
		lua.create_function(|_, (value, pretty): (Value, Option<bool>)| {
			let json = to_json(&value)?;
			let text = if pretty.unwrap_or(false) {
				serde_json::to_string_pretty(&json)
			} else {
				serde_json::to_string(&json)
			};
			text.map_err(mlua::Error::external)
		})?,
	)?;
	json.set(
		"decode",
		lua.create_function(|lua, text: mlua::LuaString| {
			let value: Json = serde_json::from_slice(&text.as_bytes()).map_err(|e| {
				mlua::Error::runtime(aiden_i18n::tr!("json.decode", error = e.to_string()))
			})?;
			from_json(lua, &value)
		})?,
	)?;
	json.set(
		"array",
		lua.create_function(|lua, t: Option<Table>| {
			let t = match t {
				Some(t) => t,
				None => lua.create_table()?,
			};
			t.set_metatable(Some(lua.array_metatable()))?;
			Ok(t)
		})?,
	)?;
	json.set("null", Value::NULL)?;
	aiden.set("json", json)
}
