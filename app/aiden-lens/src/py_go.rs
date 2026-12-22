//! Python and Go tooling: `py.test` (pytest), `py.pkg` (pip/uv listings, trees
//! and installs), `py.lint` (ruff, mypy, pyright, flake8) and
//! `go.test`/`go.build` (go test, build, vet, install, mod tidy).

use std::path::Path;

use serde_json::json;
use aiden_term::{Lens, OutputLine};

use crate::{
	Builtin, Ctx, Family,
	build::{self, Align, Col, Diag, Item, MAX_ROWS, Node, NodeExt, Severity, Span, TreeNode, span},
	collect, collect_done,
	command::Command,
	parse,
};

/// A family view builder, as `collect` takes it.
type View = fn(&[OutputLine], Option<i32>, &Ctx) -> Option<Node>;

/// Options of `pip` itself that take a value, so `pip --cache-dir d list` finds
/// `list`.
const PIP_VALUED: &[&str] = &[
	"--python",
	"--cache-dir",
	"--log",
	"--proxy",
	"--cert",
	"--client-cert",
	"--timeout",
	"--retries",
];

/// Options of `uv` itself that take a value, so `uv --directory d tree` finds
/// `tree`.
const UV_VALUED: &[&str] = &[
	"--directory",
	"--project",
	"-p",
	"--python",
	"--cache-dir",
	"--config-file",
	"--color",
	"--package",
];

/// Options of `go` itself that take a value (`go -C dir test`).
const GO_VALUED: &[&str] = &["-C"];

/// pytest options that print something other than a test run.
const PYTEST_DECLINE: &[&str] = &[
	"--version",
	"-V",
	"-h",
	"--help",
	"--co",
	"--collect-only",
	"--fixtures",
	"--markers",
	"--setup-plan",
];

/// Python and Go tooling.
pub const FAMILY: Family = Family {
	title_key: "families.python_and_go",
	lenses: &[
		Builtin {
			id:           "py.test",
			name_key:     "builtins.py_test_name",
			commands_key: "builtins.py_test_commands",
		},
		Builtin {
			id:           "py.lint",
			name_key:     "builtins.py_lint_name",
			commands_key: "builtins.py_lint_commands",
		},
		Builtin {
			id:           "py.pkg",
			name_key:     "builtins.py_pkg_name",
			commands_key: "builtins.py_pkg_commands",
		},
		Builtin {
			id:           "go.test",
			name_key:     "builtins.go_test_name",
			commands_key: "builtins.go_test_commands",
		},
		Builtin {
			id:           "go.build",
			name_key:     "builtins.go_build_name",
			commands_key: "builtins.go_build_commands",
		},
	],
	open,
};

/// Opens the Python/Go lens for a recognized command.
pub fn open(cmd: &Command<'_>) -> Option<Box<dyn Lens>> {
	let program = cmd.program.as_str();
	let (id, view, live): (&'static str, View, bool) = if program == "pytest" || program == "py.test"
	{
		let (id, view) = pytest_lens(&cmd.args)?;
		(id, view, true)
	} else if versioned(program, "python") {
		let (module, args) = module(cmd)?;
		match module {
			"pytest" => {
				let (id, view) = pytest_lens(args)?;
				(id, view, true)
			},
			"pip" => pip(args)?,
			_ => return None,
		}
	} else if versioned(program, "pip") {
		pip(&cmd.args)?
	} else {
		match program {
			"uv" => uv(cmd)?,
			"ruff" if cmd.sub(&[]) == Some("check") => ("py.lint", lint, true),
			"mypy" | "pyright" | "flake8" => ("py.lint", lint, true),
			"go" => {
				let (id, view) = go(cmd)?;
				(id, view, true)
			},
			_ => return None,
		}
	};
	Some(if live {
		collect(id, view, Ctx::of(cmd))
	} else {
		collect_done(id, view, Ctx::of(cmd))
	})
}

/// `name` is `base` or `base` with a version suffix (`python3`, `python3.12`,
/// `pip3`).
fn versioned(name: &str, base: &str) -> bool {
	name
		.strip_prefix(base)
		.is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The module of `python [opts] -m module args…` and the arguments after it.
fn module<'a>(cmd: &'a Command<'_>) -> Option<(&'a str, &'a [String])> {
	let at = cmd.args.iter().position(|a| a == "-m")?;
	if !cmd.args[..at].iter().all(|a| a.starts_with('-')) {
		return None;
	}
	Some((cmd.args.get(at + 1)?.as_str(), cmd.args.get(at + 2..)?))
}

/// First argument of `args` that isn't an option, skipping options in `valued`
/// with their value; with its index.
fn word<'a>(args: &'a [String], valued: &[&str]) -> Option<(usize, &'a str)> {
	let mut i = 0;
	while let Some(a) = args.get(i) {
		if !a.starts_with('-') {
			return Some((i, a));
		}
		i += if valued.contains(&a.as_str()) { 2 } else { 1 };
	}
	None
}

/// Value of `--format` in `args` (`--format json`, `--format=json`).
fn format(args: &[String]) -> Option<&str> {
	args.iter().enumerate().find_map(|(i, a)| {
		a.strip_prefix("--format=").or_else(|| {
			(a == "--format")
				.then(|| args.get(i + 1).map(String::as_str))
				.flatten()
		})
	})
}

/// `py.test` unless the options ask pytest for something other than a run.
fn pytest_lens(args: &[String]) -> Option<(&'static str, View)> {
	(!args.iter().any(|a| PYTEST_DECLINE.contains(&a.as_str())))
		.then_some(("py.test", pytest as View))
}

/// `py.pkg` for `pip list|freeze|show|install` (`args` start at pip's own
/// options).
fn pip(args: &[String]) -> Option<(&'static str, View, bool)> {
	let (at, sub) = word(args, PIP_VALUED)?;
	let (view, live): (View, bool) = match sub {
		"list" => match format(&args[at + 1..]) {
			Some("json") => return None,
			Some("freeze") => (pip_freeze, false),
			_ => (pip_list, false),
		},
		"freeze" => (pip_freeze, false),
		"show" => (pip_show, false),
		"install" => (install, true),
		_ => return None,
	};
	Some(("py.pkg", view, live))
}

/// `py.pkg` for `uv pip list|freeze|install`, `uv tree`, `uv sync`, `uv add`.
fn uv(cmd: &Command<'_>) -> Option<(&'static str, View, bool)> {
	let (view, live): (View, bool) = match cmd.sub(UV_VALUED)? {
		"pip" => return pip(cmd.rest(UV_VALUED)),
		"tree" => (uv_tree, false),
		"sync" | "add" => (install, true),
		_ => return None,
	};
	Some(("py.pkg", view, live))
}

/// `go.test` for `go test` (not `-json`), `go.build` for `go
/// build|vet|install|mod tidy`.
fn go(cmd: &Command<'_>) -> Option<(&'static str, View)> {
	match cmd.sub(GO_VALUED)? {
		"test" if !cmd.args.iter().any(|a| a == "-json") => Some(("go.test", go_test as View)),
		"build" | "vet" | "install" => Some(("go.build", go_build as View)),
		"mod" if word(cmd.rest(GO_VALUED), &[]).is_some_and(|(_, w)| w == "tidy") => {
			Some(("go.build", go_build as View))
		},
		_ => None,
	}
}

/// The lines' plain text.
fn texts(lines: &[OutputLine]) -> Vec<&str> {
	lines.iter().map(|l| l.text.as_str()).collect()
}

/// A line of `count` fixed spans, muted when zero.
fn count(n: u32, style: &str) -> Vec<Span> {
	vec![span(n.to_string(), if n == 0 { "muted" } else { style })]
}

/// Pass/fail/skip totals of a test run.
#[derive(Clone, Debug, Default, PartialEq)]
struct Totals {
	passed:  u32,
	failed:  u32,
	skipped: u32,
	took:    Option<String>,
}

/// pytest's final `3 failed, 5 passed, 1 skipped in 0.12s` (banner stripped).
fn totals(s: &str) -> Option<Totals> {
	let (counts, took) = s.rsplit_once(" in ")?;
	let took = took.split_whitespace().next()?;
	if !took.ends_with('s') || !took.starts_with(|c: char| c.is_ascii_digit()) {
		return None;
	}
	let mut t = Totals { took: Some(took.to_owned()), ..Totals::default() };
	if counts == "no tests ran" {
		return Some(t);
	}
	for part in counts.split(", ") {
		let (n, word) = part.split_once(' ')?;
		let n: u32 = n.parse().ok()?;
		match word {
			"passed" | "xpassed" => t.passed += n,
			"failed" | "error" | "errors" => t.failed += n,
			"skipped" | "xfailed" => t.skipped += n,
			"deselected" | "warning" | "warnings" | "rerun" => {},
			_ => return None,
		}
	}
	Some(t)
}

/// The title of a `=== title ===` (or `___`, `!!!`) banner line.
fn banner(t: &str, c: char) -> Option<&str> {
	if !t.starts_with([c; 3].iter().collect::<String>().as_str()) || !t.ends_with(c) {
		return None;
	}
	let title = t.trim_matches(c).trim();
	(!title.is_empty()).then_some(title)
}

