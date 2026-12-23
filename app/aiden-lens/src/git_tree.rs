//! Git working-tree lenses: `git status`, `diff`, `branch`, `tag`, `remote -v`,
//! the transfers (`fetch`/`pull`/`push`/`clone`) and file lists (`ls-files`,
//! `ls-tree -r --name-only`), read from git's human output.

use std::path::Path;

use aiden_term::{Lens, OutputLine};

use crate::{
	Builtin, Ctx, Family,
	build::{self, Align, Cell, Col, Item, MAX_ROWS, Node, NodeExt, Span, TreeNode, Truncate},
	collect, collect_done,
	command::Command,
	parse,
};

/// Options of `git` itself that take a value, so `git -C dir status` finds
/// `status`.
const VALUED: &[&str] = &["-C", "-c", "--git-dir", "--work-tree", "--namespace"];

/// Whether git was asked for a pager (`git -p log`, `git --paginate diff`):
/// the pager then owns the terminal, and the shell integration leaves
/// `GIT_PAGER` alone for it.
pub fn paged(cmd: &Command<'_>) -> bool {
	let mut args = cmd.args.iter().map(String::as_str);
	while let Some(arg) = args.next() {
		match arg {
			"-p" | "--paginate" => return true,
			arg if VALUED.contains(&arg) => {
				args.next();
			},
			arg if arg.starts_with('-') => {},
			_ => return false,
		}
	}
	false
}

/// A view builder handed to [`collect`].
type View = fn(&[OutputLine], Option<i32>, &Ctx) -> Option<Node>;

/// Git's working tree, refs and remotes.
pub const FAMILY: Family = Family {
	title_key: "families.git",
	lenses: &[
		Builtin {
			id:           "git.status",
			name_key:     "builtins.git_status_name",
			commands_key: "builtins.git_status_commands",
		},
		Builtin {
			id:           "git.diff",
			name_key:     "builtins.git_diff_name",
			commands_key: "builtins.git_diff_commands",
		},
		Builtin {
			id:           "git.branch",
			name_key:     "builtins.git_branch_name",
			commands_key: "builtins.git_branch_commands",
		},
		Builtin {
			id:           "git.tag",
			name_key:     "builtins.git_tag_name",
			commands_key: "builtins.git_tag_commands",
		},
		Builtin {
			id:           "git.remote",
			name_key:     "builtins.git_remote_name",
			commands_key: "builtins.git_remote_commands",
		},
		Builtin {
			id:           "git.transfer",
			name_key:     "builtins.git_transfer_name",
			commands_key: "builtins.git_transfer_commands",
		},
		Builtin {
			id:           "git.files",
			name_key:     "builtins.git_files_name",
			commands_key: "builtins.git_files_commands",
		},
	],
	open,
};

/// A lens for a `git` command of this family, or `None` for other commands and
/// formats it doesn't read.
pub fn open(cmd: &Command<'_>) -> Option<Box<dyn Lens>> {
	if cmd.program != "git" || paged(cmd) {
		return None;
	}
	let sub = cmd.sub(VALUED)?;
	let rest = cmd.rest(VALUED);
	let positional = rest.iter().any(|a| !a.starts_with('-'));
	let (id, view): (&'static str, View) = match sub {
		"status" => {
			let v2 = rest
				.iter()
				.any(|a| a == "--porcelain=v2" || a == "--porcelain=2");
			if v2 || cmd.flag(&["-v", "--verbose", "-z", "--null"]) {
				return None;
			}
			("git.status", status)
		},
		"diff" => {
			let stat = cmd.flag(&["--stat"]);
			if cmd.flag(&[
				"--word-diff",
				"--color-words",
				"--word-diff-regex",
				"-z",
				"--format",
				"--pretty",
				"--numstat",
				"--shortstat",
				"--dirstat",
				"-X",
				"--raw",
				"--check",
				"--summary",
				"--compact-summary",
				"--patch-with-stat",
				"--patch-with-raw",
			]) || (stat && cmd.flag(&["-p", "-u", "--patch"]))
			{
				return None;
			}
			let view: View = if cmd.flag(&["--name-only"]) {
				diff_names
			} else if cmd.flag(&["--name-status"]) {
				diff_name_status
			} else if stat {
				diff_stat
			} else {
				diff_patch
			};
			("git.diff", view)
		},
		"branch" => {
			let listing = cmd.flag(&[
				"-l",
				"--list",
				"-a",
				"--all",
				"-r",
				"--remotes",
				"--contains",
				"--no-contains",
				"--merged",
				"--no-merged",
				"--points-at",
			]);
			if (positional && !listing)
				|| cmd.flag(&[
					"-d",
					"-D",
					"--delete",
					"-m",
					"-M",
					"--move",
					"--copy",
					"--show-current",
					"--format",
					"--column",
					"--set-upstream-to",
					"--unset-upstream",
					"--edit-description",
				]) {
				return None;
			}
			("git.branch", branch)
		},
		"tag" => {
			let listing = cmd.flag(&[
				"-l",
				"--list",
				"-n",
				"--contains",
				"--no-contains",
				"--merged",
				"--points-at",
			]);
			if (positional && !listing)
				|| cmd.flag(&[
					"-d",
					"--delete",
					"-a",
					"--annotate",
					"-s",
					"--sign",
					"-u",
					"-m",
					"-F",
					"-f",
					"-v",
					"--verify",
					"--format",
					"--column",
				]) {
				return None;
			}
			("git.tag", tag)
		},
		"remote" => {
			if positional || !cmd.flag(&["-v", "--verbose"]) {
				return None;
			}
			("git.remote", remote)
		},
		"fetch" | "pull" | "push" | "clone" => {
			if cmd.flag(&["--porcelain"]) {
				return None;
			}
			("git.transfer", transfer)
		},
		"ls-files" => {
			if cmd.flag(&[
				"-s",
				"--stage",
				"-u",
				"--unmerged",
				"-z",
				"--format",
				"-t",
				"-v",
				"-f",
				"--debug",
				"--eol",
				"--resolve-undo",
			]) {
				return None;
			}
			("git.files", files)
		},
		"ls-tree" => {
			let names = cmd.flag(&["--name-only", "--name-status"]);
			if !names
				|| !cmd.flag(&["-r"])
				|| cmd.flag(&["-z", "--format", "-t", "-d", "-l", "--long"])
			{
				return None;
			}
			("git.files", files)
		},
		_ => return None,
	};
	let live = !matches!(id, "git.branch" | "git.tag" | "git.remote");
	Some(if live {
		collect(id, view, Ctx::of(cmd))
	} else {
		collect_done(id, view, Ctx::of(cmd))
	})
}

/// Status areas in display order: title, key and tone of the section.
const AREAS: [(&str, &str, &str); 5] = [
	("git_tree.conflicts_section", "conflicts", "error"),
	("git_tree.staged_section", "staged", "success"),
	("git_tree.unstaged_section", "unstaged", "warning"),
	("git_tree.untracked_section", "untracked", "muted"),
	("git_tree.ignored_section", "ignored", "muted"),
];
const CONFLICTS: usize = 0;
const STAGED: usize = 1;
const UNSTAGED: usize = 2;
const UNTRACKED: usize = 3;
const IGNORED: usize = 4;

/// One changed path.
struct Entry {
	/// What happened (`modified`, `renamed`, `both modified`, …) and its span
	/// tone.
	change: (&'static str, &'static str),
	path:   String,
	/// The old path of a rename or copy.
	from:   Option<String>,
	/// Submodule remarks such as `new commits`.
	note:   Option<String>,
}

/// The branch a status or transfer reports.
#[derive(Default)]
struct Head {
	branch:   Option<String>,
	detached: bool,
	upstream: Option<String>,
	ahead:    u32,
	behind:   u32,
	gone:     bool,
}

/// A parsed `git status`.
#[derive(Default)]
struct Status {
	head:     Head,
	notes:    Vec<String>,
	sections: [Vec<Entry>; 5],
	clean:    bool,
}

/// `git status` in either form: short (`-s`, `-sb`, `--porcelain`) when every
/// line reads as one, else long.
fn status(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let s = status_short(lines).or_else(|| status_long(lines))?;
	Some(status_view(&s, ctx.cwd.as_deref()))
}

/// The change a long-form label (`modified:`) or a short-form letter names.
fn change(word: &str) -> Option<(&'static str, &'static str)> {
	Some(match word {
		"modified" | "M" => ("modified", "warning"),
		"new file" | "A" => ("added", "success"),
		"deleted" | "D" => ("deleted", "error"),
		"renamed" | "R" => ("renamed", "info"),
		"copied" | "C" => ("copied", "info"),
		"typechange" | "T" => ("typechange", "info"),
		"U" => ("updated", "warning"),
		_ => return conflict(word),
	})
}

/// The conflict a long-form label or short-form code (`UU`) names.
fn conflict(word: &str) -> Option<(&'static str, &'static str)> {
	let label = match word {
		"both modified" | "UU" => "both modified",
		"both added" | "AA" => "both added",
		"both deleted" | "DD" => "both deleted",
		"added by us" | "AU" => "added by us",
		"added by them" | "UA" => "added by them",
		"deleted by us" | "DU" => "deleted by us",
		"deleted by them" | "UD" => "deleted by them",
		_ => return None,
	};
	Some((label, "error"))
}

