//! Search shapes in omp's vocabulary: `grep` (Claude `Grep`, Codex search
//! commands; omp's `grep.ts` and `grouped-file-output.ts`), `glob` (Claude
//! `Glob` / `LS`, Codex `List files …` commands; omp's `glob.ts`) and `find`
//! (Codex fuzzy file search; omp's `find.ts`). All three are inline.

use std::{collections::HashSet, path::Path};

use serde_json::Value;
use aiden_acp::acp;
use aiden_sdk::ui::{self, BadgeSpec, Node, Span};

use super::{
	Card, Clamp, Cx, FileRow, NumLine, display_path, file_href, file_row, input, input_bool,
	lang_of, line_href, note_text, numbered_code, output_text, plain_title, search_file, stats_text,
	tool_response,
};
use crate::{
	model::{Tool, ToolStatus},
	msg::Msg,
};

/// Files a collapsed grep shows (`NATIVE_COLLAPSED_FILES`).
const COLLAPSED_FILES: usize = 2;
/// Files a glob lists as rows; more wrap as chips (`NATIVE_LIST_MAX`).
const LIST_MAX: usize = 6;
/// Hits a collapsed find shows (`COLLAPSED_HITS`).
const COLLAPSED_HITS: usize = 5;

/// omp's grep: `Grep` · the pattern; before a result the scope and flags as
/// meta, after it `N matches · M files` and `in <scope>`; the matches
/// grouped per file (`omp.tool.search.file`: file row with a count chip,
/// numbered code with the match lines marked), only the first two files
/// while collapsed; files-with-matches output as file rows, counts as rows
/// with count chips; `0 matches` as a warning. Inline, 12-line preview.
pub(super) fn grep(tool: &Tool, cx: &Cx<'_>) -> Card {
	let (title_query, title_scope) = codex_search(&tool.title);
	let mut card = Card::new(aiden_i18n::tr!("view_tools_search.grep").into_owned(), "pattern");
	card.inline = true;
	card.preview = Some(Clamp::Lines(12));
	card.target = Some(
		input(tool, "pattern")
			.map(str::to_owned)
			.or(title_query)
			.unwrap_or_else(|| "?".to_owned()),
	);
	let scope = input(tool, "path")
		.map(|p| display_path(Path::new(p), cx.cwd))
		.or(title_scope)
		.or_else(|| tool.locations.first().map(|l| location_label(l, cx)))
		.map(|s| format!("in {s}"));
	let exit = tool
		.raw_output
		.as_ref()
		.and_then(|o| o.get("exit_code"))
		.and_then(Value::as_i64);
	let text = output_text(tool);
	// A Codex search that found nothing exits 1 and fails.
	let empty_exit = tool.status == ToolStatus::Error && exit == Some(1) && text.is_none();
	if !(tool.status == ToolStatus::Done || empty_exit) {
		card.meta.extend(scope.into_iter().map(Into::into));
		if input_bool(tool, "-i") == Some(true) {
			card.meta.push("case:insensitive".into());
		}
		for (key, label) in [("glob", "glob"), ("type", "type")] {
			if let Some(v) = input(tool, key) {
				card.meta.push(format!("{label}:{v}").into());
			}
		}
		return card;
	}
	let found = if empty_exit {
		Found::Nothing
	} else {
		found(tool, text.as_deref().unwrap_or(""))
	};
	let response = tool_response(tool);
	let count = |key: &str| response.and_then(|r| r.get(key)).and_then(Value::as_u64);
	let mut counts = |matches: Option<u64>, files: usize| {
		let files = aiden_i18n::tr!("counts.files", count = files);
		card.meta.push(match matches {
			Some(m) => {
				format!("{} · {files}", aiden_i18n::tr!("counts.matches", count = m as usize)).into()
			},
			None => files.into(),
		});
		card.meta.extend(scope.clone().map(Into::into));
	};
	let expanded = cx.fold(&tool.id) == Some(false);
	match found {
		Found::Nothing => {
			card.meta.push(
				aiden_i18n::tr!("view_tools_search.0_matches")
					.into_owned()
					.into(),
			);
			card.meta.extend(scope.clone().map(Into::into));
			card.tone = Some("warning");
			if empty_exit {
				// The call failed; say why, or `node` shows a failure.
				card
					.body
					.push(note_text(aiden_i18n::tr!("view_tools_search.no_matches")));
			}
		},
		Found::Files(files) => {
			counts(None, count("numFiles").map_or(files.len(), |n| n as usize));
			card.body.push(file_list(&files, cx, true));
		},
		Found::Counts(rows) => {
			let total = count("numMatches").unwrap_or_else(|| rows.iter().map(|(_, n)| n).sum());
			counts(Some(total), count("numFiles").map_or(rows.len(), |n| n as usize));
			let rows = rows.iter().map(|(path, n)| {
				let shown = display_path(Path::new(path), cx.cwd);
				file_row(&shown, FileRow {
					chip: Some((
						n.to_string(),
						Some(aiden_i18n::tr!("counts.matches", count = *n as usize)),
					)),
					href: Some(file_href(Path::new(path), cx.cwd)),
					..FileRow::default()
				})
			});
			card.body.push(
				ui::col()
					.key("files")
					.role("omp.tool.files")
					.gap("none")
					.children(rows)
					.into(),
			);
		},
		Found::Lines { loose, groups } => {
			let marks = groups
				.iter()
				.flat_map(|g| &g.lines)
				.chain(&loose)
				.filter(|l| l.mark)
				.count();
			let marks = marks + groups.iter().map(|g| g.plain.len()).sum::<usize>();
			counts(Some(marks as u64), groups.len());
			card.body.extend(numbered_code(&loose, None));
			let shown = if expanded {
				groups.len()
			} else {
				groups.len().min(COLLAPSED_FILES)
			};
			for group in &groups[..shown] {
				card.body.push(group.node(cx));
			}
			let hidden = groups.len() - shown;
			if hidden > 0 {
				card
					.body
					.extend(foot(&aiden_i18n::tr!("counts.more_files", count = hidden)));
			}
		},
		Found::Text(text) => {
			card.body.push(ui::code(text).key("p0").into());
		},
	}
	if response
		.and_then(|r| r.get("appliedLimit"))
		.is_some_and(|v| !v.is_null())
		|| text
			.as_deref()
			.is_some_and(|t| t.contains("[Showing results with pagination"))
	{
		card.badges.push(truncated_badge());
	}
	card
}