/// Tests of one file as its progress lines report them.
#[derive(Debug, Default, PartialEq)]
struct FileRow {
	path:    String,
	passed:  u32,
	failed:  u32,
	skipped: u32,
}

impl FileRow {
	/// Counts one outcome letter (`.`, `F`, `E`, `s`, `x`, `X`) or verbose word.
	fn add(&mut self, outcome: &str) {
		match outcome {
			"." | "X" | "PASSED" | "XPASS" => self.passed += 1,
			"F" | "E" | "FAILED" | "ERROR" => self.failed += 1,
			"s" | "x" | "SKIPPED" | "XFAIL" => self.skipped += 1,
			_ => {},
		}
	}
}

/// A test progress line: its file (none on quiet or continuation lines) and
/// outcomes.
#[expect(
	clippy::case_sensitive_file_extension_comparisons,
	reason = "pytest prints collected paths as written; its modules end in lowercase `.py`"
)]
fn progress(t: &str) -> Option<(Option<&str>, Vec<&str>)> {
	let body = match t.strip_suffix("%]") {
		Some(b) => b[..b.rfind('[')?].trim_end(),
		None => t.trim_end(),
	};
	let marks = |s: &str| !s.is_empty() && s.chars().all(|c| ".FEsxX".contains(c));
	if marks(body) {
		return Some((None, body.split("").filter(|s| !s.is_empty()).collect()));
	}
	let (id, rest) = body.split_once(' ')?;
	let rest = rest.trim_start();
	if let Some((file, _)) = id.split_once("::") {
		let status = rest.split_whitespace().next()?;
		return ["PASSED", "FAILED", "SKIPPED", "ERROR", "XFAIL", "XPASS"]
			.contains(&status)
			.then(|| (Some(file), vec![status]));
	}
	(id.ends_with(".py") && marks(rest))
		.then(|| (Some(id), rest.split("").filter(|s| !s.is_empty()).collect()))
}

/// One `___ name ___` section of FAILURES or ERRORS.
#[derive(Debug, Default)]
struct Failure {
	name:  String,
	lines: Vec<String>,
}

/// Where the reader is in pytest's output.
#[derive(Clone, Copy, PartialEq)]
enum Part {
	Head,
	Failures,
	Short,
	Other,
}

/// What a pytest run printed.
#[derive(Debug, Default)]
struct Pytest {
	started:   bool,
	collected: Option<u32>,
	rootdir:   Option<String>,
	files:     Vec<FileRow>,
	failures:  Vec<Failure>,
	/// `FAILED path::Class::name - message` from the short summary:
	/// (`Class.name`, path, message).
	reasons:   Vec<(String, String, String)>,
	totals:    Option<Totals>,
	notes:     Vec<String>,
}

impl Pytest {
	/// Reads pytest's default, `-v` and `-q` output.
	fn read(lines: &[&str]) -> Self {
		let mut p = Self::default();
		let mut part = Part::Head;
		for &t in lines {
			if let Some(title) = banner(t, '=') {
				if title == "test session starts" {
					p.started = true;
					part = Part::Head;
				} else if let Some(tot) = totals(title) {
					p.totals = Some(tot);
					part = Part::Other;
				} else {
					part = match title {
						"FAILURES" | "ERRORS" => Part::Failures,
						"short test summary info" => Part::Short,
						_ => Part::Other,
					};
				}
				continue;
			}
			if let Some(title) = banner(t, '!') {
				p.notes.push(title.to_owned());
				continue;
			}
			if part != Part::Failures
				&& let Some(tot) = totals(t)
			{
				p.totals = Some(tot);
				continue;
			}
			match part {
				Part::Head => p.head(t),
				Part::Failures => match banner(t, '_') {
					Some(name) => p
						.failures
						.push(Failure { name: name.to_owned(), lines: Vec::new() }),
					None => {
						if let Some(f) = p.failures.last_mut() {
							f.lines.push(t.to_owned());
						}
					},
				},
				Part::Short => {
					if let Some(rest) = t
						.strip_prefix("FAILED ")
						.or_else(|| t.strip_prefix("ERROR "))
					{
						let (id, msg) = rest.split_once(" - ").unwrap_or((rest, ""));
						let (path, name) = id.split_once("::").unwrap_or((id, ""));
						p.reasons
							.push((name.replace("::", "."), path.to_owned(), msg.to_owned()));
					}
				},
				Part::Other => {},
			}
		}
		p
	}

	/// A header or progress line.
	fn head(&mut self, t: &str) {
		if let Some(dir) = t.strip_prefix("rootdir: ") {
			self.rootdir = Some(dir.split(", ").next().unwrap_or(dir).to_owned());
		} else if let Some(at) = t.find("collected ") {
			self.collected = t[at + 10..]
				.split_whitespace()
				.next()
				.and_then(|n| n.parse().ok());
		} else if let Some((file, outcomes)) = progress(t) {
			let row = if let Some(path) = file {
				if let Some(i) = self.files.iter().position(|r| r.path == path) {
					&mut self.files[i]
				} else {
					self
						.files
						.push_mut(FileRow { path: path.to_owned(), ..FileRow::default() })
				}
			} else {
				match self.files.last_mut() {
					Some(row) => row,
					None => self.files.push_mut(FileRow::default()),
				}
			};
			for o in outcomes {
				row.add(o);
			}
		}
	}

	/// Totals from the final line, or summed from progress while it hasn't come.
	fn counts(&self) -> Totals {
		self.totals.clone().unwrap_or_else(|| Totals {
			passed:  self.files.iter().map(|r| r.passed).sum(),
			failed:  self.files.iter().map(|r| r.failed).sum(),
			skipped: self.files.iter().map(|r| r.skipped).sum(),
			took:    None,
		})
	}
}

/// `py.test`: pass/fail meter, a card per failure with its traceback, and
/// per-file counts.
fn pytest(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let p = Pytest::read(&texts(lines));
	if !p.started && p.totals.is_none() && p.files.is_empty() {
		return None;
	}
	let base = p.rootdir.as_deref().map(Path::new).or(ctx.cwd.as_deref());
	let t = p.counts();
	let mut c = vec![build::test_summary(t.passed, t.failed, t.skipped, t.took.as_deref())];
	if status.is_none()
		&& let Some(total) = p.collected.filter(|n| *n > 0)
	{
		let done = t.passed + t.failed + t.skipped;
		c.push(build::progress(Some(f64::from(done) / f64::from(total)), vec![span(
			aiden_i18n::tr!("py_go.tests", done = done, total = total),
			"muted",
		)]));
	}
	if !p.notes.is_empty() {
		c.push(build::lines(
			p.notes
				.iter()
				.map(|n| build::text(vec![span(n.clone(), "warning")]))
				.collect(),
		));
	}
	for f in &p.failures {
		let reason = p.reasons.iter().find(|(name, ..)| *name == f.name);
		c.push(failure_card(f, reason, base));
	}
	if p.files.iter().any(|r| !r.path.is_empty()) {
		c.push(files_table(&p.files, base));
	}
	Some(build::col(c))
}

/// A failure section as an error card: test name, location, summary message,
/// traceback with `E` lines marked.
fn failure_card(
	f: &Failure,
	reason: Option<&(String, String, String)>,
	base: Option<&Path>,
) -> Node {
	let first = f
		.lines
		.iter()
		.position(|l| !l.trim().is_empty())
		.unwrap_or(f.lines.len());
	let last = f
		.lines
		.iter()
		.rposition(|l| !l.trim().is_empty())
		.map_or(first, |i| i + 1);
	let body = &f.lines[first..last.max(first)];
	let mut head = vec![span(f.name.clone(), "strong")];
	if let Some((path, line, _)) = body.iter().rev().find_map(|l| parse::location(l)) {
		head.push(span("  ", ""));
		head.push(build::path(path, base));
		head.push(span(format!(":{line}"), "muted"));
	} else if let Some((_, path, _)) = reason {
		head.push(span("  ", ""));
		head.push(build::path(path.clone(), base));
	}
	let mut c = Vec::new();
	if let Some((.., msg)) = reason.filter(|(.., m)| !m.is_empty()) {
		c.push(build::text(vec![span(msg.clone(), "error")]));
	}
	let marks: Vec<_> = body
		.iter()
		.enumerate()
		.filter(|(_, l)| *l == "E" || l.starts_with("E "))
		.map(|(i, _)| json!({ "line": i + 1, "tone": "error" }))
		.collect();
	c.push(build::code(body.join("\n"), Some("python"), None).prop("marks", marks));
	build::card(head, c).tone("error")
}

