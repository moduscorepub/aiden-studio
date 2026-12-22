//! The `view` family: file viewers (`cat`, `bat`, `head`, `tail`), log
//! follow (`tail -f`), unified `diff`, JSON processors (`jq`, `yq`, `gron`),
//! SQL shells (`sqlite3`, `psql`, `mysql`, `duckdb`) and table formatters
//! (`column -t`, `csvlook`).

use std::{collections::VecDeque, path::PathBuf};

use serde_json::{Map, Value};
use aiden_term::{Lens, OutputLine};

use crate::{
	Builtin, Ctx, Family, Incremental,
	build::{
		self, Align, Col, MAX_ROWS, Node, NodeExt, Span, badge, card, code, col, lang_of, md,
		overflow, row, rule, section, span, table, text,
	},
	collect_done,
	command::Command,
	parse, stream,
};

/// Column ids of tables whose columns come from the output.
const IDS: [&str; 64] = [
	"c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10", "c11", "c12", "c13", "c14",
	"c15", "c16", "c17", "c18", "c19", "c20", "c21", "c22", "c23", "c24", "c25", "c26", "c27",
	"c28", "c29", "c30", "c31", "c32", "c33", "c34", "c35", "c36", "c37", "c38", "c39", "c40",
	"c41", "c42", "c43", "c44", "c45", "c46", "c47", "c48", "c49", "c50", "c51", "c52", "c53",
	"c54", "c55", "c56", "c57", "c58", "c59", "c60", "c61", "c62", "c63",
];

/// Long `diff` options that keep unified output unified.
const DIFF_LONG: &[&str] = &[
	"recursive",
	"new-file",
	"unidirectional-new-file",
	"text",
	"binary",
	"strip-trailing-cr",
	"show-c-function",
	"show-function-line",
	"report-identical-files",
	"minimal",
	"speed-large-files",
	"color",
	"palette",
	"expand-tabs",
	"initial-tab",
	"tabsize",
	"no-dereference",
	"label",
	"exclude",
	"exclude-from",
	"starting-file",
	"from-file",
	"to-file",
	"horizon-lines",
	"suppress-blank-empty",
	"ignore-file-name-case",
	"no-ignore-file-name-case",
];

/// Characters that draw table frames (box-drawing, ASCII and markdown).
const FRAME: &str = "─━═-+┌┐└┘├┤┬┴┼╭╮╰╯╞╡╪│|: ";
/// Frame characters where columns meet.
const JOINTS: &str = "┌┐└┘├┤┬┴┼╭╮╰╯╞╡╪+|│";

/// Viewers of files and data.
pub const FAMILY: Family = Family {
	title_key: "families.viewers",
	lenses: &[
		Builtin {
			id:           "view.file",
			name_key:     "builtins.view_file_name",
			commands_key: "builtins.view_file_commands",
		},
		Builtin {
			id:           "view.follow",
			name_key:     "builtins.view_follow_name",
			commands_key: "builtins.view_follow_commands",
		},
		Builtin {
			id:           "view.diff",
			name_key:     "builtins.view_diff_name",
			commands_key: "builtins.view_diff_commands",
		},
		Builtin {
			id:           "view.json",
			name_key:     "builtins.view_json_name",
			commands_key: "builtins.view_json_commands",
		},
		Builtin {
			id:           "view.sql",
			name_key:     "builtins.view_sql_name",
			commands_key: "builtins.view_sql_commands",
		},
		Builtin {
			id:           "view.table",
			name_key:     "builtins.view_table_name",
			commands_key: "builtins.view_table_commands",
		},
	],
	open,
};

/// The view lens for `cmd`, or `None` when it isn't one of this family's
/// commands or asks for output the family doesn't read.
pub fn open(cmd: &Command<'_>) -> Option<Box<dyn Lens>> {
	if cmd
		.args
		.iter()
		.any(|a| matches!(a.as_str(), "--help" | "--version"))
	{
		return None;
	}
	let ctx = Ctx::of(cmd);
	match cmd.program.as_str() {
		"cat" | "bat" | "batcat" | "head" | "tail" => {
			let show = Show::read(&cmd.program, &cmd.args)?;
			if show.follow {
				Some(stream(
					"view.follow",
					FollowStream::new(show.files.into_iter().map(str::to_owned).collect(), ctx.cwd),
				))
			} else {
				Some(collect_done("view.file", file, ctx))
			}
		},
		"diff" | "colordiff" if unified(&cmd.args) => Some(collect_done("view.diff", diff, ctx)),
		"jq" | "jaq" | "gojq" | "yq" | "gron"
			if !cmd
				.args
				.iter()
				.any(|a| matches!(a.as_str(), "-h" | "--seq" | "--stream")) =>
		{
			Some(collect_done("view.json", json, ctx))
		},
		"sqlite3" | "psql" | "mysql" | "mariadb" | "duckdb" => {
			Sql::read(&cmd.program, &cmd.args)?;
			Some(collect_done("view.sql", sql, ctx))
		},
		"column" | "csvlook" if tabular(&cmd.program, &cmd.args) => {
			Some(collect_done("view.table", tabled, ctx))
		},
		_ => None,
	}
}

/// One command-line argument of a viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arg<'a> {
	/// An operand.
	File(&'a str),
	/// A short option letter with its value when it takes one (`#` for `-5`).
	Short(char, Option<&'a str>),
	/// A long option name (no `--`) with its value (`--name=v`, or the next word
	/// when it takes one).
	Long(&'a str, Option<&'a str>),
}

/// `args` as options and operands; `short` and `long` list the options that
/// take a value. `None` for stdin (`-`) or a missing value.
fn scan<'a>(args: &'a [String], short: &str, long: &[&str]) -> Option<Vec<Arg<'a>>> {
	let mut out = Vec::new();
	let mut it = args.iter();
	let mut operands = false;
	while let Some(arg) = it.next() {
		let a = arg.as_str();
		if operands || !a.starts_with('-') {
			out.push(Arg::File(a));
		} else if a == "-" {
			return None;
		} else if a == "--" {
			operands = true;
		} else if let Some(name) = a.strip_prefix("--") {
			match name.split_once('=') {
				Some((n, v)) => out.push(Arg::Long(n, Some(v))),
				None if long.contains(&name) => out.push(Arg::Long(name, Some(it.next()?.as_str()))),
				None => out.push(Arg::Long(name, None)),
			}
		} else if a[1..].bytes().all(|b| b.is_ascii_digit()) {
			out.push(Arg::Short('#', Some(&a[1..])));
		} else {
			for (i, c) in a[1..].char_indices() {
				if short.contains(c) {
					let rest = &a[1 + i + c.len_utf8()..];
					let value = if rest.is_empty() {
						it.next()?.as_str()
					} else {
						rest
					};
					out.push(Arg::Short(c, Some(value)));
					break;
				}
				out.push(Arg::Short(c, None));
			}
		}
	}
	Some(out)
}

/// What a `cat`/`bat`/`head`/`tail` invocation prints.
struct Show<'a> {
	/// The files, in order.
	files:  Vec<&'a str>,
	/// Number of the first line shown, when known (`tail` counts from the end).
	start:  Option<u32>,
	/// Decorations the program adds to the lines.
	deco:   Deco,
	/// Language forced with `bat -l`.
	lang:   Option<&'a str>,
	/// `tail -f`/`-F`: the files are followed.
	follow: bool,
}

/// Decorations a viewer adds around a file's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Deco {
	/// The file's text as it is.
	Plain,
	/// `cat -n`: a right-aligned number and a tab before each line.
	Numbers,
	/// `bat`: grid rules, a file header and a line-number gutter.
	Bat,
}

impl<'a> Show<'a> {
	/// Reads the arguments of `program`; `None` for stdin, byte counts,
	/// unknown options, binary files or a file count the program's view
	/// doesn't take (one for `cat`/`bat`, one or more for `head`/`tail`).
	fn read(program: &str, args: &'a [String]) -> Option<Self> {
		let mut show = Self {
			files:  Vec::new(),
			start:  Some(1),
			deco:   Deco::Plain,
			lang:   None,
			follow: false,
		};
		let mut quiet = false;
		match program {
			"cat" => {
				for arg in scan(args, "", &[])? {
					match arg {
						Arg::File(f) => show.files.push(f),
						Arg::Short('n', None) | Arg::Long("number", None) => show.deco = Deco::Numbers,
						_ => return None,
					}
				}
			},
			"bat" | "batcat" => {
				show.deco = Deco::Bat;
				let long = [
					"language",
					"style",
					"paging",
					"color",
					"theme",
					"tabs",
					"wrap",
					"decorations",
					"italic-text",
					"terminal-width",
					"map-syntax",
					"file-name",
					"highlight-line",
				];
				for arg in scan(args, "lHm", &long)? {
					match arg {
						Arg::File(f) => show.files.push(f),
						Arg::Short('l', Some(v)) | Arg::Long("language", Some(v)) => show.lang = Some(v),
						Arg::Short('p', None)
						| Arg::Long("plain", None)
						| Arg::Long("style", Some("plain"))
						| Arg::Long("decorations", Some("never")) => show.deco = Deco::Plain,
						Arg::Short('n' | 'P' | 'f' | 'u' | 'S', None)
						| Arg::Long(
							"number" | "no-paging" | "force-colorization" | "unbuffered"
							| "chop-long-lines",
							None,
						)
						| Arg::Short('H' | 'm', Some(_)) => {},
						Arg::Long(name, Some(_)) if long.contains(&name) => {},
						_ => return None,
					}
				}
			},
			"head" | "tail" => {
				let tail = program == "tail";
				if tail {
					show.start = None;
				}
				for arg in scan(args, "ncs", &[
					"lines",
					"bytes",
					"sleep-interval",
					"pid",
					"max-unchanged-stats",
				])? {
					match arg {
						Arg::File(f) => show.files.push(f),
						Arg::Short('n' | '#', Some(v)) | Arg::Long("lines", Some(v)) => {
							let n = v.trim_start_matches(['-', '+']).parse::<u32>().ok()?;
							if tail {
								show.start = v.starts_with('+').then_some(n.max(1));
							}
						},
						Arg::Short('q', None) | Arg::Long("quiet" | "silent", None) => quiet = true,
						Arg::Short('v', None) | Arg::Long("verbose", None) => {},
						Arg::Short('f' | 'F', None)
						| Arg::Long("follow", _)
						| Arg::Long("retry", None)
							if tail =>
						{
							show.follow = true;
						},
						Arg::Short('s', Some(_))
						| Arg::Long("sleep-interval" | "pid" | "max-unchanged-stats", Some(_))
							if tail => {},
						_ => return None,
					}
				}
			},
			_ => return None,
		}
		let several = matches!(program, "head" | "tail") && !quiet;
		if show.files.is_empty() || (show.files.len() > 1 && !several) {
			return None;
		}
		if show.files.iter().any(|f| {
			aiden_filetype::FileType::from_path(f.as_ref())
				.is_some_and(aiden_filetype::FileType::is_binary)
		}) {
			return None;
		}
		Some(show)
	}
}

