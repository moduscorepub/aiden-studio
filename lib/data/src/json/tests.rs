use serde_json::json;

use super::{edit, parse};
use crate::{EditError, Format, New, NodeId, Op, Seg, Tree, Value, apply};

const PACKAGE: &str = r#"{
  "name": "@acme/web",
  "version": "1.4.2",
  "private": true,
  "scripts": {
    "dev": "vite",
    "build": "tsc -b && vite build",
    "test": "vitest run"
  },
  "dependencies": {
    "react": "^18.3.1",
    "zod": "^3.23.8"
  },
  "files": ["dist", "README.md"],
  "engines": {}
}
"#;

const TSCONFIG: &str = "// Base config for the web app.
{
\t/* Visit https://aka.ms/tsconfig */
\t\"compilerOptions\": {
\t\t// Language and environment
\t\t\"target\": \"ES2022\",
\t\t\"lib\": [\"ES2022\", \"DOM\"], // keep DOM
\t\t\"strict\": true,

\t\t// Modules
\t\t\"module\": \"ESNext\",
\t\t\"paths\": {},
\t},
\t\"include\": [\"src\"],
}
";

const JSON5: &str = r"// Server settings
{
  name: 'api',
  port: 0x1F90,
  ratio: .5,
  limit: +10,
  big: Infinity,
  quoted: 'yes',
  'single-key': 'it\'s',
  multi: 'line one \
line two',
  list: [1, 2, 3,],
}
";

const JSONL: &str = r#"{"id":1,"name":"Ada"}
{"id":2,"name":"Grace","tags":["navy"]}

{"id":3,"name":"Linus"}
"#;

/// The node at `path` (`/`-separated keys and indices).
fn at(tree: &Tree, path: &str) -> NodeId {
	let segs: Vec<Seg> = path
		.split('/')
		.filter(|s| !s.is_empty())
		.map(|s| s.parse().map_or_else(|_| Seg::key(s), Seg::Index))
		.collect();
	tree
		.find(&segs)
		.unwrap_or_else(|| panic!("no node at {path}"))
}

fn src<'t>(text: &'t str, range: &std::ops::Range<usize>) -> &'t str {
	&text[range.clone()]
}

/// `text` after `op` (made from its tree); the result must parse cleanly.
fn run(format: Format, text: &str, op: impl for<'t> Fn(&'t Tree) -> Op<'static>) -> String {
	try_run(format, text, op).unwrap_or_else(|e| panic!("edit failed: {e}"))
}

fn try_run(
	format: Format,
	text: &str,
	op: impl for<'t> Fn(&'t Tree) -> Op<'static>,
) -> Result<String, EditError> {
	let tree = parse(text, format);
	assert_eq!(tree.errors, [], "fixture parses");
	let splices = edit(&tree, text, &op(&tree))?;
	for pair in splices.windows(2) {
		assert!(pair[0].range.end <= pair[1].range.start, "sorted, disjoint: {splices:?}");
	}
	let out = apply(text, &splices);
	let again = parse(&out, format);
	assert_eq!(again.errors, [], "result parses:\n{out}");
	Ok(out)
}

fn ops(format: Format, text: &str, path: &str, op: fn(NodeId) -> Op<'static>) -> String {
	run(format, text, |t| op(at(t, path)))
}

// ── Parsing ──────────────────────────────────────────────────────────────