/// Per-file pass/fail/skip counts.
fn files_table(files: &[FileRow], base: Option<&Path>) -> Node {
	let num = |id: &'static str, head: std::borrow::Cow<'static, str>| Col {
		align: Align::End,
		..Col::new(id, head)
	};
	let cols = vec![
		Col { grow: 1.0, ..Col::new("file", aiden_i18n::tr!("py_go.file")) },
		num("passed", aiden_i18n::tr!("py_go.passed")),
		num("failed", aiden_i18n::tr!("py_go.failed")),
		num("skipped", aiden_i18n::tr!("py_go.skipped")),
	];
	let rows = files
		.iter()
		.take(MAX_ROWS)
		.map(|r| {
			vec![
				vec![build::path(r.path.clone(), base)],
				count(r.passed, "success"),
				count(r.failed, "error"),
				count(r.skipped, "warning"),
			]
		})
		.collect();
	with_overflow(build::table(cols, rows), files.len())
}

/// `node` followed by an overflow line when `len` exceeds `MAX_ROWS`.
fn with_overflow(node: Node, len: usize) -> Node {
	if len > MAX_ROWS {
		build::col(vec![node, build::overflow(len - MAX_ROWS)])
	} else {
		node
	}
}

/// Positional column ids for tables whose columns come from the output.
const COLS: [&str; 8] = ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"];

/// A rule line under a table header (`------- -------`).
fn is_rule(t: &str) -> bool {
	t.contains('-') && t.chars().all(|c| c == '-' || c == ' ')
}

/// A table whose rule line (`------- -------`) marks where each column starts,
/// the last taking the rest.
fn ruled(head: &str, rule: &str, rows: &[&str]) -> parse::Columns {
	let starts: Vec<usize> = rule
		.char_indices()
		.filter(|&(i, c)| c == '-' && (i == 0 || rule.as_bytes()[i - 1] == b' '))
		.map(|(i, _)| i)
		.collect();
	let cells = |line: &str| -> Vec<String> {
		let chars: Vec<char> = line.chars().collect();
		(0..starts.len())
			.map(|j| {
				let end = starts
					.get(j + 1)
					.map_or(chars.len(), |&e| e.min(chars.len()));
				chars[starts[j].min(end)..end]
					.iter()
					.collect::<String>()
					.trim()
					.to_owned()
			})
			.collect()
	};
	parse::Columns { head: cells(head), rows: rows.iter().map(|r| cells(r)).collect() }
}

/// `pip list` / `uv pip list`: the package table (`Package  Version  [Latest
/// Type  Location …]`).
fn pip_list(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let text = texts(lines);
	let start = text.iter().position(|t| t.starts_with("Package "))?;
	let body: Vec<&str> = text[start..]
		.iter()
		.copied()
		.take_while(|t| !t.trim().is_empty())
		.collect();
	// pip separates columns by a single space, too narrow for `parse::columns`;
	// its rule marks them.
	let table = match body.as_slice() {
		[head, rule, rows @ ..] if is_rule(rule) => ruled(head, rule, rows),
		_ => parse::columns(&body)?,
	};
	let heads: Vec<&str> = table
		.head
		.iter()
		.map(String::as_str)
		.take(COLS.len())
		.collect();
	let cols = heads
		.iter()
		.zip(COLS)
		.map(|(&head, id)| Col {
			grow: if head.contains("ocation") { 1.0 } else { 0.0 },
			..Col::new(id, head)
		})
		.collect();
	let rows = table
		.rows
		.iter()
		.take(MAX_ROWS)
		.map(|row| {
			heads
				.iter()
				.enumerate()
				.map(|(i, &head)| {
					let cell = row.get(i).map_or_default(String::as_str);
					match head {
						_ if cell.is_empty() => Vec::new(),
						"Package" => vec![span(cell, "strong")],
						"Version" => vec![span(cell, "")],
						"Latest" => vec![span(cell, "accent")],
						h if h.contains("ocation") => vec![build::path(cell, ctx.cwd.as_deref())],
						_ => vec![span(cell, "")],
					}
				})
				.collect()
		})
		.collect();
	Some(with_overflow(build::table(cols, rows), table.rows.len()))
}

/// `pip freeze` / `pip list --format=freeze`: `name==version` (or `name @ url`,
/// `-e url`) lines as a table.
fn pip_freeze(lines: &[OutputLine], _status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let rows: Vec<Vec<Vec<Span>>> = texts(lines)
		.into_iter()
		.map(str::trim)
		.filter(|t| !t.is_empty() && !t.starts_with('#') && !t.starts_with('['))
		.filter_map(|t| {
			if let Some(url) = t.strip_prefix("-e ") {
				let name = url.rsplit_once("#egg=").map_or(url, |(_, egg)| egg);
				return Some(vec![vec![span(name, "strong")], vec![
					span(aiden_i18n::tr!("py_go.editable"), "muted"),
					span(url, "path"),
				]]);
			}
			if let Some((name, url)) = t.split_once(" @ ") {
				return Some(vec![vec![span(name, "strong")], vec![span(url, "path")]]);
			}
			let (name, version) = t.split_once("===").or_else(|| t.split_once("=="))?;
			Some(vec![vec![span(name, "strong")], vec![span(version, "")]])
		})
		.collect();
	if rows.is_empty() {
		return None;
	}
	let len = rows.len();
	let cols = vec![Col::new("package", aiden_i18n::tr!("py_go.package")), Col {
		grow: 1.0,
		..Col::new("version", aiden_i18n::tr!("py_go.version"))
	}];
	Some(with_overflow(build::table(cols, rows.into_iter().take(MAX_ROWS).collect()), len))
}

/// `pip show`: `Key: value` records (separated by `---`) as kv, a card per
/// package when several.
fn pip_show(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let mut records: Vec<Vec<(String, String, usize)>> = vec![Vec::new()];
	for t in texts(lines) {
		if t == "---" {
			records.push(Vec::new());
		} else if t.starts_with(' ') {
			if let Some((.., more)) = records.last_mut().and_then(|r| r.last_mut()) {
				*more += 1;
			}
		} else if let Some((k, v)) = t.split_once(':')
			&& k.starts_with(|c: char| c.is_ascii_uppercase())
			&& let Some(r) = records.last_mut()
		{
			r.push((k.to_owned(), v.trim().to_owned(), 0));
		}
	}
	records.retain(|r| r.iter().any(|(k, ..)| k == "Name"));
	if records.is_empty() {
		return None;
	}
	let cwd = ctx.cwd.as_deref();
	let kv = |r: &[(String, String, usize)]| {
		build::kv(
			r.iter()
				.map(|(k, v, more)| {
					let value = match k.as_str() {
						_ if *more > 0 => {
							vec![span(aiden_i18n::tr!("py_go.entries", more = *more), "muted")]
						},
						_ if v.is_empty() => vec![span("—", "muted")],
						"Location" | "Editable project location" => vec![build::path(v.clone(), cwd)],
						"Home-page" if v.contains("://") => vec![build::link(v.clone(), v.clone(), "")],
						"Version" => vec![span(v.clone(), "")],
						_ => vec![span(v.clone(), "")],
					};
					(vec![span(k.clone(), "")], value)
				})
				.collect(),
		)
	};
	if let [one] = records.as_slice() {
		return Some(kv(one));
	}
	let cards = records
		.iter()
		.map(|r| {
			let name = r
				.iter()
				.find(|(k, ..)| k == "Name")
				.map_or_default(|(_, v, _)| v.clone());
			build::card(vec![span(name, "strong")], vec![kv(r)])
		})
		.collect();
	Some(build::col(cards))
}

/// A package change an installer reported.
#[derive(Debug, PartialEq)]
enum Change {
	Added { name: String, version: String, from: Option<String> },
	Removed { name: String, version: String },
	Reinstalled { name: String, version: String },
	Already { name: String, version: String },
	Collecting(String),
}

/// What `pip install`, `uv pip install`, `uv add` and `uv sync` printed.
#[derive(Debug, Default)]
struct Install {
	changes:  Vec<Change>,
	/// uv's `Resolved 6 packages in 272ms`-style lines.
	stats:    Vec<String>,
	errors:   Vec<String>,
	warnings: Vec<String>,
}

/// pip's `name-version` (`Successfully installed six-1.16.0`).
fn dashed(s: &str) -> (String, String) {
	let (name, version) = s.rsplit_once('-').unwrap_or((s, ""));
	(name.to_owned(), version.to_owned())
}

/// uv's `name==version[ (from url)]`.
fn pinned(s: &str) -> (String, String, Option<String>) {
	let (spec, from) = match s.split_once(" (from ") {
		Some((spec, from)) => (spec, Some(from.trim_end_matches(')').to_owned())),
		None => (s, None),
	};
	let (name, version) = spec.split_once("==").unwrap_or((spec, ""));
	(name.to_owned(), version.to_owned(), from)
}

/// Package names compare case-insensitively with `-`, `_` and `.` alike.
fn same(a: &str, b: &str) -> bool {
	let norm = |s: &str| s.to_ascii_lowercase().replace(['_', '.'], "-");
	norm(a) == norm(b)
}