/// `view.file`: each file as highlighted code, a JSON tree, a table or
/// markdown by its extension; a section per file when there are several.
fn file(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let status = status?;
	let show = Show::read(&ctx.program, &ctx.args)?;
	let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
	if binary(&texts) {
		return None;
	}
	let mut out = Vec::new();
	let mut parts: Vec<(&str, Vec<&str>)> = Vec::new();
	for &line in &texts {
		if status != 0 && complaint(line, &ctx.program) {
			out.push(text(vec![span(line, "error")]));
		} else if let Some(name) = header(line).filter(|n| show.files.contains(n)) {
			if let Some((_, body)) = parts.last_mut() {
				body.pop_if(|l| l.is_empty());
			}
			parts.push((name, Vec::new()));
		} else {
			match parts.last_mut() {
				Some((_, body)) => body.push(line),
				None => parts.push((show.files[0], vec![line])),
			}
		}
	}
	if parts.iter().all(|(_, body)| body.is_empty()) {
		return None;
	}
	let several = parts.len() > 1;
	for (name, body) in parts {
		let view = body_view(name, &body, &show);
		out.push(if several {
			section(vec![build::path(name, ctx.cwd.as_deref())], vec![view])
		} else {
			view
		});
	}
	one(out)
}

/// `nodes` as one node: the node itself when alone, else a column of them.
fn one(mut nodes: Vec<Node>) -> Option<Node> {
	match nodes.len() {
		0 => None,
		1 => nodes.pop(),
		_ => Some(col(nodes)),
	}
}

/// One file's text as its extension reads best.
fn body_view(name: &str, lines: &[&str], show: &Show<'_>) -> Node {
	if lines.is_empty() {
		return text(vec![span(aiden_i18n::tr!("view.empty"), "muted")]);
	}
	let lines: Vec<String> = match show.deco {
		Deco::Plain => lines.iter().map(|l| (*l).to_owned()).collect(),
		Deco::Numbers => lines.iter().map(|l| unnumber(l).to_owned()).collect(),
		Deco::Bat => unbat(lines, name),
	};
	let lang = show
		.lang
		.map_or_else(|| lang_of(name), str::to_ascii_lowercase);
	let joined = lines.join("\n");
	use aiden_filetype::FileType;
	match FileType::from_extension(&lang) {
		Some(FileType::Json) => {
			parse::json_tree(&joined).unwrap_or_else(|| numbered(&lines, Some("json"), show.start))
		},
		Some(kind @ (FileType::Csv | FileType::Tsv)) if show.start == Some(1) => {
			delimited(&joined, kind == FileType::Csv)
				.unwrap_or_else(|| numbered(&lines, Some(lang.as_str()), show.start))
		},
		Some(FileType::Markdown) => md(joined),
		_ => numbered(&lines, Some(lang.as_str()), show.start),
	}
}

/// `lines` as highlighted code numbered from `start`, lines past
/// `MAX_ROWS` summarized.
fn numbered<S: AsRef<str>>(lines: &[S], lang: Option<&str>, start: Option<u32>) -> Node {
	let shown = lines.len().min(MAX_ROWS);
	let body: Vec<&str> = lines[..shown].iter().map(AsRef::as_ref).collect();
	let node = code(body.join("\n"), lang, start);
	if shown == lines.len() {
		node
	} else {
		col(vec![node, overflow(lines.len() - shown)])
	}
}

/// The file named by a `==> name <==` separator of `head`/`tail`.
fn header(line: &str) -> Option<&str> {
	line.strip_circumfix("==> ", " <==")
}

/// Whether `line` is the program's own complaint (`head: x: No such file or
/// directory`, `[bat error]: …`).
fn complaint(line: &str, program: &str) -> bool {
	line
		.strip_prefix(program)
		.is_some_and(|r| r.starts_with(": "))
		|| line.starts_with("[bat error]")
}

/// Whether the output reads as a binary file's bytes (replacement
/// characters and controls) rather than text.
fn binary(lines: &[&str]) -> bool {
	let (mut all, mut odd) = (0_usize, 0_usize);
	for c in lines.iter().flat_map(|l| l.chars()) {
		all += 1;
		odd += usize::from(c == '\u{FFFD}' || (c.is_control() && c != '\t'));
	}
	odd * 50 > all
}

/// A `cat -n` line without its number: the digits and the tab after them,
/// which the screen expands to spaces up to the next tab stop.
fn unnumber(line: &str) -> &str {
	let rest = line
		.trim_start_matches(' ')
		.trim_start_matches(|c: char| c.is_ascii_digit());
	if let Some(rest) = rest.strip_prefix('\t') {
		return rest;
	}
	let at = line.len() - rest.len();
	let stop = (at / 8 + 1) * 8;
	let pad = rest
		.bytes()
		.take(stop - at)
		.take_while(|&b| b == b' ')
		.count();
	&rest[pad..]
}

/// Source lines of `bat` output: grid rules, the file header and the
/// line-number gutter dropped, wrapped rows rejoined.
fn unbat(lines: &[&str], name: &str) -> Vec<String> {
	let rule = |l: &str| l.contains('─') && l.chars().all(|c| matches!(c, '─' | '┬' | '┼' | '┴'));
	if lines.iter().any(|&l| rule(l)) {
		let body = match lines.iter().position(|&l| rule(l) && l.contains('┼')) {
			Some(i) => &lines[i + 1..],
			None => lines,
		};
		let mut out: Vec<String> = Vec::new();
		for &l in body {
			if rule(l) {
				continue;
			}
			match l.split_once('│') {
				Some((gutter, rest)) => {
					let rest = rest.strip_prefix(' ').unwrap_or(rest);
					if gutter.trim().is_empty()
						&& let Some(last) = out.last_mut()
					{
						last.push_str(rest);
					} else {
						out.push(rest.to_owned());
					}
				},
				None => out.push(l.to_owned()),
			}
		}
		return out;
	}
	if let Some(out) = bat_numbers(lines) {
		return out;
	}
	let skip = usize::from(
		lines
			.first()
			.is_some_and(|l| l.strip_prefix("File: ") == Some(name)),
	);
	lines[skip..].iter().map(|l| (*l).to_owned()).collect()
}

/// Lines of `bat --style=numbers` output without the gutter, when every
/// line is numbered consecutively from 1 or continues a wrapped one.
fn bat_numbers(lines: &[&str]) -> Option<Vec<String>> {
	let first = lines.first()?;
	let width = first.len()
		- first
			.trim_start_matches(' ')
			.trim_start_matches(|c: char| c.is_ascii_digit())
			.len();
	let mut next = 1;
	let mut out: Vec<String> = Vec::new();
	for l in lines {
		let gutter = l.get(..width.min(l.len()))?;
		let rest = l.get(gutter.len()..)?;
		let rest = rest.strip_prefix(' ').unwrap_or(rest);
		match gutter.trim().parse::<u32>() {
			Ok(n) if n == next => {
				next += 1;
				out.push(rest.to_owned());
			},
			Err(_) if gutter.trim().is_empty() && !out.is_empty() => out.last_mut()?.push_str(rest),
			_ => return None,
		}
	}
	Some(out)
}

/// A CSV (or TSV) file's records as a table under its first record; `None`
/// when it has fewer than two columns or an unclosed quote.
fn delimited(text: &str, csv: bool) -> Option<Node> {
	let mut rows = if csv {
		records(text, ',')?
	} else if text.contains('\t') {
		records(text, '\t')?
	} else {
		xutf::lines_str(text, xutf::LineEnds::Lf)
			.map(|line| line.text())
			.filter(|line| !line.is_empty())
			.map(untab)
			.collect()
	};
	if rows.first()?.len() < 2 {
		return None;
	}
	let head = rows.remove(0);
	grid(head, rows)
}

/// RFC 4180 records split on `sep`: quoted fields keep separators,
/// newlines and doubled quotes; blank lines are skipped. `None` on an
/// unclosed quote.
fn records(text: &str, sep: char) -> Option<Vec<Vec<String>>> {
	let mut out = Vec::new();
	let mut record = Vec::new();
	let mut field = String::new();
	let (mut quoted, mut fresh) = (false, true);
	let mut chars = text.chars().peekable();
	while let Some(c) = chars.next() {
		if quoted {
			if c != '"' {
				field.push(c);
			} else if chars.peek() == Some(&'"') {
				chars.next();
				field.push('"');
			} else {
				quoted = false;
			}
			continue;
		}
		match c {
			'"' if fresh => {
				quoted = true;
				fresh = false;
			},
			'\n' => {
				record.push(std::mem::take(&mut field));
				if record.len() > 1 || !record[0].is_empty() {
					out.push(std::mem::take(&mut record));
				}
				record.clear();
				fresh = true;
			},
			'\r' if chars.peek() == Some(&'\n') => {},
			c if c == sep => {
				record.push(std::mem::take(&mut field));
				fresh = true;
			},
			c => {
				field.push(c);
				fresh = false;
			},
		}
	}
	if quoted {
		return None;
	}
	if !record.is_empty() || !field.is_empty() {
		record.push(field);
		out.push(record);
	}
	Some(out)
}

