//! Per-VM plugin translations and locale-aware formatting.

use std::{path::Path, rc::Rc};

use mlua::{Error, Lua, Table, Value};
use aiden_i18n::{Arg, CatalogEntries, ListStyle, Locale, PluralCategory, tr};
use aiden_time::Format;

use crate::{i18n::disk, vm::State};

pub(super) fn install(lua: &Lua, aiden: &Table, state: &Rc<State>) -> mlua::Result<()> {
	crate::i18n::init();
	let api = lua.create_table()?;
	install_messages(lua, &api, state)?;
	install_formats(lua, &api, state)?;
	aiden.set("i18n", api)
}

fn install_messages(lua: &Lua, api: &Table, state: &Rc<State>) -> mlua::Result<()> {
	let vm = Rc::clone(state);
	api.set("locale", lua.create_function(move |lua, ()| lua.create_string(vm.locale().tag()))?)?;
	let vm = Rc::clone(state);
	api.set("dir", lua.create_function(move |_, ()| Ok(vm.locale().direction().as_attr()))?)?;
	let vm = Rc::clone(state);
	api.set(
		"fallback_chain",
		lua.create_function(move |lua, ()| {
			let chain = vm.locale().fallback_chain();
			lua.create_sequence_from(chain.iter().map(Locale::tag))
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"locales",
		lua.create_function(move |lua, ()| {
			let locales = vm.bundle.borrow().locales();
			lua.create_sequence_from(locales.iter().map(Locale::tag))
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"t",
		lua.create_function(move |_, (key, args): (String, Option<Table>)| {
			let locale = locale(&vm, args.as_ref())?;
			if let Some(text) =
				with_args(args.as_ref(), |args| vm.bundle.borrow().translate(&locale, &key, args))?
			{
				return Ok(text);
			}
			Ok(option(args.as_ref(), "default")?.unwrap_or(key))
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"has",
		lua.create_function(move |_, (key, tag): (String, Option<String>)| {
			let locale = tag
				.as_deref()
				.map_or_else(|| Ok(vm.locale()), parse_locale)?;
			Ok(vm.bundle.borrow().has(&locale, &key))
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"load",
		lua.create_function(move |_, tables: Table| {
			let mut locales = Vec::new();
			for pair in tables.pairs::<String, Table>() {
				let (tag, table) = pair?;
				let mut entries = CatalogEntries::default();
				flatten(&mut entries, table, &mut String::new(), 0)?;
				locales.push((parse_locale(&tag)?, entries));
			}
			locales.sort_by(|a, b| a.0.cmp(&b.0));
			if locales.windows(2).any(|pair| pair[0].0 == pair[1].0) {
				return Err(Error::runtime(tr!("i18n.duplicate_locale")));
			}
			let mut bundle = vm.bundle.borrow_mut();
			Ok(locales
				.into_iter()
				.map(|(tag, entries)| disk::merge(&mut bundle, &tag, entries))
				.sum::<usize>())
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"load_dir",
		lua.create_function(move |_, rel: Option<String>| {
			let rel = Path::new(rel.as_deref().unwrap_or(disk::DEFAULT_DIR));
			let locales = disk::load(&vm.dir, rel).map_err(Error::runtime)?;
			let count = locales.len();
			let mut bundle = vm.bundle.borrow_mut();
			for (tag, entries) in locales {
				disk::merge(&mut bundle, &tag, entries);
			}
			Ok(count)
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"host_t",
		lua.create_function(move |_, (domain, key, args): (String, String, Option<Table>)| {
			let locale = locale(&vm, args.as_ref())?;
			with_args(args.as_ref(), |args| aiden_i18n::lookup_domain(&domain, &locale, &key, args))
		})?,
	)
}

fn install_formats(lua: &Lua, api: &Table, state: &Rc<State>) -> mlua::Result<()> {
	let vm = Rc::clone(state);
	api.set(
		"plural",
		lua.create_function(move |_, (n, opts): (f64, Option<Table>)| {
			let locale = locale(&vm, opts.as_ref())?;
			let category = if option(opts.as_ref(), "ordinal")?.unwrap_or(false) {
				aiden_i18n::ordinal(&locale, n)
			} else {
				aiden_i18n::cardinal(&locale, n)
			};
			Ok(category.as_str())
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"number",
		lua.create_function(move |_, (n, opts): (f64, Option<Table>)| {
			let locale = locale(&vm, opts.as_ref())?;
			if option(opts.as_ref(), "bytes")?.unwrap_or(false) {
				if !n.is_finite() || !(0.0..(u64::MAX as f64)).contains(&n) {
					return Err(Error::runtime(tr!("i18n.invalid_bytes")));
				}
				#[expect(clippy::cast_sign_loss, reason = "nonnegative byte count checked above")]
				return Ok(aiden_i18n::format_bytes(&locale, n as u64));
			}
			let decimals = option::<usize>(opts.as_ref(), "decimals")?;
			if decimals.is_some_and(|places| places > 100) {
				return Err(Error::runtime(tr!("i18n.invalid_decimals")));
			}
			Ok(if option(opts.as_ref(), "percent")?.unwrap_or(false) {
				aiden_i18n::format_percent(&locale, n, decimals)
			} else {
				aiden_i18n::format_float(&locale, n, decimals)
			})
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"ago",
		lua.create_function(move |_, (then, opts): (i64, Option<Table>)| {
			let locale = locale(&vm, opts.as_ref())?;
			let format = match option::<String>(opts.as_ref(), "form")?.as_deref() {
				None | Some("compact") => Format::COMPACT,
				Some("prose") => Format::PROSE,
				Some(_) => return Err(Error::runtime(tr!("i18n.invalid_form"))),
			};
			let now =
				option(opts.as_ref(), "now")?.unwrap_or_else(|| aiden_time::clock::now().as_second());
			Ok(aiden_i18n::with_locale(locale, || aiden_time::ago(now, then, format)))
		})?,
	)?;
	let vm = Rc::clone(state);
	api.set(
		"list",
		lua.create_function(move |_, (items, opts): (Vec<String>, Option<Table>)| {
			let locale = locale(&vm, opts.as_ref())?;
			let style = match option::<String>(opts.as_ref(), "style")?.as_deref() {
				None | Some("and") => ListStyle::And,
				Some("or") => ListStyle::Or,
				Some("unit") => ListStyle::Unit,
				Some(_) => return Err(Error::runtime(tr!("i18n.invalid_list_style"))),
			};
			Ok(aiden_i18n::format_list(&locale, &items, style))
		})?,
	)
}

fn parse_locale(tag: &str) -> mlua::Result<Locale> {
	Locale::parse(tag)
		.map_err(|_| Error::runtime(tr!("i18n.invalid_locale", tag = format!("{tag:?}"))))
}

fn locale(state: &State, options: Option<&Table>) -> mlua::Result<Locale> {
	option::<String>(options, "locale")?
		.as_deref()
		.map_or_else(|| Ok(state.locale()), parse_locale)
}

fn option<T: mlua::FromLua>(options: Option<&Table>, key: &str) -> mlua::Result<Option<T>> {
	options.map_or(Ok(None), |table| table.raw_get(key))
}

pub(crate) fn with_args<T>(
	table: Option<&Table>,
	f: impl FnOnce(&[(&str, Arg<'_>)]) -> T,
) -> mlua::Result<T> {
	let Some(table) = table else {
		return Ok(f(&[]));
	};
	let mut values = Vec::new();
	for pair in table.pairs::<Value, Value>() {
		let (key, value) = pair?;
		let Value::String(key) = key else { continue };
		let key = key.to_str()?;
		if matches!(key.as_ref(), "locale" | "default") {
			continue;
		}
		let value = match value {
			Value::String(s) => Arg::Owned(s.to_string_lossy()),
			Value::Integer(n) => Arg::Int(n),
			Value::Number(n) => Arg::Float(n),
			Value::Boolean(b) => Arg::Bool(b),
			_ => continue,
		};
		values.push((key, value));
	}
	let args: Vec<_> = values
		.iter()
		.map(|(key, value)| {
			let arg = if let Arg::Owned(s) = value {
				Arg::Str(s)
			} else {
				value.clone()
			};
			(key.as_ref(), arg)
		})
		.collect();
	Ok(f(&args))
}

fn flatten(
	entries: &mut CatalogEntries,
	table: Table,
	path: &mut String,
	depth: usize,
) -> mlua::Result<()> {
	if depth == 64 {
		return Err(Error::runtime(tr!("i18n.catalog_depth")));
	}
	let prefix = path.len();
	for pair in table.pairs::<String, Value>() {
		let (key, value) = pair?;
		if depth != 0 {
			path.push('.');
		}
		path.push_str(&key);
		let duplicate = match value {
			Value::String(text) => {
				entries.plurals.contains_key(path.as_str())
					|| entries
						.messages
						.insert(path.clone(), text.to_str()?.to_owned())
						.is_some()
			},
			Value::Table(child) => {
				if let Some(forms) = plural_table(&child)? {
					entries.messages.contains_key(path.as_str())
						|| entries.plurals.insert(path.clone(), forms).is_some()
				} else {
					flatten(entries, child, path, depth + 1)?;
					false
				}
			},
			_ => return Err(Error::runtime(tr!("i18n.catalog_value", key = path.as_str()))),
		};
		if duplicate {
			return Err(Error::runtime(tr!("i18n.duplicate_message", key = path.as_str())));
		}
		path.truncate(prefix);
	}
	Ok(())
}

fn plural_table(table: &Table) -> mlua::Result<Option<aiden_hash::HashMap<String, String>>> {
	let mut forms = aiden_hash::HashMap::default();
	for pair in table.clone().pairs::<String, Value>() {
		let (key, value) = pair?;
		let Value::String(text) = value else {
			return Ok(None);
		};
		if PluralCategory::parse(&key).is_none()
			&& key
				.strip_prefix('=')
				.is_none_or(|n| n.parse::<i128>().is_err())
		{
			return Ok(None);
		}
		forms.insert(key, text.to_str()?.to_owned());
	}
	Ok((!forms.is_empty()).then_some(forms))
}