/// omp's glob: `Glob` · the pattern (`LS`: the directory; Codex: the listed
/// path); `N files` and `in <scope>` once settled; the files as rows (≤ 6)
/// or a wrap of chips; `0 files` as a warning; a `truncated` badge and
/// footnote. Inline, 8-line preview.
pub(super) fn glob(tool: &Tool, cx: &Cx<'_>) -> Card {
	let ls = tool
		.given
		.as_deref()
		.is_some_and(|g| g.eq_ignore_ascii_case("ls") || g.eq_ignore_ascii_case("list_directory"));
	let codex = tool.raw_input.is_none() && tool.title.starts_with("List files");
	let mut card = Card::new(aiden_i18n::tr!("view_tools_search.glob").into_owned(), "pattern");
	card.inline = true;
	card.preview = Some(Clamp::Lines(8));
	let path = input(tool, "path").map(|p| display_path(Path::new(p), cx.cwd));
	let (target, scope) = if codex {
		(codex_list(&tool.title), None)
	} else if ls {
		(path, None)
	} else {
		(input(tool, "pattern").map(str::to_owned), path)
	};
	card.target = Some(
		target
			.or_else(|| tool.locations.first().map(|l| location_label(l, cx)))
			.or_else(|| plain_title(tool).filter(|_| !codex))
			.unwrap_or_else(|| "*".to_owned()),
	);
	let scope = scope.map(|s| format!("in {s}"));
	if tool.status != ToolStatus::Done {
		if !tool.status.settled() {
			card.meta.extend(scope.map(Into::into));
		}
		return card;
	}
	let response = tool_response(tool);
	let text = output_text(tool).unwrap_or_default();
	let mut truncated = response
		.and_then(|r| r.get("truncated"))
		.and_then(Value::as_bool)
		.unwrap_or(false);
	let tree;
	let files: Vec<&str> = if let Some(names) = response
		.and_then(|r| r.get("filenames"))
		.and_then(Value::as_array)
	{
		names.iter().filter_map(Value::as_str).collect()
	} else if ls && let Some(entries) = ls_tree(&text) {
		tree = entries;
		tree.iter().map(String::as_str).collect()
	} else if let Some(entries) = grouped_tree(&text) {
		tree = entries;
		tree.iter().map(String::as_str).collect()
	} else {
		let mut files = Vec::new();
		for line in xutf::lines_str(&text, xutf::LineEnds::Lf)
			.map(|line| line.text().trim())
			.filter(|l| !l.is_empty())
		{
			if line.starts_with("(Results are truncated") {
				truncated = true;
			} else if !(line.starts_with("No files found") || line.starts_with("No files matching")) {
				files.push(line);
			}
		}
		files
	};
	if codex && files.iter().any(|f| long_listing(f)) {
		card
			.body
			.push(ui::ansi(text.trim_end()).key("output").into());
		return card;
	}
	if files.is_empty() {
		card.meta.push(
			aiden_i18n::tr!("view_tools_search.0_files")
				.into_owned()
				.into(),
		);
		card.meta.extend(scope.map(Into::into));
		card.tone = Some("warning");
		return card;
	}
	let n = response
		.and_then(|r| r.get("numFiles"))
		.and_then(Value::as_u64)
		.map_or(files.len(), |n| n as usize);
	card
		.meta
		.push(aiden_i18n::tr!("counts.files", count = n).into());
	card.meta.extend(scope.map(Into::into));
	card.body.push(file_list(&files, cx, !codex));
	if truncated {
		card.badges.push(truncated_badge());
		card
			.body
			.extend(foot(&format!("truncated: limit {} results", files.len())));
	}
	card
}

/// omp's find over Codex's fuzzy file search: `Find` · the query, `N hits`;
/// one `omp.tool.find.hit` per file found (its linked file row), the first
/// five while collapsed; `0 hits` as a warning. Inline, 12-line preview.
pub(super) fn find(tool: &Tool, cx: &Cx<'_>) -> Card {
	let mut card = Card::new(aiden_i18n::tr!("view_tools_search.find").into_owned(), "query");
	card.inline = true;
	card.target = Some(
		input(tool, "query")
			.map(str::to_owned)
			.or_else(|| codex_search(&tool.title).0)
			.unwrap_or_default(),
	);
	// Each file once, at the first line a location names in it.
	let mut hits: Vec<(&Path, Option<u32>)> = Vec::new();
	for loc in &tool.locations {
		match hits
			.iter_mut()
			.find(|(path, _)| *path == loc.path.as_path())
		{
			Some((_, line)) => *line = line.or(loc.line),
			None => hits.push((&loc.path, loc.line)),
		}
	}
	if hits.is_empty() {
		if tool.status == ToolStatus::Done {
			card.meta.push(
				aiden_i18n::tr!("view_tools_search.0_hits")
					.into_owned()
					.into(),
			);
			card.tone = Some("warning");
		}
		return card;
	}
	card.preview = Some(Clamp::Lines(12));
	card
		.meta
		.push(aiden_i18n::tr!("counts.hits", count = hits.len()).into());
	let expanded = cx.fold(&tool.id) == Some(false);
	let shown = if expanded {
		hits.len()
	} else {
		hits.len().min(COLLAPSED_HITS)
	};
	for &(hit, line) in &hits[..shown] {
		let rel = display_path(hit, cx.cwd);
		let range = line.map(|l| format!(":{l}"));
		let row = file_row(&rel, FileRow {
			range: range.as_deref(),
			href: Some(line_href(file_href(hit, cx.cwd), line)),
			key: Some("hit".to_owned()),
			..FileRow::default()
		});
		card.body.push(
			ui::col()
				.key(rel)
				.role("omp.tool.find.hit")
				.gap("xs")
				.child(row)
				.into(),
		);
	}
	let hidden = hits.len() - shown;
	if hidden > 0 {
		card
			.body
			.extend(foot(&aiden_i18n::tr!("counts.more_hits", count = hidden)));
	}
	card
}