/// Fields of a tab-separated line whose tabs the screen expanded to spaces:
/// a run of spaces ending on a tab stop (every 8 columns) is one tab per
/// stop it reaches.
fn untab(line: &str) -> Vec<String> {
	let chars: Vec<char> = line.chars().collect();
	let mut fields = Vec::new();
	let mut field = String::new();
	let mut i = 0;
	while i < chars.len() {
		if chars[i] != ' ' {
			field.push(chars[i]);
			i += 1;
			continue;
		}
		let end = chars[i..]
			.iter()
			.position(|&c| c != ' ')
			.map_or(chars.len(), |n| i + n);
		if end.is_multiple_of(8) && end < chars.len() {
			fields.push(std::mem::take(&mut field));
			for _ in 1..(end / 8 - i / 8) {
				fields.push(String::new());
			}
		} else {
			field.extend(&chars[i..end]);
		}
		i = end;
	}
	fields.push(field);
	fields
}

/// Values SQL shells print for NULL.
fn null(cell: &str) -> bool {
	matches!(cell, "NULL" | "null" | "<null>" | "(null)" | "∅")
}

/// Whether `cell` reads as a number (`-12`, `3.5e3`, `1,204`, `42%`).
fn number(cell: &str) -> bool {
	let bare = cell.strip_suffix('%').unwrap_or(cell).replace(',', "");
	bare.bytes().any(|b| b.is_ascii_digit())
		&& bare
			.bytes()
			.all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
		&& bare.parse::<f64>().is_ok()
}

/// Whether every filled cell of column `j` is a number (NULLs aside).
fn numeric(rows: &[Vec<String>], j: usize) -> bool {
	let mut cells = rows
		.iter()
		.filter_map(|r| r.get(j))
		.map(|c| c.trim())
		.filter(|c| !c.is_empty() && !null(c))
		.peekable();
	cells.peek().is_some() && cells.all(number)
}

/// The spans of one table cell.
fn cell(c: &str, numeric: bool) -> Vec<Span> {
	if c.is_empty() {
		Vec::new()
	} else if null(c) {
		vec![span(c, "muted")]
	} else if numeric {
		vec![span(c, "num")]
	} else {
		vec![span(c, "")]
	}
}

/// A table of `rows` under `head`: numeric columns end-aligned, NULLs
/// muted, the row count below and rows past `MAX_ROWS` summarized. `None`
/// without columns or with more than the table can key.
fn grid(head: Vec<String>, rows: Vec<Vec<String>>) -> Option<Node> {
	let width = rows
		.iter()
		.map(Vec::len)
		.chain([head.len()])
		.max()
		.unwrap_or(0);
	if width == 0 || width > IDS.len() {
		return None;
	}
	let nums: Vec<bool> = (0..width).map(|j| numeric(&rows, j)).collect();
	let cols: Vec<Col> = nums
		.iter()
		.enumerate()
		.map(|(j, &num)| Col {
			align: if num { Align::End } else { Align::Start },
			..Col::new(IDS[j], head.get(j).cloned().unwrap_or_default())
		})
		.collect();
	let count = rows.len();
	let cells: Vec<Vec<Vec<Span>>> = rows
		.into_iter()
		.take(MAX_ROWS)
		.map(|r| {
			(0..width)
				.map(|j| cell(r.get(j).map_or_default(String::as_str), nums[j]))
				.collect()
		})
		.collect();
	let mut out = vec![table(cols, cells)];
	if count > MAX_ROWS {
		out.push(overflow(count - MAX_ROWS));
	}
	let label = aiden_i18n::tr!("view.rows", count = count);
	out.push(text(vec![span(label, "muted")]));
	Some(col(out))
}

/// Incremental state for `view.follow` (`tail -f`): parses each committed log
/// line once into a bounded ring buffer of [`Node`]s.
struct FollowStream {
	files:   Vec<String>,
	cwd:     Option<PathBuf>,
	nodes:   VecDeque<Node>,
	skipped: usize,
}

impl FollowStream {
	const fn new(files: Vec<String>, cwd: Option<PathBuf>) -> Self {
		Self { files, cwd, nodes: VecDeque::new(), skipped: 0 }
	}

	/// Renders one non-empty followed log line as a rule (file header) or log
	/// entry.
	fn render_line(&self, t: &str) -> Node {
		match header(t).filter(|n| self.files.iter().any(|f| f == n)) {
			Some(name) => rule(vec![build::path(name, self.cwd.as_deref())]),
			None => entry(t),
		}
	}
}

impl Incremental for FollowStream {
	fn push(&mut self, line: &OutputLine) {
		let t = line.text.as_str();
		if t.is_empty() {
			return;
		}
		if self.nodes.len() == MAX_ROWS {
			self.nodes.pop_front();
			self.skipped += 1;
		}
		self.nodes.push_back(self.render_line(t));
	}

	fn view(&mut self, tail: &[OutputLine], _status: Option<i32>) -> Option<Node> {
		let extra: Vec<Node> = tail
			.iter()
			.map(|l| l.text.as_str())
			.filter(|t| !t.is_empty())
			.map(|t| self.render_line(t))
			.collect();
		let total = self.skipped + self.nodes.len() + extra.len();
		if total == 0 {
			return None;
		}
		let skip = total.saturating_sub(MAX_ROWS);
		let drop_committed = skip.saturating_sub(self.skipped);
		let mut out = Vec::with_capacity((total - skip) + usize::from(skip > 0));
		if skip > 0 {
			out.push(overflow(skip));
		}
		out.extend(self.nodes.iter().skip(drop_committed).cloned());
		out.extend(extra);
		Some(build::lines(out))
	}
}

/// Severity of a log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
	/// Errors, fatals, panics.
	Error,
	/// Warnings.
	Warn,
	/// Informational lines.
	Info,
	/// Debug output.
	Debug,
	/// Trace output.
	Trace,
}

impl Level {
	/// The level a log word names (`ERROR`, `warning`, `notice`).
	fn parse(word: &str) -> Option<Self> {
		Some(match word.to_ascii_lowercase().as_str() {
			"error" | "err" | "fatal" | "crit" | "critical" | "panic" | "alert" | "emerg"
			| "severe" => Self::Error,
			"warn" | "warning" => Self::Warn,
			"info" | "notice" => Self::Info,
			"debug" | "dbg" => Self::Debug,
			"trace" | "trc" => Self::Trace,
			_ => return None,
		})
	}

	/// A numeric level (pino/bunyan: 10 trace … 50 error, 60 fatal).
	const fn number(n: u64) -> Self {
		match n {
			0..=10 => Self::Trace,
			11..=20 => Self::Debug,
			21..=30 => Self::Info,
			31..=40 => Self::Warn,
			_ => Self::Error,
		}
	}

	/// The badge text.
	fn name(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Error => aiden_i18n::tr!("levels.error"),
			Self::Warn => aiden_i18n::tr!("levels.warn"),
			Self::Info => aiden_i18n::tr!("levels.info"),
			Self::Debug => aiden_i18n::tr!("levels.debug"),
			Self::Trace => aiden_i18n::tr!("levels.trace"),
		}
	}

	/// The badge tone.
	const fn tone(self) -> &'static str {
		match self {
			Self::Error => "error",
			Self::Warn => "warning",
			Self::Info => "info",
			Self::Debug | Self::Trace => "muted",
		}
	}
}

/// A log line read as timestamp, level and message.
struct Log {
	/// The timestamp, shown muted.
	time:    Option<String>,
	/// The level, shown as a badge.
	level:   Option<Level>,
	/// The rest of the line.
	message: Vec<Span>,
}

impl Log {
	/// Reads a JSON log line, a logfmt line or a plain one.
	fn read(line: &str) -> Self {
		json_log(line)
			.or_else(|| logfmt(line))
			.unwrap_or_else(|| plain_log(line))
	}
}

/// One log line: a level badge, the timestamp muted, the message.
fn entry(line: &str) -> Node {
	let log = Log::read(line);
	let mut spans = Vec::new();
	if let Some(time) = log.time {
		spans.push(span(time, "muted"));
		spans.push(span(" ", ""));
	}
	spans.extend(log.message);
	let body = text(spans);
	match log.level {
		Some(level) => row(vec![badge(level.name(), level.tone()), body]).prop("align", "baseline"),
		None => body,
	}
}

/// A JSON value as log text: strings unquoted, the rest compact JSON.
fn scalar(v: &Value) -> String {
	match v {
		Value::String(s) => s.clone(),
		_ => v.to_string(),
	}
}

/// Message spans: `message` plain, then `extra` pairs muted.
fn message(message: Option<String>, extra: impl IntoIterator<Item = String>) -> Vec<Span> {
	let mut spans: Vec<Span> = message.into_iter().map(|m| span(m, "")).collect();
	let mut sep = if spans.is_empty() { "" } else { " " };
	for pair in extra {
		spans.push(span(format!("{sep}{pair}"), "muted"));
		sep = " ";
	}
	spans
}

