use super::*;

/// A slice of this repository's own justfile.
const REPO: &str = r#"# aiden native command runner — the source of truth for workspace commands.
# `just` or `just --list` shows every recipe; `just <recipe>` runs one.

set shell := ["bash", "-euo", "pipefail", "-c"]

# List available recipes.
default:
    @just --list

# Paths the asset checks cover.
test_assets := "crates tools/oracle/native"

# Fetch the assets missing or changed under the given paths (default: all), e.g. `just assets docs`.
[group('assets')]
assets *prefixes:
    python3 tools/assets/assets.py fetch {{ prefixes }}

# Run every workspace test (nextest + doctests).
[group('test')]
test: (assets test_assets) && (doctest "--workspace")
    cargo nextest run --workspace --locked --no-tests=pass

# Run tests for a single crate, e.g. `just test-pkg aiden-term`.
[group('test')]
test-pkg pkg: (assets test_assets) && (doctest "-p" pkg)
    cargo nextest run -p {{ pkg }} --locked --no-tests=pass

# Fuzz Rust patch decoding or generation with ASan (apply, roundtrip).
[group('test')]
fuzz-hpatch-rust target="apply" seconds="60":
    mkdir -p crates/hpatch/fuzz/corpus/{{ target }}

# Doctests; runs none for bin-only selections.
[private]
doctest flag pkg="":
    #!/usr/bin/env bash
    set -euo pipefail
    n=$(cargo metadata --no-deps --format-version 1 --locked | jq --arg pkg '{{ pkg }}' \
        '[.packages[] | select($pkg == "" or .name == $pkg) | .targets[] | select(.doctest)] | length')
    if (( n > 0 )); then cargo test --doc {{ flag }} {{ pkg }} --locked; fi

[group('studio')]
[positional-arguments]
studio-demo *args:
    aiden ctl studio demo "${@:-all}"

aiden_release := "--release --locked --features luau-jit"

[group('aiden')]
aiden dir=invocation_directory() *flags:
    cargo run -p aiden {{ aiden_release }} -- {{ dir }} {{ flags }}

[group('aiden')]
[macos]
aiden-install: _aiden-bundle-install
    echo installed

_aiden-bundle-install:
    echo bundle

alias i18n := translate

# Translate the catalogs.
[group('housekeeping')]
translate:
    bun tools/i18n/translate.ts
"#;

