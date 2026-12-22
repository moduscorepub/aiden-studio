//! `cx.session:annotate`, `:unannotate` and `:annotations`: a plugin's notes
//! over the text of a pane's surfaces ([`crate::plugins::notes`]).

use mlua::{Lua, Table, UserDataMethods, Value};
use aiden_surface::notes::{Look, Note, Of, RANGES_MAX, TextRange};

use super::{Caller, SessionCx, borrow, read::resolve};

/// Most characters of a note's `id`.
const ID_MAX: usize = 64;
/// Most characters of a note's `badge`.
const BADGE_MAX: usize = 32;
/// Most characters of a note's `title`.
const TITLE_MAX: usize = 200;

/// Registers the note methods on each scoped context.
pub(super) fn methods<'a, M: UserDataMethods<SessionCx<'a>>>(methods: &mut M) {
	methods.add_method("annotate", |_, cx, (pane, spec): (Value, Table)| {
		let owner = owner(&cx.caller, "annotate")?;
		let note = note(owner, &spec).map_err(|why| fail("annotate", &why))?;
		let mut app = borrow(&cx.app)?;
		let Some(pane) = resolve(&app, pane)? else {
			return Ok(false);
		};
		Ok(crate::plugins::notes::set(&mut app, pane, note))
	});
	methods.add_method("unannotate", |_, cx, (pane, id): (Value, Option<String>)| {
		let owner = owner(&cx.caller, "unannotate")?;
		let mut app = borrow(&cx.app)?;
		let Some(pane) = resolve(&app, pane)? else {
			return Ok(false);
		};
		Ok(crate::plugins::notes::remove(&mut app, pane, owner, id.as_deref()))
	});
	methods.add_method("annotations", |lua, cx, pane: Value| {
		let owner = owner(&cx.caller, "annotations")?;
		let app = borrow(&cx.app)?;
		let list = lua.create_table()?;
		let Some(pane) = resolve(&app, pane)? else {
			return Ok(list);
		};
		for note in crate::plugins::notes::of(&app, pane, owner) {
			list.push(table(lua, note)?)?;
		}
		Ok(list)
	});
}

/// The plugin calling: notes are a plugin's alone (their events reach its
/// `annotation` handlers).
fn owner<'c>(caller: &'c Caller, method: &str) -> mlua::Result<&'c str> {
	match caller {
		Caller::Plugin(id) => Ok(id),
		Caller::Companion { .. } => Err(fail(method, "only a plugin's window half sets notes")),
	}
}

/// `cx.session:<method>: <why>`.
fn fail(method: &str, why: &str) -> mlua::Error {
	mlua::Error::runtime(format!("cx.session:{method}: {why}"))
}