/// A JSON log line (`{"level":"error","msg":…}`): level, time and message
/// fields, the other fields as muted `key=value`.
fn json_log(line: &str) -> Option<Log> {
	if !line.starts_with('{') {
		return None;
	}
	let mut fields: Map<String, Value> = serde_json::from_str(line).ok()?;
	let mut take = |keys: &[&str]| keys.iter().find_map(|k| fields.remove(*k));
	let level = take(&["level", "lvl", "severity", "log.level"]).and_then(|v| match v {
		Value::String(s) => Level::parse(&s),
		Value::Number(n) => n.as_u64().map(Level::number),
		_ => None,
	});
	let time = take(&["time", "ts", "timestamp", "@timestamp"]).map(|v| scalar(&v));
	let msg = take(&["msg", "message", "@message"]).map(|v| scalar(&v));
	let extra = fields.iter().map(|(k, v)| format!("{k}={}", scalar(v)));
	Some(Log { time, level, message: message(msg, extra) })
}

/// A logfmt line (`level=warn ts=… msg="…"`): level, time and message
/// pairs, the other pairs muted.
fn logfmt(line: &str) -> Option<Log> {
	let pairs = words(line);
	if !pairs
		.iter()
		.any(|p| p.starts_with("level=") || p.starts_with("lvl="))
	{
		return None;
	}
	let (mut time, mut level, mut msg, mut extra) = (None, None, None, Vec::new());
	for pair in pairs {
		match pair.split_once('=') {
			Some(("level" | "lvl", v)) => level = Level::parse(unquote(v)),
			Some(("ts" | "time", v)) => time = Some(unquote(v).to_owned()),
			Some(("msg" | "message", v)) => msg = Some(unquote(v).to_owned()),
			_ => extra.push(pair.to_owned()),
		}
	}
	Some(Log { time, level, message: message(msg, extra) })
}

/// Space-separated words of `line`, double-quoted spans kept whole.
fn words(line: &str) -> Vec<&str> {
	let mut out = Vec::new();
	let mut start = None;
	let (mut quoted, mut escaped) = (false, false);
	for (i, c) in line.char_indices() {
		if c == ' ' && !quoted {
			if let Some(s) = start.take() {
				out.push(&line[s..i]);
			}
			escaped = false;
			continue;
		}
		if c == '"' && !escaped {
			quoted = !quoted;
		}
		escaped = c == '\\' && !escaped;
		start.get_or_insert(i);
	}
	if let Some(s) = start {
		out.push(&line[s..]);
	}
	out
}

/// `v` without surrounding double quotes.
fn unquote(v: &str) -> &str {
	v.strip_circumfix('"', '"').unwrap_or(v)
}

/// A plain log line: a leading timestamp, and a level word among the first
/// words when it is upper-case or marked (`ERROR`, `[warn]`, `info:`).
fn plain_log(line: &str) -> Log {
	let (time, rest) = match timestamp(line) {
		Some(n) => (Some(line[..n].to_owned()), line[n..].trim_start()),
		None => (None, line),
	};
	let mut level = None;
	let mut msg = rest.to_owned();
	let mut at = 0;
	for word in rest.split(' ').take(4) {
		let bare = word.trim_matches(['[', ']', '<', '>', '(', ')', ':', '|']);
		let marked = bare.len() != word.len() || bare.chars().all(|c| c.is_ascii_uppercase());
		if marked && let Some(found) = Level::parse(bare) {
			level = Some(found);
			msg = format!("{}{}", &rest[..at], rest[at + word.len()..].trim_start());
			break;
		}
		at += word.len() + 1;
	}
	Log { time, level, message: vec![span(msg, "")] }
}

/// Whether `b` starts with `pattern`, where `9` stands for any digit.
fn shape(b: &[u8], pattern: &[u8]) -> bool {
	b.len() >= pattern.len()
		&& pattern.iter().zip(b).all(|(&p, c)| {
			if p == b'9' {
				c.is_ascii_digit()
			} else {
				p == *c
			}
		})
}

/// Length of a clock time opening `b` (`10:00:01`, `10:00:01.250`).
fn clock(b: &[u8]) -> Option<usize> {
	if !shape(b, b"99:99:99") {
		return None;
	}
	let fraction = match b.get(8) {
		Some(b'.' | b',') => b[9..].iter().take_while(|c| c.is_ascii_digit()).count(),
		_ => 0,
	};
	Some(if fraction > 0 { 9 + fraction } else { 8 })
}

/// Length of a UTC offset opening `b` (`Z`, `+02:00`, `-0500`).
fn zone(b: &[u8]) -> usize {
	if b.first() == Some(&b'Z') {
		1
	} else if shape(b, b"+99:99") || shape(b, b"-99:99") {
		6
	} else if shape(b, b"+9999") || shape(b, b"-9999") {
		5
	} else {
		0
	}
}

/// Byte length of a timestamp opening `line`: ISO 8601
/// (`2026-09-30T10:00:01.5Z`, `2026-09-30 10:00:01`), a clock time, syslog
/// (`Sep 30 10:00:01`) or a bracketed stamp holding a clock time.
fn timestamp(line: &str) -> Option<usize> {
	let b = line.as_bytes();
	if b.first() == Some(&b'[') {
		let end = line.find(']')?;
		let inner = &line[..end];
		return (inner.contains(':') && inner.bytes().any(|c| c.is_ascii_digit())).then_some(end + 1);
	}
	if shape(b, b"9999-99-99") {
		let mut n = 10;
		if matches!(b.get(n), Some(b'T' | b' '))
			&& let Some(t) = clock(&b[n + 1..])
		{
			n += 1 + t;
		}
		return Some(n + zone(&b[n..]));
	}
	if let Some(n) = clock(b) {
		return Some(n);
	}
	const MONTHS: [&str; 12] =
		["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
	if b.len() > 5 && b[3] == b' ' && MONTHS.iter().any(|m| b.starts_with(m.as_bytes())) {
		let from = if b[4] == b' ' { 5 } else { 4 };
		let days = b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
		if (1..=2).contains(&days) && b.get(from + days) == Some(&b' ') {
			return clock(&b[from + days + 1..]).map(|t| from + days + 1 + t);
		}
	}
	None
}

/// Whether `diff` is asked for unified output (`-u`, `-U n`, `--unified`)
/// of two operands, with only options that keep it unified.
fn unified(args: &[String]) -> bool {
	let long = [
		"exclude",
		"exclude-from",
		"ignore-matching-lines",
		"show-function-line",
		"label",
		"starting-file",
		"from-file",
		"to-file",
		"palette",
		"tabsize",
		"horizon-lines",
	];
	let Some(items) = scan(args, "UxXIFLS", &long) else {
		return false;
	};
	let (mut wanted, mut files, mut named) = (false, 0, false);
	for item in items {
		match item {
			Arg::File(_) => files += 1,
			Arg::Short('u' | 'U', _) | Arg::Long("unified", _) => wanted = true,
			Arg::Long("from-file" | "to-file", _) => named = true,
			Arg::Short(
				'r' | 'N' | 'a' | 'w' | 'b' | 'B' | 'E' | 'Z' | 'i' | 'p' | 'd' | 't' | 'T' | 's' | 'P',
				None,
			)
			| Arg::Short('x' | 'X' | 'I' | 'F' | 'L' | 'S', Some(_)) => {},
			Arg::Long(name, _) if DIFF_LONG.contains(&name) || name.starts_with("ignore-") => {},
			_ => return false,
		}
	}
	wanted && (files == 2 || named)
}

/// `view.diff`: a bare card per file with its native diff and change
/// counts; `Only in …` and `Binary files … differ` kept as muted lines.
fn diff(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	status?;
	let lines: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
	let mut out = Vec::new();
	let mut files = 0;
	let mut i = 0;
	while i < lines.len() {
		let (Some(old), Some(new)) =
			(lines[i].strip_prefix("--- "), lines.get(i + 1).and_then(|l| l.strip_prefix("+++ ")))
		else {
			let note = lines[i].trim();
			if !note.is_empty() && !note.starts_with("diff ") {
				out.push(text(vec![span(note, "muted")]));
			}
			i += 1;
			continue;
		};
		let mut body = vec![lines[i].to_owned(), lines[i + 1].to_owned()];
		i += 2;
		let (mut added, mut removed) = (0, 0);
		while let Some((mut left, mut right)) = lines.get(i).and_then(|l| hunk(l)) {
			body.push(lines[i].to_owned());
			i += 1;
			while (left > 0 || right > 0) && i < lines.len() {
				let l = lines[i];
				match l.as_bytes().first() {
					Some(b'+') => {
						right = right.saturating_sub(1);
						added += 1;
						body.push(l.to_owned());
					},
					Some(b'-') => {
						left = left.saturating_sub(1);
						removed += 1;
						body.push(l.to_owned());
					},
					Some(b'\\') => body.push(l.to_owned()),
					_ => {
						left = left.saturating_sub(1);
						right = right.saturating_sub(1);
						body.push(format!(" {}", l.strip_prefix(' ').unwrap_or(l)));
					},
				}
				i += 1;
			}
			while let Some(l) = lines.get(i).filter(|l| l.starts_with('\\')) {
				body.push((*l).to_owned());
				i += 1;
			}
		}
		let path = match stamp(new) {
			"/dev/null" => stamp(old),
			path => path,
		};
		files += 1;
		let head = vec![
			build::path(path, ctx.cwd.as_deref()),
			span(" ", ""),
			span(format!("+{added}"), "ins"),
			span(" ", ""),
			span(format!("−{removed}"), "del"),
		];
		out.push(card(head, vec![build::diff(body.join("\n"), Some(path))]).prop("variant", "bare"));
	}
	if files == 0 {
		return None;
	}
	one(out)
}

/// Old and new line counts of a `@@ -a,b +c,d @@` hunk header.
fn hunk(line: &str) -> Option<(usize, usize)> {
	let rest = line.strip_prefix("@@ -")?;
	let (old, rest) = rest.split_once(" +")?;
	let (new, _) = rest.split_once(" @@")?;
	let count = |range: &str| match range.split_once(',') {
		Some((_, n)) => n.parse().ok(),
		None => range.parse::<usize>().ok().map(|_| 1),
	};
	Some((count(old)?, count(new)?))
}

/// The path of a `---`/`+++` header without its timestamp (after a tab,
/// which the screen expands to spaces).
fn stamp(header: &str) -> &str {
	if let Some((path, _)) = header.split_once('\t') {
		return path;
	}
	header
		.char_indices()
		.find(|&(i, c)| c == ' ' && shape(header[i..].trim_start().as_bytes(), b"9999-99-99"))
		.map_or(header, |(i, _)| &header[..i])
		.trim_end()
}

/// `view.json`: JSON documents (pretty or one per line) as a collapsible
/// tree, the program's error after them; `yq` YAML and `gron` statements as
/// code; `None` for raw strings and scalars.
fn json(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	status?;
	let lines: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
	let all = lines.join("\n");
	let end = documents(&all);
	let rest = all[end..].trim();
	let failed = rest
		.strip_prefix(ctx.program.as_str())
		.is_some_and(|r| r.starts_with(": "))
		|| rest.starts_with("Error: ");
	if !rest.is_empty() && !failed {
		return match ctx.program.as_str() {
			"yq" if end == 0 && lines.len() > 1 => Some(numbered(&lines, Some("yaml"), None)),
			"gron" if end == 0 => Some(numbered(&lines, Some("js"), None)),
			_ => None,
		};
	}
	let tree = parse::json_tree(&all[..end])?;
	if failed {
		Some(col(vec![tree, text(vec![span(rest, "error")])]))
	} else {
		Some(tree)
	}
}

/// Byte length of the JSON documents at the start of `text`.
fn documents(text: &str) -> usize {
	let mut stream = serde_json::Deserializer::from_str(text).into_iter::<Value>();
	let mut end = 0;
	while let Some(Ok(_)) = stream.next() {
		end = stream.byte_offset();
	}
	end
}

/// How a SQL shell prints its results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
	/// Box-drawn, ASCII, markdown, psql-aligned or dash-ruled tables.
	Aligned,
	/// One record per line, fields split by the separator.
	List,
	/// CSV records.
	Csv,
	/// JSON arrays of row objects.
	Json,
}