/// A path as git prints it, surrounding quotes removed.
fn unquote(p: &str) -> String {
	let p = p.trim();
	p.strip_circumfix('"', '"').unwrap_or(p).to_owned()
}

/// `old -> new` into `(new, Some(old))`, a plain path into `(path, None)`.
fn renamed(p: &str) -> (String, Option<String>) {
	match p.split_once(" -> ") {
		Some((from, to)) => (unquote(to), Some(unquote(from))),
		None => (unquote(p), None),
	}
}

/// The short form, or `None` when any line isn't `## branch` or `XY path`.
fn status_short(lines: &[OutputLine]) -> Option<Status> {
	let mut s = Status::default();
	let mut any = false;
	for line in lines {
		let t = line.text.trim_end();
		if t.is_empty() {
			continue;
		}
		any = true;
		if let Some(b) = t.strip_prefix("## ") {
			s.head = short_branch(b);
			continue;
		}
		let b = t.as_bytes();
		let code = |c: u8| b" MADRCUT?!".contains(&c);
		if b.len() < 4 || b[2] != b' ' || !code(b[0]) || !code(b[1]) {
			return None;
		}
		let (x, y, rest) = (&t[..1], &t[1..2], &t[3..]);
		match &t[..2] {
			"??" => s.sections[UNTRACKED].push(entry(("untracked", "muted"), rest)),
			"!!" => s.sections[IGNORED].push(entry(("ignored", "muted"), rest)),
			xy => {
				if let Some(c) = conflict(xy) {
					s.sections[CONFLICTS].push(entry(c, rest));
					continue;
				}
				if let Some(c) = change(x) {
					s.sections[STAGED].push(entry(c, rest));
				}
				if let Some(c) = change(y) {
					let (path, _) = renamed(rest);
					s.sections[UNSTAGED].push(Entry { change: c, path, from: None, note: None });
				}
			},
		}
	}
	any.then_some(s)
}

/// An entry of `change` for the path text `p` (`old -> new` for renames).
fn entry(change: (&'static str, &'static str), p: &str) -> Entry {
	let (path, from) = renamed(p);
	Entry { change, path, from, note: None }
}

/// The `## ` line of `-sb`: `main...origin/main [ahead 1, behind 2]`, `HEAD (no
/// branch)`, `No commits yet on main`.
fn short_branch(b: &str) -> Head {
	let mut head = Head::default();
	let (name, track) = match b.strip_suffix(']').and_then(|b| b.rsplit_once(" [")) {
		Some((name, track)) => (name, Some(track)),
		None => (b, None),
	};
	let name = name
		.strip_prefix("No commits yet on ")
		.or_else(|| name.strip_prefix("Initial commit on "))
		.unwrap_or(name);
	if name == "HEAD (no branch)" {
		head.detached = true;
		head.branch = Some("HEAD".into());
	} else {
		let (branch, upstream) = match name.split_once("...") {
			Some((b, u)) => (b, Some(u)),
			None => (name, None),
		};
		head.branch = Some(branch.to_owned());
		head.upstream = upstream.map(str::to_owned);
	}
	for part in track.into_iter().flat_map(|t| t.split(", ")) {
		tracking(&mut head, part);
	}
	head
}

/// One `ahead N` / `behind N` / `gone` part of a tracking summary.
fn tracking(head: &mut Head, part: &str) {
	let part = part.trim();
	if let Some(n) = part.strip_prefix("ahead ") {
		head.ahead = n.parse().unwrap_or(0);
	} else if let Some(n) = part.strip_prefix("behind ") {
		head.behind = n.parse().unwrap_or(0);
	} else if part == "gone" {
		head.gone = true;
	}
}

/// The `'origin/main'` quoted in a long-form tracking sentence, and what
/// follows it.
fn quoted(s: &str) -> Option<(&str, &str)> {
	let (_, rest) = s.split_once('\'')?;
	rest.split_once('\'')
}

/// The first number in `s`.
fn number(s: &str) -> u32 {
	s.split(|c: char| !c.is_ascii_digit())
		.find(|w| !w.is_empty())
		.and_then(|n| n.parse().ok())
		.unwrap_or(0)
}

/// The long form, or `None` when neither a branch line nor a section appears.
fn status_long(lines: &[OutputLine]) -> Option<Status> {
	let mut s = Status::default();
	let mut known = false;
	let mut area: Option<usize> = None;
	// The rows of an untracked or ignored area, read once it ends.
	let mut listed: Vec<&str> = Vec::new();
	let mut diverged = false;
	for line in lines {
		let raw = line.text.trim_end();
		let t = raw.trim_start();
		if t.is_empty() {
			list_paths(&mut s, area, &mut listed);
			area = None;
			continue;
		}
		if raw.len() != t.len() {
			match area {
				_ if t.starts_with('(') => {},
				Some(UNTRACKED | IGNORED) => listed.push(t),
				Some(a) => status_entry(&mut s.sections[a], t),
				None => {},
			}
			continue;
		}
		if diverged {
			diverged = false;
			if let Some(rest) = t.strip_prefix("and have ") {
				let mut nums = rest.split(" and ").map(number);
				s.head.ahead = nums.next().unwrap_or(0);
				s.head.behind = nums.next().unwrap_or(0);
				continue;
			}
		}
		if let Some(b) = t.strip_prefix("On branch ") {
			s.head.branch = Some(b.to_owned());
			known = true;
		} else if let Some(at) = t.strip_prefix("HEAD detached ") {
			let at = at
				.strip_prefix("at ")
				.or_else(|| at.strip_prefix("from "))
				.unwrap_or(at);
			s.head.branch = Some(at.to_owned());
			s.head.detached = true;
			known = true;
		} else if t == "Not currently on any branch." {
			s.head.branch = Some("HEAD".into());
			s.head.detached = true;
			known = true;
		} else if let Some(rest) = t.strip_prefix("Your branch ") {
			let Some((upstream, after)) = quoted(rest) else {
				s.notes.push(t.to_owned());
				continue;
			};
			s.head.upstream = Some(upstream.to_owned());
			if rest.starts_with("is ahead") {
				s.head.ahead = number(after);
			} else if rest.starts_with("is behind") {
				s.head.behind = number(after);
			} else if rest.starts_with("and ") {
				diverged = true;
			} else if after.contains("upstream is gone") {
				s.head.gone = true;
			}
		} else if let Some(a) = section(t) {
			list_paths(&mut s, area, &mut listed);
			area = Some(a);
			known = true;
		} else if t.starts_with("nothing to commit") {
			s.clean = true;
		} else if !t.starts_with("no changes added to commit")
			&& !t.starts_with("nothing added to commit")
		{
			s.notes.push(t.to_owned());
		}
	}
	list_paths(&mut s, area, &mut listed);
	known.then_some(s)
}

/// Takes the untracked or ignored paths `rows` listed under `area`: one per
/// line, or packed into columns with `column.ui` ([`parse::packed`]).
///
/// Git leaves spaces in these paths unquoted, so a lone `a b c.png` reads as
/// three columns. Git sorts the list, so columns that read out of order were
/// blanks inside paths: the rows are then one path each.
fn list_paths(s: &mut Status, area: Option<usize>, rows: &mut Vec<&str>) {
	let (a, change) = match area {
		Some(a @ UNTRACKED) => (a, ("untracked", "muted")),
		Some(a @ IGNORED) => (a, ("ignored", "muted")),
		_ => return,
	};
	let packed = parse::packed(rows);
	if packed.is_sorted_by(|x, y| x < y) {
		s.sections[a].extend(packed.iter().map(|p| entry(change, p)));
	} else {
		s.sections[a].extend(rows.iter().map(|p| entry(change, p)));
	}
	rows.clear();
}

/// The area a long-form section header opens.
fn section(t: &str) -> Option<usize> {
	Some(match t {
		"Changes to be committed:" => STAGED,
		"Changes not staged for commit:" => UNSTAGED,
		"Unmerged paths:" => CONFLICTS,
		"Untracked files:" => UNTRACKED,
		"Ignored files:" => IGNORED,
		_ => return None,
	})
}

/// One indented long-form line of a tracked area: `modified:   path (new
/// commits)`.
fn status_entry(entries: &mut Vec<Entry>, t: &str) {
	let Some((c, rest)) = t
		.split_once(':')
		.and_then(|(w, rest)| Some((change(w)?, rest)))
	else {
		return;
	};
	let rest = rest.trim();
	let (rest, note) = match rest.strip_suffix(')').and_then(|r| r.rsplit_once(" (")) {
		Some((p, note)) => (p, Some(note.to_owned())),
		None => (rest, None),
	};
	let (path, from) = renamed(rest);
	entries.push(Entry { change: c, path, from, note });
}

/// The branch line: branch icon and name, upstream, ahead/behind badges.
fn head_row(head: &Head) -> Option<Node> {
	let branch = head.branch.as_deref()?;
	let mut spans = vec![build::span(branch, "strong accent")];
	if let Some(u) = &head.upstream {
		spans.push(build::span(" → ", "muted"));
		spans.push(build::span(u.as_str(), "muted"));
	}
	let mut c = vec![build::icon("branch"), build::text(spans)];
	if head.detached {
		c.push(build::badge(aiden_i18n::tr!("git_tree.detached"), "warning"));
	}
	if head.ahead > 0 {
		c.push(build::badge(aiden_i18n::tr!("git_tree.ahead", count = head.ahead), "success"));
	}
	if head.behind > 0 {
		c.push(build::badge(aiden_i18n::tr!("git_tree.behind", count = head.behind), "warning"));
	}
	if head.gone {
		c.push(build::badge(aiden_i18n::tr!("git_tree.upstream_gone"), "error"));
	}
	Some(build::row(c))
}