/// A location as a head shows it: its display path, `:line` when it names
/// one.
fn location_label(location: &acp::ToolCallLocation, cx: &Cx<'_>) -> String {
	let path = display_path(&location.path, cx.cwd);
	match location.line {
		Some(line) => format!("{path}:{line}"),
		None => path,
	}
}

// ---------------------------------------------------------------------------
// Grep output
// ---------------------------------------------------------------------------

/// One file's lines in grep output.
struct Group<'a> {
	/// The path as printed.
	path:  &'a str,
	/// Numbered lines (matches marked, context not; `n: None` at `--`).
	lines: Vec<NumLine<'a>>,
	/// Unnumbered match lines (`-n` off).
	plain: Vec<&'a str>,
}

impl<'a> Group<'a> {
	/// An empty group for `path`.
	const fn new(path: &'a str) -> Self {
		Self { path, lines: Vec::new(), plain: Vec::new() }
	}

	/// omp's per-file grouped output; unnumbered lines as plain `code` under
	/// the file row.
	fn node(&self, cx: &Cx<'_>) -> Node<Msg> {
		let shown = display_path(Path::new(self.path), cx.cwd);
		let href = Some(file_href(Path::new(self.path), cx.cwd));
		if self.plain.is_empty() {
			return search_file(&shown, href, &self.lines);
		}
		let count = self.plain.len();
		let row = file_row(&shown, FileRow {
			chip: Some((count.to_string(), Some(aiden_i18n::tr!("counts.matches", count = count)))),
			href,
			key: Some("file".to_owned()),
			..FileRow::default()
		});
		let mut code = ui::code(self.plain.join("\n")).key("p0");
		if let Some(lang) = lang_of(Path::new(self.path)) {
			code = code.lang(lang);
		}
		ui::col()
			.key(format!("f:{shown}"))
			.role("omp.tool.search.file")
			.gap("xs")
			.child(row)
			.child(code)
			.into()
	}
}

/// What a search printed.
enum Found<'a> {
	/// No matches.
	Nothing,
	/// The files with matches.
	Files(Vec<&'a str>),
	/// Matches per file.
	Counts(Vec<(&'a str, u64)>),
	/// Matching lines: those before any file, and per file.
	Lines {
		/// Lines no file owns.
		loose:  Vec<NumLine<'a>>,
		/// Per file, in order of appearance.
		groups: Vec<Group<'a>>,
	},
	/// Output none of the above.
	Text(&'a str),
}

/// The search's result: Claude's structured `toolResponse` (`mode`,
/// `filenames`, `content`) first, else `text` read by the call's
/// `output_mode` (Claude's default lists files), else by its shape (Codex).
fn found<'a>(tool: &'a Tool, text: &'a str) -> Found<'a> {
	let response = tool_response(tool);
	let mode = response
		.and_then(|r| r.get("mode"))
		.and_then(Value::as_str)
		.or_else(|| input(tool, "output_mode"))
		.or_else(|| {
			tool
				.given
				.as_deref()
				.is_some_and(|g| g.eq_ignore_ascii_case("grep"))
				.then_some("files_with_matches")
		});
	if mode == Some("files_with_matches")
		&& let Some(names) = response
			.and_then(|r| r.get("filenames"))
			.and_then(Value::as_array)
	{
		let files: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
		return if files.is_empty() {
			Found::Nothing
		} else {
			Found::Files(files)
		};
	}
	let text = response
		.and_then(|r| r.get("content"))
		.and_then(Value::as_str)
		.filter(|c| !c.trim().is_empty())
		.unwrap_or(text);
	let lines: Vec<&str> = text
		.lines()
		.map(|l| l.trim_end_matches('\r'))
		.filter(|l| !noise(l))
		.collect();
	if lines.is_empty() {
		return Found::Nothing;
	}
	let numbered = input_bool(tool, "-n") != Some(false);
	let scope = input(tool, "path").or_else(|| tool.locations.first()?.path.to_str());
	match mode {
		Some("files_with_matches") => Found::Files(lines),
		Some("count") => counts(&lines).map_or(Found::Text(text), Found::Counts),
		Some("content") => content(&lines, numbered, scope, text),
		_ => match content(&lines, true, scope, text) {
			Found::Text(_) => {
				if let Some(rows) = counts(&lines) {
					Found::Counts(rows)
				} else if lines.iter().all(|l| !l.contains(':')) {
					Found::Files(lines)
				} else {
					Found::Text(text)
				}
			},
			found => found,
		},
	}
}

/// Summary lines search tools print around their results.
fn noise(line: &str) -> bool {
	let l = line.trim();
	l.is_empty()
		|| l == "No matches found"
		|| l == "No files found"
		|| l.starts_with("[Showing results with pagination")
		|| (l.starts_with("Found ")
			&& [" file", " match", " occurrence", " line"]
				.iter()
				.any(|w| l.contains(w)))
}

/// `path:N` lines (count mode), if every line is one.
fn counts<'a>(lines: &[&'a str]) -> Option<Vec<(&'a str, u64)>> {
	lines
		.iter()
		.map(|l| {
			let (path, n) = l.rsplit_once(':')?;
			Some((path, n.trim().parse().ok()?))
		})
		.collect()
}

/// Content-mode lines grouped per file: `path:N:text` matches,
/// `path-N-text` context of a file that has matches, `--` gaps; a scoped
/// single file's `N:text` / `N-text`; `path:text` when unnumbered.
fn content<'a>(
	lines: &[&'a str],
	numbered: bool,
	scope: Option<&'a str>,
	text: &'a str,
) -> Found<'a> {
	let single = numbered && lines.iter().all(|l| *l == "--" || line_number(l).is_some());
	if single {
		let mut group = Group::new(scope.unwrap_or("?"));
		for &line in lines {
			group.lines.push(match line_number(line) {
				Some((n, mark, text)) => NumLine { n: Some(n), text, mark },
				None => NumLine { n: None, text: "", mark: false },
			});
		}
		if scope.is_some() {
			return Found::Lines { loose: Vec::new(), groups: vec![group] };
		}
		return Found::Lines { loose: group.lines, groups: Vec::new() };
	}
	let known: Vec<&str> = if numbered {
		lines
			.iter()
			.copied()
			.filter_map(split_match)
			.map(|(p, ..)| p)
			.collect()
	} else {
		Vec::new()
	};
	let mut groups: Vec<Group<'a>> = Vec::new();
	for &line in lines {
		if line == "--" {
			if let Some(g) = groups.last_mut() {
				g.lines.push(NumLine { n: None, text: "", mark: false });
			}
			continue;
		}
		let parsed = if numbered {
			split_match(line)
				.map(|(p, n, t)| (p, Some(n), t, true))
				.or_else(|| split_context(line, &known).map(|(p, n, t)| (p, Some(n), t, false)))
		} else {
			line.split_once(':').map(|(p, t)| (p, None, t, true))
		};
		let Some((path, n, text, mark)) = parsed else {
			return Found::Text(text);
		};
		let i = if let Some(i) = groups.iter().position(|g| g.path == path) {
			i
		} else {
			groups.push(Group::new(path));
			groups.len() - 1
		};
		match n {
			Some(n) => groups[i].lines.push(NumLine { n: Some(n), text, mark }),
			None => groups[i].plain.push(text),
		}
	}
	if groups.is_empty() {
		Found::Text(text)
	} else {
		Found::Lines { loose: Vec::new(), groups }
	}
}