impl Install {
	/// Reads pip's and uv's install output.
	fn read(lines: &[&str]) -> Self {
		let mut out = Self::default();
		for &line in lines {
			let t = line.trim();
			if let Some(rest) = t.strip_prefix("+ ") {
				let (name, version, from) = pinned(rest);
				out.changes.push(Change::Added { name, version, from });
			} else if let Some(rest) = t.strip_prefix("- ") {
				let (name, version, _) = pinned(rest);
				out.changes.push(Change::Removed { name, version });
			} else if let Some(rest) = t.strip_prefix("~ ") {
				let (name, version, _) = pinned(rest);
				out.changes.push(Change::Reinstalled { name, version });
			} else if let Some(rest) = t.strip_prefix("Successfully installed ") {
				for (name, version) in rest.split_whitespace().map(dashed) {
					out.changes
						.push(Change::Added { name, version, from: None });
				}
			} else if let Some(rest) = t.strip_prefix("Successfully uninstalled ") {
				let (name, version) = dashed(rest);
				out.changes.push(Change::Removed { name, version });
			} else if let Some(rest) = t.strip_prefix("Requirement already satisfied: ") {
				let spec = rest.split(" in ").next().unwrap_or(rest);
				let name = spec
					.split(['=', '<', '>', '!', '~', '[', ' '])
					.next()
					.unwrap_or(spec);
				let version = rest
					.rsplit_once('(')
					.map_or_default(|(_, v)| v.trim_end_matches(')').to_owned());
				out.changes
					.push(Change::Already { name: name.to_owned(), version });
			} else if let Some(spec) = t.strip_prefix("Collecting ") {
				let name = spec
					.split(['=', '<', '>', '!', '~', '[', ' '])
					.next()
					.unwrap_or(spec);
				out.changes.push(Change::Collecting(name.to_owned()));
			} else if let Some(msg) = t
				.strip_prefix("ERROR: ")
				.or_else(|| t.strip_prefix("error: "))
			{
				out.errors.push(msg.to_owned());
			} else if let Some(msg) = t
				.strip_prefix("WARNING: ")
				.or_else(|| t.strip_prefix("warning: "))
			{
				out.warnings.push(msg.to_owned());
			} else if is_stat(t) {
				out.stats.push(t.to_owned());
			}
		}
		out
	}
}

/// uv's summary lines (`Resolved 6 packages in 272ms`, `Installed 1 package in
/// 3ms`).
fn is_stat(t: &str) -> bool {
	let mut w = t.split_whitespace();
	matches!(
		w.next(),
		Some(
			"Resolved"
				| "Prepared"
				| "Installed"
				| "Uninstalled"
				| "Audited"
				| "Checked"
				| "Downloaded"
				| "Updated"
				| "Built"
				| "Bytecode"
		)
	) && w.any(|w| w.starts_with("package"))
}

/// `py.pkg` installs: added / upgraded / removed packages with versions, errors
/// and uv's timing lines.
fn install(lines: &[OutputLine], status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let out = Install::read(&texts(lines));
	let mut items: Vec<Item> = Vec::new();
	let message = |text: &String, tone| Item {
		label: vec![span(text.clone(), "")],
		tone: Some(tone),
		..Item::default()
	};
	items.extend(out.errors.iter().map(|e| message(e, "error")));
	items.extend(out.warnings.iter().map(|w| message(w, "warning")));
	let settled = |name: &str| {
		out.changes.iter().any(|c| match c {
			Change::Added { name: n, .. } | Change::Already { name: n, .. } => same(n, name),
			_ => false,
		})
	};
	for c in &out.changes {
		let item = match c {
			Change::Added { name, version, from } => {
				let old = out.changes.iter().find_map(|c| match c {
					Change::Removed { name: n, version } if same(n, name) => Some(version),
					_ => None,
				});
				let (value, tone) = match old {
					Some(old) => (
						vec![
							span(old.clone(), "del"),
							span(" → ", "muted"),
							span(version.clone(), "ins"),
						],
						"info",
					),
					None => (vec![span(version.clone(), "ins")], "success"),
				};
				Item {
					label: vec![span(name.clone(), "strong")],
					detail: from.iter().map(|f| span(f.clone(), "muted")).collect(),
					value,
					tone: Some(tone),
					..Item::default()
				}
			},
			Change::Removed { name, version } if !settled(name) => Item {
				label: vec![span(name.clone(), "strong")],
				value: vec![span(version.clone(), "del")],
				tone: Some("error"),
				..Item::default()
			},
			Change::Reinstalled { name, version } => Item {
				label: vec![span(name.clone(), "strong")],
				detail: vec![span(aiden_i18n::tr!("py_go.reinstalled"), "muted")],
				value: vec![span(version.clone(), "")],
				tone: Some("info"),
				..Item::default()
			},
			Change::Already { name, version } => Item {
				label: vec![span(name.clone(), "")],
				detail: vec![span(aiden_i18n::tr!("py_go.already_satisfied"), "muted")],
				value: vec![span(version.clone(), "muted")],
				tone: Some("muted"),
				..Item::default()
			},
			Change::Collecting(name) if status.is_none() && !settled(name) => Item {
				label: vec![span(name.clone(), "")],
				detail: vec![span(aiden_i18n::tr!("py_go.collecting"), "muted")],
				tone: Some("pending"),
				..Item::default()
			},
			_ => continue,
		};
		items.push(item);
	}
	if items.is_empty() && out.stats.is_empty() {
		return None;
	}
	let mut c = Vec::new();
	if !out.stats.is_empty() {
		c.push(build::text(vec![span(out.stats.join(" · "), "muted")]));
	}
	if !items.is_empty() {
		let len = items.len();
		items.truncate(MAX_ROWS);
		c.push(with_overflow(build::list(items), len));
	}
	Some(build::col(c))
}

/// `uv tree`: the dependency tree, names strong and versions/markers muted.
fn uv_tree(lines: &[OutputLine], _status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let mut stats = Vec::new();
	let mut forest = parse::Forest::default();
	for t in texts(lines) {
		if is_stat(t) || t.starts_with("warning:") {
			stats.push(t);
			continue;
		}
		let Some(branch) = parse::branch(t) else {
			continue;
		};
		let label = branch.label();
		let (name, rest) = label.split_once(' ').unwrap_or((label, ""));
		let mut spans = vec![span(name, "strong")];
		if !rest.is_empty() {
			spans.push(span(format!(" {rest}"), "muted"));
		}
		forest.push(&branch, |depth| TreeNode {
			label: spans,
			open: depth < 2,
			..TreeNode::default()
		});
	}
	if forest.is_empty() {
		return None;
	}
	let mut c = Vec::new();
	if !stats.is_empty() {
		c.push(build::text(vec![span(stats.join(" · "), "muted")]));
	}
	c.push(build::tree(forest.finish()));
	Some(build::col(c))
}

/// A lint rule code (`E401`, `F401`, `PLR0913`).
fn is_code(s: &str) -> bool {
	let digits = s.trim_start_matches(|c: char| c.is_ascii_uppercase());
	digits.len() < s.len() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Severity of a lint code: pycodestyle warnings (`W…`) warn, everything else
/// is an error.
fn code_severity(code: &str) -> Severity {
	if code.starts_with('W') {
		Severity::Warning
	} else {
		Severity::Error
	}
}

/// A leading `error:` / `warning:` / `note:` / `information:` word.
fn severity(s: &str) -> Option<(Severity, &str)> {
	let (word, rest) = s.split_once(':')?;
	let sev = match word {
		"error" => Severity::Error,
		"warning" => Severity::Warning,
		"note" | "information" | "info" => Severity::Note,
		"help" => Severity::Help,
		_ => return None,
	};
	Some((sev, rest.trim_start()))
}

/// A trailing `(reportRule)` of pyright: the text before it and the rule.
fn pyright_rule(s: &str) -> Option<(&str, &str)> {
	let (text, rule) = s.strip_suffix(')')?.rsplit_once(" (")?;
	rule.starts_with("report").then_some((text, rule))
}

/// Severity, code and message of a diagnostic's text after its location, or of
/// a ruff header line.
fn parts(s: &str) -> (Severity, Option<String>, String) {
	let s = s.trim();
	if let Some((sev, rest)) = severity(s) {
		if let Some((msg, code)) = rest.strip_suffix(']').and_then(|r| r.rsplit_once("  [")) {
			return (sev, Some(code.to_owned()), msg.to_owned());
		}
		if let Some((msg, rule)) = pyright_rule(rest) {
			return (sev, Some(rule.to_owned()), msg.to_owned());
		}
		return (sev, None, rest.to_owned());
	}
	let (first, rest) = s.split_once(' ').unwrap_or((s, ""));
	if is_code(first) {
		let rest = rest.strip_prefix("[*] ").unwrap_or(rest);
		return (code_severity(first), Some(first.to_owned()), rest.to_owned());
	}
	if let Some(word) = first.strip_suffix(':')
		&& word.contains('-')
		&& word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
	{
		return (Severity::Error, Some(word.to_owned()), rest.to_owned());
	}
	(Severity::Error, None, s.to_owned())
}

/// The text after `path:line[:col]` in `s` (a `: ` or pyright's ` - ` separator
/// dropped).
fn after_location<'a>(s: &'a str, path: &str) -> &'a str {
	let mut rest = &s[path.len()..];
	for _ in 0..2 {
		match rest.strip_prefix(':') {
			Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => {
				rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
			},
			_ => break,
		}
	}
	rest
		.strip_prefix(" - ")
		.or_else(|| rest.strip_prefix(':'))
		.unwrap_or(rest)
		.trim_start()
}