/// A path label: `old → new` for renames, each a link.
fn path_label(path: &str, from: Option<&str>, cwd: Option<&Path>) -> Vec<Span> {
	match from {
		Some(from) => {
			vec![build::path(from, cwd), build::span(" → ", "muted"), build::path(path, cwd)]
		},
		None => vec![build::path(path, cwd)],
	}
}

/// A list capped at [`MAX_ROWS`], the rest summarized.
fn capped(items: Vec<Item>) -> Vec<Node> {
	let hidden = items.len().saturating_sub(MAX_ROWS);
	let mut c = vec![build::list(items.into_iter().take(MAX_ROWS).collect())];
	if hidden > 0 {
		c.push(build::overflow(hidden));
	}
	c
}

/// The tiny tinted letter a status row leads with (`M` modified, `A` added,
/// `D` deleted, `?` untracked, …), beside its path instead of a word across
/// the pane; a conflict's `U` (its kind follows the path).
fn status_pill(change: (&'static str, &'static str), key: &str) -> Span {
	let letter = match change.0 {
		_ if key == "untracked" => "?",
		_ if key == "ignored" => "!",
		"added" => "A",
		"deleted" => "D",
		"renamed" => "R",
		"copied" => "C",
		"typechange" => "T",
		"modified" => "M",
		_ => "U",
	};
	let tone = if key == "untracked" || key == "ignored" {
		"muted"
	} else {
		change.1
	};
	build::span(letter, &format!("mark status {tone}"))
}

/// Branch head, notes, then one section per non-empty area. A row leads
/// with its change's letter ([`status_pill`]); a conflict names its kind
/// after the path.
fn status_view(s: &Status, cwd: Option<&Path>) -> Node {
	let mut c: Vec<Node> = head_row(&s.head).into_iter().collect();
	if !s.notes.is_empty() {
		c.push(build::lines(
			s.notes
				.iter()
				.map(|n| build::text(vec![build::span(n.as_str(), "muted")]))
				.collect(),
		));
	}
	for ((title_key, key, tone), entries) in AREAS.iter().zip(&s.sections) {
		if entries.is_empty() {
			continue;
		}
		let items = entries
			.iter()
			.map(|e| Item {
				label: std::iter::once(status_pill(e.change, key))
					.chain(path_label(&e.path, e.from.as_deref(), cwd))
					.collect(),
				detail: e
					.note
					.iter()
					.map(|n| build::span(n.as_str(), "muted"))
					.chain((e.change.1 == "error").then(|| build::span(e.change.0, "error")))
					.collect(),
				..Item::default()
			})
			.collect();
		let head = vec![
			build::span(aiden_i18n::tr!(title_key), "strong"),
			build::span(format!(" {}", entries.len()), "muted"),
		];
		c.push(build::section(head, capped(items)).key(*key).tone(tone));
	}
	if s.clean {
		c.push(build::text(vec![build::span(
			aiden_i18n::tr!("git_tree.nothing_to_commit_working_tree_clean"),
			"success",
		)]));
	}
	build::col(c)
}

/// One file of a patch.
pub struct FileDiff {
	path:   String,
	from:   Option<String>,
	change: (&'static str, &'static str),
	/// Hunks from the first `@@` on.
	hunks:  String,
	/// A combined (`diff --cc`) diff, which the native diff doesn't read.
	merged: bool,
	binary: bool,
	ins:    usize,
	del:    usize,
}

impl FileDiff {
	/// An empty file record for `path`.
	const fn new(path: String, change: (&'static str, &'static str), merged: bool) -> Self {
		Self { path, from: None, change, hunks: String::new(), merged, binary: false, ins: 0, del: 0 }
	}

	/// The file as a bare card: status, path and counts in the head, the
	/// native diff as body. `commit` is the commit whose patch it is, if one's:
	/// the card is keyed `commit:path` (a log shows a path once per commit), and
	/// a combined diff is its merge's, not a conflict.
	pub fn card(&self, commit: Option<&str>, cwd: Option<&Path>) -> Node {
		let change = if self.merged && commit.is_some() {
			("merged", "info")
		} else {
			self.change
		};
		let mut head = vec![build::span(change.0, change.1), build::span(" ", "")];
		head.extend(path_label(&self.path, self.from.as_deref(), cwd));
		if self.ins + self.del > 0 {
			head.push(build::span("  ", ""));
			head.push(build::span(format!("+{}", self.ins), "ins"));
			head.push(build::span(" ", ""));
			head.push(build::span(format!("−{}", self.del), "del"));
		}
		let body = if self.merged {
			vec![build::code(self.hunks.as_str(), Some("diff"), None)]
		} else if !self.hunks.is_empty() {
			vec![build::diff(self.hunks.as_str(), Some(self.path.as_str()))]
		} else if self.binary {
			vec![build::text(vec![build::span(aiden_i18n::tr!("git_tree.binary_file"), "muted")])]
		} else {
			Vec::new()
		};
		let card = build::card(head, body).prop("variant", "bare");
		match commit {
			Some(commit) => card.key(format!("{commit}:{}", self.path)),
			None => card.key(self.path.as_str()),
		}
	}
}

/// `x` from an `a/x` / `b/x` side of a header (any one-letter prefix, quotes
/// removed).
fn unprefix(s: &str) -> String {
	let s = unquote(s.trim_end_matches('\t'));
	let b = s.as_bytes();
	if b.len() > 2 && b[1] == b'/' && b[0].is_ascii_lowercase() {
		s[2..].to_owned()
	} else {
		s
	}
}

/// The path of `diff --git a/x b/x` (both sides equal), else its second side.
fn git_header_path(h: &str) -> String {
	let n = h.len();
	if n % 2 == 1
		&& let Some((a, b)) = h.split_at_checked(n / 2)
		&& let Some(b) = b.strip_prefix(' ')
	{
		let (a, b) = (unprefix(a), unprefix(b));
		if a == b {
			return b;
		}
	}
	h.split_once(" b/")
		.map_or_else(|| unprefix(h), |(_, b)| unquote(b))
}

/// The files of a patch, in order; `* Unmerged path x` lines become
/// content-less entries.
pub fn patch_files<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<FileDiff> {
	let mut files: Vec<FileDiff> = Vec::new();
	let mut in_hunks = false;
	let mut parents = 1;
	for t in lines {
		if let Some(h) = t.strip_prefix("diff --git ") {
			files.push(FileDiff::new(git_header_path(h), ("modified", "warning"), false));
			(in_hunks, parents) = (false, 1);
			continue;
		}
		if let Some(p) = t
			.strip_prefix("diff --cc ")
			.or_else(|| t.strip_prefix("diff --combined "))
		{
			files.push(FileDiff::new(unquote(p), ("conflict", "error"), true));
			(in_hunks, parents) = (false, 2);
			continue;
		}
		if let Some(p) = t.strip_prefix("* Unmerged path ") {
			files.push(FileDiff::new(unquote(p), ("unmerged", "error"), false));
			in_hunks = false;
			continue;
		}
		let Some(f) = files.last_mut() else {
			continue;
		};
		if t.starts_with("@@") {
			in_hunks = true;
			parents = t
				.bytes()
				.take_while(|&b| b == b'@')
				.count()
				.saturating_sub(1)
				.max(1);
		}
		if in_hunks {
			let marks = t.get(..parents.min(t.len())).unwrap_or("");
			if !t.starts_with("@@") {
				if marks.contains('+') {
					f.ins += 1;
				} else if marks.contains('-') {
					f.del += 1;
				}
			}
			f.hunks.push_str(t);
			f.hunks.push('\n');
			continue;
		}
		if t.starts_with("new file mode") {
			f.change = ("added", "success");
		} else if t.starts_with("deleted file mode") {
			f.change = ("deleted", "error");
		} else if let Some(p) = t.strip_prefix("rename from ") {
			f.from = Some(unquote(p));
			f.change = ("renamed", "info");
		} else if let Some(p) = t.strip_prefix("rename to ") {
			f.path = unquote(p);
		} else if let Some(p) = t.strip_prefix("copy from ") {
			f.from = Some(unquote(p));
			f.change = ("copied", "info");
		} else if let Some(p) = t.strip_prefix("copy to ") {
			f.path = unquote(p);
		} else if t.starts_with("old mode") && f.change.0 == "modified" {
			f.change = ("mode", "info");
		} else if let Some(p) = t.strip_prefix("+++ ") {
			if p != "/dev/null" && !f.merged {
				f.path = unprefix(p);
			}
		} else if t.starts_with("Binary files ") || t == "GIT binary patch" {
			f.binary = true;
		}
	}
	files
}

/// A patch as one bare card per file ([`FileDiff::card`]), `None` without
/// files.
pub fn patch(lines: &[OutputLine], cwd: Option<&Path>) -> Option<Node> {
	let files = patch_files(lines.iter().map(|l| l.text.as_str()));
	if files.is_empty() {
		return None;
	}
	let hidden = files.len().saturating_sub(MAX_ROWS);
	let mut cards: Vec<Node> = files
		.iter()
		.take(MAX_ROWS)
		.map(|f| f.card(None, cwd))
		.collect();
	if hidden > 0 {
		cards.push(build::overflow(hidden));
	}
	Some(build::col(cards))
}