fn names(f: &Justfile) -> Vec<&str> {
	f.recipes.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn reads_the_repository_justfile() {
	let f = Justfile::parse(REPO);
	assert_eq!(f.errors, vec![]);
	assert_eq!(names(&f), [
		"default",
		"assets",
		"test",
		"test-pkg",
		"fuzz-hpatch-rust",
		"doctest",
		"studio-demo",
		"aiden",
		"aiden-install",
		"_aiden-bundle-install",
		"translate"
	]);
	assert_eq!(f.settings.len(), 1);
	assert_eq!(f.settings[0].label().as_deref(), Some("shell bash"));
	assert_eq!(
		f.variables
			.iter()
			.map(|v| v.name.as_str())
			.collect::<Vec<_>>(),
		["test_assets", "aiden_release"]
	);
	assert_eq!(f.variables[0].value, r#""crates tools/oracle/native""#);

	let default = f.recipe("default").unwrap();
	assert_eq!(default.doc.as_deref(), Some("List available recipes."));
	assert_eq!(default.body, ["@just --list"]);
	assert_eq!(default.preview().as_deref(), Some("just --list"));
	assert_eq!(&REPO[default.span.clone()], "# List available recipes.\ndefault:\n    @just --list");
	assert_eq!(&REPO[default.name_span.clone()], "default");

	let test = f.recipe("test").unwrap();
	assert_eq!(test.groups(), ["test"]);
	assert_eq!(test.deps, [Dep { name: "assets".into(), args: vec!["test_assets".into()] }]);
	assert_eq!(test.after, [Dep { name: "doctest".into(), args: vec![r#""--workspace""#.into()] }]);
	assert!(REPO[test.span.clone()].starts_with("# Run every workspace test"));

	let pkg = f.recipe("test-pkg").unwrap();
	assert!(pkg.needs_args());
	assert_eq!(pkg.after[0].args, [r#""-p""#, "pkg"]);

	let fuzz = f.recipe("fuzz-hpatch-rust").unwrap();
	assert_eq!(fuzz.params.iter().map(Param::label).collect::<Vec<_>>(), [
		r#"target="apply""#,
		r#"seconds="60""#
	]);
	assert_eq!(fuzz.params[0].default_value().as_deref(), Some("apply"));
	assert!(!fuzz.needs_args());

	let doctest = f.recipe("doctest").unwrap();
	assert!(doctest.private() && doctest.shebang());
	assert_eq!(doctest.body.len(), 5);
	assert_eq!(
		doctest.body[3],
		"    '[.packages[] | select($pkg == \"\" or .name == $pkg) | .targets[] | select(.doctest)] \
		 | length')"
	);
	assert!(doctest.preview().unwrap().starts_with("n=$(cargo metadata"));
	assert!(doctest.preview().unwrap().ends_with("| length')"));

	let aiden = f.recipe("aiden").unwrap();
	assert_eq!(aiden.params[0].default.as_deref(), Some("invocation_directory()"));
	assert_eq!(aiden.params[0].default_value(), None);
	assert_eq!(aiden.params[1].variadic, Some(Variadic::Star));

	let install = f.recipe("aiden-install").unwrap();
	assert_eq!(install.os(), ["macos"]);
	assert_eq!(install.deps[0].name, "_aiden-bundle-install");
	assert!(f.recipe("_aiden-bundle-install").unwrap().private());
	assert!(
		f.recipe("studio-demo")
			.unwrap()
			.attr("positional-arguments")
			.is_some()
	);

	assert_eq!(f.recipe("translate").unwrap().aliases, ["i18n"]);
	assert_eq!(f.recipe("i18n").unwrap().name, "translate");
}

#[test]
fn reads_parameters() {
	let f = Justfile::parse(
		"build $mode='dev' +files *rest:\n\techo\n@quiet a=(x + 'y') b=env('X', \"d\"):\n\techo\n",
	);
	assert_eq!(f.errors, vec![]);
	let build = &f.recipes[0];
	assert_eq!(build.params[0], Param {
		name:     "mode".into(),
		default:  Some("'dev'".into()),
		variadic: None,
		export:   true,
	});
	assert_eq!(build.params[1].variadic, Some(Variadic::Plus));
	assert!(build.params[1].required());
	assert!(!build.params[2].required());
	assert_eq!(build.params.iter().map(Param::label).collect::<Vec<_>>(), [
		"$mode='dev'",
		"+files",
		"*rest"
	]);
	let quiet = &f.recipes[1];
	assert!(quiet.quiet);
	assert_eq!(quiet.params[0].default.as_deref(), Some("(x + 'y')"));
	assert_eq!(quiet.params[1].default.as_deref(), Some("env('X', \"d\")"));
}

#[test]
fn reads_statements() {
	let text = "set dotenv-load\nset positional-arguments := true\nset quiet := false\nexport PATH \
	            := \"bin:\" + env('PATH')\nimport 'common.just'\nimport? \"local.just\"\n# \
	            Deployment.\nmod deploy\nmod? tools 'tools/tasks.just'\nunexport SECRET\nalias b \
	            := build\nx := '''\n  a\n  b\n'''\nlist := (\n    'a' +\n    \
	            'b'\n)\nbuild:\n\techo {{x}}\n";
	let f = Justfile::parse(text);
	assert_eq!(f.errors, vec![]);
	let labels: Vec<_> = f.settings.iter().filter_map(Setting::label).collect();
	assert_eq!(labels, ["dotenv-load", "positional-arguments"]);
	assert_eq!(f.setting("quiet"), Some(Some("false")));
	assert_eq!(f.variables[0].name, "PATH");
	assert!(f.variables[0].export);
	assert_eq!(f.variables[0].value, "\"bin:\" + env('PATH')");
	assert_eq!(f.variables[1].value, "'''\n  a\n  b\n'''");
	assert_eq!(f.variables[2].value, "(\n    'a' +\n    'b'\n)");
	let spans: Vec<_> = f.imports.iter().map(|i| &text[i.span.clone()]).collect();
	assert_eq!(spans, [
		"import 'common.just'",
		"import? \"local.just\"",
		"# Deployment.\nmod deploy",
		"mod? tools 'tools/tasks.just'"
	]);
	let imports: Vec<_> = f
		.imports
		.iter()
		.cloned()
		.map(|i| Import { span: 0..0, ..i })
		.collect();
	assert_eq!(imports, [
		Import {
			module:   None,
			path:     Some("common.just".into()),
			optional: false,
			doc:      None,
			span:     0..0,
		},
		Import {
			module:   None,
			path:     Some("local.just".into()),
			optional: true,
			doc:      None,
			span:     0..0,
		},
		Import {
			module:   Some("deploy".into()),
			path:     None,
			optional: false,
			doc:      Some("Deployment.".into()),
			span:     0..0,
		},
		Import {
			module:   Some("tools".into()),
			path:     Some("tools/tasks.just".into()),
			optional: true,
			doc:      None,
			span:     0..0,
		},
	]);
	assert_eq!(names(&f), ["build"]);
	assert_eq!(f.recipes[0].aliases, ["b"]);
}

#[test]
fn reads_attributes_and_docs() {
	let text = "# Ignored: not directly above.\n\n# Shown.\n[private, confirm('Sure?')]\n[group: \
	            'ops'] [linux]\n[no-cd]\nship:\n  echo\n\n[doc('From the attribute.')]\n# From the \
	            comment.\n[confirm]\n[script('python3')]\npy:\n  print(1)\n\n# \
	            Hidden.\n[doc]\nnodoc:\n";
	let f = Justfile::parse(text);
	assert_eq!(f.errors, vec![]);
	let ship = &f.recipes[0];
	assert_eq!(ship.doc.as_deref(), Some("Shown."));
	assert_eq!(
		ship
			.attributes
			.iter()
			.map(|a| a.name.as_str())
			.collect::<Vec<_>>(),
		["private", "confirm", "group", "linux", "no-cd"]
	);
	assert_eq!(ship.confirm(), Some(Some("Sure?")));
	assert_eq!(ship.groups(), ["ops"]);
	assert_eq!(ship.os(), ["linux"]);
	assert!(ship.private());
	assert!(text[ship.span.clone()].starts_with("# Shown.\n[private"));
	assert!(text[ship.span.clone()].ends_with("ship:\n  echo"));
	let py = &f.recipes[1];
	assert_eq!(py.doc.as_deref(), Some("From the attribute."));
	assert_eq!(py.confirm(), Some(None));
	assert!(py.shebang());
	assert_eq!(py.preview().as_deref(), Some("print(1)"));
	assert_eq!(f.recipes[2].doc, None);
	assert_eq!(f.recipes[2].body, Vec::<String>::new());
	assert_eq!(f.recipes[2].body_span, None);
}

#[test]
fn reads_bodies() {
	let text = "a:\r\n    echo one \\\r\n      two\r\n\r\n    echo three\r\n\r\n\r\nb:\n\t-rm x\n";
	let f = Justfile::parse(text);
	assert_eq!(f.errors, vec![]);
	let a = &f.recipes[0];
	assert_eq!(a.body, ["echo one \\", "  two", "", "echo three"]);
	assert_eq!(a.preview().as_deref(), Some("echo one two"));
	assert_eq!(
		&text[a.body_span.clone().unwrap()],
		"    echo one \\\r\n      two\r\n\r\n    echo three"
	);
	assert_eq!(f.recipes[1].preview().as_deref(), Some("rm x"));
}

#[test]
fn keeps_going_past_what_it_cannot_read() {
	let text = "good:\n  echo\n\nthis isn't valid\n  with a body\n\n  stray = 1\nbad 'x:\n  \
	            echo\n[unclosed\nlater a='b:\nx := (\nafter:\n  ok\n[orphan]\n";
	let f = Justfile::parse(text);
	assert_eq!(names(&f), ["good", "after"]);
	let lines: Vec<_> = f
		.errors
		.iter()
		.map(|(r, why)| (&text[r.clone()], why.as_str()))
		.collect();
	assert_eq!(lines, [
		("this isn't valid", "unclosed string"),
		("bad 'x:", "unclosed string"),
		("[unclosed", "unreadable attribute"),
		("later a='b:", "unclosed string"),
		("x := (", "unclosed bracket"),
		("[orphan]", "attribute with nothing under it"),
	]);
	assert_eq!(f.recipes[1].body, ["ok"]);
}

#[test]
fn never_panics_on_odd_text() {
	for text in [
		"",
		"\n",
		"'",
		"\"\"\"",
		"(",
		"a:",
		"@",
		"é:\n  x",
		"[a('b'",
		"x := `",
		"a b=:",
		"a: (",
		"a: ()",
		"set",
		"mod?",
		"import",
		"  indented",
		"a:\n\t",
		"\u{feff}a:\n  b",
		"a \"\\",
		"[]",
		"alias a :=",
	] {
		let _ = Justfile::parse(text);
	}
}

#[test]
fn quotes_commands() {
	assert_eq!(command("build", &[]), "just build");
	assert_eq!(
		command("test", &["a b".into(), String::new(), "it's".into(), "--x=1".into()]),
		"just test 'a b' '' 'it'\\''s' --x=1"
	);
	assert_eq!(
		command("t", &["$HOME".into(), "*.rs".into(), "a;b".into()]),
		"just t '$HOME' '*.rs' 'a;b'"
	);
	assert_eq!(command_in("Justfile", "t", &[]), "just t");
	assert_eq!(command_in("my tasks.just", "t", &["x".into()]), "just -f 'my tasks.just' t x");
}

#[test]
fn unquotes_literals() {
	assert_eq!(unquote("'a\\nb'").as_deref(), Some("a\\nb"));
	assert_eq!(unquote("\"a\\nb \\\"q\\\" \\u{1F600}\"").as_deref(), Some("a\nb \"q\" 😀"));
	assert_eq!(unquote("'''x'''").as_deref(), Some("x"));
	assert_eq!(unquote("'a' + 'b'"), None);
	assert_eq!(unquote("VAR"), None);
	assert_eq!(unquote("\"a\" + \"b\""), None);
}
