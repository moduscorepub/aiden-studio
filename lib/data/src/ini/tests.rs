use serde_json::json;

use super::{edit, parse};
use crate::{EditError, Format, New, NodeId, Op, Seg, Tree, Value, apply};

const GIT: &str = "[user]\n\tname = Jane Doe\n\temail = jane@example.com\n[core]\n\teditor = \
                   vim\n\tautocrlf = input ; keep LF\n[remote \"origin\"]\n\turl = \
                   git@github.com:jane/repo.git\n\tfetch = \
                   +refs/heads/*:refs/remotes/origin/*\n\tfetch = +refs/tags/*:refs/tags/*\n# \
                   aliases\n[alias]\n\tst = status -sb\n\tlg = \"log --oneline \\\"--graph\\\"\"\n";

const EDITORCONFIG: &str = "# top-most\nroot = true\n\n[*]\nindent_style             = \
                            tab\nend_of_line              = lf\ntrim_trailing_whitespace = \
                            true\n\n[*.md]\ntrim_trailing_whitespace = false\n";

const DESKTOP: &str = "[Desktop Entry]\nType=Application\nName=Aiden\nName[de]=Aiden \
                       Terminal\nComment=A terminal; and \
                       more\nCategories=Development;TerminalEmulator;\nExec=aiden %U\n";

const PROPS: &str = "# App settings\n! legacy\napp.name = Aiden\\u00e9\ngreeting:Hello\\, \
                     world\npath\\ with\\ spaces = C:\\\\Program Files\\\\Aiden\nlong.text = first \
                     \\\n            second \\\n            third\nempty\nkey\\=with\\:seps=v\n";

const ENV: &str =
	"# Database\nexport DATABASE_URL=\"postgres://localhost/db\"\nAPI_KEY='abc#123'\nDEBUG=true # \
	 verbose\nMULTI=\"line one\nline two\"\nESCAPED=\"tab\\tquote\\\"nl\\n\"\nEMPTY=\n";

const CRLF: &str = "[a]\r\nx = 1\r\n\r\n[b]\r\ny = 2";

fn id(tree: &Tree, path: &[&str]) -> NodeId {
	let path: Vec<Seg> = path.iter().map(|s| Seg::key(*s)).collect();
	tree.find(&path).unwrap_or_else(|| panic!("no {path:?}"))
}

fn text_of(tree: &Tree, id: NodeId) -> &str {
	match &tree.node(id).value {
		Value::Str(s) => s,
		other => panic!("not a string: {other:?}"),
	}
}