/// `git diff`: its patch.
fn diff_patch(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	patch(lines, ctx.cwd.as_deref())
}

/// One `--stat` (or `--numstat`) row.
pub struct StatRow {
	pub(crate) path:  String,
	pub(crate) from:  Option<String>,
	/// Changed lines, `None` for binary or unmerged files.
	pub(crate) count: Option<usize>,
	pub(crate) ins:   usize,
	pub(crate) del:   usize,
	/// What git prints instead of a count (`Bin 0 -> 12 bytes`, `Unmerged`).
	pub(crate) note:  Option<String>,
}

/// A rename in a stat path: `old => new` or `dir/{a => b}/f`.
pub fn stat_path(p: &str) -> (String, Option<String>) {
	if let (Some(open), Some(close)) = (p.find('{'), p.rfind('}'))
		&& let Some((a, b)) = p[open + 1..close].split_once(" => ")
	{
		let (pre, post) = (&p[..open], &p[close + 1..]);
		let join = |mid: &str| {
			let p = format!("{pre}{mid}{post}").replace("//", "/");
			p.strip_prefix('/').map_or_else(|| p.clone(), str::to_owned)
		};
		return (join(b), Some(join(a)));
	}
	match p.split_once(" => ") {
		Some((a, b)) => (b.to_owned(), Some(a.to_owned())),
		None => (p.to_owned(), None),
	}
}

/// A ` path | 12 ++++--` line; insertions and deletions split `count` as
/// the graph's `+` and `-` do.
pub fn stat_row(t: &str) -> Option<StatRow> {
	let (p, r) = t.rsplit_once(" | ")?;
	let (path, from) = stat_path(p.trim());
	let r = r.trim();
	let (count, rest) = r.split_once(' ').unwrap_or((r, ""));
	let Ok(count) = count.parse::<usize>() else {
		return Some(StatRow { path, from, count: None, ins: 0, del: 0, note: Some(r.to_owned()) });
	};
	let plus = rest.bytes().filter(|&b| b == b'+').count();
	let minus = rest.bytes().filter(|&b| b == b'-').count();
	let ins = (count * plus + usize::midpoint(plus, minus))
		.checked_div(plus + minus)
		.unwrap_or(0);
	Some(StatRow { path, from, count: Some(count), ins, del: count - ins, note: None })
}

/// Whether `t` is the ` N files changed, …` summary.
pub fn stat_summary(t: &str) -> bool {
	t.contains(" file changed") || t.contains(" files changed")
}

/// Per-file stat rows as one table: the path (a link; shortened `.../x` paths
/// stay plain), `+N −M`, and a meter split into insertions and deletions,
/// scaled to the largest file. Binary and unmerged files show git's note in
/// place of the counts.
pub fn stat_table(rows: &[StatRow], cwd: Option<&Path>) -> Vec<Node> {
	let max = rows
		.iter()
		.filter_map(|r| r.count)
		.max()
		.unwrap_or(0)
		.max(1) as f64;
	let hidden = rows.len().saturating_sub(MAX_ROWS);
	let cols = vec![
		Col { grow: 1.0, priority: 2, truncate: Truncate::Start, ..Col::new("path", "") },
		Col { align: Align::End, priority: 1, ..Col::new("count", "") },
		Col { grow: 0.5, ..Col::new("bar", "") },
	];
	let cells: Vec<Vec<Cell>> = rows
		.iter()
		.take(MAX_ROWS)
		.map(|r| {
			let path = if r.path.starts_with("...") {
				vec![build::span(r.path.as_str(), "path")]
			} else {
				path_label(&r.path, r.from.as_deref(), cwd)
			};
			if r.count.is_none() {
				let note = r.note.as_deref().unwrap_or("");
				let tone = if note == "Unmerged" { "error" } else { "muted" };
				return vec![path.into(), Vec::new().into(), vec![build::span(note, tone)].into()];
			}
			let counts = vec![
				build::span(format!("+{}", r.ins), "ins"),
				build::span(" ", ""),
				build::span(format!("−{}", r.del), "del"),
			];
			let bar = build::meter_parts_cell(&[
				(r.ins as f64 / max, "toolDiffAdded"),
				(r.del as f64 / max, "toolDiffRemoved"),
			]);
			vec![path.into(), counts.into(), bar]
		})
		.collect();
	let mut c = vec![build::table(cols, cells)];
	if hidden > 0 {
		c.push(build::overflow(hidden));
	}
	c
}

/// `git diff --stat`: meter rows and the summary line.
fn diff_stat(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let mut rows = Vec::new();
	let mut summary = None;
	for line in lines {
		let t = line.text.as_str();
		if stat_summary(t) {
			summary = Some(t.trim());
		} else if let Some(r) = stat_row(t) {
			rows.push(r);
		}
	}
	if rows.is_empty() {
		return None;
	}
	let mut c = stat_table(&rows, ctx.cwd.as_deref());
	c.extend(summary.map(|s| build::text(vec![build::span(s, "muted")])));
	Some(build::col(c))
}

/// `git diff --name-only`: a list of paths.
fn diff_names(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let cwd = ctx.cwd.as_deref();
	let items: Vec<Item> = lines
		.iter()
		.map(|l| l.text.trim())
		.filter(|t| !t.is_empty())
		.map(|t| Item {
			label: vec![build::path(unquote(t), cwd)],
			icon: Some("file".into()),
			..Item::default()
		})
		.collect();
	(!items.is_empty()).then(|| build::col(capped(items)))
}

/// `git diff --name-status`: paths with their status (`M`, `A`, `D`, `R100 old
/// new`).
fn diff_name_status(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let cwd = ctx.cwd.as_deref();
	let mut items = Vec::new();
	for line in lines {
		let t = line.text.trim();
		if t.is_empty() {
			continue;
		}
		let (code, rest) = t.split_once(char::is_whitespace)?;
		let letter = code.get(..1)?;
		let (word, tone) = change(letter)?;
		let word = if letter == "U" { "unmerged" } else { word };
		let rest = rest.trim();
		let pair = if matches!(letter, "R" | "C") {
			rest
				.split_once('\t')
				.or_else(|| rest.split_once(char::is_whitespace))
		} else {
			None
		};
		let label = match pair {
			Some((from, to)) => path_label(&unquote(to), Some(&unquote(from)), cwd),
			None => path_label(&unquote(rest), None, cwd),
		};
		let similarity = code.get(1..).filter(|s| !s.is_empty());
		items.push(Item {
			label,
			detail: similarity.map_or_default(|s| vec![build::span(format!("{s}%"), "muted")]),
			value: vec![build::span(word, tone)],
			..Item::default()
		});
	}
	(!items.is_empty()).then(|| build::col(capped(items)))
}

/// `git branch` (`-v`, `-vv`, `-a`, `-r`): current branch marked, upstream and
/// ahead/behind, sha and subject.
fn branch(lines: &[OutputLine], _status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let mut items = Vec::new();
	for line in lines {
		let t = line.text.trim_end();
		if t.is_empty() {
			continue;
		}
		let (marker, name) = t.split_at_checked(2)?;
		if !matches!(marker, "* " | "  " | "+ ") {
			return None;
		}
		items.push(branch_item(marker, name));
	}
	(!items.is_empty()).then(|| build::col(capped(items)))
}

/// One branch line after its two-column marker (`*` current, `+` checked out in
/// another worktree).
fn branch_item(marker: &str, t: &str) -> Item {
	let (name, rest) =
		if let Some((inner, rest)) = t.strip_prefix('(').and_then(|r| r.split_once(')')) {
			(format!("({inner})"), rest)
		} else {
			let (n, r) = t.split_once(' ').unwrap_or((t, ""));
			(n.to_owned(), r)
		};
	let rest = rest.trim_start();
	let current = marker == "* ";
	let style = if current {
		"strong accent"
	} else if name.starts_with("remotes/") {
		"muted"
	} else {
		""
	};
	let mut item = Item {
		label: vec![build::span(name, style)],
		icon: Some(if current { "check" } else { "branch" }.into()),
		tone: current.then_some("accent"),
		..Item::default()
	};
	if marker == "+ " {
		item
			.detail
			.push(build::span(aiden_i18n::tr!("git_tree.worktree"), "info"));
	}
	if let Some(target) = rest.strip_prefix("-> ") {
		item
			.detail
			.push(build::span(format!("→ {target}"), "muted"));
		return item;
	}
	let (sha, rest) = rest.split_once(' ').unwrap_or((rest, ""));
	if sha.is_empty() {
		return item;
	}
	let mut subject = rest.trim_start();
	if let Some((track, after)) = subject.strip_prefix('[').and_then(|s| {
		s.split_once("] ")
			.or_else(|| s.strip_suffix(']').map(|s| (s, "")))
	}) {
		subject = after;
		let (upstream, counts) = match track.split_once(": ") {
			Some((u, c)) => (Some(u), c),
			None if track.starts_with("ahead") || track.starts_with("behind") || track == "gone" => {
				(None, track)
			},
			None => (Some(track), ""),
		};
		let mut head = Head::default();
		for part in counts.split(", ") {
			tracking(&mut head, part);
		}
		if let Some(u) = upstream {
			item.value.push(build::span(u, "muted"));
		}
		if head.ahead > 0 {
			item
				.value
				.push(build::span(format!(" ↑{}", head.ahead), "success"));
		}
		if head.behind > 0 {
			item
				.value
				.push(build::span(format!(" ↓{}", head.behind), "warning"));
		}
		if head.gone {
			item
				.value
				.push(build::span(aiden_i18n::tr!("git_tree.gone"), "error"));
		}
	}
	item.detail.push(build::span(sha, "muted"));
	if !subject.is_empty() {
		item.detail.push(build::span(" ", ""));
		item.detail.push(build::span(subject, ""));
	}
	item
}