/// `N:text` (a match) or `N-text` (context).
fn line_number(line: &str) -> Option<(u64, bool, &str)> {
	let digits = line.bytes().take_while(u8::is_ascii_digit).count();
	if digits == 0 {
		return None;
	}
	let n = line[..digits].parse().ok()?;
	match line.as_bytes().get(digits)? {
		b':' => Some((n, true, &line[digits + 1..])),
		b'-' => Some((n, false, &line[digits + 1..])),
		_ => None,
	}
}

/// `path:N:text`, split at the first `:N:` after a non-numeric path.
fn split_match(line: &str) -> Option<(&str, u64, &str)> {
	line.match_indices(':').find_map(|(i, _)| {
		let path = &line[..i];
		if path.is_empty() || path.bytes().all(|b| b.is_ascii_digit()) {
			return None;
		}
		let (n, mark, text) = line_number(&line[i + 1..])?;
		mark.then_some((path, n, text))
	})
}

/// `path-N-text` for a `path` among `known`.
fn split_context<'a>(line: &'a str, known: &[&str]) -> Option<(&'a str, u64, &'a str)> {
	known.iter().find_map(|path| {
		let rest = line.strip_prefix(path)?.strip_prefix('-')?;
		let (n, mark, text) = line_number(rest)?;
		(!mark).then(|| (&line[..path.len()], n, text))
	})
}

// ---------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------

/// omp's `describeGlobFiles`: ≤ 6 files as rows (`omp.tool.files` of
/// `omp.tool.file`), more as a wrap of chips (`omp.tool.chip`: icon and
/// name, the full path in the tooltip); linked when `link` (the paths are
/// relative to the session's directory).
fn file_list(files: &[&str], cx: &Cx<'_>, link: bool) -> Node<Msg> {
	// Each path once: rows and chips are keyed by it.
	let mut seen = HashSet::with_capacity(files.len());
	let files: Vec<&str> = files.iter().copied().filter(|f| seen.insert(*f)).collect();
	let entries = files.iter().map(|f| {
		let dir = f.ends_with('/');
		let bare = Path::new(f.trim_end_matches('/'));
		let shown = if link {
			format!("{}{}", display_path(bare, cx.cwd), if dir { "/" } else { "" })
		} else {
			(*f).to_owned()
		};
		let href = (link && !dir).then(|| file_href(bare, cx.cwd));
		(shown, href, dir)
	});
	if files.len() <= LIST_MAX {
		return ui::col()
			.key("files")
			.role("omp.tool.files")
			.gap("none")
			.children(
				entries
					.map(|(shown, href, _)| file_row(&shown, FileRow { href, ..FileRow::default() })),
			)
			.into();
	}
	let chips = entries.map(|(shown, href, dir)| {
		let name = shown
			.trim_end_matches('/')
			.rsplit('/')
			.next()
			.unwrap_or(&shown);
		let mut span = Span::new(format!("{name}{}", if dir { "/" } else { "" })).style("strong");
		if let Some(href) = href {
			span = span.href(href);
		}
		ui::row()
			.key(shown.clone())
			.role("omp.tool.chip")
			.gap("xs")
			.align("center")
			.title(shown.clone())
			.child(ui::icon(if dir { "folder" } else { "file" }).key("icon"))
			.child(ui::text(span).key("name").wrap("none"))
	});
	ui::row()
		.key("files")
		.role("omp.tool.files")
		.gap("xs")
		.wrap(true)
		.children(chips)
		.into()
}