/// The note `spec` describes, owned by plugin `owner`, or why it can't be.
fn note(owner: &str, spec: &Table) -> Result<Note, String> {
	const FIELDS: [&str; 8] = ["id", "ranges", "surface", "look", "tone", "muted", "badge", "title"];
	for pair in spec.pairs::<Value, Value>() {
		let (key, _) = pair.map_err(|e| e.to_string())?;
		let name = key
			.as_string()
			.and_then(|k| k.to_str().ok().map(|k| k.to_owned()))
			.unwrap_or_else(|| key.type_name().to_owned());
		if !FIELDS.contains(&name.as_str()) {
			return Err(format!(
				"unknown field {name} (id, ranges, surface, look, tone, muted, badge, title)"
			));
		}
	}
	let id = text(spec, "id", ID_MAX)?.ok_or("no `id`")?;
	let list = match spec.get::<Value>("ranges").map_err(|e| e.to_string())? {
		Value::Table(list) => list,
		Value::Nil => return Err(String::from("no `ranges`")),
		other => return Err(format!("`ranges` is a list, not a {}", other.type_name())),
	};
	let mut ranges = Vec::new();
	for (at, range) in list.sequence_values::<Value>().enumerate() {
		let Value::Table(range) = range.map_err(|e| e.to_string())? else {
			return Err(format!("range {} is not a table", at + 1));
		};
		ranges.push(text_range(&range).map_err(|why| format!("range {}: {why}", at + 1))?);
	}
	if ranges.is_empty() || ranges.len() > RANGES_MAX {
		return Err(format!("{} ranges (1 to {RANGES_MAX})", ranges.len()));
	}
	let look = match text(spec, "look", ID_MAX)? {
		None => Look::Highlight,
		Some(word) => Look::parse(&word)
			.ok_or_else(|| format!("`look` {word:?} is not \"highlight\" or \"underline\""))?,
	};
	let tone = text(spec, "tone", ID_MAX)?;
	if let Some(tone) = tone
		.as_deref()
		.filter(|t| !aiden_surface::tokens::TONES.contains(t))
	{
		return Err(format!(
			"`tone` {tone:?} is not one of {}",
			aiden_surface::tokens::TONES.join(", ")
		));
	}
	let muted = match spec.get::<Value>("muted").map_err(|e| e.to_string())? {
		Value::Nil => false,
		Value::Boolean(on) => on,
		other => return Err(format!("`muted` is a boolean, not a {}", other.type_name())),
	};
	Ok(Note {
		owner: owner.to_owned(),
		id,
		surface: text(spec, "surface", usize::MAX)?,
		ranges,
		look,
		tone,
		muted,
		badge: text(spec, "badge", BADGE_MAX)?,
		title: text(spec, "title", TITLE_MAX)?,
	})
}

/// The range table `r` describes (`{ node, from, to, of? }`; its other
/// fields, such as a selection range's `text`, are left), or why it can't
/// be.
fn text_range(r: &Table) -> Result<TextRange, String> {
	let node = text(r, "node", usize::MAX)?.ok_or("no `node`")?;
	let offset = |key: &str| -> Result<usize, String> {
		let n = match r.get::<Value>(key).map_err(|e| e.to_string())? {
			Value::Integer(n) => n as f64,
			Value::Number(n) => n,
			Value::Nil => return Err(format!("no `{key}`")),
			other => return Err(format!("`{key}` is a number, not a {}", other.type_name())),
		};
		if n.fract() != 0.0 || !(0.0..=9_007_199_254_740_992.0).contains(&n) {
			return Err(format!("`{key}` is a byte offset from 0, not {n}"));
		}
		Ok(n as usize)
	};
	let (from, to) = (offset("from")?, offset("to")?);
	if to < from {
		return Err(format!("`to` ({to}) is before `from` ({from})"));
	}
	let of = match text(r, "of", ID_MAX)? {
		None => Of::Drawn,
		Some(word) => {
			Of::parse(&word).ok_or_else(|| format!("`of` {word:?} is not \"source\" or \"drawn\""))?
		},
	};
	Ok(TextRange { node, from, to, of })
}

/// Field `key` of `t` (nil: `None`): a string of 1 to `max` characters, not
/// all blank.
fn text(t: &Table, key: &str, max: usize) -> Result<Option<String>, String> {
	match t.get::<Value>(key).map_err(|e| e.to_string())? {
		Value::Nil => Ok(None),
		Value::String(s) => {
			let s = s.to_str().map_err(|e| e.to_string())?.to_owned();
			let chars = s.chars().count();
			if s.trim().is_empty() || chars > max {
				return Err(format!("`{key}` is 1 to {max} characters, not all blank"));
			}
			Ok(Some(s))
		},
		other => Err(format!("`{key}` is a string, not a {}", other.type_name())),
	}
}

