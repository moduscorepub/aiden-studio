//! The native prompt's data model (`npp;s`/`npp;m` and what Aiden computes).
//!
//! The shell-only state a shell reports at each prompt ([`ShellState`]), the
//! values Aiden's segments compute for a pane ([`Values`]), and the user's
//! choice of preset and design parts ([`PromptConfig`]). The screen renders a
//! bar from them ([`crate::Screen::set_prompt_config`],
//! [`crate::Screen::set_prompt_values`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{PromptStyle, design::Parts};

/// What the shell reports at each prompt (`npp;s`) and while it is up
/// (`npp;m`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellState {
	/// The last command line's exit status (the shell keeps it over empty
	/// lines).
	pub status:      i32,
	/// Every command's status when the last command line was a pipeline of
	/// 2+.
	pub pipestatus:  Vec<i32>,
	/// Milliseconds the last command line took; `None` when none ran since
	/// the previous prompt.
	pub duration_ms: Option<u64>,
	/// Background jobs.
	pub jobs:        u32,
	/// zsh's vi state: `insert`, `normal`, `visual`, `overtype`; empty
	/// elsewhere.
	pub vi:          String,
	/// The shell's effective uid (0 = root); `None` when unknown (Windows:
	/// elevated = 0).
	pub uid:         Option<u32>,
	/// The `AIDEN_PROMPT_ENV` variables that are set in the shell, by name
	/// (`PATH` and `HOME` included).
	pub env:         BTreeMap<String, String>,
}

/// Everything Aiden's segments computed for a pane.
///
/// The core facts the looks format themselves, plus every other element as
/// generic p10k segments. `cwd` is the directory they were computed for:
/// cwd-dependent values computed for another directory than the screen's
/// current one are not drawn (no stale git or directory after `cd`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
	/// The directory the values were computed for.
	pub cwd:           String,
	/// The facts the looks format per style.
	pub core:          Core,
	/// Element name → its segments (most have one; p10k elements may draw
	/// several).
	pub extra:         BTreeMap<String, Vec<Generic>>,
	/// Elements of `extra` whose values depend on the directory (hidden
	/// while `cwd` is stale). Empty: none do.
	pub cwd_dependent: BTreeSet<String>,
}

/// The facts the looks format per style (what `ShellState` doesn't carry).
/// Every field is optional; an absent one is not applicable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Core {
	/// `macos`, `windows`, a BSD, `android`, or Linux's `/etc/os-release` ID.
	pub os:      String,
	/// The working directory; `None` while it computes (bars draw the path
	/// alone then). Left out rather than `null`: older readers take a `Dir`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub dir:     Option<Dir>,
	/// The git work tree the directory is in.
	pub vcs:     Option<Vcs>,
	/// direnv is active.
	pub direnv:  bool,
	/// `$VIRTUAL_ENV`.
	pub venv:    String,
	/// The conda environment's name.
	pub conda:   String,
	/// The project's Node version.
	pub node:    String,
	/// The project's Go version.
	pub go:      String,
	/// The project's Rust version.
	pub rust:    String,
	/// Who and where.
	pub context: Context,
	/// `HH:MM:SS`, local, 24h.
	pub time:    String,
}

/// A segment p10k draws generically: `_p9k_prompt_segment STATE BG FG ICON
/// CONTENT`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Generic {
	/// p10k state suffix (`""`, `"REMOTE"`, `"CHARGING"`, …): selects
	/// per-state parameters.
	pub state:   String,
	/// p10k's default background (color name or 0–255).
	pub bg:      String,
	/// p10k's default foreground (color name or 0–255).
	pub fg:      String,
	/// An icon name from p10k's table (`AWS_ICON`), or a literal glyph
	/// prefixed with U+0001.
	pub icon:    String,
	/// The text, plain (no prompt escapes).
	pub content: String,
	/// The native (aiden) look's tone: `accent info success warning error
	/// muted`, or empty for the kind's default.
	pub tone:    String,
}

/// A user's choice of elements (names as p10k spells them), overriding a
/// style's; the input line's prompt character stays the style's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
	/// The bar's left side, in order.
	pub left:  Vec<String>,
	/// The bar's right side, in order.
	pub right: Vec<String>,
}

/// How a pane's Aiden-rendered bars look: the preset style (or
/// [`PromptStyle::Imported`]) and the parts the user picked over it
/// ([`PromptConfig::resolve`]). Unknown fields and names read as the
/// preset's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptConfig {
	/// The preset the design starts from, or the user's own powerlevel10k
	/// configuration.
	pub style: PromptStyle,
	/// The user's picks over the preset's.
	pub parts: Parts,
}