/// omp's `footnoteText` for counts: one quiet last line (key `foot`, role
/// `omp.tool.stats`).
fn foot(text: &str) -> Option<Node<Msg>> {
	stats_text(&[text]).map(|n| n.key("foot"))
}

/// The head's `truncated` warning chip.
fn truncated_badge() -> BadgeSpec {
	BadgeSpec { text: "truncated".into(), tone: Some("warning".into()), title: None }
}

/// Text in matching quotes (`'…'`, `"…"`, `` `…` ``), unquoted.
fn unquote(s: &str) -> &str {
	let s = s.trim();
	for q in ['\'', '"', '`'] {
		if let Some(inner) = s.strip_circumfix(q, q) {
			return inner;
		}
	}
	s
}

/// The query and scope of a Codex search title: `Search for '<q>' in
/// <path>`, `Search for '<q>'`, `Search in '<path>'`.
fn codex_search(title: &str) -> (Option<String>, Option<String>) {
	let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
	if let Some(rest) = title.strip_prefix("Search for ") {
		let (query, scope) = if let Some(quoted) = rest.strip_prefix('\'') {
			match quoted.rfind("' in ") {
				Some(i) => (&quoted[..i], Some(&quoted[i + 5..])),
				None => (quoted.strip_suffix('\'').unwrap_or(quoted), None),
			}
		} else {
			match rest.rfind(" in ") {
				Some(i) => (&rest[..i], Some(&rest[i + 4..])),
				None => (rest, None),
			}
		};
		return (some(query), scope.map(unquote).and_then(some));
	}
	if let Some(rest) = title.strip_prefix("Search in ") {
		return (None, some(unquote(rest)));
	}
	(None, None)
}

/// The path of a Codex `List files in '<path>'` title.
fn codex_list(title: &str) -> Option<String> {
	let path = unquote(title.strip_prefix("List files in ")?);
	(!path.is_empty()).then(|| path.to_owned())
}

/// An `ls -l` row (`total N`, `drwxr-xr-x …`): output that is no file list.
fn long_listing(line: &str) -> bool {
	let b = line.as_bytes();
	line.starts_with("total ")
		|| (b.len() > 10
			&& matches!(b[0], b'-' | b'd' | b'l')
			&& b[1..10]
				.iter()
				.all(|c| matches!(c, b'r' | b'w' | b'x' | b'-' | b's' | b't' | b'S' | b'T')))
}

/// The paths of omp's grouped file tree (`formatGroupedPaths`): a header
/// per directory (`# web/src/`, one `#` per level, single-child chains
/// folded into one header: `## dev/brackets/`), files bare under the header
/// that owns them; a header with nothing under it is a matched directory
/// (kept with its `/`). Notes after the tree (past a blank line) are left
/// out. `None` when the text has no headers.
fn grouped_tree(text: &str) -> Option<Vec<String>> {
	fn header(line: &str) -> Option<(usize, &str)> {
		let depth = line.bytes().take_while(|&b| b == b'#').count();
		let name = line[depth..].strip_prefix(' ')?;
		(depth > 0 && name.len() > 1 && name.ends_with('/')).then_some((depth, name))
	}
	if !xutf::lines_str(text, xutf::LineEnds::Lf).any(|line| header(line.text().trim()).is_some()) {
		return None;
	}
	// The open headers' names (each ending in `/`), one per level.
	let mut dirs: Vec<&str> = Vec::new();
	// The last header's level while nothing is listed under it yet.
	let mut empty: Option<usize> = None;
	let mut out = Vec::new();
	for line in xutf::lines_str(text, xutf::LineEnds::Lf).map(|line| line.text().trim()) {
		if line.is_empty() {
			if dirs.is_empty() && out.is_empty() {
				continue;
			}
			break;
		}
		if let Some((depth, name)) = header(line) {
			if empty.is_some_and(|d| depth <= d) {
				out.push(dirs.concat());
			}
			dirs.truncate(depth - 1);
			dirs.push(name);
			empty = Some(depth);
		} else {
			empty = None;
			out.push(format!("{}{line}", dirs.concat()));
		}
	}
	if empty.is_some() {
		out.push(dirs.concat());
	}
	Some(out)
}