/// A SQL shell invocation's output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sql {
	/// The result format.
	mode:   Mode,
	/// Whether list and CSV output start with a header record.
	header: bool,
	/// The list-mode field separator.
	sep:    char,
}

impl Sql {
	/// The output format of `program`'s options, or `None` without a query
	/// on the command line (an interactive shell) or with a format this
	/// family doesn't read (`-line`, `-x`, `--html`, …).
	fn read(program: &str, args: &[String]) -> Option<Self> {
		match program {
			"sqlite3" | "duckdb" => lite(program == "duckdb", args),
			"psql" => psql(args),
			_ => mysql(args),
		}
	}
}

/// `sqlite3`/`duckdb` options (one or two dashes); a query must follow the
/// database (`db "sql"`) or come with duckdb's `-c`.
fn lite(duck: bool, args: &[String]) -> Option<Sql> {
	let mut sql =
		Sql { mode: if duck { Mode::Aligned } else { Mode::List }, header: duck, sep: '|' };
	let (mut operands, mut query) = (0, false);
	let mut it = args.iter();
	while let Some(arg) = it.next() {
		let Some(opt) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
			operands += 1;
			continue;
		};
		match opt {
			"header" | "headers" => sql.header = true,
			"noheader" => sql.header = false,
			"column" | "box" | "table" | "markdown" | "qbox" | "duckbox" => sql.mode = Mode::Aligned,
			"list" => (sql.mode, sql.sep) = (Mode::List, '|'),
			"tabs" => (sql.mode, sql.sep) = (Mode::List, '\t'),
			"csv" => (sql.mode, sql.header) = (Mode::Csv, sql.header || duck),
			"json" => sql.mode = Mode::Json,
			"separator" => {
				let mut chars = it.next()?.chars();
				sql.sep = chars.next()?;
				if chars.next().is_some() {
					return None;
				}
			},
			"c" | "s" if duck => {
				it.next()?;
				query = true;
			},
			"cmd" | "init" | "nullvalue" | "vfs" | "maxsize" | "mmap" | "pagecache" | "lookaside"
			| "heap" => {
				it.next()?;
			},
			"bail" | "batch" | "readonly" | "nofollow" | "safe" | "unsigned" | "no-stdin" => {},
			_ => return None,
		}
	}
	(query || operands >= 2).then_some(sql)
}

/// `psql` options: a query (`-c`, `-f`, `-l`) printed aligned (default) or
/// as `--csv`.
fn psql(args: &[String]) -> Option<Sql> {
	let long = [
		"command",
		"dbname",
		"file",
		"host",
		"port",
		"username",
		"variable",
		"set",
		"pset",
		"field-separator",
		"record-separator",
		"table-attr",
		"output",
		"log-file",
	];
	let mut sql = Sql { mode: Mode::Aligned, header: true, sep: '|' };
	let mut query = false;
	for arg in scan(args, "cdfhpUvPFRToL", &long)? {
		match arg {
			Arg::Short('c' | 'f', Some(_))
			| Arg::Long("command" | "file", Some(_))
			| Arg::Short('l', None)
			| Arg::Long("list", None) => {
				query = true;
			},
			Arg::Long("csv", None) => sql.mode = Mode::Csv,
			Arg::Short('A' | 'x' | 'H' | 't' | 'e' | 'a' | 'E' | 's' | 'o' | '?', _)
			| Arg::Long(
				"no-align" | "expanded" | "html" | "tuples-only" | "echo-queries" | "echo-all"
				| "echo-errors" | "echo-hidden" | "single-step" | "output",
				_,
			) => return None,
			Arg::Short('P', Some(v)) | Arg::Long("pset", Some(v)) if !v.starts_with("pager") => {
				return None;
			},
			_ => {},
		}
	}
	query.then_some(sql)
}

/// `mysql`/`mariadb` options: a query (`-e`) printed as a box table, or
/// tab-separated with `-B`/`-s`.
fn mysql(args: &[String]) -> Option<Sql> {
	let long = [
		"execute",
		"host",
		"user",
		"port",
		"database",
		"socket",
		"default-character-set",
		"protocol",
		"init-command",
		"defaults-file",
		"defaults-extra-file",
		"login-path",
	];
	let kept: Vec<String> = args
		.iter()
		.filter(|a| !a.starts_with("-p"))
		.cloned()
		.collect();
	let mut sql = Sql { mode: Mode::Aligned, header: true, sep: '\t' };
	let mut query = false;
	for arg in scan(&kept, "ehuPDS", &long)? {
		match arg {
			Arg::Short('e', Some(_)) | Arg::Long("execute", Some(_)) => query = true,
			Arg::Short('B' | 's', None) | Arg::Long("batch" | "silent", None) => sql.mode = Mode::List,
			Arg::Short('t', None) | Arg::Long("table", None) => sql.mode = Mode::Aligned,
			Arg::Short('E' | 'H' | 'X' | 'N' | 'G' | '?', _)
			| Arg::Long("vertical" | "html" | "xml" | "skip-column-names" | "help", _) => return None,
			_ => {},
		}
	}
	query.then_some(sql)
}

/// `view.sql`: each result set as a table with numeric columns end-aligned
/// and a row count; messages between them muted.
fn sql(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let status = status?;
	let fmt = Sql::read(&ctx.program, &ctx.args)?;
	let lines: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
	let first = lines
		.iter()
		.map(|l| l.trim_start())
		.find(|l| !l.is_empty())?;
	if fmt.mode == Mode::Aligned || first.starts_with(['┌', '╭', '+', '|']) {
		return results(&lines);
	}
	if status != 0 {
		return None;
	}
	let filled = || lines.iter().filter(|l| !l.is_empty());
	let rows: Vec<Vec<String>> = match fmt.mode {
		Mode::Json => return json_tables(&lines.join("\n")),
		Mode::Csv => records(&lines.join("\n"), ',')?,
		_ if fmt.sep == '\t' && !first.contains('\t') => filled().map(|l| untab(l)).collect(),
		_ => filled()
			.map(|l| l.split(fmt.sep).map(str::to_owned).collect())
			.collect(),
	};
	headed(rows, fmt.header)
}

/// Records as a table: the first one the header when `header`, else
/// unnamed columns; `None` when the records disagree on their width.
fn headed(mut rows: Vec<Vec<String>>, header: bool) -> Option<Node> {
	let width = rows.first()?.len();
	if rows.iter().any(|r| r.len() != width) {
		return None;
	}
	let head = if header {
		rows.remove(0)
	} else {
		vec![String::new(); width]
	};
	grid(head, rows)
}

/// `-json` output: each array of row objects as a table.
fn json_tables(all: &str) -> Option<Node> {
	let end = documents(all);
	if !all[end..].trim().is_empty() {
		return None;
	}
	let tables: Vec<Node> = serde_json::Deserializer::from_str(&all[..end])
		.into_iter::<Value>()
		.filter_map(|doc| match doc {
			Ok(v) => objects(&v),
			Err(e) => {
				tracing::debug!(error = %e, "cannot read a json document");
				None
			},
		})
		.collect();
	one(tables)
}

/// An array of row objects as a table, columns in the objects' key order.
fn objects(v: &Value) -> Option<Node> {
	let rows = v.as_array()?;
	let mut head: Vec<String> = Vec::new();
	for r in rows {
		for k in r.as_object()?.keys() {
			if !head.contains(k) {
				head.push(k.clone());
			}
		}
	}
	let cells: Vec<Vec<String>> = rows
		.iter()
		.map(|r| {
			head
				.iter()
				.map(|k| match r.get(k) {
					None | Some(Value::Null) => String::from("NULL"),
					Some(v) => scalar(v),
				})
				.collect()
		})
		.collect();
	grid(head, cells)
}