/// Note `note` as `annotations` lists it: the fields `annotate` takes.
fn table(lua: &Lua, note: Note) -> mlua::Result<Table> {
	let t = lua.create_table()?;
	t.set("id", note.id)?;
	let ranges = lua.create_table()?;
	for range in note.ranges {
		let r = lua.create_table()?;
		r.set("node", range.node)?;
		r.set("from", range.from)?;
		r.set("to", range.to)?;
		r.set("of", range.of.name())?;
		ranges.push(r)?;
	}
	t.set("ranges", ranges)?;
	t.set("surface", note.surface)?;
	t.set("look", note.look.name())?;
	t.set("tone", note.tone)?;
	t.set("muted", note.muted)?;
	t.set("badge", note.badge)?;
	t.set("title", note.title)?;
	Ok(t)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The note Lua chunk `src` returns, as `annotate` reads it.
	fn read(src: &str) -> Result<Note, String> {
		let lua = Lua::new();
		let spec: Table = lua.load(src).eval().unwrap();
		note("review", &spec)
	}

	/// A selection's ranges pass through as they are: their extra fields
	/// stay behind, and a note keeps the offsets and texts they count.
	#[test]
	fn a_selection_range_becomes_a_note() {
		let note = read(
			r#"return { id = "c1", badge = "Comment", tone = "warning", muted = true,
				look = "underline", title = "Rename this",
				ranges = {
					{ node = "m3", from = 10, to = 42, of = "source", kind = "md",
						text = "the **build** passes", message = "r2", role = "assistant" },
					{ node = "t1", from = 0, to = 5 },
				} }"#,
		)
		.unwrap();
		assert_eq!(note, Note {
			owner:   "review".into(),
			id:      "c1".into(),
			surface: None,
			ranges:  vec![
				TextRange { node: "m3".into(), from: 10, to: 42, of: Of::Source },
				TextRange { node: "t1".into(), from: 0, to: 5, of: Of::Drawn },
			],
			look:    Look::Underline,
			tone:    Some("warning".into()),
			muted:   true,
			badge:   Some("Comment".into()),
			title:   Some("Rename this".into()),
		});
	}

	#[test]
	fn bad_notes_say_why() {
		for (src, why) in [
			(r#"return { ranges = { { node = "a", from = 0, to = 1 } } }"#, "no `id`"),
			(r#"return { id = "x" }"#, "no `ranges`"),
			(r#"return { id = "x", ranges = {} }"#, "0 ranges"),
			(r#"return { id = "x", ranges = { { node = "a", from = 3, to = 1 } } }"#, "before `from`"),
			(r#"return { id = "x", ranges = { { node = "a", from = -1, to = 1 } } }"#, "byte offset"),
			(r#"return { id = "x", ranges = { { node = "a", from = 0.5, to = 1 } } }"#, "byte offset"),
			(r#"return { id = "x", ranges = { { from = 0, to = 1 } } }"#, "no `node`"),
			(
				r#"return { id = "x", ranges = { { node = "a", from = 0, to = 1, of = "bytes" } } }"#,
				"`of`",
			),
			(
				r#"return { id = "x", tone = "pink", ranges = { { node = "a", from = 0, to = 1 } } }"#,
				"`tone`",
			),
			(
				r#"return { id = "x", look = "box", ranges = { { node = "a", from = 0, to = 1 } } }"#,
				"`look`",
			),
			(
				r#"return { id = "x", colour = "red", ranges = { { node = "a", from = 0, to = 1 } } }"#,
				"unknown field colour",
			),
			(
				r#"return { id = "x", badge = string.rep("b", 33), ranges = { { node = "a", from = 0, to = 1 } } }"#,
				"`badge` is 1 to 32",
			),
		] {
			let err = read(src).unwrap_err();
			assert!(err.contains(why), "{src}: {err}");
		}
		let many = format!(
			"local r = {{}} for i = 1, {} do r[i] = {{ node = 'a', from = 0, to = 1 }} end return {{ \
			 id = 'x', ranges = r }}",
			RANGES_MAX + 1
		);
		assert!(read(&many).unwrap_err().contains("ranges (1 to 16)"));
	}

	/// What `annotations` lists is what `annotate` takes back.
	#[test]
	fn listed_notes_read_back() {
		let lua = Lua::new();
		let note = read(
			r#"return { id = "q", badge = "Question", ranges = { { node = "m", from = 2, to = 9, of = "source" } } }"#,
		)
		.unwrap();
		let listed = table(&lua, note.clone()).unwrap();
		assert_eq!(super::note("review", &listed).unwrap(), note);
	}
}