/// `op` (built against the parsed tree) applied to `text`; the result must
/// parse cleanly.
fn run<'a>(format: Format, text: &str, op: impl FnOnce(&Tree) -> Op<'a>) -> String {
	let tree = parse(text, format);
	assert!(tree.errors.is_empty(), "{:?}", tree.errors);
	let op = op(&tree);
	let splices = edit(&tree, text, &op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
	let out = apply(text, &splices);
	let again = parse(&out, format);
	assert!(again.errors.is_empty(), "{out:?}: {:?}", again.errors);
	out
}

fn try_op(
	format: Format,
	text: &str,
	op: impl FnOnce(&Tree) -> Op<'static>,
) -> Result<(), EditError> {
	let tree = parse(text, format);
	edit(&tree, text, &op(&tree)).map(|_| ())
}

#[test]
fn gitconfig_shape() {
	let tree = parse(GIT, Format::Ini);
	assert!(tree.errors.is_empty());
	let names: Vec<_> = tree
		.root()
		.children
		.iter()
		.map(|&c| tree.node(c).name().unwrap())
		.collect();
	assert_eq!(names, ["user", "core", "remote \"origin\"", "alias"]);
	let remote = id(&tree, &["remote \"origin\""]);
	let keys: Vec<_> = tree
		.node(remote)
		.children
		.iter()
		.map(|&c| tree.node(c).name().unwrap())
		.collect();
	assert_eq!(keys, ["url", "fetch", "fetch"]);
	assert_eq!(
		text_of(&tree, id(&tree, &["remote \"origin\"", "url"])),
		"git@github.com:jane/repo.git"
	);
	let crlf = id(&tree, &["core", "autocrlf"]);
	assert_eq!(text_of(&tree, crlf), "input");
	assert_eq!(tree.node(crlf).comments.after.as_ref().unwrap().text, "keep LF");
	assert_eq!(&GIT[tree.node(crlf).entry.clone()], "autocrlf = input ; keep LF");
	assert_eq!(text_of(&tree, id(&tree, &["alias", "lg"])), "log --oneline \"--graph\"");
	assert_eq!(tree.node(id(&tree, &["alias"])).comments.before[0].text, "aliases");
	let core = tree.node(id(&tree, &["core"]));
	assert_eq!(&GIT[core.entry.clone()], "[core]\n\teditor = vim\n\tautocrlf = input ; keep LF");
	assert!(GIT[tree.node(remote).span.clone()].ends_with("refs/tags/*"));
}

#[test]
fn gitconfig_edits() {
	let git = |op: fn(&Tree) -> Op<'static>| run(Format::Ini, GIT, op);
	assert_eq!(
		git(|t| Op::Set { node: id(t, &["user", "email"]), value: New::Str("jane@work.dev") }),
		GIT.replace("jane@example.com", "jane@work.dev")
	);
	assert_eq!(
		git(|t| Op::Set { node: id(t, &["core", "autocrlf"]), value: New::Bool(true) }),
		GIT.replace("input ; keep", "true ; keep")
	);
	assert_eq!(
		git(|t| Op::Insert {
			parent: id(t, &["core"]),
			index:  2,
			key:    Some("pager"),
			value:  New::Str("less -R"),
		}),
		GIT.replace("keep LF\n", "keep LF\n\tpager = less -R\n")
	);
	let pull = json!({"rebase": true});
	assert_eq!(
		run(Format::Ini, GIT, |_| Op::Insert {
			parent: NodeId::ROOT,
			index:  4,
			key:    Some("pull"),
			value:  New::Json(&pull),
		}),
		format!("{GIT}[pull]\n\trebase = true\n")
	);
	let start = GIT.find("[remote").unwrap();
	let end = GIT.find("# aliases").unwrap();
	assert_eq!(
		git(|t| Op::Remove { node: id(t, &["remote \"origin\""]) }),
		format!("{}{}", &GIT[..start], &GIT[end..])
	);
	assert_eq!(
		git(|t| Op::Move { node: id(t, &["alias"]), index: 0 }),
		format!("{}{}", &GIT[end..], &GIT[..end])
	);
	assert_eq!(
		git(|t| Op::Rename { node: id(t, &["remote \"origin\""]), key: "remote \"upstream\"" }),
		GIT.replace("[remote \"origin\"]", "[remote \"upstream\"]")
	);
	assert_eq!(
		git(|t| Op::Comment { node: id(t, &["core", "editor"]), text: Some("the editor") }),
		GIT.replace("\teditor", "\t# the editor\n\teditor")
	);
	assert_eq!(
		git(|t| Op::Comment { node: id(t, &["alias"]), text: None }),
		GIT.replace("# aliases\n", "")
	);
	assert_eq!(
		git(|t| Op::Move { node: id(t, &["core", "editor"]), index: 2 }),
		GIT.replace(
			"\teditor = vim\n\tautocrlf = input ; keep LF\n",
			"\tautocrlf = input ; keep LF\n\teditor = vim\n"
		)
	);
	assert_eq!(
		try_op(Format::Ini, GIT, |t| Op::Insert {
			parent: id(t, &["core"]),
			index:  0,
			key:    Some("sub"),
			value:  New::Map,
		}),
		Err(EditError::Unsupported(super::edit::NO_NESTING))
	);
	assert!(matches!(
		try_op(Format::Ini, GIT, |t| Op::Rename {
			node: id(t, &["core", "editor"]),
			key:  "autocrlf",
		}),
		Err(EditError::Invalid(_))
	));
}

#[test]
fn editorconfig_edits() {
	let ec = |op: fn(&Tree) -> Op<'static>| run(Format::Ini, EDITORCONFIG, op);
	let tree = parse(EDITORCONFIG, Format::Ini);
	let root = id(&tree, &["root"]);
	assert_eq!(tree.node(root).comments.before[0].text, "top-most");
	assert_eq!(tree.node(id(&tree, &["*"])).children.len(), 3);

	assert_eq!(
		ec(|t| Op::Insert {
			parent: id(t, &["*"]),
			index:  3,
			key:    Some("charset"),
			value:  New::Str("utf-8"),
		}),
		EDITORCONFIG.replace(
			"whitespace = true\n\n",
			&format!("whitespace = true\ncharset{}= utf-8\n\n", " ".repeat(18))
		)
	);
	assert_eq!(
		ec(|_| Op::Insert {
			parent: NodeId::ROOT,
			index:  1,
			key:    Some("x"),
			value:  New::Str("y"),
		}),
		EDITORCONFIG.replace("root = true\n", "root = true\nx = y\n")
	);
	assert_eq!(
		ec(|t| Op::Remove { node: id(t, &["*.md"]) }),
		"# top-most\nroot = true\n\n[*]\nindent_style             = tab\nend_of_line              = \
		 lf\ntrim_trailing_whitespace = true\n"
	);
	assert_eq!(
		ec(|_| Op::Insert {
			parent: NodeId::ROOT,
			index:  3,
			key:    Some("*.py"),
			value:  New::Map,
		}),
		format!("{EDITORCONFIG}\n[*.py]\n")
	);
	let star = "[*]\nindent_style             = tab\nend_of_line              = \
	            lf\ntrim_trailing_whitespace = true\n";
	let md = "[*.md]\ntrim_trailing_whitespace = false\n";
	let head = "# top-most\nroot = true\n\n";
	assert_eq!(ec(|t| Op::Move { node: id(t, &["*.md"]), index: 1 }), format!("{head}{md}\n{star}"));
	assert_eq!(ec(|t| Op::Move { node: id(t, &["*"]), index: 3 }), format!("{head}{md}\n{star}"));
	assert_eq!(
		try_op(Format::Ini, EDITORCONFIG, |t| Op::Move { node: id(t, &["*"]), index: 2 }),
		Ok(())
	);
	let tree = parse(EDITORCONFIG, Format::Ini);
	let op = Op::Move { node: id(&tree, &["*"]), index: 2 };
	assert!(edit(&tree, EDITORCONFIG, &op).unwrap().is_empty());
}

#[test]
fn desktop_entries() {
	let tree = parse(DESKTOP, Format::Ini);
	assert_eq!(text_of(&tree, id(&tree, &["Desktop Entry", "Name[de]"])), "Aiden Terminal");
	let comment = id(&tree, &["Desktop Entry", "Comment"]);
	assert_eq!(text_of(&tree, comment), "A terminal; and more");
	assert!(tree.node(comment).comments.after.is_none());
	let de = |op: fn(&Tree) -> Op<'static>| run(Format::Ini, DESKTOP, op);
	assert_eq!(
		de(|t| Op::Insert {
			parent: id(t, &["Desktop Entry"]),
			index:  3,
			key:    Some("Name[fr]"),
			value:  New::Str("Terminal Aiden"),
		}),
		DESKTOP.replace("Comment=", "Name[fr]=Terminal Aiden\nComment=")
	);
	assert_eq!(
		de(|t| Op::Set {
			node:  id(t, &["Desktop Entry", "Exec"]),
			value: New::Str("aiden --new %U"),
		}),
		DESKTOP.replace("aiden %U", "aiden --new %U")
	);
	assert_eq!(
		de(|t| Op::Set {
			node:  id(t, &["Desktop Entry", "Comment"]),
			value: New::Str("Fast ; really"),
		}),
		DESKTOP.replace("A terminal; and more", "\"Fast ; really\"")
	);
	assert_eq!(
		de(|t| Op::Set { node: id(t, &["Desktop Entry", "Type"]), value: New::Literal("\"Link\"") }),
		DESKTOP.replace("Application", "\"Link\"")
	);
	assert!(matches!(
		try_op(Format::Ini, DESKTOP, |t| Op::Set {
			node:  id(t, &["Desktop Entry", "Type"]),
			value: New::Literal("a ; b"),
		}),
		Err(EditError::Invalid(_))
	));
}

#[test]
fn properties_escapes() {
	let tree = parse(PROPS, Format::Properties);
	assert!(tree.errors.is_empty());
	let name = id(&tree, &["app.name"]);
	assert_eq!(text_of(&tree, name), "Aiden\u{e9}");
	let before: Vec<_> = tree
		.node(name)
		.comments
		.before
		.iter()
		.map(|c| c.text.as_str())
		.collect();
	assert_eq!(before, ["App settings", "legacy"]);
	assert_eq!(text_of(&tree, id(&tree, &["greeting"])), "Hello, world");
	assert_eq!(text_of(&tree, id(&tree, &["path with spaces"])), "C:\\Program Files\\Aiden");
	assert_eq!(text_of(&tree, id(&tree, &["long.text"])), "first second third");
	assert_eq!(text_of(&tree, id(&tree, &["empty"])), "");
	assert_eq!(text_of(&tree, id(&tree, &["key=with:seps"])), "v");

	let p = |op: fn(&Tree) -> Op<'static>| run(Format::Properties, PROPS, op);
	assert_eq!(
		p(|t| Op::Set { node: id(t, &["app.name"]), value: New::Str("Aiden\u{f6}") }),
		PROPS.replace("Aiden\\u00e9", "Aiden\\u00F6")
	);
	assert_eq!(
		p(|t| Op::Set { node: id(t, &["long.text"]), value: New::Str("short") }),
		PROPS.replace("first \\\n            second \\\n            third", "short")
	);
	assert_eq!(
		p(|t| Op::Rename { node: id(t, &["greeting"]), key: "greet ing" }),
		PROPS.replace("greeting:", "greet\\ ing:")
	);
	assert_eq!(
		p(|t| Op::Set { node: id(t, &["empty"]), value: New::Str(" x") }),
		PROPS.replace("\nempty\n", "\nempty = \\ x\n")
	);
	assert_eq!(
		p(|_| Op::Insert {
			parent: NodeId::ROOT,
			index:  7,
			key:    Some("new.key"),
			value:  New::Str("a=b c"),
		}),
		format!("{PROPS}new.key=a=b c\n")
	);
	assert_eq!(
		p(|t| Op::Remove { node: id(t, &["app.name"]) }),
		PROPS.replace("# App settings\n! legacy\napp.name = Aiden\\u00e9\n", "")
	);
	assert_eq!(
		try_op(Format::Properties, PROPS, |_| Op::Insert {
			parent: NodeId::ROOT,
			index:  0,
			key:    Some("m"),
			value:  New::Map,
		}),
		Err(EditError::Unsupported(super::edit::TEXT_ONLY))
	);
	assert!(
		!parse("bad = \\u12x4\n", Format::Properties)
			.errors
			.is_empty()
	);
	let surrogate = parse("e = \\uD83D\\uDE00\n", Format::Properties);
	assert_eq!(text_of(&surrogate, id(&surrogate, &["e"])), "\u{1f600}");
	let blank = parse("a b\nc\\\n  d: e\n", Format::Properties);
	assert_eq!(text_of(&blank, id(&blank, &["a"])), "b");
	assert_eq!(text_of(&blank, id(&blank, &["cd"])), "e");
}

#[test]
fn dotenv_edits() {
	let tree = parse(ENV, Format::Env);
	assert!(tree.errors.is_empty(), "{:?}", tree.errors);
	let url = id(&tree, &["DATABASE_URL"]);
	assert_eq!(text_of(&tree, url), "postgres://localhost/db");
	assert_eq!(tree.node(url).comments.before[0].text, "Database");
	assert_eq!(
		&ENV[tree.node(url).entry.clone()],
		"export DATABASE_URL=\"postgres://localhost/db\""
	);
	assert_eq!(text_of(&tree, id(&tree, &["API_KEY"])), "abc#123");
	let debug = id(&tree, &["DEBUG"]);
	assert_eq!(text_of(&tree, debug), "true");
	assert_eq!(tree.node(debug).comments.after.as_ref().unwrap().text, "verbose");
	assert_eq!(text_of(&tree, id(&tree, &["MULTI"])), "line one\nline two");
	assert_eq!(text_of(&tree, id(&tree, &["ESCAPED"])), "tab\tquote\"nl\n");
	assert_eq!(text_of(&tree, id(&tree, &["EMPTY"])), "");

	let env = |op: fn(&Tree) -> Op<'static>| run(Format::Env, ENV, op);
	assert_eq!(
		env(|t| Op::Set { node: id(t, &["DEBUG"]), value: New::Str("false") }),
		ENV.replace("DEBUG=true", "DEBUG=false")
	);
	assert_eq!(
		env(|t| Op::Set { node: id(t, &["DATABASE_URL"]), value: New::Str("postgres://db/x") }),
		ENV.replace("postgres://localhost/db", "postgres://db/x")
	);
	assert_eq!(
		env(|t| Op::Set { node: id(t, &["API_KEY"]), value: New::Str("it's") }),
		ENV.replace("'abc#123'", "\"it's\"")
	);
	assert_eq!(
		env(|t| Op::Set { node: id(t, &["EMPTY"]), value: New::Str("a b") }),
		ENV.replace("EMPTY=", "EMPTY=\"a b\"")
	);
	assert_eq!(
		env(|t| Op::Remove { node: id(t, &["MULTI"]) }),
		ENV.replace("MULTI=\"line one\nline two\"\n", "")
	);
	assert_eq!(
		env(|_| Op::Insert {
			parent: NodeId::ROOT,
			index:  1,
			key:    Some("REDIS_URL"),
			value:  New::Str("redis://x"),
		}),
		ENV.replace("API_KEY", "export REDIS_URL=\"redis://x\"\nAPI_KEY")
	);
	assert_eq!(
		env(|t| Op::Comment { node: id(t, &["DEBUG"]), text: Some("toggle\nfor dev") }),
		ENV.replace("DEBUG", "# toggle\n# for dev\nDEBUG")
	);
	assert_eq!(
		env(|t| Op::Move { node: id(t, &["EMPTY"]), index: 0 }),
		format!("EMPTY=\n{}", ENV.strip_suffix("EMPTY=\n").unwrap())
	);
	assert!(matches!(
		try_op(Format::Env, ENV, |t| Op::Rename { node: id(t, &["DEBUG"]), key: "NOT VALID" }),
		Err(EditError::Invalid(_))
	));
	assert_eq!(parse("A=\"open\nB=1\n", Format::Env).errors.len(), 1);
	assert_eq!(parse("A=\"x\" y\n", Format::Env).errors.len(), 1);
}

#[test]
fn crlf_and_missing_final_newline() {
	let c = |op: fn(&Tree) -> Op<'static>| run(Format::Ini, CRLF, op);
	assert_eq!(
		c(|t| Op::Insert {
			parent: id(t, &["b"]),
			index:  1,
			key:    Some("z"),
			value:  New::Int(3),
		}),
		"[a]\r\nx = 1\r\n\r\n[b]\r\ny = 2\r\nz = 3"
	);
	assert_eq!(c(|t| Op::Remove { node: id(t, &["b", "y"]) }), "[a]\r\nx = 1\r\n\r\n[b]");
	assert_eq!(c(|t| Op::Remove { node: id(t, &["b"]) }), "[a]\r\nx = 1");
	assert_eq!(
		c(|t| Op::Move { node: id(t, &["b"]), index: 0 }),
		"[b]\r\ny = 2\r\n\r\n[a]\r\nx = 1"
	);
	assert_eq!(
		c(|t| Op::Move { node: id(t, &["a"]), index: 2 }),
		"[b]\r\ny = 2\r\n\r\n[a]\r\nx = 1"
	);
	assert_eq!(
		c(|t| Op::Set { node: id(t, &["a", "x"]), value: New::Float(1.5) }),
		"[a]\r\nx = 1.5\r\n\r\n[b]\r\ny = 2"
	);
	assert_eq!(
		c(|_| Op::Insert { parent: NodeId::ROOT, index: 2, key: Some("c"), value: New::Map }),
		"[a]\r\nx = 1\r\n\r\n[b]\r\ny = 2\r\n\r\n[c]\r\n"
	);
}

#[test]
fn bare_keys_and_continuations() {
	let text = "[core]\n\tbare\n\tlong = one \\\n\t  two\n\tx = 1\n";
	let tree = parse(text, Format::Ini);
	assert_eq!(text_of(&tree, id(&tree, &["core", "bare"])), "");
	assert_eq!(text_of(&tree, id(&tree, &["core", "long"])), "one \t  two");
	assert_eq!(
		run(Format::Ini, text, |t| Op::Set {
			node:  id(t, &["core", "bare"]),
			value: New::Str("yes"),
		}),
		text.replace("\tbare\n", "\tbare = yes\n")
	);
	let errors = parse("[open\nk\n= v\n[s] junk\n", Format::Ini).errors;
	assert_eq!(errors.len(), 3, "{errors:?}");
}

/// Every member set to its own value leaves the text alone; set to awkward
/// strings, it reads back as written.
#[test]
fn values_round_trip() {
	const AWKWARD: &[&str] = &[
		"plain",
		"with space",
		" lead",
		"trail ",
		"a ; b",
		"a # b",
		"#start",
		";start",
		"quote\"in",
		"'single'",
		"back\\slash",
		"ends\\",
		"multi\nline",
		"\u{fc}\u{f1}\u{ed}",
		"x=y:z",
		"\ttab",
		"",
	];
	for (format, text) in [
		(Format::Ini, GIT),
		(Format::Ini, EDITORCONFIG),
		(Format::Ini, DESKTOP),
		(Format::Ini, CRLF),
		(Format::Properties, PROPS),
		(Format::Env, ENV),
	] {
		let tree = parse(text, format);
		for node in tree.ids().skip(1) {
			let json = tree.to_json(node);
			let same = edit(&tree, text, &Op::Set { node, value: New::Json(&json) }).unwrap();
			assert_eq!(apply(text, &same), text);
			let Value::Str(cur) = &tree.node(node).value else {
				continue;
			};
			let same = edit(&tree, text, &Op::Set { node, value: New::Str(cur) }).unwrap();
			assert!(same.is_empty());
			for s in AWKWARD {
				let out =
					apply(text, &edit(&tree, text, &Op::Set { node, value: New::Str(s) }).unwrap());
				let again = parse(&out, format);
				assert!(again.errors.is_empty(), "{out:?}");
				assert_eq!(again.len(), tree.len(), "{out:?}");
				assert_eq!(again.node(node).name(), tree.node(node).name(), "{out:?}");
				assert_eq!(text_of(&again, node), *s, "{format:?} {out:?}");
			}
		}
	}
}

/// A last line whose backslash continues onto nothing keeps its bytes and
/// value; what is written after it is kept off it by a blank line.
#[test]
fn dangling_continuation_at_the_end() {
	let ini = "[a]\nx = 1\npath = C:\\dir\\";
	let tree = parse(ini, Format::Ini);
	assert_eq!(text_of(&tree, id(&tree, &["a", "path"])), "C:\\dir");
	let after = "[a]\nx = 1\npath = C:\\dir\\\n\ny = 2";
	let out = run(Format::Ini, ini, |t| Op::Insert {
		parent: id(t, &["a"]),
		index:  2,
		key:    Some("y"),
		value:  New::Int(2),
	});
	assert_eq!(out, after);
	let again = parse(&out, Format::Ini);
	assert_eq!(text_of(&again, id(&again, &["a", "path"])), "C:\\dir");
	assert_eq!(text_of(&again, id(&again, &["a", "y"])), "2");
	let moved = "[a]\npath = C:\\dir\\\n\nx = 1";
	assert_eq!(run(Format::Ini, ini, |t| Op::Move { node: id(t, &["a", "path"]), index: 0 }), moved);
	assert_eq!(run(Format::Ini, ini, |t| Op::Move { node: id(t, &["a", "x"]), index: 2 }), moved);
	let again = parse(moved, Format::Ini);
	assert_eq!(text_of(&again, id(&again, &["a", "path"])), "C:\\dir");
	assert_eq!(text_of(&again, id(&again, &["a", "x"])), "1");
	assert_eq!(
		run(Format::Ini, ini, |_| Op::Insert {
			parent: NodeId::ROOT,
			index:  1,
			key:    Some("b"),
			value:  New::Map,
		}),
		format!("{ini}\n\n[b]\n")
	);

	let props = "a=1\nb=two\\\n";
	let out = run(Format::Properties, props, |_| Op::Insert {
		parent: NodeId::ROOT,
		index:  2,
		key:    Some("c"),
		value:  New::Int(3),
	});
	assert_eq!(out, "a=1\nb=two\\\n\nc=3\n");
	let again = parse(&out, Format::Properties);
	assert_eq!(text_of(&again, id(&again, &["b"])), "two");
	assert_eq!(text_of(&again, id(&again, &["c"])), "3");
	let moved = "b=two\\\n\na=1\n";
	assert_eq!(
		run(Format::Properties, props, |t| Op::Move { node: id(t, &["a"]), index: 2 }),
		moved
	);
	assert_eq!(
		run(Format::Properties, props, |t| Op::Move { node: id(t, &["b"]), index: 0 }),
		moved
	);
	let again = parse(moved, Format::Properties);
	assert_eq!(
		(text_of(&again, id(&again, &["b"])), text_of(&again, id(&again, &["a"]))),
		("two", "1")
	);
}