/// `git tag` (`-l`, `-n`): tags with their annotation lines as detail.
fn tag(lines: &[OutputLine], _status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let mut items: Vec<Item> = Vec::new();
	for line in lines {
		let t = line.text.trim_end();
		if t.is_empty() {
			continue;
		}
		if t.starts_with(' ') {
			let last = items.last_mut()?;
			last
				.detail
				.push(build::span(format!(" {}", t.trim()), "muted"));
			continue;
		}
		let (name, note) = t.split_once(' ').unwrap_or((t, ""));
		let note = note.trim();
		items.push(Item {
			label: vec![build::span(name, "strong")],
			detail: if note.is_empty() {
				Vec::new()
			} else {
				vec![build::span(note, "")]
			},
			icon: Some("tag".into()),
			..Item::default()
		});
	}
	(!items.is_empty()).then(|| build::col(capped(items)))
}

/// A URL as a link when it is a web address, else plain text.
fn url_span(url: &str) -> Span {
	if url.starts_with("https://") || url.starts_with("http://") {
		build::link(url, url, "")
	} else {
		build::span(url, "")
	}
}

/// `git remote -v`: one row per remote and URL, fetch and push merged when they
/// match.
fn remote(lines: &[OutputLine], _status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let mut rows: Vec<(String, String, Vec<&'static str>)> = Vec::new();
	for line in lines {
		let t = line.text.trim();
		if t.is_empty() {
			continue;
		}
		let (name, rest) = t.split_once(char::is_whitespace)?;
		let rest = rest.trim();
		let (url, dir) = if let Some((u, _)) = rest.rsplit_once(" (fetch)") {
			(u.trim(), "fetch")
		} else if let Some((u, _)) = rest.rsplit_once(" (push)") {
			(u.trim(), "push")
		} else {
			return None;
		};
		match rows.iter_mut().find(|(n, u, _)| n == name && u == url) {
			Some((_, _, dirs)) => dirs.push(dir),
			None => rows.push((name.to_owned(), url.to_owned(), vec![dir])),
		}
	}
	if rows.is_empty() {
		return None;
	}
	let cols = vec![
		Col::new("name", aiden_i18n::tr!("git_tree.name")),
		Col { grow: 1.0, ..Col::new("url", aiden_i18n::tr!("git_tree.url")) },
		Col::new("dir", aiden_i18n::tr!("git_tree.direction")),
	];
	let rows = rows
		.iter()
		.map(|(name, url, dirs)| {
			vec![vec![build::span(name.as_str(), "strong")], vec![url_span(url)], vec![build::span(
				dirs.join(" · "),
				"muted",
			)]]
		})
		.collect();
	Some(build::table(cols, rows))
}

/// Progress phases git and remotes report.
const PHASES: &[&str] = &[
	"Enumerating objects",
	"Counting objects",
	"Compressing objects",
	"Writing objects",
	"Receiving objects",
	"Unpacking objects",
	"Resolving deltas",
	"Checking connectivity",
	"Updating files",
	"Checking out files",
	"Filtering content",
	"Updating index flags",
];

/// One progress phase at its latest line.
struct Phase {
	name:   String,
	/// Fraction done, `None` when git only counts.
	value:  Option<f64>,
	/// `1/17` or a plain count.
	counts: String,
	/// Throughput and sizes (`911 bytes | 911.00 KiB/s`).
	extra:  String,
	done:   bool,
}

/// A progress line: `Receiving objects:  45% (690/1532), 3.10 MiB | 6.20
/// MiB/s`, `remote: Counting objects: 17, done.`
fn phase(t: &str) -> Option<Phase> {
	let t = t.strip_prefix("remote: ").unwrap_or(t).trim();
	let (name, rest) = t.split_once(": ")?;
	if !PHASES.contains(&name) {
		return None;
	}
	let rest = rest.trim();
	let (rest, done) = match rest
		.split_once(", done")
		.or_else(|| rest.split_once(", completed"))
	{
		Some((r, _)) => (r, true),
		None => (rest, false),
	};
	let (value, counts, extra) = match rest.split_once('%') {
		Some((pct, after)) => {
			let pct: f64 = pct.trim().parse().ok()?;
			let after = after.trim();
			let (counts, extra) = match after.strip_prefix('(').and_then(|a| a.split_once(')')) {
				Some((c, e)) => (c, e.trim_start_matches(',').trim()),
				None => ("", after),
			};
			(Some(pct / 100.0), counts, extra)
		},
		None => (done.then_some(1.0), rest, ""),
	};
	Some(Phase {
		name: name.to_owned(),
		value,
		counts: counts.to_owned(),
		extra: extra.to_owned(),
		done,
	})
}

/// One ref update of a fetch/push report.
struct RefUpdate {
	/// git's flag: ` ` fast-forward, `+` forced, `-` pruned, `t` tag update, `*`
	/// new, `!` rejected, `=` up to date.
	flag:   char,
	/// `a1b2..c3d4`, `[new branch]`, `branch`, …
	change: String,
	from:   String,
	to:     String,
	reason: String,
}

/// ` + d9082d7...a88b7b4 feature    -> origin/feature  (forced update)`.
fn ref_update(t: &str) -> Option<RefUpdate> {
	let mut chars = t.chars();
	let (lead, flag, sep) = (chars.next()?, chars.next()?, chars.next()?);
	if lead != ' ' || sep != ' ' || !" +-t*!=".contains(flag) {
		return None;
	}
	let rest = t[3..].trim_start();
	let (change, rest) = if let Some((c, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']'))
	{
		(format!("[{c}]"), r)
	} else {
		let (c, r) = rest.split_once(' ')?;
		(c.to_owned(), r)
	};
	let (from, to) = rest.split_once(" -> ")?;
	let to = to.trim();
	let (to, reason) = match to.strip_suffix(')').and_then(|r| r.rsplit_once(" (")) {
		Some((to, reason)) => (to.trim(), reason),
		None => (to, ""),
	};
	Some(RefUpdate {
		flag,
		change,
		from: from.trim().to_owned(),
		to: to.to_owned(),
		reason: reason.to_owned(),
	})
}

impl RefUpdate {
	/// The state word and tone of this update.
	fn state(&self) -> (String, &'static str) {
		match self.flag {
			'*' => (self.change.trim_matches(['[', ']']).to_owned(), "success"),
			'+' => ("forced".into(), "warning"),
			'-' => ("deleted".into(), "muted"),
			't' => ("tag update".into(), "info"),
			'!' => ("rejected".into(), "error"),
			'=' => (aiden_i18n::tr!("git_tree.up_to_date").into_owned(), "muted"),
			_ => ("updated".into(), "info"),
		}
	}
}

/// A transfer's report line that isn't progress, a ref or a stat, with its
/// tone.
fn note(t: &str) -> (String, &'static str) {
	let tone = if t.starts_with("error:") || t.starts_with("fatal:") || t.starts_with("CONFLICT") {
		"error"
	} else if t.starts_with("warning:") {
		"warning"
	} else if t == "Fast-forward"
		|| t.starts_with("Already up to date")
		|| t.starts_with("Successfully rebased")
	{
		"success"
	} else {
		"muted"
	};
	(t.to_owned(), tone)
}

/// `git fetch`/`pull`/`push`/`clone`: live phase progress, the ref-update
/// table, pull's diffstat and git's notes.
fn transfer(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let mut heads: Vec<Node> = Vec::new();
	let mut phases: Vec<Phase> = Vec::new();
	let mut refs: Vec<RefUpdate> = Vec::new();
	let mut stats: Vec<StatRow> = Vec::new();
	let mut summary = None;
	let mut notes: Vec<(String, &'static str)> = Vec::new();
	for line in lines {
		let t = line.text.trim_end();
		if t.trim().is_empty() {
			continue;
		}
		if let Some(p) = phase(t) {
			match phases.iter_mut().find(|q| q.name == p.name) {
				Some(q) => *q = p,
				None => phases.push(p),
			}
		} else if let Some(r) = ref_update(t) {
			refs.push(r);
		} else if let Some((word, url)) = t
			.split_once(' ')
			.filter(|(w, _)| matches!(*w, "From" | "To"))
		{
			heads.push(build::text(vec![
				build::span(format!("{word} "), "muted"),
				url_span(url.trim()),
			]));
		} else if t.starts_with("Cloning into ") {
			heads.push(build::text(vec![build::span(t, "strong")]));
		} else if stat_summary(t) {
			summary = Some(t.trim().to_owned());
		} else if let Some(r) = t.starts_with(' ').then(|| stat_row(t)).flatten() {
			stats.push(r);
		} else if let Some(msg) = t.strip_prefix("remote:") {
			let msg = msg.trim();
			if !msg.is_empty() {
				notes.push((msg.to_owned(), "muted"));
			}
		} else {
			notes.push(note(t.trim()));
		}
	}
	let mut c = heads;
	for p in &phases {
		let mut label = vec![build::span(p.name.as_str(), "strong")];
		if !p.counts.is_empty() {
			label.push(build::span(format!("  {}", p.counts), "num"));
		}
		if !p.extra.is_empty() {
			label.push(build::span(format!("  {}", p.extra), "muted"));
		}
		let value = if p.done { Some(1.0) } else { p.value };
		c.push(build::progress(value, label).key(p.name.as_str()));
	}
	if !refs.is_empty() {
		let cols = vec![
			Col::new("state", aiden_i18n::tr!("git_tree.state")),
			Col::new("change", aiden_i18n::tr!("git_tree.change")),
			Col::new("from", aiden_i18n::tr!("git_tree.from")),
			Col { grow: 1.0, ..Col::new("to", aiden_i18n::tr!("git_tree.to")) },
			Col::new("reason", aiden_i18n::tr!("git_tree.reason")),
		];
		let rows = refs
			.iter()
			.map(|r| {
				let (state, tone) = r.state();
				let change = if r.change.starts_with('[') {
					String::new()
				} else {
					r.change.clone()
				};
				vec![
					vec![build::span(state, tone)],
					vec![build::span(change, "muted")],
					vec![build::span(r.from.as_str(), "")],
					vec![build::span(r.to.as_str(), "strong")],
					vec![build::span(r.reason.as_str(), if r.flag == '!' { "error" } else { "muted" })],
				]
			})
			.collect();
		c.push(build::table(cols, rows));
	}
	if !stats.is_empty() {
		c.extend(stat_table(&stats, ctx.cwd.as_deref()));
	}
	c.extend(summary.map(|s| build::text(vec![build::span(s, "muted")])));
	if !notes.is_empty() {
		c.push(build::lines(
			notes
				.into_iter()
				.map(|(n, tone)| {
					let span = if n.starts_with("http") {
						url_span(&n)
					} else {
						build::span(n, tone)
					};
					build::text(vec![span])
				})
				.collect(),
		));
	}
	(!c.is_empty()).then(|| build::col(c))
}

/// A directory or file of a path tree.
struct PathNode {
	name:     String,
	/// The whole path, for links.
	full:     String,
	children: Vec<Self>,
	dir:      bool,
}

/// Inserts the path `full` split into `parts` under `nodes`, the children
/// of directory `dir` (`""` at the top).
fn insert(nodes: &mut Vec<PathNode>, dir: &str, parts: &[&str], full: &str) {
	let Some((first, rest)) = parts.split_first() else {
		return;
	};
	if rest.is_empty() {
		nodes.push(PathNode {
			name:     (*first).to_owned(),
			full:     full.to_owned(),
			children: Vec::new(),
			dir:      false,
		});
		return;
	}
	let at = if let Some(at) = nodes.iter().rposition(|n| n.dir && n.name == *first) {
		at
	} else {
		nodes.push(PathNode {
			name:     (*first).to_owned(),
			full:     if dir.is_empty() {
				(*first).to_owned()
			} else {
				format!("{dir}/{first}")
			},
			children: Vec::new(),
			dir:      true,
		});
		nodes.len() - 1
	};
	let node = &mut nodes[at];
	insert(&mut node.children, &node.full, rest, full);
}

/// Files under `n`.
fn file_count(n: &PathNode) -> usize {
	if n.dir {
		n.children.iter().map(file_count).sum()
	} else {
		1
	}
}

/// A path tree node, its name linking to it: directories open at the top
/// level (everywhere when `open_all`).
fn tree_node(n: PathNode, depth: usize, open_all: bool, cwd: Option<&Path>) -> TreeNode {
	let count = file_count(&n);
	let mut label = build::path(n.full.as_str(), cwd);
	label["t"] = n.name.into();
	if !n.dir {
		return TreeNode { label: vec![label], icon: Some("file".into()), ..TreeNode::default() };
	}
	label["s"] = "path strong".into();
	TreeNode {
		label:    vec![label, build::span(format!("  {count}"), "muted")],
		icon:     Some("folder".into()),
		open:     open_all || depth == 0,
		children: n
			.children
			.into_iter()
			.map(|c| tree_node(c, depth + 1, open_all, cwd))
			.collect(),
	}
}

/// `git ls-files` / `git ls-tree -r --name-only`: the paths as a tree.
fn files(lines: &[OutputLine], _status: Option<i32>, ctx: &Ctx) -> Option<Node> {
	let paths: Vec<String> = lines
		.iter()
		.map(|l| l.text.trim())
		.filter(|t| !t.is_empty())
		.map(unquote)
		.collect();
	if paths.is_empty() {
		return None;
	}
	let mut roots = Vec::new();
	for p in paths.iter().take(MAX_ROWS) {
		insert(&mut roots, "", &p.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>(), p);
	}
	let open_all = paths.len() <= 200;
	let cwd = ctx.cwd.as_deref();
	let mut c = vec![
		build::text(vec![build::span(
			aiden_i18n::tr!("counts.files", count = paths.len()),
			"muted",
		)]),
		build::tree(
			roots
				.into_iter()
				.map(|n| tree_node(n, 0, open_all, cwd))
				.collect(),
		),
	];
	if paths.len() > MAX_ROWS {
		c.push(build::overflow(paths.len() - MAX_ROWS));
	}
	Some(build::col(c))
}

#[cfg(test)]
mod tests {
	use serde_json::Value;
	use aiden_term::Invocation;

	use super::*;
	use crate::testing::{find, recognize, view};

	/// What this family opens for `line` in `/tmp`.
	fn try_open(line: &str) -> Option<Box<dyn Lens>> {
		let run = Invocation { line, typed: line, cwd: Some(Path::new("/tmp")) };
		open(&Command::parse(&run).expect("simple command"))
	}

	/// The lens this family opens for `line` in `/tmp`.
	fn lens(line: &str) -> Box<dyn Lens> {
		try_open(line).expect("recognized")
	}

	/// Concatenated span text of a span array.
	fn spans_text(v: &Value) -> String {
		v.as_array()
			.into_iter()
			.flatten()
			.filter_map(|s| s["t"].as_str())
			.collect()
	}

	/// Every item label's text, in order.
	fn labels(node: &Node) -> Vec<String> {
		find(node, "list")
			.iter()
			.flat_map(|l| l["c"].as_array().cloned().unwrap_or_default())
			.map(|i| {
				// A status row's leading letter pill is not part of its name.
				let label: Vec<Value> = i["p"]["label"]
					.as_array()
					.into_iter()
					.flatten()
					.filter(|s| !s["s"].as_str().is_some_and(|s| s.contains("status")))
					.cloned()
					.collect();
				spans_text(&Value::Array(label))
			})
			.collect()
	}

	/// The section whose key is `key`.
	fn section_of<'a>(node: &'a Node, key: &str) -> &'a Node {
		find(node, "section")
			.into_iter()
			.find(|s| s["p"]["key"] == key)
			.expect(key)
	}

	#[test]
	fn recognizes_the_family_and_declines_unread_formats() {
		assert_eq!(recognize("git status").as_deref(), Some("git.status"));
		assert_eq!(recognize("git -C src status -sb").as_deref(), Some("git.status"));
		assert_eq!(recognize("git diff --cached --stat").as_deref(), Some("git.diff"));
		assert_eq!(recognize("git branch -vv").as_deref(), Some("git.branch"));
		assert_eq!(recognize("git tag -n").as_deref(), Some("git.tag"));
		assert_eq!(recognize("git remote -v").as_deref(), Some("git.remote"));
		assert_eq!(recognize("git pull --ff-only").as_deref(), Some("git.transfer"));
		assert_eq!(recognize("git ls-files").as_deref(), Some("git.files"));
		assert_eq!(recognize("git ls-tree -r --name-only HEAD").as_deref(), Some("git.files"));
		for line in [
			"git status --porcelain=v2",
			"git status -z",
			"git diff --word-diff",
			"git diff --color-words",
			"git diff --stat -p",
			"git diff --format=%H",
			"git branch new-feature",
			"git branch -D old",
			"git tag v1.0",
			"git tag -a v1.0 -m release",
			"git remote",
			"git remote add origin url",
			"git push --porcelain",
			"git ls-files -s",
			"git ls-tree HEAD",
		] {
			assert!(try_open(line).is_none(), "{line}");
		}
	}

	#[test]
	fn long_status_sections_cover_conflicts_renames_and_columned_untracked() {
		let v =
			view(lens("git status"), include_str!("../tests/fixtures/git_tree/status_long.txt"), 0)
				.unwrap();
		let staged = section_of(&v, "staged");
		assert_eq!(spans_text(&staged["p"]["head"]), "Staged 4");
		assert_eq!(labels(staged), [
			"docs/notes.md",
			"gone.txt",
			"old.txt → renamed.txt",
			"src/lib.rs"
		]);
		assert_eq!(labels(section_of(&v, "conflicts")), ["README.md"]);
		assert_eq!(section_of(&v, "conflicts")["p"]["tone"], "error");
		assert_eq!(labels(section_of(&v, "unstaged")), ["docs/notes.md", "src/main.rs"]);
		assert_eq!(labels(section_of(&v, "untracked")), ["build/", "scratch.log"]);
		let rename = find(staged, "item").into_iter().nth(2).unwrap();
		assert_eq!(rename["p"]["label"][0]["t"], "R");
		assert_eq!(rename["p"]["label"][3]["href"], "file:///tmp/renamed.txt");
		assert!(
			find(&v, "text")
				.iter()
				.any(|t| spans_text(&t["p"]["spans"]) == "You have unmerged paths.")
		);
	}

	/// `column.ui` pads each column by one blank past its longest path, fills
	/// columns top down, and leaves spaces in paths unquoted.
	#[test]
	fn columned_untracked_paths_split_at_column_starts_only() {
		let v =
			view(lens("git status"), include_str!("../tests/fixtures/git_tree/status_columns.txt"), 0)
				.unwrap();
		assert_eq!(labels(section_of(&v, "untracked")), [
			"crates/aiden/goldens/fixtures/lens-just.just",
			"crates/aiden/goldens/lens-just.txt",
			"crates/lens/tests/fixtures/rust/just_install.txt",
			"d1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.txt",
			"d2/bb.just",
			"d2/cccccc.txt",
			"my file.txt",
		]);
	}

	/// Without `column.ui` each row is one path, spaces and all, even when the
	/// words of different rows line up.
	#[test]
	fn untracked_paths_with_spaces_stay_whole() {
		let out = "On branch main\nUntracked files:\n  (use \"git add <file>...\" to include in \
		           what will be committed)\n\tart/active and inactive game graphic \
		           buttons.png\n\tart/my notes.txt\n\tart/my plans.txt\n";
		let v = view(lens("git status"), out, 0).unwrap();
		assert_eq!(labels(section_of(&v, "untracked")), [
			"art/active and inactive game graphic buttons.png",
			"art/my notes.txt",
			"art/my plans.txt",
		]);
	}

	#[test]
	fn short_status_classifies_xy_codes_into_areas() {
		let v = view(
			lens("git status -sb"),
			include_str!("../tests/fixtures/git_tree/status_short_b.txt"),
			0,
		)
		.unwrap();
		assert_eq!(labels(section_of(&v, "conflicts")), ["README.md"]);
		assert_eq!(labels(section_of(&v, "staged")), [
			"docs/notes.md",
			"gone.txt",
			"old.txt → renamed.txt",
			"src/lib.rs"
		]);
		assert_eq!(labels(section_of(&v, "unstaged")), ["docs/notes.md", "src/main.rs"]);
		assert_eq!(labels(section_of(&v, "untracked")), ["build/", "scratch.log"]);
		let conflict = find(section_of(&v, "conflicts"), "item")[0];
		assert_eq!(conflict["p"]["label"][0]["t"], "U");
		assert_eq!(spans_text(&conflict["p"]["detail"]), "both modified");
	}

	#[test]
	fn status_branch_line_shows_upstream_and_divergence() {
		let v = view(
			lens("git status"),
			include_str!("../tests/fixtures/git_tree/status_diverged.txt"),
			0,
		)
		.unwrap();
		let badges: Vec<_> = find(&v, "badge")
			.iter()
			.map(|b| b["p"]["text"].as_str().unwrap().to_owned())
			.collect();
		assert_eq!(badges, ["ahead 2", "behind 3"]);
		assert!(find(&v, "section").is_empty());
		assert!(
			find(&v, "text")
				.iter()
				.any(|t| spans_text(&t["p"]["spans"]).contains("origin/feature"))
		);

		let v = view(lens("git status -sb"), "## feature...origin/feature [behind 4]\n M a.rs\n", 0)
			.unwrap();
		let badges: Vec<_> = find(&v, "badge")
			.iter()
			.map(|b| b["p"]["text"].as_str().unwrap().to_owned())
			.collect();
		assert_eq!(badges, ["behind 4"]);
		assert_eq!(labels(section_of(&v, "unstaged")), ["a.rs"]);
	}

	#[test]
	fn status_outside_a_repository_unwraps() {
		let out = "fatal: not a git repository (or any of the parent directories): .git\n";
		assert!(view(lens("git status"), out, 128).is_none());
	}

	#[test]
	fn diff_is_one_bare_card_per_file_with_counts() {
		let v = view(
			lens("git diff --cached"),
			include_str!("../tests/fixtures/git_tree/diff_cached.txt"),
			0,
		)
		.unwrap();
		let cards = find(&v, "card");
		let keys: Vec<_> = cards
			.iter()
			.map(|c| c["p"]["key"].as_str().unwrap())
			.collect();
		assert_eq!(keys, ["README.md", "docs/notes.md", "gone.txt", "renamed.txt", "src/lib.rs"]);
		assert!(cards.iter().all(|c| c["p"]["variant"] == "bare"));
		let heads: Vec<_> = cards.iter().map(|c| spans_text(&c["p"]["head"])).collect();
		assert_eq!(heads, [
			"unmerged README.md",
			"modified docs/notes.md  +0 −1",
			"deleted gone.txt  +0 −1",
			"renamed old.txt → renamed.txt",
			"added src/lib.rs  +1 −0",
		]);
		assert_eq!(find(&v, "diff").len(), 3);
		assert!(find(cards[3], "diff").is_empty());
	}

	#[test]
	fn diff_of_a_conflict_shows_the_combined_hunk_as_code() {
		let v =
			view(lens("git diff"), include_str!("../tests/fixtures/git_tree/diff.txt"), 0).unwrap();
		let cards = find(&v, "card");
		assert_eq!(spans_text(&cards[0]["p"]["head"]), "conflict README.md  +6 −0");
		assert_eq!(find(cards[0], "code").len(), 1);
		assert_eq!(spans_text(&cards[2]["p"]["head"]), "modified src/main.rs  +2 −1");
		assert!(
			find(cards[2], "diff")[0]["p"]["text"]
				.as_str()
				.unwrap()
				.starts_with("@@ -1,3 +1,4 @@")
		);
	}

	#[test]
	fn empty_diff_unwraps() {
		assert!(view(lens("git diff"), "", 0).is_none());
	}

	#[test]
	fn diff_stat_rows_split_insertions_and_deletions() {
		let v = view(
			lens("git diff --cached --stat"),
			include_str!("../tests/fixtures/git_tree/diff_stat.txt"),
			0,
		)
		.unwrap();
		let tables = find(&v, "table");
		assert_eq!(tables.len(), 1, "every file is a row of one table");
		let cols: Vec<_> = tables[0]["p"]["cols"]
			.as_array()
			.unwrap()
			.iter()
			.map(|c| c["id"].clone())
			.collect();
		assert_eq!(cols, ["path", "count", "bar"]);
		assert_eq!(tables[0]["p"]["cols"][1]["align"], "end");
		let rows = tables[0]["p"]["rows"].as_array().unwrap();
		let paths: Vec<_> = rows
			.iter()
			.map(|r| spans_text(&r["cells"]["path"]))
			.collect();
		assert_eq!(paths, [
			"README.md",
			"docs/notes.md",
			"gone.txt",
			"old.txt → renamed.txt",
			"src/lib.rs"
		]);
		assert_eq!(spans_text(&rows[0]["cells"]["bar"]), "Unmerged");
		assert_eq!(spans_text(&rows[1]["cells"]["count"]), "+0 −1");
		assert_eq!(spans_text(&rows[4]["cells"]["count"]), "+1 −0");
		// Parts scale to the largest file (one line here).
		let parts = |r: &serde_json::Value| -> Vec<f64> {
			r["cells"]["bar"]["meter"]["parts"]
				.as_array()
				.unwrap()
				.iter()
				.map(|p| p["value"].as_f64().unwrap())
				.collect()
		};
		assert_eq!(parts(&rows[1]), [0.0, 1.0]);
		assert_eq!(parts(&rows[3]), [0.0, 0.0], "a pure rename changes nothing");
		assert_eq!(parts(&rows[4]), [1.0, 0.0]);
		assert_eq!(rows[4]["cells"]["bar"]["meter"]["parts"][0]["token"], "toolDiffAdded");
		assert!(
			find(&v, "text")
				.iter()
				.any(|t| spans_text(&t["p"]["spans"]).starts_with("4 files changed"))
		);
	}

	#[test]
	fn stat_rows_scale_and_expand_brace_renames() {
		let r = stat_row(" src/{a => b}/lib.rs | 12 +++++++++---").unwrap();
		assert_eq!((r.path.as_str(), r.from.as_deref()), ("src/b/lib.rs", Some("src/a/lib.rs")));
		assert_eq!((r.ins, r.del), (9, 3));
		let r = stat_row(" {old => }/x.rs | 2 +-").unwrap();
		assert_eq!((r.path.as_str(), r.from.as_deref()), ("x.rs", Some("old/x.rs")));
		let r = stat_row(" logo.png | Bin 0 -> 1234 bytes").unwrap();
		assert_eq!((r.count, r.note.as_deref()), (None, Some("Bin 0 -> 1234 bytes")));
	}

	#[test]
	fn name_lists_carry_status_words() {
		let v = view(
			lens("git diff --cached --name-status"),
			include_str!("../tests/fixtures/git_tree/diff_name_status.txt"),
			0,
		)
		.unwrap();
		assert_eq!(labels(&v), [
			"README.md",
			"docs/notes.md",
			"gone.txt",
			"old.txt → renamed.txt",
			"src/lib.rs"
		]);
		let words: Vec<_> = find(&v, "item")
			.iter()
			.map(|i| spans_text(&i["p"]["value"]))
			.collect();
		assert_eq!(words, ["unmerged", "modified", "deleted", "renamed", "added"]);
		let v = view(
			lens("git diff --name-only"),
			include_str!("../tests/fixtures/git_tree/diff_name_only.txt"),
			0,
		)
		.unwrap();
		assert_eq!(labels(&v).len(), 5);
	}

	#[test]
	fn branch_vv_marks_current_and_tracking() {
		let v =
			view(lens("git branch -vv"), include_str!("../tests/fixtures/git_tree/branch_vv.txt"), 0)
				.unwrap();
		assert_eq!(labels(&v), ["hotfix", "main", "feature"]);
		let items = find(&v, "item");
		assert_eq!(items[1]["p"]["tone"], "accent");
		assert_eq!(spans_text(&items[1]["p"]["value"]), "origin/main ↑1");
		assert_eq!(spans_text(&items[1]["p"]["detail"]), "e3c96ac local ahead");
		assert_eq!(spans_text(&items[2]["p"]["value"]), "origin/feature");
		assert_eq!(spans_text(&items[0]["p"]["value"]), "");
	}

	#[test]
	fn branch_v_and_all_read_counts_aliases_and_detached_heads() {
		let v =
			view(lens("git branch -v"), include_str!("../tests/fixtures/git_tree/branch_v.txt"), 0)
				.unwrap();
		assert_eq!(spans_text(&find(&v, "item")[1]["p"]["value"]), " ↑1");
		let v =
			view(lens("git branch -a"), include_str!("../tests/fixtures/git_tree/branch_a.txt"), 0)
				.unwrap();
		let items = find(&v, "item");
		assert_eq!(items.len(), 8);
		assert_eq!(spans_text(&items[3]["p"]["detail"]), "→ local/main");
		let v = view(
			lens("git branch -vv"),
			"* (HEAD detached at 1a2b3c4) 1a2b3c4 wip\n  main 9f8e7d6 [origin/main: behind 2] base\n",
			0,
		)
		.unwrap();
		assert_eq!(labels(&v), ["(HEAD detached at 1a2b3c4)", "main"]);
		assert_eq!(spans_text(&find(&v, "item")[1]["p"]["value"]), "origin/main ↓2");
	}

	#[test]
	fn branch_errors_unwrap() {
		assert!(view(lens("git branch"), "fatal: not a git repository\n", 128).is_none());
	}

	#[test]
	fn tags_keep_annotations_and_continuations() {
		let v =
			view(lens("git tag -n"), include_str!("../tests/fixtures/git_tree/tag_n.txt"), 0).unwrap();
		assert_eq!(labels(&v), ["v0.2.0", "v0.1.0"]);
		assert_eq!(spans_text(&find(&v, "item")[0]["p"]["detail"]), "Second release");
		let v = view(lens("git tag -n3"), "v1.0            Release\n    with notes\n", 0).unwrap();
		assert_eq!(spans_text(&find(&v, "item")[0]["p"]["detail"]), "Release with notes");
	}

	#[test]
	fn remotes_merge_equal_fetch_and_push_rows() {
		let v = view(lens("git remote -v"), include_str!("../tests/fixtures/git_tree/remote.txt"), 0)
			.unwrap();
		let rows = v["p"]["rows"].as_array().unwrap();
		let cells: Vec<_> = rows
			.iter()
			.map(|r| {
				[
					spans_text(&r["cells"]["name"]),
					spans_text(&r["cells"]["url"]),
					spans_text(&r["cells"]["dir"]),
				]
			})
			.collect();
		assert_eq!(cells[0], ["local".to_owned(), "/tmp/gt/r".into(), "fetch · push".into()]);
		assert_eq!(cells[2], [
			"upstream".to_owned(),
			"https://github.com/example/r.git".into(),
			"fetch".into()
		]);
		assert_eq!(cells[3], [
			"upstream".to_owned(),
			"git@github.com:me/r.git".into(),
			"push".into()
		]);
		assert_eq!(rows[2]["cells"]["url"][0]["href"], "https://github.com/example/r.git");
	}

	#[test]
	fn clone_progress_resolves_to_finished_phases() {
		let v = view(
			lens("git clone file:///tmp/gt/r2 c3"),
			include_str!("../tests/fixtures/git_tree/clone.txt"),
			0,
		)
		.unwrap();
		let bars = find(&v, "progress");
		let names: Vec<_> = bars
			.iter()
			.map(|b| b["p"]["label"][0]["t"].as_str().unwrap())
			.collect();
		assert_eq!(names, [
			"Enumerating objects",
			"Counting objects",
			"Compressing objects",
			"Receiving objects",
			"Resolving deltas"
		]);
		assert!(bars.iter().all(|b| b["p"]["value"] == 1.0));
	}

	#[test]
	fn partial_progress_is_a_fraction() {
		let p = phase("Receiving objects:  45% (690/1532), 3.10 MiB | 6.20 MiB/s").unwrap();
		assert_eq!(
			(p.value, p.counts.as_str(), p.extra.as_str(), p.done),
			(Some(0.45), "690/1532", "3.10 MiB | 6.20 MiB/s", false)
		);
		let p = phase("remote: Enumerating objects: 17, done.").unwrap();
		assert_eq!((p.value, p.counts.as_str(), p.done), (Some(1.0), "17", true));
		assert!(phase("remote: Total 6 (delta 1), reused 0 (delta 0)").is_none());
	}

	#[test]
	fn fetch_ref_updates_carry_state_tones() {
		let v =
			view(lens("git fetch --prune"), include_str!("../tests/fixtures/git_tree/fetch.txt"), 0)
				.unwrap();
		let table = find(&v, "table")[0];
		let states: Vec<_> = table["p"]["rows"]
			.as_array()
			.unwrap()
			.iter()
			.map(|r| {
				(
					spans_text(&r["cells"]["state"]),
					r["cells"]["state"][0]["s"].as_str().unwrap().to_owned(),
				)
			})
			.collect();
		assert_eq!(states, [
			("deleted".to_owned(), "muted".to_owned()),
			("updated".into(), "info".into()),
			("forced".into(), "warning".into()),
			("new branch".into(), "success".into()),
			("new tag".into(), "success".into()),
		]);
		let forced = &table["p"]["rows"][2]["cells"];
		assert_eq!(spans_text(&forced["change"]), "d9082d7...a88b7b4");
		assert_eq!(spans_text(&forced["to"]), "origin/feature");
		assert_eq!(spans_text(&forced["reason"]), "forced update");
	}

	#[test]
	fn rejected_push_is_an_error_row() {
		let v =
			view(lens("git push"), include_str!("../tests/fixtures/git_tree/push_rejected.txt"), 1)
				.unwrap();
		let rows = find(&v, "table")[0]["p"]["rows"]
			.as_array()
			.unwrap()
			.clone();
		assert_eq!(spans_text(&rows[1]["cells"]["state"]), "rejected");
		assert_eq!(rows[1]["cells"]["state"][0]["s"], "error");
		assert_eq!(spans_text(&rows[1]["cells"]["reason"]), "fetch first");
		assert!(
			find(&v, "text")
				.iter()
				.any(|t| t["p"]["spans"][0]["s"] == "error")
		);
		assert!(
			find(&v, "text")
				.iter()
				.any(|t| t["p"]["spans"][0]["href"] == "https://github.com/acme/widget/pull/new/topic")
		);
	}

	#[test]
	fn pull_fast_forward_shows_its_diffstat() {
		let v = view(
			lens("git pull --ff-only origin main"),
			include_str!("../tests/fixtures/git_tree/pull.txt"),
			0,
		)
		.unwrap();
		let stat = find(&v, "table")
			.into_iter()
			.find(|t| t["p"]["cols"][2]["id"] == "bar")
			.expect("stat table");
		assert_eq!(stat["p"]["rows"].as_array().unwrap().len(), 2);
		let texts: Vec<_> = find(&v, "text")
			.iter()
			.map(|t| spans_text(&t["p"]["spans"]))
			.collect();
		assert!(texts.contains(&"2 files changed, 3 insertions(+)".to_owned()));
		assert!(texts.contains(&"Fast-forward".to_owned()));
		assert_eq!(find(&v, "table")[0]["p"]["rows"][0]["cells"]["to"][0]["t"], "FETCH_HEAD");
	}

	#[test]
	fn ls_files_builds_a_path_tree() {
		let v = view(
			lens("git ls-files"),
			"Cargo.toml\nsrc/lib.rs\nsrc/kinds/a.rs\nsrc/kinds/b.rs\nREADME.md\n",
			0,
		)
		.unwrap();
		let tree = find(&v, "tree")[0];
		let top: Vec<_> = tree["p"]["nodes"]
			.as_array()
			.unwrap()
			.iter()
			.map(|n| spans_text(&n["label"]))
			.collect();
		assert_eq!(top, ["Cargo.toml", "src  3", "README.md"]);
		let src = &tree["p"]["nodes"][1];
		assert_eq!(spans_text(&src["children"][1]["label"]), "kinds  2");
		assert_eq!(src["children"][1]["label"][0]["href"], "file:///tmp/src/kinds");
		assert_eq!(
			src["children"][1]["children"][0]["label"][0]["href"],
			"file:///tmp/src/kinds/a.rs"
		);
		assert!(view(lens("git ls-files"), "", 0).is_none());
	}
}