/// Tables in aligned output (box-drawn, ASCII, markdown, psql, dash-ruled)
/// with each run of lines between them as one passage of muted notes; `None`
/// without a table.
fn results(lines: &[&str]) -> Option<Node> {
	let mut out = Vec::new();
	let mut notes = Vec::new();
	let mut tables = 0;
	let mut i = 0;
	while i < lines.len() {
		if let Some((node, next)) = framed(lines, i).or_else(|| ruled(lines, i)) {
			if !notes.is_empty() {
				out.push(build::lines(std::mem::take(&mut notes)));
			}
			out.push(node);
			tables += 1;
			i = next;
			continue;
		}
		let note = lines[i].trim();
		if !note.is_empty() && !count_line(note) {
			notes.push(text(vec![span(note, "muted")]));
		}
		i += 1;
	}
	if tables == 0 {
		return None;
	}
	if !notes.is_empty() {
		out.push(build::lines(notes));
	}
	one(out)
}

/// Whether `line` is a shell's row-count footer (`(2 rows)`, `2 rows in set
/// (0.00 sec)`, `Empty set`).
fn count_line(line: &str) -> bool {
	(line.starts_with('(') && (line.ends_with(" rows)") || line.ends_with(" row)")))
		|| line.contains(" in set (")
		|| line.starts_with("Empty set")
}

/// Whether `line` is a frame rule (`├───┼───┤`, `+----+`, `|----|`).
fn frame_rule(line: &str) -> bool {
	let t = line.trim();
	!t.is_empty() && t.chars().all(|c| FRAME.contains(c)) && t.contains(['─', '━', '═', '-'])
}

/// Column ranges between the joints of frame rule `rule`.
fn joints(rule: &str) -> Vec<(usize, usize)> {
	let at: Vec<usize> = rule
		.chars()
		.enumerate()
		.filter(|&(_, c)| JOINTS.contains(c))
		.map(|(i, _)| i)
		.collect();
	at.array_windows().map(|&[a, b]| (a + 1, b)).collect()
}

/// Trimmed cells of `line` in character ranges `ranges`.
fn slice(line: &str, ranges: &[(usize, usize)]) -> Vec<String> {
	let chars: Vec<char> = line.chars().collect();
	ranges
		.iter()
		.map(|&(a, b)| {
			let a = a.min(chars.len());
			let b = b.clamp(a, chars.len());
			chars[a..b].iter().collect::<String>().trim().to_owned()
		})
		.collect()
}

/// A framed table (box-drawn, ASCII `+---+`, markdown `|---|`) starting at
/// line `at`: its node and the index after it. Header rows come before the
/// first rule under them (duckdb's type row is dropped); rows after a
/// closing `┴` rule are footer notes.
fn framed(lines: &[&str], at: usize) -> Option<(Node, usize)> {
	let starts = |l: &str| {
		l.trim_start()
			.starts_with(['┌', '╭', '├', '╞', '└', '╰', '+', '|', '│'])
	};
	let reference = lines[at..]
		.iter()
		.take_while(|l| starts(l))
		.find(|l| frame_rule(l))?;
	let ranges = joints(reference);
	if ranges.is_empty() {
		return None;
	}
	let (mut head, mut body, mut notes) = (Vec::new(), Vec::new(), Vec::new());
	let (mut in_head, mut footer) = (true, false);
	let mut j = at;
	while j < lines.len() && starts(lines[j]) {
		let l = lines[j];
		j += 1;
		if frame_rule(l) {
			if l.contains(['└', '╰']) {
				break;
			}
			if footer {
				continue;
			}
			if in_head {
				in_head = head.is_empty();
				continue;
			}
			if l.contains('┴') {
				footer = true;
				continue;
			}
			break;
		}
		if footer {
			notes.push(text(vec![span(l.trim().trim_matches(['│', '|']).trim(), "muted")]));
		} else if in_head {
			head.push(slice(l, &ranges));
		} else {
			body.push(slice(l, &ranges));
		}
	}
	if in_head {
		body = std::mem::take(&mut head);
	}
	let names = head
		.into_iter()
		.next()
		.unwrap_or_else(|| vec![String::new(); ranges.len()]);
	body.retain(|r| !r.iter().all(|c| matches!(c.as_str(), "·" | "…" | "...")));
	let table = grid(names, body)?;
	let node = if notes.is_empty() {
		table
	} else {
		col(vec![table, build::lines(notes)])
	};
	Some((node, j))
}

/// Column ranges of a psql rule (`----+------`, joints at `+`) or a dash
/// rule (`--  -----`, one column per run of dashes).
fn rule_ranges(rule: &str) -> Option<Vec<(usize, usize)>> {
	if !rule.starts_with('-') {
		return None;
	}
	if rule.bytes().all(|b| b == b'-' || b == b'+') {
		let mut ranges = Vec::new();
		let mut from = 0;
		for (i, b) in rule.bytes().enumerate() {
			if b == b'+' {
				ranges.push((from, i));
				from = i + 1;
			}
		}
		ranges.push((from, usize::MAX));
		return Some(ranges);
	}
	if rule.bytes().all(|b| b == b'-' || b == b' ') {
		let bytes = rule.as_bytes();
		let starts: Vec<usize> = (0..bytes.len())
			.filter(|&i| bytes[i] == b'-' && (i == 0 || bytes[i - 1] == b' '))
			.collect();
		let ranges = starts
			.iter()
			.enumerate()
			.map(|(k, &s)| (s, starts.get(k + 1).copied().unwrap_or(usize::MAX)))
			.collect();
		return Some(ranges);
	}
	None
}

/// A psql-aligned or dash-ruled (`sqlite3 -column`) table whose header is
/// line `at`: its node and the index after its rows.
fn ruled(lines: &[&str], at: usize) -> Option<(Node, usize)> {
	let ranges = rule_ranges(lines.get(at + 1)?)?;
	if lines[at].trim().is_empty() {
		return None;
	}
	let head = slice(lines[at], &ranges);
	let mut body = Vec::new();
	let mut j = at + 2;
	while let Some(&l) = lines.get(j) {
		let next_is_rule = lines.get(j + 1).is_some_and(|n| rule_ranges(n).is_some());
		if l.trim().is_empty() || count_line(l.trim()) || next_is_rule {
			break;
		}
		body.push(slice(l, &ranges));
		j += 1;
	}
	Some((grid(head, body)?, j))
}

/// Whether `column`/`csvlook` reads a file into a table: `column -t` (not
/// JSON, default output separator) or `csvlook`, with a file operand.
fn tabular(program: &str, args: &[String]) -> bool {
	let column = program == "column";
	let items = if column {
		let long = [
			"separator",
			"output-separator",
			"table-columns",
			"table-name",
			"table-order",
			"table-right",
			"table-hide",
			"table-wrap",
			"table-truncate",
			"table-noextreme",
			"tree",
			"tree-id",
			"tree-parent",
			"output-width",
			"table-columns-limit",
		];
		scan(args, "socNRHWEOrilpn", &long)
	} else {
		let long = [
			"delimiter",
			"quotechar",
			"escapechar",
			"encoding",
			"maxfieldsize",
			"skip-lines",
			"snifflimit",
			"max-rows",
			"max-columns",
			"max-column-width",
			"max-precision",
			"null-value",
			"date-format",
			"datetime-format",
			"locale",
		];
		scan(args, "dqpezKy", &long)
	};
	let Some(items) = items else {
		return false;
	};
	let (mut table, mut files) = (!column, 0);
	for item in items {
		match item {
			Arg::File(_) => files += 1,
			Arg::Short('t', None) | Arg::Long("table", None) if column => table = true,
			Arg::Short('J' | 'o' | 'x' | 'c', _)
			| Arg::Long("json" | "output-separator" | "fillrows", _)
				if column =>
			{
				return false;
			},
			_ => {},
		}
	}
	table && files > 0
}

/// `view.table`: `column -t` output split at its blank gutters under its
/// first line; `csvlook` output read as a markdown table.
fn tabled(lines: &[OutputLine], status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	if status? != 0 {
		return None;
	}
	let lines: Vec<&str> = lines
		.iter()
		.map(|l| l.text.as_str())
		.filter(|l| !l.trim().is_empty())
		.collect();
	if ctx.program == "csvlook" {
		return results(&lines);
	}
	let mut rows = gutters(&lines)?;
	let head = rows.remove(0);
	grid(head, rows)
}