#[test]
fn package_json_shape_and_spans() {
	let t = parse(PACKAGE, Format::Json);
	assert_eq!(t.errors, []);
	assert_eq!(t.root().value, Value::Map);
	assert!(!t.root().inline);
	let names: Vec<_> = t
		.root()
		.children
		.iter()
		.map(|&c| t.node(c).name().unwrap())
		.collect();
	assert_eq!(names, ["name", "version", "private", "scripts", "dependencies", "files", "engines"]);
	let name = t.node(at(&t, "name"));
	assert_eq!(name.value, Value::Str("@acme/web".into()));
	assert_eq!(src(PACKAGE, &name.span), r#""@acme/web""#);
	assert_eq!(src(PACKAGE, &name.entry), r#""name": "@acme/web""#);
	assert_eq!(src(PACKAGE, &name.key.as_ref().unwrap().span), r#""name""#);
	let files = t.node(at(&t, "files"));
	assert!(files.inline);
	assert_eq!(src(PACKAGE, &files.span), r#"["dist", "README.md"]"#);
	assert!(!t.node(at(&t, "scripts")).inline);
	assert!(t.node(at(&t, "engines")).inline);
	assert_eq!(t.node(at(&t, "private")).value, Value::Bool(true));
	assert_eq!(src(PACKAGE, &t.node(at(&t, "files/1")).entry), r#""README.md""#);
	assert_eq!(t.pointer(at(&t, "scripts/build")), "/scripts/build");
	assert_eq!(t.to_json(at(&t, "dependencies")), json!({"react": "^18.3.1", "zod": "^3.23.8"}));
}

#[test]
fn numbers_and_duplicates() {
	let text =
		"[1, -2, 1.5, 1e3, 12345678901234567890, -0, 9223372036854775807, -9223372036854775808, 2.0]";
	let t = parse(text, Format::Json);
	assert_eq!(t.errors, []);
	let values: Vec<_> = t
		.root()
		.children
		.iter()
		.map(|&c| t.node(c).value.clone())
		.collect();
	assert_eq!(values, [
		Value::Int(1),
		Value::Int(-2),
		Value::Float(1.5),
		Value::Float(1000.0),
		Value::Number("12345678901234567890".into()),
		Value::Int(0),
		Value::Int(i64::MAX),
		Value::Int(i64::MIN),
		Value::Float(2.0),
	]);
	let t = parse(r#"{"a": 1, "a": 2}"#, Format::Json);
	assert_eq!(t.errors, []);
	assert_eq!(t.root().children.len(), 2);
	assert_eq!(t.node(t.child(NodeId::ROOT, "a").unwrap()).value, Value::Int(1));
}

#[test]
fn strings_unescape() {
	let text = r#"["a\"b\\c\/\n\t\u00e9\ud83d\ude00", "é raw"]"#;
	let t = parse(text, Format::Json);
	assert_eq!(t.errors, []);
	assert_eq!(t.node(at(&t, "0")).value, Value::Str("a\"b\\c/\n\té😀".into()));
	assert_eq!(t.node(at(&t, "1")).value, Value::Str("é raw".into()));
}

#[test]
fn comments_attach_before_and_after() {
	let t = parse(TSCONFIG, Format::Jsonc);
	assert_eq!(t.errors, []);
	let texts = |id: NodeId| {
		t.node(id)
			.comments
			.before
			.iter()
			.map(|c| c.text.clone())
			.collect::<Vec<_>>()
	};
	assert_eq!(texts(NodeId::ROOT), ["Base config for the web app."]);
	assert_eq!(texts(at(&t, "compilerOptions")), ["Visit https://aka.ms/tsconfig"]);
	assert_eq!(texts(at(&t, "compilerOptions/target")), ["Language and environment"]);
	assert_eq!(texts(at(&t, "compilerOptions/strict")), Vec::<String>::new());
	assert_eq!(texts(at(&t, "compilerOptions/module")), ["Modules"]);
	let lib = t.node(at(&t, "compilerOptions/lib"));
	let after = lib.comments.after.as_ref().unwrap();
	assert_eq!(after.text, "keep DOM");
	assert_eq!(src(TSCONFIG, &after.span), "// keep DOM");
	assert_eq!(src(TSCONFIG, &lib.entry), r#""lib": ["ES2022", "DOM"], // keep DOM"#);
	assert!(lib.inline);
	// A comment after a blank line is not "directly above".
	let t = parse("{\n  // far\n\n  \"a\": 1\n}", Format::Jsonc);
	assert_eq!(t.node(at(&t, "a")).comments.before, []);
}

#[test]
fn json5_syntax() {
	let t = parse(JSON5, Format::Json5);
	assert_eq!(t.errors, []);
	let v = |p: &str| t.node(at(&t, p)).value.clone();
	assert_eq!(v("name"), Value::Str("api".into()));
	assert_eq!(v("port"), Value::Int(0x1f90));
	assert_eq!(v("ratio"), Value::Float(0.5));
	assert_eq!(v("limit"), Value::Int(10));
	assert_eq!(v("big"), Value::Float(f64::INFINITY));
	assert_eq!(v("single-key"), Value::Str("it's".into()));
	assert_eq!(v("multi"), Value::Str("line one line two".into()));
	assert_eq!(t.node(at(&t, "list")).children.len(), 3);
	let t = parse("[5., -Infinity, NaN, 0xFFFFFFFFFFFFFFFF, '\\x41\\v']", Format::Json5);
	assert_eq!(t.errors, []);
	assert_eq!(t.node(at(&t, "0")).value, Value::Float(5.0));
	assert_eq!(t.node(at(&t, "1")).value, Value::Float(f64::NEG_INFINITY));
	assert!(matches!(t.node(at(&t, "2")).value, Value::Float(f) if f.is_nan()));
	assert_eq!(t.node(at(&t, "3")).value, Value::Number("0xFFFFFFFFFFFFFFFF".into()));
	assert_eq!(t.node(at(&t, "4")).value, Value::Str("A\u{b}".into()));
}

#[test]
fn json5_syntax_outside_json5_is_read_but_reported() {
	let strict = parse(JSON5, Format::Jsonc);
	let json5 = parse(JSON5, Format::Json5);
	assert!(strict.errors.len() >= 8, "{:?}", strict.errors);
	assert!(
		strict
			.errors
			.iter()
			.all(|e| e.message.contains("JSON5 syntax")),
		"{:?}",
		strict.errors
	);
	assert_eq!(strict.to_json(NodeId::ROOT), json5.to_json(NodeId::ROOT));
	// Comments and trailing commas are fine everywhere.
	let t = parse("{\"a\": [1,], // c\n}", Format::Json);
	assert_eq!(t.errors, []);
}

#[test]
fn json_lines_records() {
	let t = parse(JSONL, Format::Jsonl);
	assert_eq!(t.errors, []);
	assert!(t.stream);
	assert_eq!(t.root().value, Value::List);
	assert_eq!(t.root().children.len(), 3);
	let rec = t.node(at(&t, "1"));
	assert!(rec.inline);
	assert_eq!(src(JSONL, &rec.span), r#"{"id":2,"name":"Grace","tags":["navy"]}"#);
	assert_eq!(t.node(at(&t, "2/name")).value, Value::Str("Linus".into()));

	let bad = "{\"id\":1}\r\n{\"id\":2,\r\n{\"id\":3} x\r\n[4]";
	let t = parse(bad, Format::Jsonl);
	assert_eq!(t.root().children.len(), 4);
	assert_eq!(t.errors.len(), 2, "{:?}", t.errors);
	assert_eq!(t.node(at(&t, "1/id")).value, Value::Int(2));
	assert_eq!(t.node(at(&t, "2/id")).value, Value::Int(3));
	assert_eq!(t.node(at(&t, "3/0")).value, Value::Int(4));
	assert_eq!(src(bad, &t.node(at(&t, "2")).span), "{\"id\":3}");
}

#[test]
fn error_recovery_keeps_what_was_read() {
	let t = parse(r#"{"a": 1, "b": [1, 2"#, Format::Json);
	assert_eq!(t.errors.len(), 2, "{:?}", t.errors);
	assert_eq!(t.errors[0].span, 14..15);
	assert_eq!(t.errors[1].span, 0..1);
	assert_eq!(t.to_json(NodeId::ROOT), json!({"a": 1, "b": [1, 2]}));

	let t = parse("{\"a\": \"open\n, \"b\": 2}", Format::Json);
	assert_eq!(t.errors.len(), 1, "{:?}", t.errors);
	assert_eq!(t.errors[0].span, 6..11);
	assert_eq!(t.to_json(NodeId::ROOT), json!({"a": "open", "b": 2}));

	let t = parse(r#"{"a": 1 "b": 2}"#, Format::Json);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.errors[0].span, 7..7);
	assert_eq!(t.to_json(NodeId::ROOT), json!({"a": 1, "b": 2}));

	let t = parse(r#"{"a" 1, "b": 2}"#, Format::Json);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.errors[0].span, 4..4);
	assert_eq!(t.to_json(NodeId::ROOT), json!({"a": 1, "b": 2}));

	let t = parse(r#"{"a": , "b": 2}"#, Format::Json);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.to_json(NodeId::ROOT), json!({"a": null, "b": 2}));

	let t = parse(r#"[1, {"a": 2]"#, Format::Json);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.errors[0].span, 4..5);
	assert_eq!(t.to_json(NodeId::ROOT), json!([1, {"a": 2}]));

	let t = parse("{} x", Format::Json);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.errors[0].span, 3..4);

	let t = parse("  // nothing\n", Format::Jsonc);
	assert_eq!(t.errors.len(), 1);
	assert_eq!(t.root().value, Value::Null);

	let text = r#"{"a": [1, 2"#;
	let t = parse(text, Format::Json);
	let a = at(&t, "a");
	assert_eq!(edit(&t, text, &Op::Set { node: a, value: New::Null }), Err(EditError::Broken));
}

#[test]
fn deep_nesting_does_not_overflow() {
	let depth = 200_000;
	let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
	let t = parse(&text, Format::Json);
	assert_eq!(t.errors, []);
	assert_eq!(t.len(), depth);
	let deepest = NodeId::ROOT;
	assert_eq!(t.depth(deepest), 0);
	let open = format!("{}1", "{\"a\":".repeat(depth));
	let t = parse(&open, Format::Json);
	assert_eq!(t.errors.len(), depth);
	assert_eq!(t.len(), depth + 1);
}

// ── package.json edits ───────────────────────────────────────────────────

#[test]
fn set_scalars_in_place() {
	let out =
		ops(Format::Json, PACKAGE, "version", |n| Op::Set { node: n, value: New::Str("1.5.0") });
	assert_eq!(out, PACKAGE.replace("\"1.4.2\"", "\"1.5.0\""));
	let out =
		ops(Format::Json, PACKAGE, "private", |n| Op::Set { node: n, value: New::Bool(false) });
	assert_eq!(out, PACKAGE.replace("true", "false"));
	let out =
		ops(Format::Json, PACKAGE, "files/0", |n| Op::Set { node: n, value: New::Str("a\"b\n") });
	assert_eq!(out, PACKAGE.replace("\"dist\"", r#""a\"b\n""#));
	let out =
		ops(Format::Json, PACKAGE, "private", |n| Op::Set { node: n, value: New::Float(2.0) });
	assert_eq!(out, PACKAGE.replace("true", "2.0"));
	let out =
		ops(Format::Json, PACKAGE, "private", |n| Op::Set { node: n, value: New::Float(1e300) });
	assert_eq!(out, PACKAGE.replace("true", "1e300"));
	let out =
		ops(Format::Json, PACKAGE, "name", |n| Op::Set { node: n, value: New::Literal(" 0.10 ") });
	assert_eq!(out, PACKAGE.replace("\"@acme/web\"", "0.10"));
	let out = ops(Format::Json, PACKAGE, "files", |n| Op::Set { node: n, value: New::List });
	assert_eq!(out, PACKAGE.replace(r#"["dist", "README.md"]"#, "[]"));
}

#[test]
fn set_rejects_what_json_cannot_hold() {
	let t = parse(PACKAGE, Format::Json);
	let name = at(&t, "name");
	let set = |value| edit(&t, PACKAGE, &Op::Set { node: name, value });
	assert!(matches!(set(New::Literal("'single'")), Err(EditError::Invalid(_))));
	assert!(matches!(set(New::Literal("[1,")), Err(EditError::Invalid(_))));
	assert!(matches!(set(New::Literal("")), Err(EditError::Invalid(_))));
	assert!(matches!(set(New::Literal("1 // one")), Err(EditError::Invalid(_))));
	assert!(matches!(set(New::Float(f64::NAN)), Err(EditError::Unsupported(_))));
	let tiny = parse("1", Format::Json);
	assert_eq!(edit(&tiny, "1", &Op::Remove { node: at(&t, "engines") }), Err(EditError::Missing));
}

#[test]
fn set_json_follows_the_layout() {
	let v = json!({"node": ">=20", "bun": [">=1.1"]});
	let tree = parse(PACKAGE, Format::Json);
	let engines = at(&tree, "engines");
	let splices = edit(&tree, PACKAGE, &Op::Set { node: engines, value: New::Json(&v) }).unwrap();
	let out = apply(PACKAGE, &splices);
	// serde_json orders keys; the layout is what matters.
	let bun = "\"bun\": [\n      \">=1.1\"\n    ]";
	let node = "\"node\": \">=20\"";
	let body = if v.as_object().unwrap().keys().next().unwrap() == "bun" {
		format!("{bun},\n    {node}")
	} else {
		format!("{node},\n    {bun}")
	};
	assert_eq!(
		out,
		PACKAGE.replace("\"engines\": {}", &format!("\"engines\": {{\n    {body}\n  }}"))
	);
	let v = json!(["a", 1]);
	let files_0 = at(&tree, "files/0");
	let splices = edit(&tree, PACKAGE, &Op::Set { node: files_0, value: New::Json(&v) }).unwrap();
	assert_eq!(apply(PACKAGE, &splices), PACKAGE.replace("[\"dist\",", "[[\"a\", 1],"));
}

#[test]
fn insert_members_and_items() {
	let out = run(Format::Json, PACKAGE, |t| Op::Insert {
		parent: at(t, "scripts"),
		index:  3,
		key:    Some("lint"),
		value:  New::Str("eslint ."),
	});
	assert_eq!(
		out,
		PACKAGE.replace("\"vitest run\"\n", "\"vitest run\",\n    \"lint\": \"eslint .\"\n")
	);
	let out = run(Format::Json, PACKAGE, |t| Op::Insert {
		parent: at(t, "scripts"),
		index:  0,
		key:    Some("start"),
		value:  New::Str("vite preview"),
	});
	assert_eq!(out, PACKAGE.replace("    \"dev\"", "    \"start\": \"vite preview\",\n    \"dev\""));
	let out = run(Format::Json, PACKAGE, |t| Op::Insert {
		parent: at(t, "engines"),
		index:  0,
		key:    Some("node"),
		value:  New::Str(">=20"),
	});
	assert_eq!(
		out,
		PACKAGE.replace("\"engines\": {}", "\"engines\": {\n    \"node\": \">=20\"\n  }")
	);
	let out = run(Format::Json, PACKAGE, |t| Op::Insert {
		parent: at(t, "files"),
		index:  2,
		key:    None,
		value:  New::Str("src"),
	});
	assert_eq!(out, PACKAGE.replace("\"README.md\"]", "\"README.md\", \"src\"]"));
	let out = run(Format::Json, PACKAGE, |t| Op::Insert {
		parent: at(t, "files"),
		index:  1,
		key:    None,
		value:  New::Int(7),
	});
	assert_eq!(out, PACKAGE.replace("\"dist\", ", "\"dist\", 7, "));
	let out = run(Format::Json, PACKAGE, |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  7,
		key:    Some("publishConfig"),
		value:  New::Map,
	});
	assert_eq!(
		out,
		PACKAGE.replace("\"engines\": {}\n", "\"engines\": {},\n  \"publishConfig\": {}\n")
	);
}

#[test]
fn insert_rejects_bad_requests() {
	let t = parse(PACKAGE, Format::Json);
	let ins =
		|parent, index, key| edit(&t, PACKAGE, &Op::Insert { parent, index, key, value: New::Null });
	assert!(matches!(ins(NodeId::ROOT, 0, Some("name")), Err(EditError::Invalid(_))));
	assert!(matches!(ins(NodeId::ROOT, 0, None), Err(EditError::Invalid(_))));
	assert!(matches!(ins(NodeId::ROOT, 99, Some("x")), Err(EditError::Invalid(_))));
	assert!(matches!(ins(at(&t, "files"), 0, Some("x")), Err(EditError::Invalid(_))));
	assert_eq!(ins(at(&t, "name"), 0, None), Err(EditError::Missing));
}

#[test]
fn remove_entries_and_their_commas() {
	let out = ops(Format::Json, PACKAGE, "scripts/build", |n| Op::Remove { node: n });
	assert_eq!(out, PACKAGE.replace("    \"build\": \"tsc -b && vite build\",\n", ""));
	let out = ops(Format::Json, PACKAGE, "scripts/test", |n| Op::Remove { node: n });
	assert_eq!(
		out,
		PACKAGE.replace("vite build\",\n    \"test\": \"vitest run\"\n", "vite build\"\n")
	);
	let out = ops(Format::Json, PACKAGE, "files/0", |n| Op::Remove { node: n });
	assert_eq!(out, PACKAGE.replace("[\"dist\", ", "["));
	let out = ops(Format::Json, PACKAGE, "files/1", |n| Op::Remove { node: n });
	assert_eq!(out, PACKAGE.replace(", \"README.md\"", ""));
	let out = ops(Format::Json, PACKAGE, "engines", |n| Op::Remove { node: n });
	assert_eq!(out, PACKAGE.replace("],\n  \"engines\": {}\n", "]\n"));
	let text = "{\n  \"only\": 1\n}\n";
	assert_eq!(ops(Format::Json, text, "only", |n| Op::Remove { node: n }), "{}\n");
	assert_eq!(ops(Format::Json, "[ 1 ]", "0", |n| Op::Remove { node: n }), "[]");
	let t = parse(PACKAGE, Format::Json);
	assert!(matches!(
		edit(&t, PACKAGE, &Op::Remove { node: NodeId::ROOT }),
		Err(EditError::Unsupported(_))
	));
}

#[test]
fn rename_keys() {
	let out =
		ops(Format::Json, PACKAGE, "dependencies/zod", |n| Op::Rename { node: n, key: "valibot" });
	assert_eq!(out, PACKAGE.replace("\"zod\"", "\"valibot\""));
	let out = ops(Format::Json, PACKAGE, "name", |n| Op::Rename { node: n, key: "na\"me" });
	assert_eq!(out, PACKAGE.replace("\"name\"", r#""na\"me""#));
	let t = parse(PACKAGE, Format::Json);
	let rename = |key| edit(&t, PACKAGE, &Op::Rename { node: at(&t, "name"), key });
	assert!(matches!(rename("version"), Err(EditError::Invalid(_))));
	assert_eq!(rename("name"), Ok(vec![]));
	assert!(matches!(
		edit(&t, PACKAGE, &Op::Rename { node: at(&t, "files/0"), key: "x" }),
		Err(EditError::Invalid(_))
	));
}

#[test]
fn move_members_and_items() {
	let out = ops(Format::Json, PACKAGE, "scripts/dev", |n| Op::Move { node: n, index: 3 });
	assert_eq!(
		out,
		PACKAGE.replace(
			"    \"dev\": \"vite\",\n    \"build\": \"tsc -b && vite build\",\n    \"test\": \
			 \"vitest run\"\n",
			"    \"build\": \"tsc -b && vite build\",\n    \"test\": \"vitest run\",\n    \"dev\": \
			 \"vite\"\n",
		)
	);
	let out = ops(Format::Json, PACKAGE, "scripts/test", |n| Op::Move { node: n, index: 0 });
	assert_eq!(
		out,
		PACKAGE.replace(
			"    \"dev\": \"vite\",\n    \"build\": \"tsc -b && vite build\",\n    \"test\": \
			 \"vitest run\"\n",
			"    \"test\": \"vitest run\",\n    \"dev\": \"vite\",\n    \"build\": \"tsc -b && vite \
			 build\"\n",
		)
	);
	let out = ops(Format::Json, PACKAGE, "files/1", |n| Op::Move { node: n, index: 0 });
	assert_eq!(out, PACKAGE.replace(r#"["dist", "README.md"]"#, r#"["README.md", "dist"]"#));
	let out = ops(Format::Json, PACKAGE, "files/0", |n| Op::Move { node: n, index: 2 });
	assert_eq!(out, PACKAGE.replace(r#"["dist", "README.md"]"#, r#"["README.md", "dist"]"#));
	let t = parse(PACKAGE, Format::Json);
	let dev = at(&t, "scripts/dev");
	assert_eq!(edit(&t, PACKAGE, &Op::Move { node: dev, index: 0 }), Ok(vec![]));
	assert_eq!(edit(&t, PACKAGE, &Op::Move { node: dev, index: 1 }), Ok(vec![]));
	let three = "[1, 2, 3]";
	assert_eq!(ops(Format::Json, three, "0", |n| Op::Move { node: n, index: 3 }), "[2, 3, 1]");
	assert_eq!(ops(Format::Json, three, "1", |n| Op::Move { node: n, index: 3 }), "[1, 3, 2]");
	assert_eq!(ops(Format::Json, three, "2", |n| Op::Move { node: n, index: 1 }), "[1, 3, 2]");
}

#[test]
fn strict_json_has_no_comments() {
	let t = parse(PACKAGE, Format::Json);
	assert_eq!(
		edit(&t, PACKAGE, &Op::Comment { node: at(&t, "name"), text: Some("x") }),
		Err(EditError::Unsupported("JSON has no comments"))
	);
}

// ── tsconfig (JSONC: tabs, comments, trailing commas) ────────────────────

#[test]
fn jsonc_insert_keeps_trailing_commas_and_tabs() {
	let out = run(Format::Jsonc, TSCONFIG, |t| Op::Insert {
		parent: at(t, "compilerOptions"),
		index:  5,
		key:    Some("noEmit"),
		value:  New::Bool(true),
	});
	assert_eq!(out, TSCONFIG.replace("\"paths\": {},\n", "\"paths\": {},\n\t\t\"noEmit\": true,\n"));
	let out = run(Format::Jsonc, TSCONFIG, |t| Op::Insert {
		parent: at(t, "compilerOptions/paths"),
		index:  0,
		key:    Some("@/*"),
		value:  New::Literal("[\"src/*\"]"),
	});
	assert_eq!(
		out,
		TSCONFIG.replace("\"paths\": {},", "\"paths\": {\n\t\t\t\"@/*\": [\"src/*\"],\n\t\t},")
	);
	let out = run(Format::Jsonc, TSCONFIG, |t| Op::Insert {
		parent: at(t, "include"),
		index:  1,
		key:    None,
		value:  New::Str("test"),
	});
	assert_eq!(out, TSCONFIG.replace("[\"src\"]", "[\"src\", \"test\"]"));
	let out = run(Format::Jsonc, TSCONFIG, |t| Op::Insert {
		parent: at(t, "compilerOptions"),
		index:  1,
		key:    Some("jsx"),
		value:  New::Str("react-jsx"),
	});
	assert_eq!(out, TSCONFIG.replace("\t\t\"lib\"", "\t\t\"jsx\": \"react-jsx\",\n\t\t\"lib\""));
}

#[test]
fn jsonc_remove_takes_comments_along() {
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/lib", |n| Op::Remove { node: n });
	assert_eq!(out, TSCONFIG.replace("\t\t\"lib\": [\"ES2022\", \"DOM\"], // keep DOM\n", ""));
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/module", |n| Op::Remove { node: n });
	assert_eq!(out, TSCONFIG.replace("\t\t// Modules\n\t\t\"module\": \"ESNext\",\n", ""));
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/paths", |n| Op::Remove { node: n });
	assert_eq!(out, TSCONFIG.replace("\t\t\"paths\": {},\n", ""));
}

#[test]
fn jsonc_comments() {
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/strict", |n| Op::Comment {
		node: n,
		text: Some("Type checking"),
	});
	assert_eq!(out, TSCONFIG.replace("\t\t\"strict\"", "\t\t// Type checking\n\t\t\"strict\""));
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/target", |n| Op::Comment {
		node: n,
		text: Some("Language\n\nEnvironment"),
	});
	assert_eq!(
		out,
		TSCONFIG.replace(
			"\t\t// Language and environment\n",
			"\t\t// Language\n\t\t//\n\t\t// Environment\n"
		)
	);
	let out = ops(Format::Jsonc, TSCONFIG, "compilerOptions/module", |n| Op::Comment {
		node: n,
		text: None,
	});
	assert_eq!(out, TSCONFIG.replace("\t\t// Modules\n", ""));
	let out =
		ops(Format::Jsonc, TSCONFIG, "compilerOptions", |n| Op::Comment { node: n, text: None });
	assert_eq!(out, TSCONFIG.replace("\t/* Visit https://aka.ms/tsconfig */\n", ""));
	let t = parse(TSCONFIG, Format::Jsonc);
	assert!(matches!(
		edit(&t, TSCONFIG, &Op::Comment { node: at(&t, "include/0"), text: Some("x") }),
		Err(EditError::Unsupported(_))
	));
	let commented = run(Format::Jsonc, TSCONFIG, |t| Op::Comment {
		node: at(t, "compilerOptions/strict"),
		text: Some("Type checking"),
	});
	let again = parse(&commented, Format::Jsonc);
	assert_eq!(
		again
			.node(at(&again, "compilerOptions/strict"))
			.comments
			.before[0]
			.text,
		"Type checking"
	);
}

#[test]
fn jsonc_move_carries_comments() {
	let out =
		ops(Format::Jsonc, TSCONFIG, "compilerOptions/module", |n| Op::Move { node: n, index: 0 });
	assert_eq!(
		out,
		TSCONFIG
			.replace("\t\t// Modules\n\t\t\"module\": \"ESNext\",\n", "")
			.replace(
				"\t\t// Language",
				"\t\t// Modules\n\t\t\"module\": \"ESNext\",\n\t\t// Language"
			)
	);
	let out =
		ops(Format::Jsonc, TSCONFIG, "compilerOptions/lib", |n| Op::Move { node: n, index: 5 });
	assert_eq!(
		out,
		TSCONFIG
			.replace("\t\t\"lib\": [\"ES2022\", \"DOM\"], // keep DOM\n", "")
			.replace(
				"\"paths\": {},\n",
				"\"paths\": {},\n\t\t\"lib\": [\"ES2022\", \"DOM\"], // keep DOM\n"
			)
	);
	// The last entry, without a trailing comma, moving up.
	let text = "{\n  \"a\": 1, // one\n  \"b\": 2 // two\n}";
	let out = ops(Format::Jsonc, text, "b", |n| Op::Move { node: n, index: 0 });
	assert_eq!(out, "{\n  \"b\": 2, // two\n  \"a\": 1 // one\n}");
	let out = ops(Format::Jsonc, text, "a", |n| Op::Move { node: n, index: 2 });
	assert_eq!(out, "{\n  \"b\": 2, // two\n  \"a\": 1 // one\n}");
}

// ── JSON5 ────────────────────────────────────────────────────────────────

#[test]
fn json5_keeps_quote_and_key_style() {
	let out = ops(Format::Json5, JSON5, "name", |n| Op::Set { node: n, value: New::Str("web's") });
	assert_eq!(out, JSON5.replace("'api'", r"'web\'s'"));
	let text = "{a: \"x\", b: 1}";
	let out = ops(Format::Json5, text, "a", |n| Op::Set { node: n, value: New::Str("y") });
	assert_eq!(out, "{a: \"y\", b: 1}");
	let out = ops(Format::Json5, JSON5, "big", |n| Op::Set {
		node:  n,
		value: New::Float(f64::NEG_INFINITY),
	});
	assert_eq!(out, JSON5.replace("Infinity", "-Infinity"));
	let out =
		ops(Format::Json5, JSON5, "port", |n| Op::Set { node: n, value: New::Literal("0xff") });
	assert_eq!(out, JSON5.replace("0x1F90", "0xff"));
	let out = ops(Format::Json5, JSON5, "name", |n| Op::Rename { node: n, key: "title" });
	assert_eq!(out, JSON5.replace("name:", "title:"));
	let out = ops(Format::Json5, JSON5, "name", |n| Op::Rename { node: n, key: "the-title" });
	assert_eq!(out, JSON5.replace("name:", "'the-title':"));
	let out = ops(Format::Json5, JSON5, "single-key", |n| Op::Rename { node: n, key: "s" });
	assert_eq!(out, JSON5.replace("'single-key':", "s:"));
}

#[test]
fn json5_insert_remove_comment() {
	let out = run(Format::Json5, JSON5, |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  9,
		key:    Some("debug"),
		value:  New::Bool(true),
	});
	assert_eq!(out, JSON5.replace("3,],\n", "3,],\n  debug: true,\n"));
	let out = run(Format::Json5, JSON5, |t| Op::Insert {
		parent: at(t, "list"),
		index:  3,
		key:    None,
		value:  New::Int(4),
	});
	assert_eq!(out, JSON5.replace("[1, 2, 3,]", "[1, 2, 3, 4,]"));
	let out = run(Format::Json5, JSON5, |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  1,
		key:    Some("host"),
		value:  New::Str("localhost"),
	});
	assert_eq!(out, JSON5.replace("  port:", "  host: 'localhost',\n  port:"));
	let out = ops(Format::Json5, JSON5, "list/2", |n| Op::Remove { node: n });
	assert_eq!(out, JSON5.replace("[1, 2, 3,]", "[1, 2,]"));
	let out = ops(Format::Json5, JSON5, "multi", |n| Op::Remove { node: n });
	assert_eq!(out, JSON5.replace("  multi: 'line one \\\nline two',\n", ""));
	let out = ops(Format::Json5, JSON5, "list", |n| Op::Remove { node: n });
	assert_eq!(out, JSON5.replace("  list: [1, 2, 3,],\n", ""));
	let out =
		ops(Format::Json5, JSON5, "port", |n| Op::Comment { node: n, text: Some("HTTP port") });
	assert_eq!(out, JSON5.replace("  port:", "  // HTTP port\n  port:"));
	let v = json!({"k": "v"});
	let tree = parse(JSON5, Format::Json5);
	let splices = edit(&tree, JSON5, &Op::Set { node: at(&tree, "ratio"), value: New::Json(&v) });
	assert_eq!(apply(JSON5, &splices.unwrap()), JSON5.replace(".5", "{\n    k: 'v',\n  }"));
}

// ── JSON Lines ───────────────────────────────────────────────────────────

#[test]
fn json_lines_edits() {
	let v = json!({"id": 4});
	let tree = parse(JSONL, Format::Jsonl);
	let ins = |index| {
		let op = Op::Insert { parent: NodeId::ROOT, index, key: None, value: New::Json(&v) };
		apply(JSONL, &edit(&tree, JSONL, &op).unwrap())
	};
	assert_eq!(ins(3), format!("{JSONL}{{\"id\":4}}\n"));
	assert_eq!(ins(1), JSONL.replace("{\"id\":2", "{\"id\":4}\n{\"id\":2"));
	let out = ops(Format::Jsonl, JSONL, "1", |n| Op::Remove { node: n });
	assert_eq!(out, JSONL.replace("{\"id\":2,\"name\":\"Grace\",\"tags\":[\"navy\"]}\n", ""));
	let out = ops(Format::Jsonl, JSONL, "2", |n| Op::Remove { node: n });
	assert_eq!(out, JSONL.replace("{\"id\":3,\"name\":\"Linus\"}\n", ""));
	let out = ops(Format::Jsonl, "[1]\n[2]", "1", |n| Op::Remove { node: n });
	assert_eq!(out, "[1]");
	let out =
		ops(Format::Jsonl, JSONL, "1/name", |n| Op::Set { node: n, value: New::Str("Hopper") });
	assert_eq!(out, JSONL.replace("Grace", "Hopper"));
	let out = run(Format::Jsonl, JSONL, |t| Op::Insert {
		parent: at(t, "0"),
		index:  2,
		key:    Some("age"),
		value:  New::Int(36),
	});
	assert_eq!(out, JSONL.replace("\"Ada\"}", "\"Ada\",\"age\":36}"));
	let out = ops(Format::Jsonl, JSONL, "1/tags", |n| Op::Set {
		node:  n,
		value: New::Literal("[\n1,\n2]"),
	});
	assert_eq!(out, JSONL.replace("[\"navy\"]", "[1,2]"));
	let out = ops(Format::Jsonl, JSONL, "2", |n| Op::Move { node: n, index: 0 });
	assert_eq!(
		out,
		"{\"id\":3,\"name\":\"Linus\"}\n{\"id\":1,\"name\":\"Ada\"}\n{\"id\":2,\"name\":\"Grace\",\"\
		 tags\":[\"navy\"]}\n\n"
	);
	let out = run(Format::Jsonl, "", |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  0,
		key:    None,
		value:  New::Map,
	});
	assert_eq!(out, "{}\n");
	let out = run(Format::Jsonl, "{}", |t| Op::Insert {
		parent: at(t, "0"),
		index:  0,
		key:    Some("a"),
		value:  New::Int(1),
	});
	assert_eq!(out, "{\"a\": 1}");
	let t = parse(JSONL, Format::Jsonl);
	assert!(matches!(
		edit(&t, JSONL, &Op::Comment { node: at(&t, "0"), text: Some("x") }),
		Err(EditError::Unsupported(_))
	));
}

// ── Line endings and layouts ─────────────────────────────────────────────

#[test]
fn crlf_stays_crlf() {
	let text = "{\r\n  \"a\": 1,\r\n  \"b\": 2\r\n}\r\n";
	let out = run(Format::Jsonc, text, |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  2,
		key:    Some("c"),
		value:  New::Int(3),
	});
	assert_eq!(out, "{\r\n  \"a\": 1,\r\n  \"b\": 2,\r\n  \"c\": 3\r\n}\r\n");
	assert_eq!(
		ops(Format::Jsonc, text, "a", |n| Op::Remove { node: n }),
		"{\r\n  \"b\": 2\r\n}\r\n"
	);
	assert_eq!(
		ops(Format::Jsonc, text, "b", |n| Op::Remove { node: n }),
		"{\r\n  \"a\": 1\r\n}\r\n"
	);
	let out = ops(Format::Jsonc, text, "b", |n| Op::Comment { node: n, text: Some("note") });
	assert_eq!(out, "{\r\n  \"a\": 1,\r\n  // note\r\n  \"b\": 2\r\n}\r\n");
	let v = json!([1]);
	let tree = parse(text, Format::Jsonc);
	let splices = edit(&tree, text, &Op::Set { node: at(&tree, "a"), value: New::Json(&v) });
	assert_eq!(apply(text, &splices.unwrap()), text.replace(" 1,", " [\r\n    1\r\n  ],"));
	let out = ops(Format::Jsonc, text, "b", |n| Op::Move { node: n, index: 0 });
	assert_eq!(out, "{\r\n  \"b\": 2,\r\n  \"a\": 1\r\n}\r\n");
}

#[test]
fn odd_spacing_is_copied() {
	let text = "{\n    \"a\" : 1,\n    \"b\" : {}\n}";
	let out = run(Format::Json, text, |t| Op::Insert {
		parent: at(t, "b"),
		index:  0,
		key:    Some("c"),
		value:  New::Bool(false),
	});
	assert_eq!(out, "{\n    \"a\" : 1,\n    \"b\" : {\n        \"c\" : false\n    }\n}");
	let text = "{ \"a\":1, \"b\":{ } }";
	let out = run(Format::Json, text, |t| Op::Insert {
		parent: at(t, "b"),
		index:  0,
		key:    Some("c"),
		value:  New::Null,
	});
	assert_eq!(out, "{ \"a\":1, \"b\":{ \"c\":null } }");
	let out = run(Format::Json, "{}", |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  0,
		key:    Some("a"),
		value:  New::Int(1),
	});
	assert_eq!(out, "{\n  \"a\": 1\n}");
	let out = run(Format::Json, "{\"x\": [\n\t1\n]}", |t| Op::Insert {
		parent: at(t, "x"),
		index:  1,
		key:    None,
		value:  New::Int(2),
	});
	assert_eq!(out, "{\"x\": [\n\t1,\n\t2\n]}");
}

// ── Round trip ───────────────────────────────────────────────────────────

/// Every node set to its own value leaves the text as it was.
#[test]
fn set_to_own_value_changes_nothing() {
	for (format, text) in [
		(Format::Json, PACKAGE),
		(Format::Jsonc, TSCONFIG),
		(Format::Json5, JSON5),
		(Format::Jsonl, JSONL),
		(Format::Json, r#"[1e3, -0, 1.50, "\u00e9\/", 12345678901234567890, null, {"a": []}]"#),
	] {
		let tree = parse(text, format);
		assert_eq!(tree.errors, []);
		for id in tree.ids() {
			if tree.stream && id == NodeId::ROOT {
				continue;
			}
			let n = tree.node(id);
			let json = tree.to_json(id);
			let value = match &n.value {
				Value::Null => New::Null,
				Value::Bool(b) => New::Bool(*b),
				Value::Int(i) => New::Int(*i),
				Value::Float(f) => New::Float(*f),
				Value::Str(s) => New::Str(s),
				Value::Number(s) => New::Literal(s),
				_ if format != Format::Json5 || id != NodeId::ROOT => New::Json(&json),
				_ => continue,
			};
			let splices = edit(&tree, text, &Op::Set { node: id, value }).unwrap();
			assert_eq!(apply(text, &splices), text, "{format:?} {}", tree.pointer(id));
		}
	}
}