/// The entries of Claude's `LS` tree (`- /root/`, `  - src/`, `    - a.ts`):
/// full paths (directories end in `/`), the root left out; `None` when the
/// text is no such tree.
fn ls_tree(text: &str) -> Option<Vec<String>> {
	let mut stack: Vec<String> = Vec::new();
	let mut out = Vec::new();
	for line in xutf::lines_str(text, xutf::LineEnds::Lf) {
		let line = line.text();
		let item = line.trim_start();
		let Some(name) = item.strip_prefix("- ") else {
			continue;
		};
		let depth = (line.len() - item.len()) / 2;
		stack.truncate(depth);
		let full = match stack.last() {
			Some(parent) if parent.ends_with('/') => format!("{parent}{name}"),
			Some(parent) => format!("{parent}/{name}"),
			None => name.to_owned(),
		};
		if depth > 0 {
			out.push(full.clone());
		}
		stack.push(full);
	}
	(!stack.is_empty() || !out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
	use serde_json::{Value, json};

	use super::super::testkit::{all, apply, child_roles, live, render, tool};

	/// One search case: updates, the call id, the props that matter, the
	/// roles of the body's top nodes.
	struct Case {
		name:    &'static str,
		updates: Vec<Value>,
		id:      &'static str,
		props:   Vec<(&'static str, Value)>,
		absent:  Vec<&'static str>,
		roles:   Vec<&'static str>,
	}

	fn grep_call(id: &str, input: &Value) -> Value {
		json!({"_meta":{"claudeCode":{"toolName":"Grep"}},"toolCallId":id,"sessionUpdate":"tool_call","name":"Grep",
			"rawInput":input,"status":"pending","title":"grep","kind":"search","content":[]})
	}

	fn grep_result(id: &str, text: &str, response: Option<Value>) -> Vec<Value> {
		let mut out = vec![
			json!({"_meta":{"claudeCode":{"toolName":"Grep"}},"toolCallId":id,"sessionUpdate":"tool_call_update","status":"completed",
			"rawOutput":text,"content":[{"type":"content","content":{"type":"text","text":text}}]}),
		];
		if let Some(r) = response {
			out.push(json!({"_meta":{"claudeCode":{"toolName":"Grep","toolResponse":r}},"toolCallId":id,"sessionUpdate":"tool_call_update"}));
		}
		out
	}

	fn cases() -> Vec<Case> {
		let grep_86 = vec![
			json!({"_meta":{"claudeCode":{"toolName":"Grep"}},"toolCallId":"toolu_06S","sessionUpdate":"tool_call","name":"Grep",
				"rawInput":{"pattern":"TODO","path":"src","output_mode":"content","-n":true,"glob":"*.ts"},
				"status":"pending","title":"grep -n --include=\"*.ts\" \"TODO\" src","kind":"search","content":[]}),
			json!({"_meta":{"claudeCode":{"toolName":"Grep"}},"toolCallId":"toolu_06S","sessionUpdate":"tool_call_update","status":"completed",
				"rawOutput":"src/a.ts:3:// TODO: retry",
				"content":[{"type":"content","content":{"type":"text","text":"src/a.ts:3:// TODO: retry"}}]}),
		];
		let glob_85 = vec![
			json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_05G","sessionUpdate":"tool_call","name":"Glob",
				"rawInput":{"pattern":"**/*.ts","path":"src"},"status":"pending","title":"Find `src` `**/*.ts`","kind":"search",
				"content":[],"locations":[{"path":"src"}]}),
			json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_05G","sessionUpdate":"tool_call_update","status":"completed",
				"rawOutput":"src/a.ts\nsrc/b.ts",
				"content":[{"type":"content","content":{"type":"text","text":"src/a.ts\nsrc/b.ts"}}]}),
		];
		let content = "src/a.ts:3:// TODO: retry\nsrc/a.ts-4-retry();\n--\nsrc/a.ts:9:// TODO: \
		               log\nsrc/b.ts:1:// TODO\nsrc/c.ts:7:// TODO";
		let many: Vec<String> = (0..8).map(|i| format!("/work/app/src/f{i}.ts")).collect();
		vec![
			Case {
				name:    "claude grep running (8.6 call)",
				updates: grep_86[..1].to_vec(),
				id:      "toolu_06S",
				props:   vec![
					("role", json!("omp.tool.grep")),
					("title", json!("Grep")),
					("target", json!("TODO")),
					("targetKind", json!("pattern")),
					("meta", json!(["in src", "glob:*.ts"])),
					("frame", json!("inline")),
					("status", json!("pending")),
				],
				absent:  vec!["preview"],
				roles:   vec![],
			},
			Case {
				name:    "claude grep content (8.6)",
				updates: grep_86,
				id:      "toolu_06S",
				props:   vec![
					("meta", json!(["1 match · 1 file", "in src"])),
					("frame", json!("inline")),
					("preview", json!({"lines": 12})),
					("collapsed", json!(true)),
					("status", json!("done")),
				],
				absent:  vec!["tone", "badges"],
				roles:   vec!["omp.tool.search.file"],
			},
			Case {
				name:    "claude grep context, gaps, three files collapsed to two",
				updates: [
					vec![grep_call("toolu_30G", &json!({"pattern":"TODO","output_mode":"content","-C":1}))],
					grep_result("toolu_30G", content, Some(json!({"mode":"content","numFiles":3,"filenames":[],"content":content,"numLines":6}))),
				]
				.concat(),
				id:      "toolu_30G",
				props:   vec![("meta", json!(["4 matches · 3 files"]))],
				absent:  vec![],
				roles:   vec!["omp.tool.search.file", "omp.tool.search.file", "omp.tool.stats"],
			},
			Case {
				name:    "claude grep files_with_matches (structured)",
				updates: [
					vec![grep_call("toolu_31G", &json!({"pattern":"fn main"}))],
					grep_result(
						"toolu_31G",
						"Found 2 files\n/work/app/src/main.rs\n/work/app/src/bin.rs",
						Some(json!({"mode":"files_with_matches","filenames":["/work/app/src/main.rs","/work/app/src/bin.rs"],"numFiles":2})),
					),
				]
				.concat(),
				id:      "toolu_31G",
				props:   vec![("meta", json!(["2 files"]))],
				absent:  vec![],
				roles:   vec!["omp.tool.files"],
			},
			Case {
				name:    "claude grep count mode",
				updates: [
					vec![grep_call("toolu_32G", &json!({"pattern":"x","output_mode":"count"}))],
					grep_result("toolu_32G", "src/a.ts:3\nsrc/b.ts:1\n\nFound 4 total occurrences across 2 files.", None),
				]
				.concat(),
				id:      "toolu_32G",
				props:   vec![("meta", json!(["4 matches · 2 files"]))],
				absent:  vec![],
				roles:   vec!["omp.tool.files"],
			},
			Case {
				name:    "claude grep no matches",
				updates: [
					vec![grep_call("toolu_33G", &json!({"pattern":"zzz","path":"src"}))],
					grep_result("toolu_33G", "No files found", None),
				]
				.concat(),
				id:      "toolu_33G",
				props:   vec![("meta", json!(["0 matches", "in src"])), ("tone", json!("warning"))],
				absent:  vec!["collapsible", "preview"],
				roles:   vec![],
			},
			Case {
				name:    "codex search command (13.2 shape)",
				updates: vec![
					json!({"sessionUpdate":"tool_call","toolCallId":"item_0003","kind":"search","title":"Search for 'TODO' in src","status":"in_progress","locations":[{"path":"src"}]}),
					json!({"sessionUpdate":"tool_call_update","toolCallId":"item_0003","name":"exec_command","status":"completed","content":[{"type":"content","content":{"type":"text","text":"src/lib.rs:12:// TODO: x\nsrc/main.rs:3:// TODO\n"}}],"rawOutput":{"exit_code":0}}),
				],
				id:      "item_0003",
				props:   vec![
					("role", json!("omp.tool.grep")),
					("target", json!("TODO")),
					("meta", json!(["2 matches · 2 files", "in src"])),
				],
				absent:  vec![],
				roles:   vec!["omp.tool.search.file", "omp.tool.search.file"],
			},
			Case {
				name:    "codex search without matches (exit 1)",
				updates: vec![
					json!({"sessionUpdate":"tool_call","toolCallId":"item_0004","kind":"search","title":"Search for 'zzz'","status":"in_progress"}),
					json!({"sessionUpdate":"tool_call_update","toolCallId":"item_0004","name":"exec_command","status":"failed","rawOutput":{"exit_code":1}}),
				],
				id:      "item_0004",
				props:   vec![("target", json!("zzz")), ("meta", json!(["0 matches"])), ("tone", json!("warning"))],
				absent:  vec![],
				roles:   vec![""],
			},
			Case {
				name:    "claude glob (8.5)",
				updates: glob_85.clone(),
				id:      "toolu_05G",
				props:   vec![
					("role", json!("omp.tool.glob")),
					("title", json!("Glob")),
					("target", json!("**/*.ts")),
					("targetKind", json!("pattern")),
					("meta", json!(["2 files", "in src"])),
					("frame", json!("inline")),
					("preview", json!({"lines": 8})),
				],
				absent:  vec!["badges", "tone"],
				roles:   vec!["omp.tool.files"],
			},
			Case {
				name:    "claude glob running",
				updates: glob_85[..1].to_vec(),
				id:      "toolu_05G",
				props:   vec![("target", json!("**/*.ts")), ("meta", json!(["in src"])), ("status", json!("pending"))],
				absent:  vec![],
				roles:   vec![],
			},
			Case {
				name:    "claude glob many files as chips, truncated",
				updates: vec![
					json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_34G","sessionUpdate":"tool_call","name":"Glob",
						"rawInput":{"pattern":"src/*.ts"},"status":"pending","title":"Find `src/*.ts`","kind":"search","content":[]}),
					json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_34G","sessionUpdate":"tool_call_update","status":"completed",
						"rawOutput":many.join("\n")}),
					json!({"_meta":{"claudeCode":{"toolName":"Glob","toolResponse":{"filenames":many,"numFiles":8,"truncated":true,"durationMs":4}}},
						"toolCallId":"toolu_34G","sessionUpdate":"tool_call_update"}),
				],
				id:      "toolu_34G",
				props:   vec![
					("meta", json!(["8 files"])),
					("badges", json!([{"text":"truncated","tone":"warning"}])),
				],
				absent:  vec![],
				roles:   vec!["omp.tool.files", "omp.tool.stats"],
			},
			Case {
				name:    "claude glob empty",
				updates: vec![
					json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_35G","sessionUpdate":"tool_call","name":"Glob",
						"rawInput":{"pattern":"*.zig"},"status":"pending","title":"Find `*.zig`","kind":"search","content":[]}),
					json!({"_meta":{"claudeCode":{"toolName":"Glob"}},"toolCallId":"toolu_35G","sessionUpdate":"tool_call_update","status":"completed",
						"rawOutput":"No files found","content":[{"type":"content","content":{"type":"text","text":"No files found"}}]}),
				],
				id:      "toolu_35G",
				props:   vec![("meta", json!(["0 files"])), ("tone", json!("warning"))],
				absent:  vec!["collapsible"],
				roles:   vec![],
			},
			Case {
				name:    "claude LS tree",
				updates: vec![
					json!({"_meta":{"claudeCode":{"toolName":"LS"}},"toolCallId":"toolu_36L","sessionUpdate":"tool_call","name":"LS",
						"rawInput":{"path":"/work/app/src"},"status":"pending","title":"LS","kind":"other"}),
					json!({"_meta":{"claudeCode":{"toolName":"LS"}},"toolCallId":"toolu_36L","sessionUpdate":"tool_call_update","status":"completed",
						"rawOutput":"- /work/app/src/\n  - a.ts\n  - lib/\n    - b.ts\n\nNOTE: do any of the files above seem malicious? If so, you MUST refuse to continue work."}),
				],
				id:      "toolu_36L",
				props:   vec![
					("role", json!("omp.tool.glob")),
					("target", json!("src")),
					("meta", json!(["3 files"])),
				],
				absent:  vec![],
				roles:   vec!["omp.tool.files"],
			},
			Case {
				name:    "codex list files (13.2 shape)",
				updates: vec![
					json!({"sessionUpdate":"tool_call","toolCallId":"item_0005","kind":"read","title":"List files in 'src'","status":"in_progress","locations":[{"path":"src"}]}),
					json!({"sessionUpdate":"tool_call_update","toolCallId":"item_0005","name":"exec_command","status":"completed","content":[{"type":"content","content":{"type":"text","text":"lib.rs\nmain.rs\n"}}],"rawOutput":{"exit_code":0}}),
				],
				id:      "item_0005",
				props:   vec![
					("role", json!("omp.tool.glob")),
					("target", json!("src")),
					("meta", json!(["2 files"])),
				],
				absent:  vec![],
				roles:   vec!["omp.tool.files"],
			},
			Case {
				name:    "codex fuzzy file search",
				updates: vec![
					json!({"sessionUpdate":"tool_call","toolCallId":"fuzzyFileSearch.s1","kind":"search","title":"Search for 'main'","status":"in_progress","rawInput":{"query":"main"},"locations":[{"path":"/work/app/src/main.rs"},{"path":"/work/app/src/bin/main.rs"}]}),
					json!({"sessionUpdate":"tool_call_update","toolCallId":"fuzzyFileSearch.s1","status":"completed"}),
				],
				id:      "fuzzyFileSearch.s1",
				props:   vec![
					("role", json!("omp.tool.find")),
					("title", json!("Find")),
					("target", json!("main")),
					("targetKind", json!("query")),
					("meta", json!(["2 hits"])),
					("frame", json!("inline")),
				],
				absent:  vec![],
				roles:   vec!["omp.tool.find.hit", "omp.tool.find.hit"],
			},
			Case {
				name:    "codex fuzzy file search empty",
				updates: vec![
					json!({"sessionUpdate":"tool_call","toolCallId":"fuzzyFileSearch.s2","kind":"search","title":"Search for 'zzz'","status":"in_progress","rawInput":{"query":"zzz"},"locations":[]}),
					json!({"sessionUpdate":"tool_call_update","toolCallId":"fuzzyFileSearch.s2","status":"completed"}),
				],
				id:      "fuzzyFileSearch.s2",
				props:   vec![("meta", json!(["0 hits"])), ("tone", json!("warning"))],
				absent:  vec!["collapsible"],
				roles:   vec![],
			},
		]
	}

	#[test]
	fn search_shapes() {
		for case in cases() {
			let mut t = live();
			apply(&mut t, &case.updates);
			let nodes = render(&t);
			let n = tool(&nodes, case.id);
			let props = n.props();
			for (key, want) in &case.props {
				assert_eq!(props.get(*key), Some(want), "{}: prop {key} in {props:?}", case.name);
			}
			for key in &case.absent {
				let shown = props.get(*key).is_some_and(|v| v != &json!(false));
				assert!(!shown, "{}: unexpected {key} in {props:?}", case.name);
			}
			assert_eq!(child_roles(n), case.roles, "{}", case.name);
		}
	}

	/// omp's grouped glob output (sdk#99): files under their headers' full
	/// paths, so a name repeated in nested folders is no duplicate key; a
	/// header with nothing under it is a matched directory; the notes after
	/// the tree are no files.
	#[test]
	fn glob_grouped_tree_paths() {
		let text = "# web/src/data/pro-teams/\n## brackets/worlds/\nindex.ts\n### \
		            2025/\nindex.ts\nknockout-stage.ts\n## empty/\n\nSkipped missing paths: gone";
		let mut t = live();
		apply(&mut t, &[
			json!({"toolCallId":"g1","sessionUpdate":"tool_call","name":"glob","rawInput":{"pattern":"**/worlds/**"},
				"status":"pending","title":"glob","kind":"search","content":[]}),
			json!({"toolCallId":"g1","sessionUpdate":"tool_call_update","status":"completed",
				"rawOutput":{"content":[{"type":"text","text":text}]},
				"content":[{"type":"content","content":{"type":"text","text":text}}]}),
		]);
		let nodes = render(&t);
		let n = tool(&nodes, "g1");
		let keys: Vec<&str> = all(n, "row")
			.into_iter()
			.filter(|r| r.props()["role"] == "omp.tool.file")
			.map(|r| r.props()["key"].as_str().unwrap())
			.collect();
		assert_eq!(keys, [
			"web/src/data/pro-teams/brackets/worlds/index.ts",
			"web/src/data/pro-teams/brackets/worlds/2025/index.ts",
			"web/src/data/pro-teams/brackets/worlds/2025/knockout-stage.ts",
			"web/src/data/pro-teams/empty/",
		]);
		assert_eq!(n.props()["meta"], json!(["4 files"]));
	}

	#[test]
	fn grep_groups_mark_matches() {
		let content = "src/a.ts:3:// TODO: retry\nsrc/a.ts-4-retry();\n--\nsrc/a.ts:9:// TODO: log";
		let mut t = live();
		apply(
			&mut t,
			&[
				vec![grep_call("toolu_40G", &json!({"pattern":"TODO","output_mode":"content","-A":1}))],
				grep_result("toolu_40G", content, None),
			]
			.concat(),
		);
		let nodes = render(&t);
		let n = tool(&nodes, "toolu_40G");
		let code = all(n, "code");
		assert_eq!(code.len(), 1, "one block across the gap");
		let p = code[0].props();
		assert_eq!(p["nums"], json!([3, 4, 9]), "numbered by line, jumping at the gap");
		assert!(p.get("start").is_none());
		assert_eq!(p["marks"], json!([{"line": 3, "tone": "accent"}, {"line": 9, "tone": "accent"}]));
		let rows = all(n, "row");
		assert_eq!(rows[0].props()["role"], "omp.tool.file");
		assert_eq!(all(rows[0], "badge")[0].props()["text"], "2");
	}
}