impl PromptConfig {
	/// The elements its bars show (the user's layout, else the preset's):
	/// what Aiden's engine computes.
	#[must_use]
	pub fn elements(&self) -> Vec<String> {
		if self.style == PromptStyle::Imported {
			return Vec::new();
		}
		let layout = self.resolve().layout;
		layout.left.into_iter().chain(layout.right).collect()
	}
}

/// A fixed prompt for previews (a style picker's).
///
/// A command that failed in
/// 2.3s with one background job, in `~/work/aiden/crates/termview`, a git
/// checkout of `main` two commits ahead with two changed files and one new
/// one, a Node project, at 10:42:31.
#[must_use]
pub fn sample() -> (ShellState, Values) {
	let home = "/Users/can";
	let state = ShellState {
		status: 1,
		duration_ms: Some(2300),
		jobs: 1,
		env: BTreeMap::from([(String::from("HOME"), String::from(home))]),
		..ShellState::default()
	};
	let parts = ["work", "aiden", "crates", "termview"].map(String::from);
	let core = Core {
		os: String::from("macos"),
		dir: Some(Dir {
			root: String::from("~"),
			parts: parts.to_vec(),
			anchors: vec![1, 3],
			repo: Some(1),
			..Dir::default()
		}),
		vcs: Some(Vcs {
			branch: String::from("main"),
			commit: String::from("4f1c2d9e8b7a6f5e4d3c2b1a09f8e7d6c5b4a392"),
			remote: String::from("main"),
			remote_url: String::from("git@github.com:example/aiden.git"),
			ahead: 2,
			unstaged: 2,
			untracked: 1,
			..Vcs::default()
		}),
		node: String::from("22.11.0"),
		context: Context {
			user: String::from("can"),
			host: String::from("studio"),
			..Context::default()
		},
		time: String::from("10:42:31"),
		..Core::default()
	};
	let values = Values { cwd: format!("{home}/{}", parts.join("/")), core, ..Values::default() };
	(state, values)
}

/// [`Core::dir`]: the working directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dir {
	/// `~`, `/` or a Windows drive root (`C:\`).
	pub root:     String,
	/// The components after the root.
	pub parts:    Vec<String>,
	/// The separator to draw between components.
	pub sep:      String,
	/// Indexes into `parts` of directories holding a project marker.
	pub anchors:  Vec<usize>,
	/// Index into `parts` of the git work tree's top; -1 for the root.
	pub repo:     Option<i64>,
	/// The directory is writable.
	pub writable: bool,
	/// Each part's shortest prefix that is unique among its siblings, for a
	/// long path.
	pub short:    Vec<String>,
}

impl Default for Dir {
	fn default() -> Self {
		Self {
			root:     String::from("/"),
			parts:    Vec::new(),
			sep:      String::from("/"),
			anchors:  Vec::new(),
			repo:     None,
			writable: true,
			short:    Vec::new(),
		}
	}
}

/// [`Core::vcs`]: the git work tree, named after gitstatus's `VCS_STATUS_*`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vcs {
	/// The local branch; empty when detached.
	pub branch:           String,
	/// A tag at HEAD.
	pub tag:              String,
	/// HEAD's full hash; empty before the first commit.
	pub commit:           String,
	/// The upstream branch, without the remote.
	pub remote:           String,
	/// The upstream's remote URL.
	pub remote_url:       String,
	/// Commits ahead of the upstream.
	pub ahead:            u32,
	/// Commits behind the upstream.
	pub behind:           u32,
	/// Commits ahead of the push remote.
	pub push_ahead:       u32,
	/// Commits behind the push remote.
	pub push_behind:      u32,
	/// Stashes.
	pub stashes:          u32,
	/// The operation in progress (`merge`, `rebase-i`, …).
	pub action:           String,
	/// Conflicted files.
	pub conflicted:       u32,
	/// Staged changes.
	pub staged:           u32,
	/// Unstaged changes.
	pub unstaged:         u32,
	/// Untracked files.
	pub untracked:        u32,
	/// Staged deletions.
	pub staged_deleted:   u32,
	/// Unstaged deletions.
	pub unstaged_deleted: u32,
	/// HEAD's subject has the word `wip`.
	pub wip:              bool,
	/// The shell is still computing: this is the previous state.
	pub loading:          bool,
}

/// [`Core::context`]: who and where.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
	/// The user name.
	pub user: String,
	/// The host name, up to its first dot.
	pub host: String,
	/// Running as root (an elevated administrator on Windows).
	pub root: bool,
	/// Over SSH.
	pub ssh:  bool,
	/// Under sudo.
	pub sudo: bool,
}

impl Vcs {
	/// Nothing is known yet: zsh is computing the first status.
	pub const fn unknown(&self) -> bool {
		self.loading && self.branch.is_empty() && self.commit.is_empty() && self.tag.is_empty()
	}
}