/// Cells of whitespace-aligned lines, split at gutters: runs of two or more
/// character columns blank on every line. `None` for fewer than two columns.
fn gutters(lines: &[&str]) -> Option<Vec<Vec<String>>> {
	let rows: Vec<Vec<char>> = lines.iter().map(|l| l.chars().collect()).collect();
	let width = rows.iter().map(Vec::len).max()?;
	let mut starts = Vec::new();
	let mut run = 2;
	for x in 0..width {
		if rows.iter().all(|r| r.get(x).is_none_or(|&c| c == ' ')) {
			run += 1;
		} else {
			if run >= 2 {
				starts.push(x);
			}
			run = 0;
		}
	}
	if starts.len() < 2 {
		return None;
	}
	let ranges: Vec<(usize, usize)> = starts
		.iter()
		.enumerate()
		.map(|(k, &s)| (s, starts.get(k + 1).copied().unwrap_or(usize::MAX)))
		.collect();
	Some(lines.iter().map(|l| slice(l, &ranges)).collect())
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use aiden_term::Invocation;

	use super::*;
	use crate::testing::{self, find, recognize};

	/// Runs `line`'s view lens over `out`, finished with `status`.
	fn run(line: &str, out: &str, status: i32) -> Option<Node> {
		testing::view(lens(line), out, status)
	}

	/// The view lens of `line` (cwd `/tmp`).
	fn lens(line: &str) -> Box<dyn Lens> {
		let run = Invocation { line, typed: line, cwd: Some(Path::new("/tmp")) };
		open(&Command::parse(&run).expect("simple command")).expect("view lens")
	}

	/// Plain text of a span array.
	fn plain(spans: &Value) -> String {
		spans
			.as_array()
			.map_or_default(|a| a.iter().filter_map(|s| s["t"].as_str()).collect())
	}

	/// Headers, cell texts and alignments of table `n` in `node`.
	fn table_at(node: &Node, n: usize) -> (Vec<String>, Vec<Vec<String>>, Vec<String>) {
		let t = find(node, "table")[n];
		let cols = t["p"]["cols"].as_array().expect("cols");
		let heads = cols
			.iter()
			.map(|c| c["head"].as_str().expect("head").to_owned())
			.collect();
		let aligns = cols
			.iter()
			.map(|c| c["align"].as_str().expect("align").to_owned())
			.collect();
		let rows = t["p"]["rows"]
			.as_array()
			.expect("rows")
			.iter()
			.map(|r| {
				cols
					.iter()
					.map(|c| plain(&r["cells"][c["id"].as_str().expect("id")]))
					.collect()
			})
			.collect();
		(heads, rows, aligns)
	}

	/// Plain texts of every `text` node in `node`.
	fn texts(node: &Node) -> Vec<String> {
		find(node, "text")
			.iter()
			.map(|t| plain(&t["p"]["spans"]))
			.collect()
	}

	/// `rows` as owned strings.
	fn owned(rows: &[&[&str]]) -> Vec<Vec<String>> {
		rows
			.iter()
			.map(|r| r.iter().map(|c| (*c).to_owned()).collect())
			.collect()
	}

	#[test]
	fn recognizes_viewers_and_declines_what_they_cannot_read() {
		for (line, id) in [
			("cat src/main.rs", "view.file"),
			("cat -n notes.txt", "view.file"),
			("bat -p src/main.rs", "view.file"),
			("head -n 5 a.txt b.txt", "view.file"),
			("tail -n +20 log.txt", "view.file"),
			("tail -F app.log", "view.follow"),
			("diff -u old.txt new.txt", "view.diff"),
			("diff -ruN a b", "view.diff"),
			("jq . data.json", "view.json"),
			("sqlite3 app.db 'select 1'", "view.sql"),
			("sqlite3 -box app.db 'select 1'", "view.sql"),
			("psql -d app -c 'select 1'", "view.sql"),
			("mysql -psecret -e 'select 1' app", "view.sql"),
			("duckdb -c 'select 1'", "view.sql"),
			("column -t -s, data.csv", "view.table"),
			("csvlook data.csv", "view.table"),
		] {
			assert_eq!(recognize(line).as_deref(), Some(id), "{line}");
		}
		for line in [
			"cat",
			"cat a.txt b.txt",
			"cat -v a.txt",
			"cat -",
			"cat photo.png",
			"head -c 100 a.txt",
			"head -q a.txt b.txt",
			"bat -A a.txt",
			"tail -f",
			"diff old.txt new.txt",
			"diff -y -u a b",
			"diff -u a",
			"sqlite3 app.db",
			"sqlite3 -line app.db 'select 1'",
			"psql -d app",
			"psql -x -c 'select 1'",
			"mysql app",
			"column data.txt",
			"column -t",
		] {
			assert_eq!(recognize(line).as_deref(), None, "{line}");
		}
	}

	#[test]
	fn files_show_as_code_by_extension_numbered_from_their_first_line() {
		let rs =
			run("cat lib.rs", include_str!("../tests/fixtures/view/cat_rs.txt"), 0).expect("view");
		assert_eq!(
			(rs["k"].as_str(), rs["p"]["lang"].as_str(), rs["p"]["start"].as_u64()),
			(Some("code"), Some("rs"), Some(1))
		);
		let text = rs["p"]["text"].as_str().expect("text");
		assert!(text.starts_with("//! Aiden Surface Protocol documents rendered natively."));
		assert_eq!(
			text.lines().count(),
			include_str!("../tests/fixtures/view/cat_rs.txt")
				.lines()
				.count()
		);

		let numbered =
			run("cat -n old.txt", include_str!("../tests/fixtures/view/cat_n.txt"), 0).expect("view");
		assert_eq!(numbered["p"]["text"], "alpha\nbeta\ngamma\ndelta");

		let tail = run("tail -n 2 old.txt", "gamma\ndelta\n", 0).expect("view");
		assert!(tail["p"].get("start").is_none() && tail["p"].get("numbers").is_none());
		let counted = run("tail -n +3 old.txt", "gamma\ndelta\n", 0).expect("view");
		assert_eq!(counted["p"]["start"], 3);
	}

	#[test]
	fn json_markdown_and_partial_files_pick_their_view() {
		let json = include_str!("../tests/fixtures/view/cat_json.txt");
		assert_eq!(run("cat c.json", json, 0).expect("view")["k"], "tree");
		let head: String = json.lines().take(3).flat_map(|l| [l, "\n"]).collect();
		let partial = run("head -n 3 c.json", &head, 0).expect("view");
		assert_eq!(
			(partial["k"].as_str(), partial["p"]["lang"].as_str()),
			(Some("code"), Some("json"))
		);

		let md = run("cat r.md", include_str!("../tests/fixtures/view/cat_md.txt"), 0).expect("view");
		assert_eq!(md["k"], "md");
		assert_eq!(md["p"]["text"], "# Title\n\nSome *text* here.\n\n- one\n- two");
	}

	#[test]
	fn csv_tables_keep_quoted_separators_quotes_and_newlines() {
		let node =
			run("cat a.csv", include_str!("../tests/fixtures/view/cat_csv.txt"), 0).expect("view");
		let (heads, rows, aligns) = table_at(&node, 0);
		assert_eq!(heads, ["name", "qty", "note"]);
		assert_eq!(
			rows,
			owned(&[&["widget", "3", "red, large"], &["gadget", "12", "says \"hi\""], &[
				"multi\nline",
				"7",
				"plain"
			]])
		);
		assert_eq!(aligns, ["start", "end", "start"]);
		assert!(texts(&node).contains(&String::from("3 rows")));

		let tail = run("tail -n 2 a.csv", "gadget,12,x\nbolt,1,y\n", 0).expect("view");
		assert_eq!(tail["k"], "code", "no header row without the file's first line");
		let unclosed = run("cat b.csv", "a,b\n\"open,1\n", 0).expect("view");
		assert_eq!(unclosed["k"], "code");
	}

	#[test]
	fn tsv_fields_survive_the_screens_tab_expansion() {
		let node =
			run("cat b.tsv", include_str!("../tests/fixtures/view/cat_tsv.txt"), 0).expect("view");
		let (heads, rows, aligns) = table_at(&node, 0);
		assert_eq!(heads, ["id", "path", "size"]);
		assert_eq!(rows, owned(&[&["1", "src/main.rs", "1204"], &["2", "src/lib.rs", "88"]]));
		assert_eq!(aligns, ["end", "start", "end"]);
		assert_eq!(
			untab(&format!("a{}b", " ".repeat(15))),
			["a", "", "b"],
			"two tabs from column 1 reach column 16"
		);
	}

	#[test]
	fn head_of_several_files_is_a_section_per_file() {
		let node =
			run("head -n 3 old.txt new.txt", include_str!("../tests/fixtures/view/head_multi.txt"), 0)
				.expect("view");
		let sections = find(&node, "section");
		let heads: Vec<String> = sections.iter().map(|s| plain(&s["p"]["head"])).collect();
		assert_eq!(heads, ["old.txt", "new.txt"]);
		let codes: Vec<&str> = find(&node, "code")
			.iter()
			.filter_map(|c| c["p"]["text"].as_str())
			.collect();
		assert_eq!(codes, ["alpha\nbeta\ngamma", "alpha\nBETA\ngamma"]);
	}

	#[test]
	fn bat_decorations_are_stripped_back_to_source() {
		let full =
			run("bat old.txt", include_str!("../tests/fixtures/view/bat_full.txt"), 0).expect("view");
		assert_eq!(full["p"]["text"], "alpha\nbeta\ngamma\ndelta");
		let numbers =
			run("bat --style=numbers r.md", include_str!("../tests/fixtures/view/bat_numbers.txt"), 0)
				.expect("view");
		assert_eq!(numbers["p"]["text"], "# Title\n\nSome *text* here.\n\n- one\n- two");
		let wrapped = run("bat old.txt", "───┬───\n 1 │ a long\n   │  line\n 2 │ b\n───┴───\n", 0)
			.expect("view");
		assert_eq!(wrapped["p"]["text"], "a long line\nb");
		let plain = run("bat -p old.txt", include_str!("../tests/fixtures/view/bat_plain.txt"), 0)
			.expect("view");
		assert_eq!(plain["p"]["text"], "alpha\nbeta\ngamma\ndelta");
	}

	#[test]
	fn binary_output_and_bare_complaints_unwrap() {
		assert!(run("cat blob", "\u{FFFD}\u{FFFD}ELF\u{FFFD}\u{FFFD}\u{FFFD}\n", 0).is_none());
		assert!(run("cat nope.txt", "cat: nope.txt: No such file or directory\n", 1).is_none());
		let partly = run(
			"head a.txt nope.txt",
			"==> a.txt <==\nx\nhead: nope.txt: No such file or directory\n",
			1,
		)
		.expect("view");
		assert_eq!(find(&partly, "code")[0]["p"]["text"], "x");
		assert!(
			find(&partly, "text")
				.iter()
				.any(|t| t["p"]["spans"][0]["s"] == "error")
		);
		let mut running = lens("cat a.txt");
		for line in testing::lines("fn main() {}\n") {
			running.line(&line);
		}
		assert!(running.view().is_none(), "files show once complete");
	}

	#[test]
	fn follow_badges_levels_mutes_timestamps_and_updates_live() {
		let node =
			run("tail -f app.log", include_str!("../tests/fixtures/view/tail_follow.txt"), 130)
				.expect("view");
		let rows = find(&node, "row");
		let badges: Vec<(&str, &str)> = rows
			.iter()
			.map(|r| {
				(
					r["c"][0]["p"]["text"].as_str().unwrap_or(""),
					r["c"][0]["p"]["tone"].as_str().unwrap_or(""),
				)
			})
			.collect();
		assert_eq!(badges, [
			("INFO", "info"),
			("WARN", "warning"),
			("ERROR", "error"),
			("DEBUG", "muted"),
			("ERROR", "error")
		]);
		let first = &rows[0]["c"][1]["p"]["spans"];
		assert_eq!(
			(first[0]["t"].as_str(), first[0]["s"].as_str()),
			(Some("2026-09-30T10:00:01Z"), Some("muted"))
		);
		let messages: Vec<String> = rows
			.iter()
			.map(|r| plain(&r["c"][1]["p"]["spans"]))
			.collect();
		assert_eq!(messages[0], "2026-09-30T10:00:01Z server started on :8080");
		assert_eq!(messages[3], "2026-09-30T10:00:04Z retrying");
		assert_eq!(messages[4], "2026-09-30T10:00:05Z gave up");

		let mut live = lens("tail -F app.log");
		for line in testing::lines("Sep 30 10:00:01 host [warn] disk low\nplain line\n") {
			live.line(&line);
		}
		let view = live.view().expect("live view");
		assert_eq!(find(&view, "badge")[0]["p"]["text"], "WARN");
		assert_eq!(texts(&view), ["Sep 30 10:00:01 host disk low", "plain line"]);
	}

	#[test]
	fn unified_diff_is_a_bare_card_per_file() {
		let one =
			run("diff -u old.txt new.txt", include_str!("../tests/fixtures/view/diff_u.txt"), 1)
				.expect("view");
		assert_eq!((one["k"].as_str(), one["p"]["variant"].as_str()), (Some("card"), Some("bare")));
		assert_eq!(plain(&one["p"]["head"]), "new.txt +2 −1");
		let diff = &find(&one, "diff")[0]["p"];
		assert_eq!(diff["path"], "new.txt");
		assert!(
			diff["text"]
				.as_str()
				.expect("text")
				.contains("@@ -1,4 +1,5 @@\n alpha\n-beta\n+BETA")
		);

		let tree = run("diff -r -u d1 d2", include_str!("../tests/fixtures/view/diff_ru.txt"), 1)
			.expect("view");
		let paths: Vec<&str> = find(&tree, "diff")
			.iter()
			.filter_map(|d| d["p"]["path"].as_str())
			.collect();
		assert_eq!(paths, ["d2/x.txt", "d2/y.txt"]);

		let blank =
			run("diff -u a b", "--- a\n+++ b\n@@ -1,3 +1,3 @@\n x\n \n-y\n+z\nOnly in d1: z.txt\n", 1)
				.expect("view");
		assert!(
			find(&blank, "diff")[0]["p"]["text"]
				.as_str()
				.expect("text")
				.ends_with(" x\n \n-y\n+z")
		);
		assert_eq!(texts(&blank), ["Only in d1: z.txt"]);
		assert!(run("diff -u a b", "", 0).is_none(), "identical files");
	}

	#[test]
	fn json_documents_become_a_tree_and_raw_strings_unwrap() {
		let pretty =
			run("jq . a.json", include_str!("../tests/fixtures/view/jq_multi.txt"), 0).expect("view");
		assert_eq!(pretty["k"], "tree");
		assert_eq!(pretty["p"]["nodes"].as_array().map(Vec::len), Some(2));
		assert_eq!(
			run("jq -c . a.json", include_str!("../tests/fixtures/view/jq_compact.txt"), 0)
				.expect("view")["k"],
			"tree"
		);
		assert!(
			run("jq -r .a a.json", include_str!("../tests/fixtures/view/jq_raw.txt"), 0).is_none()
		);
		assert!(run("jq .n a.json", "1\n2\n", 0).is_none(), "scalars read fine as plain output");

		let failed = run(
			"jq .a.b a.json",
			"{\"a\":1}\njq: error (at <stdin>:1): Cannot index number with \"b\"\n",
			5,
		)
		.expect("view");
		assert_eq!(find(&failed, "tree").len(), 1);
		assert!(texts(&failed)[0].starts_with("jq: error"));

		let yaml = run("yq .spec deploy.yaml", "name: web\nports:\n  - 80\n", 0).expect("view");
		assert_eq!((yaml["k"].as_str(), yaml["p"]["lang"].as_str()), (Some("code"), Some("yaml")));
	}

	#[test]
	fn sqlite_formats_read_as_the_same_table() {
		let sql = "'select * from t'";
		for (flags, fixture, heads) in [
			("", include_str!("../tests/fixtures/view/sqlite_list.txt"), ["", "", ""]),
			("-header -column", include_str!("../tests/fixtures/view/sqlite_header_column.txt"), [
				"id", "name", "score",
			]),
			("-box", include_str!("../tests/fixtures/view/sqlite_box.txt"), ["id", "name", "score"]),
			("-table", include_str!("../tests/fixtures/view/sqlite_table.txt"), [
				"id", "name", "score",
			]),
			("-markdown", include_str!("../tests/fixtures/view/sqlite_markdown.txt"), [
				"id", "name", "score",
			]),
		] {
			let node = run(&format!("sqlite3 {flags} :memory: {sql}"), fixture, 0).expect(flags);
			let (h, rows, aligns) = table_at(&node, 0);
			assert_eq!(h, heads, "{flags}");
			assert_eq!(rows, owned(&[&["1", "ann", "9.5"], &["2", "bob", "12.25"]]), "{flags}");
			assert_eq!(aligns, ["end", "start", "end"], "{flags}");
			assert!(texts(&node).contains(&String::from("2 rows")), "{flags}");
		}

		let csv = run(
			&format!("sqlite3 -csv -header :memory: {sql}"),
			include_str!("../tests/fixtures/view/sqlite_csv.txt"),
			0,
		)
		.expect("csv");
		let (heads, rows, _) = table_at(&csv, 0);
		assert_eq!(heads, ["x", "y"]);
		assert_eq!(rows, owned(&[&["a,b", "2"], &["q\"t", "3"]]));

		let json = run(
			&format!("sqlite3 -json :memory: {sql}"),
			include_str!("../tests/fixtures/view/sqlite_json.txt"),
			0,
		)
		.expect("json");
		let (heads, rows, _) = table_at(&json, 0);
		assert_eq!(heads, ["id", "name", "note"]);
		assert_eq!(rows, owned(&[&["1", "ann", "NULL"]]));

		assert!(
			run(&format!("sqlite3 :memory: {sql}"), "1|a\n2\n", 0).is_none(),
			"ragged list output"
		);
		assert!(
			run(&format!("sqlite3 :memory: {sql}"), "Parse error near line 1: no such table: t\n", 1)
				.is_none()
		);
	}

	#[test]
	fn psql_mysql_and_duckdb_tables() {
		let psql = run("psql -c 'select …'", include_str!("../tests/fixtures/view/psql.txt"), 0)
			.expect("psql");
		let (heads, rows, aligns) = table_at(&psql, 0);
		assert_eq!(heads, ["id", "name", "score", "note"]);
		assert_eq!(rows, owned(&[&["1", "ann", "9.5", ""], &["22", "bob smith", "12.25", "x"]]));
		assert_eq!(aligns, ["end", "start", "end", "start"]);
		assert_eq!(texts(&psql), ["2 rows"]);

		let multi = run(
			"psql -c 'select 1' -c 'select 2'",
			include_str!("../tests/fixtures/view/psql_multi.txt"),
			0,
		)
		.expect("psql");
		assert_eq!(table_at(&multi, 0).0, ["n"]);
		let (heads, rows, _) = table_at(&multi, 1);
		assert_eq!(heads, ["letter", "x"]);
		assert_eq!(rows, owned(&[&["a", "2.5"]]));

		let mysql =
			run("mysql -e 'select …' app", include_str!("../tests/fixtures/view/mysql.txt"), 0)
				.expect("mysql");
		let (heads, rows, aligns) = table_at(&mysql, 0);
		assert_eq!(heads, ["id", "name", "score"]);
		assert_eq!(rows[2], ["3", "NULL", "NULL"]);
		assert_eq!(aligns, ["end", "start", "end"], "NULLs don't make a column textual");
		let null = &find(&mysql, "table")[0]["p"]["rows"][2]["cells"]["c1"][0];
		assert_eq!(null["s"], "muted");

		let duck = run("duckdb -c 'select …'", include_str!("../tests/fixtures/view/duckdb.txt"), 0)
			.expect("duckdb");
		let (heads, rows, _) = table_at(&duck, 0);
		assert_eq!(heads, ["id", "name", "score"], "type row dropped");
		assert_eq!(
			rows,
			owned(&[&["1", "ann", "9.5"], &["2", "bob", "12.25"]]),
			"elision row dropped"
		);
		assert!(texts(&duck).contains(&String::from("2000 rows (2 shown)")));
	}

	#[test]
	fn column_and_csvlook_tables() {
		let column =
			run("column -t data.txt", include_str!("../tests/fixtures/view/column_t.txt"), 0)
				.expect("column");
		let (heads, rows, aligns) = table_at(&column, 0);
		assert_eq!(heads, ["NAME", "SIZE", "KIND"]);
		assert_eq!(rows, owned(&[&["alpha", "12", "dir"], &["beta", "3400", "file"]]));
		assert_eq!(aligns, ["start", "end", "start"]);

		let look = run("csvlook a.csv", include_str!("../tests/fixtures/view/csvlook.txt"), 0)
			.expect("csvlook");
		let (heads, rows, _) = table_at(&look, 0);
		assert_eq!(heads, ["name", "qty", "note"]);
		assert_eq!(rows, owned(&[&["widget", "3", "red, large"], &["gadget", "12", "says \"hi\""]]));
		assert!(run("column -t data.txt", "single\ncolumn\n", 0).is_none());
	}
}