/// Diagnostics of linters and compilers that print `path:line[:col]: …` lines
/// (flake8, mypy, pyright, ruff concise, go build/vet) or ruff's `CODE message`
/// / ` --> path:line:col` / `N | source` blocks, and the tool's own summary
/// line with its tone.
fn diagnostics(lines: &[&str]) -> (Vec<Diag>, Option<(String, &'static str)>) {
	let mut diags: Vec<Diag> = Vec::new();
	let mut summary = None;
	let mut pending: Option<&str> = None;
	let mut snippet = false;
	for &line in lines {
		let t = line.trim_start();
		let indented = t.len() < line.len();
		if let Some(at) = t.strip_prefix("--> ") {
			if let Some((path, l, col)) = parse::location(at.trim()) {
				let (severity, code, message) = parts(pending.take().unwrap_or(""));
				diags.push(Diag {
					severity,
					code,
					message,
					path: Some(path.to_owned()),
					line: Some(l),
					col,
					..Diag::default()
				});
				snippet = true;
			}
			continue;
		}
		if snippet {
			if t.starts_with('|') || t == "..." {
				continue;
			}
			if let Some((n, code)) = t.split_once(" |")
				&& let Ok(n) = n.trim().parse::<u32>()
			{
				let code = code.strip_prefix(' ').unwrap_or(code);
				if let Some(d) = diags.last_mut() {
					match &mut d.snippet {
						Some((_, text)) => {
							text.push('\n');
							text.push_str(code);
						},
						None => d.snippet = Some((n, code.to_owned())),
					}
				}
				continue;
			}
			if let Some(note) = t
				.strip_prefix("= ")
				.unwrap_or(t)
				.strip_prefix("help: ")
				.or_else(|| t.strip_prefix("note: "))
			{
				if let Some(d) = diags.last_mut() {
					d.notes.push(note.to_owned());
				}
				continue;
			}
			if !t.is_empty() {
				snippet = false;
			}
		}
		let t = t.strip_prefix("vet: ").unwrap_or(t);
		if let Some((path, l, col)) = parse::location(t) {
			let (severity, code, message) = parts(after_location(t, path));
			if severity == Severity::Note
				&& let Some(d) = diags.last_mut()
				&& d.path.as_deref() == Some(path)
				&& d.line == Some(l)
			{
				d.notes.push(message);
				continue;
			}
			diags.push(Diag {
				severity,
				code,
				message,
				path: Some(path.to_owned()),
				line: Some(l),
				col,
				..Diag::default()
			});
			continue;
		}
		if t.is_empty() {
			continue;
		}
		if let Some(s) = summary_line(t) {
			summary = Some(s);
			continue;
		}
		if indented && let Some(d) = diags.last_mut() {
			match pyright_rule(t) {
				Some((text, rule)) if d.code.is_none() => {
					d.code = Some(rule.to_owned());
					d.notes.push(text.to_owned());
				},
				_ => d.notes.push(t.to_owned()),
			}
			continue;
		}
		pending = Some(t);
	}
	(diags, summary)
}

/// A linter's closing line (`Found 2 errors in 1 file`, `All checks passed!`,
/// `0 errors, 1 warning, …`).
fn summary_line(t: &str) -> Option<(String, &'static str)> {
	let tone = if t.starts_with("Found ") && t.contains(" error") {
		"error"
	} else if t == "All checks passed!" || t.starts_with("Success: ") {
		"success"
	} else {
		let mut w = t.split_whitespace();
		let errors: u32 = w.next()?.parse().ok()?;
		if !w.next()?.starts_with("error") {
			return None;
		}
		let warnings: u32 = w.next().and_then(|n| n.parse().ok()).unwrap_or(0);
		match (errors, warnings) {
			(0, 0) => "success",
			(0, _) => "warning",
			_ => "error",
		}
	};
	Some((t.to_owned(), tone))
}

/// Diagnostic cards grouped into a section per file, under the tool's summary
/// (or a computed count).
fn diag_view(
	diags: &[Diag],
	summary: Option<(String, &'static str)>,
	cwd: Option<&Path>,
) -> Option<Node> {
	if diags.is_empty() && summary.is_none() {
		return None;
	}
	let errors = diags
		.iter()
		.filter(|d| d.severity == Severity::Error)
		.count();
	let warnings = diags
		.iter()
		.filter(|d| d.severity == Severity::Warning)
		.count();
	let mut groups: Vec<(Option<&str>, Vec<&Diag>)> = Vec::new();
	for d in diags.iter().take(MAX_ROWS) {
		let path = d.path.as_deref();
		match groups.iter_mut().find(|(p, _)| *p == path) {
			Some((_, ds)) => ds.push(d),
			None => groups.push((path, vec![d])),
		}
	}
	let (text, tone) = summary.unwrap_or_else(|| {
		let files = groups.iter().filter(|(p, _)| p.is_some()).count();
		let text = format!(
			"{}, {} in {}",
			aiden_i18n::tr!("counts.errors", count = errors),
			aiden_i18n::tr!("counts.warnings", count = warnings),
			aiden_i18n::tr!("counts.files", count = files)
		);
		let tone = if errors > 0 {
			"error"
		} else if warnings > 0 {
			"warning"
		} else {
			"success"
		};
		(text, tone)
	});
	let mut c = vec![build::text(vec![span(text, tone)])];
	for (path, ds) in groups {
		let card = |d: &Diag| {
			if path.is_some() {
				build::file_diagnostic(d, cwd)
			} else {
				build::diagnostic(d, cwd)
			}
		};
		let cards = ds.iter().copied().map(card).collect();
		match path {
			Some(p) => c.push(build::section(
				vec![build::path(p, cwd), span(format!("  {}", ds.len()), "muted")],
				cards,
			)),
			None => c.extend(cards),
		}
	}
	if diags.len() > MAX_ROWS {
		c.push(build::overflow(diags.len() - MAX_ROWS));
	}
	Some(build::col(c))
}

/// `py.lint`: ruff, mypy, pyright and flake8 diagnostics grouped by file.
fn lint(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let (diags, summary) = diagnostics(&texts(lines));
	diag_view(&diags, summary, ctx.cwd.as_deref())
}

/// `go.build`: go build/vet/install/mod tidy diagnostics grouped by file.
fn go_build(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let text = texts(lines);
	let body: Vec<&str> = text.into_iter().filter(|t| !t.starts_with("# ")).collect();
	let (diags, _) = diagnostics(&body);
	diag_view(&diags, None, ctx.cwd.as_deref())
}

/// How a package's tests ended.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PkgStatus {
	Ok,
	Fail,
	NoTests,
}

/// A `ok  pkg  0.01s` / `FAIL  pkg  [build failed]` / `?  pkg  [no test files]`
/// line.
#[derive(Debug, PartialEq)]
struct Pkg {
	status: PkgStatus,
	name:   String,
	/// Time, `(cached)`, `[build failed]`, coverage: what follows the package.
	detail: String,
}

/// Reads a package result line.
fn package(t: &str) -> Option<Pkg> {
	let mut w = t.split_whitespace();
	let status = match w.next()? {
		"ok" => PkgStatus::Ok,
		"FAIL" => PkgStatus::Fail,
		"?" => PkgStatus::NoTests,
		_ => return None,
	};
	let name = w.next()?;
	if name.starts_with(['[', '(']) || name.ends_with(':') {
		return None;
	}
	Some(Pkg { status, name: name.to_owned(), detail: w.collect::<Vec<_>>().join(" ") })
}

/// A `--- PASS: TestX (0.00s)` result: outcome word and test name.
fn result(t: &str) -> Option<(&str, &str)> {
	let rest = t.strip_prefix("--- ")?;
	let (outcome, rest) = rest.split_once(": ")?;
	let name = rest.split_whitespace().next()?;
	["PASS", "FAIL", "SKIP"]
		.contains(&outcome)
		.then_some((outcome, name))
}

/// A failed top-level test and the output it logged.
#[derive(Debug, Default)]
struct GoFailure {
	name:  String,
	pkg:   Option<String>,
	lines: Vec<String>,
}

/// What `go test` printed.
#[derive(Debug, Default)]
struct GoTest {
	pkgs:     Vec<Pkg>,
	failures: Vec<GoFailure>,
	/// `-v` output (`=== RUN`) seen: test counts come from result lines, else
	/// from packages.
	verbose:  bool,
	tests:    Totals,
	/// Compiler output under `# pkg` headers.
	build:    Vec<String>,
}

impl GoTest {
	/// Reads `go test` output with or without `-v`.
	fn read(lines: &[&str]) -> Self {
		let mut g = Self::default();
		let mut output: Vec<(String, Vec<String>)> = Vec::new();
		let mut failed: Vec<String> = Vec::new();
		let mut current: Option<String> = None;
		let mut building = false;
		for &t in lines {
			if let Some(rest) = t.strip_prefix("=== ") {
				g.verbose = true;
				building = false;
				current = rest
					.split_whitespace()
					.nth(1)
					.map(|n| n.split('/').next().unwrap_or(n).to_owned());
				continue;
			}
			let trimmed = t.trim_start();
			if let Some((outcome, name)) = result(trimmed) {
				match outcome {
					"PASS" => g.tests.passed += 1,
					"FAIL" => g.tests.failed += 1,
					_ => g.tests.skipped += 1,
				}
				if trimmed.len() == t.len() {
					current = Some(name.to_owned());
					if outcome == "FAIL" {
						failed.push(name.to_owned());
					}
				} else if let Some(cur) = &current {
					log(&mut output, cur, t);
				}
				continue;
			}
			if let Some(pkg) = package(t) {
				for name in std::mem::take(&mut failed) {
					g.failures.push(GoFailure {
						lines: take(&mut output, &name),
						pkg: Some(pkg.name.clone()),
						name,
					});
				}
				output.clear();
				current = None;
				building = false;
				g.pkgs.push(pkg);
				continue;
			}
			if t == "FAIL" || t == "PASS" {
				continue;
			}
			if t.starts_with("# ") {
				building = true;
				continue;
			}
			if building {
				g.build.push(t.to_owned());
			} else if let Some(cur) = &current {
				log(&mut output, cur, t);
			}
		}
		for name in failed {
			g.failures
				.push(GoFailure { lines: take(&mut output, &name), pkg: None, name });
		}
		g
	}

	/// Totals: tests under `-v`, packages otherwise.
	fn counts(&self) -> Totals {
		if self.verbose {
			return self.tests.clone();
		}
		let n = |s| self.pkgs.iter().filter(|p| p.status == s).count() as u32;
		Totals {
			passed:  n(PkgStatus::Ok),
			failed:  n(PkgStatus::Fail),
			skipped: n(PkgStatus::NoTests),
			took:    None,
		}
	}
}

/// Appends `line` to the output of test `name`.
fn log(output: &mut Vec<(String, Vec<String>)>, name: &str, line: &str) {
	match output.iter_mut().find(|(n, _)| n == name) {
		Some((_, lines)) => lines.push(line.to_owned()),
		None => output.push((name.to_owned(), vec![line.to_owned()])),
	}
}

/// Removes and returns the output of test `name`.
fn take(output: &mut Vec<(String, Vec<String>)>, name: &str) -> Vec<String> {
	output
		.iter()
		.position(|(n, _)| n == name)
		.map_or_default(|i| output.remove(i).1)
}

/// Lines with their common leading indentation removed.
fn dedent(lines: &[String]) -> String {
	let indent = lines
		.iter()
		.filter(|l| !l.trim().is_empty())
		.map(|l| l.len() - l.trim_start().len())
		.min()
		.unwrap_or(0);
	lines
		.iter()
		.map(|l| l.get(indent..).unwrap_or(""))
		.collect::<Vec<_>>()
		.join("\n")
}

/// `go.test`: summary meter, a card per failed test with its log, build
/// diagnostics, and per-package rows.
fn go_test(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let g = GoTest::read(&texts(lines));
	if g.pkgs.is_empty() && g.failures.is_empty() && !g.verbose && g.build.is_empty() {
		return None;
	}
	let cwd = ctx.cwd.as_deref();
	let t = g.counts();
	let mut c = vec![build::test_summary(t.passed, t.failed, t.skipped, None)];
	for f in &g.failures {
		let mut head = vec![span(f.name.clone(), "strong")];
		if let Some(pkg) = &f.pkg {
			head.push(span(format!("  {pkg}"), "muted"));
		}
		let body = if f.lines.is_empty() {
			Vec::new()
		} else {
			vec![build::code(dedent(&f.lines), None, None)]
		};
		c.push(build::card(head, body).tone("error"));
	}
	let build_lines: Vec<&str> = g.build.iter().map(String::as_str).collect();
	let (diags, _) = diagnostics(&build_lines);
	if !diags.is_empty()
		&& let Some(node) = diag_view(&diags, None, cwd)
	{
		c.push(node);
	}
	if !g.pkgs.is_empty() {
		let cols = vec![
			Col::new("status", aiden_i18n::tr!("py_go.status")),
			Col { grow: 1.0, ..Col::new("package", aiden_i18n::tr!("py_go.package")) },
			Col { align: Align::End, ..Col::new("time", aiden_i18n::tr!("py_go.time")) },
		];
		let rows = g
			.pkgs
			.iter()
			.take(MAX_ROWS)
			.map(|p| {
				let (label, style) = match p.status {
					PkgStatus::Ok => ("ok", "success"),
					PkgStatus::Fail => ("FAIL", "error"),
					PkgStatus::NoTests => ("no tests", "muted"),
				};
				let detail_style = match p.detail.as_str() {
					d if d.starts_with("[build") || d.starts_with("[setup") => "error",
					d if d.starts_with('[') || d.starts_with('(') => "muted",
					_ => "num",
				};
				vec![
					vec![span(label, style)],
					vec![span(
						p.name.clone(),
						if p.status == PkgStatus::NoTests {
							"muted"
						} else {
							""
						},
					)],
					vec![span(p.detail.clone(), detail_style)],
				]
			})
			.collect();
		c.push(with_overflow(build::table(cols, rows), g.pkgs.len()));
	}
	Some(build::col(c))
}

#[cfg(test)]
mod tests {
	use aiden_term::Invocation;

	use super::*;
	use crate::testing::{find, view};

	/// The lens id this family opens for `line`, bypassing the other families.
	fn id(line: &str) -> Option<String> {
		let run = Invocation { line, typed: line, cwd: Some(Path::new("/tmp")) };
		open(&Command::parse(&run)?).map(|l| l.id().to_owned())
	}

	/// The final view of `line` over `fixture`.
	fn run(line: &str, fixture: &str, status: i32) -> Node {
		let invocation = Invocation { line, typed: line, cwd: Some(Path::new("/tmp")) };
		let cmd = Command::parse(&invocation).expect("simple command");
		view(open(&cmd).expect("recognized"), fixture, status).expect("a view")
	}

	/// Plain lines of a fixture.
	fn lines(fixture: &str) -> Vec<&str> {
		fixture.lines().collect()
	}

	/// Text of every span in `node`, concatenated.
	fn spans_text(node: &Node) -> String {
		match node {
			serde_json::Value::Object(o) => {
				let own = o.get("t").and_then(|t| t.as_str()).unwrap_or("").to_owned();
				o.values()
					.filter(|v| v.is_array() || v.is_object())
					.fold(own, |acc, v| acc + &spans_text(v))
			},
			serde_json::Value::Array(a) => a.iter().map(spans_text).collect(),
			_ => String::new(),
		}
	}

	#[test]
	fn recognizes_commands_and_declines_non_runs() {
		assert_eq!(id("pytest -q tests").as_deref(), Some("py.test"));
		assert_eq!(id("python3 -m pytest -x").as_deref(), Some("py.test"));
		assert_eq!(id("python3.12 -u -m pytest").as_deref(), Some("py.test"));
		assert_eq!(id("pytest --version").as_deref(), None);
		assert_eq!(id("python -m pytest --collect-only").as_deref(), None);
		assert_eq!(id("python script.py -m pytest").as_deref(), None);
		assert_eq!(id("pip list").as_deref(), Some("py.pkg"));
		assert_eq!(id("pip3 list --format=json").as_deref(), None);
		assert_eq!(id("python -m pip install requests").as_deref(), Some("py.pkg"));
		assert_eq!(id("pip --version").as_deref(), None);
		assert_eq!(id("uv pip list").as_deref(), Some("py.pkg"));
		assert_eq!(id("uv --directory app tree").as_deref(), Some("py.pkg"));
		assert_eq!(id("uv run pytest").as_deref(), None);
		assert_eq!(id("ruff check src").as_deref(), Some("py.lint"));
		assert_eq!(id("ruff format").as_deref(), None);
		assert_eq!(id("mypy app.py").as_deref(), Some("py.lint"));
		assert_eq!(id("go test ./...").as_deref(), Some("go.test"));
		assert_eq!(id("go test -json ./...").as_deref(), None);
		assert_eq!(id("go -C svc build ./...").as_deref(), Some("go.build"));
		assert_eq!(id("go mod tidy").as_deref(), Some("go.build"));
		assert_eq!(id("go mod download").as_deref(), None);
		assert_eq!(id("go run .").as_deref(), None);
	}

	#[test]
	fn pytest_reads_failures_summary_and_files() {
		let p = Pytest::read(&lines(include_str!("../tests/fixtures/py_go/pytest_failures.txt")));
		assert_eq!(
			p.totals,
			Some(Totals { passed: 3, failed: 3, skipped: 1, took: Some("0.02s".into()) })
		);
		assert_eq!(p.collected, Some(7));
		assert_eq!(p.rootdir.as_deref(), Some("/private/tmp/pyg/py"));
		assert_eq!(p.files, vec![
			FileRow { path: "tests/test_calc.py".into(), passed: 1, failed: 2, skipped: 1 },
			FileRow { path: "tests/test_more.py".into(), passed: 2, failed: 1, skipped: 0 },
		]);
		let names: Vec<&str> = p.failures.iter().map(|f| f.name.as_str()).collect();
		assert_eq!(names, ["test_add_wrong", "test_div", "test_c"]);
		let (name, path, msg) = &p.reasons[1];
		assert_eq!(
			(name.as_str(), path.as_str(), msg.as_str()),
			("test_div", "tests/test_calc.py", "ZeroDivisionError: division by zero")
		);
	}

	#[test]
	fn pytest_failure_cards_mark_e_lines_and_link_the_location() {
		let v = run("pytest", include_str!("../tests/fixtures/py_go/pytest_failures.txt"), 1);
		let cards = find(&v, "card");
		assert_eq!(cards.len(), 3);
		let head = spans_text(&cards[0]["p"]["head"]);
		assert!(
			head.contains("test_add_wrong")
				&& head.contains("tests/test_calc.py")
				&& head.contains(":11")
		);
		let code = find(cards[0], "code")[0]["p"].clone();
		let text = code["text"].as_str().unwrap();
		let lines: Vec<&str> = text.lines().collect();
		assert_eq!(lines.first(), Some(&"    def test_add_wrong():"));
		assert_eq!(lines.last(), Some(&"tests/test_calc.py:11: AssertionError"));
		let marked: Vec<&str> = code["marks"]
			.as_array()
			.unwrap()
			.iter()
			.map(|m| lines[m["line"].as_u64().unwrap() as usize - 1])
			.collect();
		assert_eq!(marked, ["E       assert 4 == 5"]);
		assert_eq!(
			find(cards[2], "code")[0]["p"]["marks"]
				.as_array()
				.unwrap()
				.len(),
			4
		);
		let table = find(&v, "table");
		assert_eq!(table[0]["p"]["rows"].as_array().unwrap().len(), 2);
	}

	#[test]
	fn pytest_verbose_quiet_and_color_agree_on_counts() {
		let verbose =
			Pytest::read(&lines(include_str!("../tests/fixtures/py_go/pytest_verbose.txt")));
		assert_eq!(verbose.files[0], FileRow {
			path:    "tests/test_calc.py".into(),
			passed:  1,
			failed:  2,
			skipped: 1,
		});
		assert_eq!(verbose.failures.len(), 3);
		let quiet = Pytest::read(&lines(include_str!("../tests/fixtures/py_go/pytest_quiet.txt")));
		let (q, v) = (quiet.counts(), verbose.counts());
		assert_eq!((q.passed, q.failed, q.skipped), (v.passed, v.failed, v.skipped));
		assert_eq!(quiet.files, vec![FileRow {
			path:    String::new(),
			passed:  3,
			failed:  3,
			skipped: 1,
		}]);
		let v = run("pytest -q", include_str!("../tests/fixtures/py_go/pytest_quiet.txt"), 1);
		assert!(find(&v, "table").is_empty());
		let v = run("pytest -x", include_str!("../tests/fixtures/py_go/pytest_color.txt"), 1);
		assert!(spans_text(&v).contains("stopping after 1 failures"));
		assert_eq!(find(&v, "card").len(), 1);
	}

	#[test]
	fn pytest_collection_error_is_a_failure_card() {
		let p = Pytest::read(&lines(include_str!("../tests/fixtures/py_go/pytest_error.txt")));
		assert_eq!(p.totals.as_ref().map(|t| t.failed), Some(1));
		assert_eq!(p.failures[0].name, "ERROR collecting test_err.py");
		assert_eq!(p.notes, ["Interrupted: 1 error during collection"]);
		let passed = Pytest::read(&lines(include_str!("../tests/fixtures/py_go/pytest_pass.txt")));
		assert_eq!(passed.counts().passed, 2);
		assert!(passed.failures.is_empty());
	}

	#[test]
	fn pytest_totals_parse_every_outcome_and_reject_prose() {
		let t = totals(
			"1 failed, 2 passed, 1 xfailed, 1 xpassed, 3 errors, 2 warnings in 62.10s (0:01:02)",
		)
		.unwrap();
		assert_eq!(t, Totals { passed: 3, failed: 4, skipped: 1, took: Some("62.10s".into()) });
		assert_eq!(totals("no tests ran in 0.01s").map(|t| t.passed), Some(0));
		assert_eq!(totals("the test in question"), None);
		assert_eq!(totals("3 widgets in 0.1s"), None);
	}

	#[test]
	fn pytest_without_markers_unwraps() {
		let v = view(
			open(&Command::parse(&Invocation { line: "pytest", typed: "pytest", cwd: None }).unwrap())
				.unwrap(),
			"usage: pytest [options]\npytest: error: unrecognized arguments: --bogus\n",
			4,
		);
		assert!(v.is_none());
	}

	#[test]
	fn pip_list_skips_rule_and_notice_lines() {
		let v = run("pip list", include_str!("../tests/fixtures/py_go/pip_list.txt"), 0);
		let rows = find(&v, "table")[0]["p"]["rows"]
			.as_array()
			.unwrap()
			.clone();
		assert_eq!(rows.len(), 3);
		assert!(!spans_text(&serde_json::Value::Array(rows)).contains("---"));
		let v = run("uv pip list", include_str!("../tests/fixtures/py_go/uv_pip_list.txt"), 0);
		assert_eq!(find(&v, "table")[0]["p"]["rows"].as_array().unwrap().len(), 3);
		let v = run("pip list -v", include_str!("../tests/fixtures/py_go/pip_list_v.txt"), 0);
		assert_eq!(find(&v, "table")[0]["p"]["cols"].as_array().unwrap().len(), 4);
		let notice = "Package Version\n------- -------\nsix     1.16.0\n\n[notice] A new release of \
		              pip is available\n";
		let v = run("pip list", notice, 0);
		assert_eq!(find(&v, "table")[0]["p"]["rows"].as_array().unwrap().len(), 1);
	}

	#[test]
	fn pip_freeze_and_show() {
		let v = run("pip freeze", include_str!("../tests/fixtures/py_go/pip_freeze.txt"), 0);
		assert_eq!(find(&v, "table")[0]["p"]["rows"].as_array().unwrap().len(), 2);
		let v =
			run("pip freeze", "-e git+https://x/y.git@abc#egg=y\nz @ file:///src/z\n# comment\n", 0);
		assert!(spans_text(&v).contains("editable"));
		assert_eq!(find(&v, "table")[0]["p"]["rows"].as_array().unwrap().len(), 2);
		let v = run("pip show six", include_str!("../tests/fixtures/py_go/pip_show.txt"), 0);
		let items = find(&v, "kv")[0]["p"]["items"].as_array().unwrap().clone();
		assert_eq!(items.len(), 10);
		assert!(find(&v, "card").is_empty());
		let two = format!(
			"{}---\n{}",
			include_str!("../tests/fixtures/py_go/pip_show.txt"),
			"Name: idna\nVersion: 3.20\n"
		);
		assert_eq!(find(&run("pip show six idna", &two, 0), "card").len(), 2);
		assert!(
			view(
				open(
					&Command::parse(&Invocation {
						line:  "pip show x",
						typed: "pip show x",
						cwd:   None,
					})
					.unwrap()
				)
				.unwrap(),
				"WARNING: Package(s) not found: x\n",
				1,
			)
			.is_none()
		);
	}

	#[test]
	fn installs_list_added_upgraded_and_already_satisfied() {
		let out = Install::read(&lines(include_str!("../tests/fixtures/py_go/pip_install.txt")));
		assert!(out.changes.contains(&Change::Added {
			name:    "six".into(),
			version: "1.16.0".into(),
			from:    None,
		}));
		let v =
			run("pip install six idna", include_str!("../tests/fixtures/py_go/pip_install.txt"), 0);
		let items = find(&v, "item");
		assert_eq!(items.len(), 2);
		assert!(items.iter().all(|i| i["p"]["tone"] == "success"));
		let v = run(
			"uv pip install six==1.17.0",
			include_str!("../tests/fixtures/py_go/uv_pip_install.txt"),
			0,
		);
		let items = find(&v, "item");
		assert_eq!(items.len(), 1, "a removed + added pair is one upgrade");
		assert_eq!(items[0]["p"]["tone"], "info");
		assert!(spans_text(items[0]).contains("1.16.0 → 1.17.0"));
		assert!(spans_text(&v).contains("Resolved 1 package in 160ms"));
		let v = run("uv add requests", include_str!("../tests/fixtures/py_go/uv_add.txt"), 0);
		let items = find(&v, "item");
		assert_eq!(items.len(), 6);
		assert!(spans_text(items[3]).contains("file:///private/tmp/pyg/proj"));
		let v =
			run("pip install six", include_str!("../tests/fixtures/py_go/pip_install_already.txt"), 0);
		assert_eq!(find(&v, "item")[0]["p"]["tone"], "muted");
		assert!(
			view(
				open(
					&Command::parse(&Invocation { line: "uv sync", typed: "uv sync", cwd: None })
						.unwrap()
				)
				.unwrap(),
				"",
				0,
			)
			.is_none()
		);
	}

	#[test]
	fn uv_tree_nests_by_indent() {
		let v = run("uv tree", include_str!("../tests/fixtures/py_go/uv_tree.txt"), 0);
		let nodes = find(&v, "tree")[0]["p"]["nodes"]
			.as_array()
			.unwrap()
			.clone();
		assert_eq!(nodes.len(), 1);
		let requests = &nodes[0]["children"][0];
		assert!(spans_text(&requests["label"]).starts_with("requests"));
		assert_eq!(requests["children"].as_array().unwrap().len(), 4);
		assert_eq!(requests["open"], true, "the root and its dependencies are open");
		assert!(spans_text(&v).contains("Resolved 6 packages"));
	}

	#[test]
	fn ruff_full_and_concise_formats_agree() {
		let (full, sum) = diagnostics(&lines(include_str!("../tests/fixtures/py_go/ruff.txt")));
		let (concise, _) =
			diagnostics(&lines(include_str!("../tests/fixtures/py_go/ruff_concise.txt")));
		assert_eq!(sum, Some(("Found 4 errors.".into(), "error")));
		assert_eq!(full.len(), 4);
		for (a, b) in full.iter().zip(&concise) {
			assert_eq!(
				(&a.code, &a.message, &a.path, a.line, a.col),
				(&b.code, &b.message, &b.path, b.line, b.col)
			);
		}
		assert_eq!(full[1].code.as_deref(), Some("F401"));
		assert_eq!(full[1].message, "`os` imported but unused");
		assert_eq!(full[1].col, Some(8));
		assert_eq!(
			full[0].snippet,
			Some((1, "import os, sys\ndef f(x: int) -> str:\n    return x + 1".into()))
		);
		assert_eq!(full[0].notes, ["Split imports"]);
		assert!(full[3].notes.is_empty());
	}

	#[test]
	fn mypy_summary_codes_and_notes() {
		let (diags, sum) = diagnostics(&lines(include_str!("../tests/fixtures/py_go/mypy.txt")));
		assert_eq!(sum, Some(("Found 2 errors in 1 file (checked 1 source file)".into(), "error")));
		assert_eq!(diags.len(), 3);
		assert_eq!(diags[0].code.as_deref(), Some("return-value"));
		assert_eq!(
			diags[0].message,
			"Incompatible return value type (got \"int\", expected \"str\")"
		);
		assert_eq!((diags[0].line, diags[0].col), (Some(3), None));
		assert_eq!(diags[2].severity, Severity::Note);
		let (diags, _) = diagnostics(&["a.py:3: error: Bad  [x]", "a.py:3: note: See docs"]);
		assert_eq!(diags.len(), 1);
		assert_eq!(diags[0].notes, ["See docs"]);
		let v = run("mypy app.py", include_str!("../tests/fixtures/py_go/mypy.txt"), 1);
		assert!(spans_text(&v).starts_with("Found 2 errors in 1 file"));
		assert_eq!(find(&v, "section").len(), 1);
		let ok = run("mypy app.py", "Success: no issues found in 1 source file\n", 0);
		assert_eq!(ok["c"][0]["p"]["spans"][0]["s"], "success");
	}

	#[test]
	fn pyright_rules_from_continuations() {
		let (diags, sum) = diagnostics(&lines(include_str!("../tests/fixtures/py_go/pyright.txt")));
		assert_eq!(sum, Some(("2 errors, 0 warnings, 0 informations".into(), "error")));
		assert_eq!(diags.len(), 2);
		assert_eq!(diags[0].code.as_deref(), Some("reportReturnType"));
		assert_eq!(diags[0].message, "Type \"int\" is not assignable to return type \"str\"");
		assert_eq!(diags[0].notes, ["\"int\" is not assignable to \"str\""]);
		assert_eq!((diags[1].line, diags[1].col), (Some(5), Some(10)));
		assert_eq!(
			summary_line("0 errors, 2 warnings, 0 informations").map(|s| s.1),
			Some("warning")
		);
	}

	#[test]
	fn flake8_groups_by_file_with_warning_codes() {
		let (diags, _) = diagnostics(&lines(include_str!("../tests/fixtures/py_go/flake8.txt")));
		assert_eq!(diags.len(), 6);
		assert_eq!(diags[2].code.as_deref(), Some("E401"));
		let (w, _) = diagnostics(&[
			"b.py:1:80: W291 trailing whitespace",
			"a.py:2:1: E302 expected 2 blank lines",
		]);
		assert_eq!(w[0].severity, Severity::Warning);
		let v = run(
			"flake8",
			"b.py:1:80: W291 trailing whitespace\na.py:2:1: E302 expected\na.py:3:1: E302 expected\n",
			1,
		);
		let sections = find(&v, "section");
		assert_eq!(sections.len(), 2);
		assert_eq!(find(sections[1], "card").len(), 2);
		assert_eq!(spans_text(&v["c"][0]), "2 errors, 1 warning in 2 files");
	}

	#[test]
	fn go_test_mixed_packages_and_failures() {
		let g = GoTest::read(&lines(include_str!("../tests/fixtures/py_go/go_test.txt")));
		let status: Vec<(PkgStatus, &str)> =
			g.pkgs.iter().map(|p| (p.status, p.name.as_str())).collect();
		assert_eq!(status, [
			(PkgStatus::Fail, "example.com/demo/calc"),
			(PkgStatus::NoTests, "example.com/demo/cmd/app"),
			(PkgStatus::Ok, "example.com/demo/util"),
		]);
		assert_eq!(g.pkgs[0].detail, "0.005s");
		assert_eq!(g.counts(), Totals { passed: 1, failed: 1, skipped: 1, took: None });
		let names: Vec<&str> = g.failures.iter().map(|f| f.name.as_str()).collect();
		assert_eq!(names, ["TestAddWrong", "TestSub"]);
		assert_eq!(g.failures[0].pkg.as_deref(), Some("example.com/demo/calc"));
		assert_eq!(
			dedent(&g.failures[0].lines),
			"calc_test.go:13: computing 4\ncalc_test.go:15: Add(2, 2) = 4; want 5"
		);
		assert!(dedent(&g.failures[1].lines).contains("--- FAIL: TestSub/two"));
		let v = run("go test ./...", include_str!("../tests/fixtures/py_go/go_test.txt"), 1);
		assert_eq!(find(&v, "card").len(), 2);
		assert_eq!(find(&v, "table")[0]["p"]["rows"].as_array().unwrap().len(), 3);
	}

	#[test]
	fn go_test_verbose_counts_tests_and_keeps_run_output() {
		let g = GoTest::read(&lines(include_str!("../tests/fixtures/py_go/go_test_v.txt")));
		assert!(g.verbose);
		assert_eq!(g.counts(), Totals { passed: 3, failed: 3, skipped: 1, took: None });
		assert_eq!(g.failures.len(), 2);
		assert!(g.failures[0].lines.iter().any(|l| l.contains("want 5")));
		assert!(!g.failures[0].lines.iter().any(|l| l.contains("later")));
		assert_eq!(g.failures[1].pkg.as_deref(), Some("example.com/demo/calc"));
		assert_eq!(g.pkgs.len(), 3);
	}

	#[test]
	fn go_test_build_failure_becomes_diagnostics() {
		let g = GoTest::read(&lines(include_str!("../tests/fixtures/py_go/go_test_build.txt")));
		assert_eq!(g.build.len(), 2);
		assert_eq!(g.pkgs[0], Pkg {
			status: PkgStatus::Fail,
			name:   "example.com/demo/broken".into(),
			detail: "[build failed]".into(),
		});
		assert_eq!(g.pkgs[3].detail, "(cached)");
		let v = run("go test ./...", include_str!("../tests/fixtures/py_go/go_test_build.txt"), 1);
		assert_eq!(find(&v, "section").len(), 1);
	}

	#[test]
	fn go_build_and_vet_diagnostics() {
		let v = run("go build ./...", include_str!("../tests/fixtures/py_go/go_build.txt"), 1);
		let (diags, _) = diagnostics(&lines(include_str!("../tests/fixtures/py_go/go_build.txt")));
		assert_eq!(diags.len(), 2);
		assert_eq!(diags[1].code, None);
		assert_eq!(
			diags[1].message,
			"cannot use \"x\" (untyped string constant) as int value in return statement"
		);
		assert_eq!(find(&v, "section").len(), 1);
		let v = run("go vet ./...", include_str!("../tests/fixtures/py_go/go_vet.txt"), 1);
		assert_eq!(spans_text(&v["c"][0]), "1 error, 0 warnings in 1 file");
		let old = "# example.com/demo/broken\nvet: broken/b.go:5:2: undefined: y\nbroken/b.go:9:1: \
		           missing return\n\thave ()\n";
		let (diags, _) = diagnostics(&lines(old));
		assert_eq!(diags.len(), 2);
		assert_eq!(diags[1].notes, ["have ()"]);
		assert!(
			view(
				open(
					&Command::parse(&Invocation { line: "go build", typed: "go build", cwd: None })
						.unwrap()
				)
				.unwrap(),
				"",
				0,
			)
			.is_none()
		);
	}
}
