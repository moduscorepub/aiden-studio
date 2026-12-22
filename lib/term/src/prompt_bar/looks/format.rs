//! The segments of a bar: each element of the layout formatted from the
//! facts in the design's formats ([`Resolved`]), with its role ([`Role`])
//! for the palette's colors, before any fill or frame.

use std::collections::BTreeMap;

use super::icons;
use crate::prompt_bar::{
	design::{Clock, DirFormat, GitFormat, Resolved, Role},
	facts::{Facts, Vcs},
	icon_glyph,
	model::Generic,
};

/// A formatted segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seg {
	/// The element it shows (`dir`, `vcs`, a catalog segment's name).
	pub element: String,
	/// Its colors.
	pub role:    Role,
	/// Its icon, when icons are on and it has one.
	pub icon:    Option<String>,
	/// Its text.
	pub pieces:  Vec<Piece>,
}

/// A piece of a segment's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
	/// The text.
	pub text: String,
	/// Its own role, drawn in that role's text color (colored text only;
	/// on a block it takes the block's).
	pub role: Option<Role>,
	/// Bold.
	pub bold: bool,
}

impl Piece {
	/// Text in the segment's colors.
	fn plain(text: impl Into<String>) -> Self {
		Self { text: text.into(), role: None, bold: false }
	}

	/// Text in `role`'s color.
	fn of(text: impl Into<String>, role: Role) -> Self {
		Self { text: text.into(), role: Some(role), bold: false }
	}
}

/// How long a command must take for its duration to show, in seconds.
const DURATION_THRESHOLD: f64 = 2.0;

/// zsh's `$signals` on the BSDs and macOS, from `EXIT` (0).
const BSD_SIGNALS: [&str; 34] = [
	"EXIT", "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "EMT", "FPE", "KILL", "BUS", "SEGV", "SYS",
	"PIPE", "ALRM", "TERM", "URG", "STOP", "TSTP", "CONT", "CHLD", "TTIN", "TTOU", "IO", "XCPU",
	"XFSZ", "VTALRM", "PROF", "WINCH", "INFO", "USR1", "USR2", "ZERR", "DEBUG",
];

/// zsh's `$signals` on Linux.
const LINUX_SIGNALS: [&str; 34] = [
	"EXIT", "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "BUS", "FPE", "KILL", "USR1", "SEGV",
	"USR2", "PIPE", "ALRM", "TERM", "STKFLT", "CHLD", "CONT", "STOP", "TSTP", "TTIN", "TTOU", "URG",
	"XCPU", "XFSZ", "VTALRM", "PROF", "WINCH", "POLL", "PWR", "SYS", "ZERR", "DEBUG",
];

/// The catalog's cloud segments.
const CLOUD: [&str; 9] = [
	"kubecontext",
	"terraform",
	"terraform_version",
	"aws",
	"aws_eb_env",
	"azure",
	"docker_context",
	"gcloud",
	"google_app_cred",
];

/// The catalog's system segments, and the elements about the machine.
const SYSTEM: [&str; 11] = [
	"battery",
	"ram",
	"swap",
	"disk_usage",
	"load",
	"wifi",
	"ip",
	"vpn_ip",
	"public_ip",
	"proxy",
	"vi_mode",
];

/// The catalog's language segments that aren't named for a version or an
/// environment manager.
const LANG: [&str; 9] =
	["asdf", "nvm", "rvm", "chruby", "fvm", "perlbrew", "package", "haskell_stack", "anaconda"];

/// The role a catalog segment's element is drawn in, by its family: cloud,
/// system, language, else environment.
fn family(element: &str) -> Role {
	if CLOUD.contains(&element) {
		Role::Cloud
	} else if SYSTEM.contains(&element) {
		Role::System
	} else if LANG.contains(&element)
		|| element.ends_with("_version")
		|| element.ends_with("env")
		|| element == "virtualenv"
	{
		Role::Lang
	} else {
		Role::Env
	}
}

/// The segments `layout_side` shows for `facts` and the catalog's values
/// (`extra`), in order: elements without anything to show are left out.
pub(super) fn segments(
	side: &[String],
	facts: &Facts,
	extra: &BTreeMap<String, Vec<Generic>>,
	design: &Resolved,
) -> Vec<Seg> {
	let f = Formatter { facts, design };
	side
		.iter()
		.flat_map(|element| match f.core(element) {
			Core::Known(seg) => seg.into_iter().collect(),
			Core::Unknown => extra
				.get(element)
				.into_iter()
				.flatten()
				.filter_map(|generic| f.generic(element, generic))
				.collect::<Vec<_>>(),
		})
		.collect()
}

/// What a core element formats to.
enum Core {
	/// A core element: its segment, or nothing to show.
	Known(Option<Seg>),
	/// Not a core element: the catalog's values draw it.
	Unknown,
}

/// Formats elements in a design.
struct Formatter<'a> {
	/// The prompt's facts.
	facts:  &'a Facts,
	/// The design.
	design: &'a Resolved,
}

impl Formatter<'_> {
	/// A segment of `element` in `role` with p10k icon `icon` and `pieces`.
	fn seg(&self, element: &str, role: Role, icon: &str, pieces: Vec<Piece>) -> Seg {
		let icon = self
			.design
			.icons
			.then(|| icon_glyph(icon))
			.flatten()
			.filter(|icon| !icon.is_empty());
		Seg { element: element.to_owned(), role, icon, pieces }
	}

	/// Core element `element`.
	fn core(&self, element: &str) -> Core {
		let f = self.facts;
		let version = |icon: &str, version: &str| {
			(!version.is_empty())
				.then(|| self.seg(element, Role::Lang, icon, vec![Piece::plain(version)]))
		};
		Core::Known(match element {
			"dir" => Some(self.dir()),
			"vcs" => f.vcs.as_ref().map(|vcs| self.vcs(vcs)),
			"status" => self.status(),
			"command_execution_time" => self.duration(),
			"background_jobs" => self.jobs(),
			"context" => self.context(),
			"time" => self.time(),
			"os_icon" => self.os(),
			"node_version" => version("NODE_ICON", &f.node),
			"go_version" => version("GO_ICON", &f.go),
			"rust_version" => version("RUST_ICON", &f.rust),
			"virtualenv" => version("PYTHON_ICON", base(&f.venv)),
			"anaconda" => version("PYTHON_ICON", &f.conda),
			"direnv" => f.direnv.then(|| {
				let text = if self.design.icons { "" } else { "direnv" };
				self.seg(element, Role::Env, "DIRENV_ICON", vec![Piece::plain(text)])
			}),
			"vi_mode" => self.vi_mode(),
			// The input line's, not the bar's; and p10k's line breaks.
			"prompt_char" | "newline" => None,
			_ => return Core::Unknown,
		})
	}

	/// The directory, in the design's [`DirFormat`]: anchors (the
	/// repository's root, project markers, the last part) bold in
	/// [`Role::DirAnchor`], a lock when it isn't writable.
	fn dir(&self) -> Seg {
		let dir = &self.facts.dir;
		let sep = if dir.sep.is_empty() {
			"/"
		} else {
			dir.sep.as_str()
		};
		let repo = dir.repo.and_then(|r| usize::try_from(r).ok());
		let last = dir.parts.len().checked_sub(1);
		let root = dir.root.trim_end_matches(['/', '\\']);
		// What goes before the parts shown, and the first part shown.
		let (lead, from) = match self.design.dir {
			DirFormat::Repo if repo.is_some() => (None, repo.unwrap_or(0)),
			DirFormat::Short if dir.parts.len() > 3 => (Some("…"), dir.parts.len() - 3),
			DirFormat::Last if last.is_some() => (None, last.unwrap_or(0)),
			_ => (Some(root), 0),
		};
		let icon = match (dir.root.as_str(), dir.parts.is_empty()) {
			("~", true) => "HOME_ICON",
			("~", false) => "HOME_SUB_ICON",
			_ => "FOLDER_ICON",
		};
		let mut pieces: Vec<Piece> = if dir.parts.is_empty() {
			vec![Piece { text: dir.root.clone(), role: Some(Role::DirAnchor), bold: true }]
		} else {
			lead.map(Piece::plain).into_iter().collect()
		};
		for (at, part) in dir.parts.iter().enumerate().skip(from) {
			if at > from || lead.is_some() {
				pieces.push(Piece::plain(sep));
			}
			let anchor = Some(at) == last || Some(at) == repo || dir.anchors.contains(&at);
			pieces.push(Piece {
				text: part.clone(),
				role: anchor.then_some(Role::DirAnchor),
				bold: anchor,
			});
		}
		if !dir.writable && self.design.icons {
			pieces.push(Piece::plain(" "));
			pieces.push(Piece::plain(icon_glyph("LOCK_ICON").unwrap_or_default()));
		}
		self.seg("dir", Role::Dir, icon, pieces)
	}

	/// The git work tree in the design's [`GitFormat`]: clean, dirty or in
	/// conflict.
	fn vcs(&self, vcs: &Vcs) -> Seg {
		let changed = vcs.staged + vcs.unstaged + vcs.untracked + vcs.conflicted > 0;
		let role = if vcs.conflicted > 0 || !vcs.action.is_empty() {
			Role::VcsConflict
		} else if changed {
			Role::VcsDirty
		} else {
			Role::VcsClean
		};
		let (name, icon) = if !vcs.branch.is_empty() {
			(vcs.branch.clone(), "VCS_BRANCH_ICON")
		} else if !vcs.tag.is_empty() {
			(vcs.tag.clone(), "VCS_TAG_ICON")
		} else if !vcs.commit.is_empty() {
			(vcs.commit.chars().take(7).collect(), "VCS_COMMIT_ICON")
		} else {
			(String::from("…"), "VCS_BRANCH_ICON")
		};
		let mut pieces = vec![Piece::plain(name)];
		let dirty = |text: String| Piece::of(text, Role::VcsDirty);
		match self.design.git {
			GitFormat::Counts => {
				let mut counts = Vec::new();
				let mut count = |symbol: &str, n: u32, role: Role| {
					if n > 0 {
						counts.push(Piece::of(format!("{symbol}{n}"), role));
					}
				};
				count("⇣", vcs.behind, Role::VcsClean);
				count("⇡", vcs.ahead, Role::VcsClean);
				count("*", vcs.stashes, Role::VcsClean);
				count("~", vcs.conflicted, Role::VcsConflict);
				count("+", vcs.staged, Role::VcsDirty);
				count("!", vcs.unstaged, Role::VcsDirty);
				count("?", vcs.untracked, Role::VcsDirty);
				if !vcs.action.is_empty() {
					counts.insert(0, Piece::of(vcs.action.clone(), Role::VcsConflict));
				}
				for piece in counts {
					pieces.push(Piece::plain(" "));
					pieces.push(piece);
				}
			},
			GitFormat::Symbols => {
				let marks = format!("{}{}", changes(vcs), arrows(vcs));
				if !vcs.action.is_empty() {
					pieces.push(Piece::of(format!(" ({})", vcs.action), Role::VcsConflict));
				}
				if !marks.is_empty() {
					pieces.push(dirty(format!(" [{marks}]")));
				}
			},
			GitFormat::Compact => {
				pieces.push(Piece::plain(" "));
				pieces.push(if changed {
					dirty("✗".into())
				} else {
					Piece::of("✔", Role::VcsClean)
				});
			},
			GitFormat::Branch => {},
			GitFormat::Robby => {
				pieces.insert(0, Piece::of("git:(", Role::Separator));
				pieces.push(Piece::of(")", Role::Separator));
				if changed {
					pieces.push(dirty(" ✗".into()));
				}
			},
		}
		self.seg("vcs", role, icon, pieces)
	}

	/// A failed command line's status: its code or signal, each pipeline
	/// command's when one failed.
	fn status(&self) -> Option<Seg> {
		let f = self.facts;
		let failed = f.status != 0 || f.pipestatus.iter().any(|&s| s != 0);
		if !failed {
			return None;
		}
		let text = if f.pipestatus.len() > 1 {
			f.pipestatus
				.iter()
				.map(|&code| self.exit_text(code))
				.collect::<Vec<_>>()
				.join("|")
		} else {
			self.exit_text(f.status)
		};
		Some(self.seg("status", Role::StatusErr, "FAIL_ICON", vec![Piece::plain(text)]))
	}

	/// An exit code as zsh names it: `SIGINT` for a signal's 128 + n.
	fn exit_text(&self, code: i64) -> String {
		let signals: &[&str] = match self.facts.os.as_str() {
			"windows" => &[],
			"macos" | "freebsd" | "openbsd" | "netbsd" | "dragonfly" => &BSD_SIGNALS,
			_ => &LINUX_SIGNALS,
		};
		usize::try_from(code - 128)
			.ok()
			.filter(|&n| n >= 1)
			.and_then(|n| signals.get(n))
			.map_or_else(|| code.to_string(), |name| format!("SIG{name}"))
	}

	/// How long the command line took, from 2 s: `5s`, `1m 5s`, `2h 0m 5s`.
	fn duration(&self) -> Option<Seg> {
		let secs = self.facts.duration.filter(|&d| d >= DURATION_THRESHOLD)?;
		#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a duration")]
		let secs = secs.round() as u64;
		let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
		let text = if h > 0 {
			format!("{h}h {m}m {s}s")
		} else if m > 0 {
			format!("{m}m {s}s")
		} else {
			format!("{s}s")
		};
		Some(self.seg("command_execution_time", Role::Duration, "EXECUTION_TIME_ICON", vec![
			Piece::plain(text),
		]))
	}

	/// Background jobs: their icon (or `✦` without icons) and their count
	/// when more than one.
	fn jobs(&self) -> Option<Seg> {
		let jobs = self.facts.jobs;
		if jobs == 0 {
			return None;
		}
		let mut text = if self.design.icons {
			String::new()
		} else {
			String::from("✦")
		};
		if jobs > 1 {
			text += jobs.format_into(&mut std::fmt::NumBuffer::new());
		}
		Some(
			self.seg("background_jobs", Role::Jobs, "BACKGROUND_JOBS_ICON", vec![Piece::plain(text)]),
		)
	}

	/// `user@host` when it matters: as root, under sudo or over SSH.
	fn context(&self) -> Option<Seg> {
		let c = &self.facts.context;
		if !(c.root || c.sudo || c.ssh) {
			return None;
		}
		let (role, icon) = if c.root {
			(Role::ContextRoot, "ROOT_ICON")
		} else if c.ssh {
			(Role::Context, "SSH_ICON")
		} else {
			(Role::Context, "")
		};
		Some(self.seg("context", role, icon, vec![Piece::plain(format!("{}@{}", c.user, c.host))]))
	}

	/// The time the prompt was drawn, in the design's [`Clock`].
	fn time(&self) -> Option<Seg> {
		let time = &self.facts.time;
		if time.is_empty() {
			return None;
		}
		let text = match self.design.clock {
			Clock::H24Seconds => time.clone(),
			Clock::H24 => time.chars().take(5).collect(),
			Clock::H12 => {
				let hour: u32 = time.get(..2).and_then(|h| h.parse().ok()).unwrap_or(0);
				let minutes = time.get(3..5).unwrap_or("00");
				let half = if hour < 12 { "AM" } else { "PM" };
				let hour = match hour % 12 {
					0 => 12,
					h => h,
				};
				format!("{hour}:{minutes} {half}")
			},
		};
		Some(self.seg("time", Role::Time, "TIME_ICON", vec![Piece::plain(text)]))
	}

	/// The system's logo: an icon alone, so nothing without icons.
	fn os(&self) -> Option<Seg> {
		if !self.design.icons || self.facts.os.is_empty() {
			return None;
		}
		Some(self.seg("os_icon", Role::Os, icons::os(&self.facts.os), Vec::new()))
	}

	/// vi's mode, but insert: `NORMAL`, `VISUAL`, `OVERTYPE`.
	fn vi_mode(&self) -> Option<Seg> {
		let mode = match self.facts.vi.as_str() {
			"normal" => "NORMAL",
			"visual" => "VISUAL",
			"overtype" => "OVERTYPE",
			_ => return None,
		};
		Some(self.seg("vi_mode", Role::System, "", vec![Piece {
			text: mode.into(),
			role: None,
			bold: true,
		}]))
	}

	/// A catalog segment from its values: its icon and content, in its
	/// family's role ([`Role::StatusErr`] when its tone is an error).
	fn generic(&self, element: &str, generic: &Generic) -> Option<Seg> {
		let role = if generic.tone == "error" {
			Role::StatusErr
		} else {
			family(element)
		};
		let seg = self.seg(element, role, &generic.icon, vec![Piece::plain(generic.content.clone())]);
		(seg.icon.is_some() || !generic.content.is_empty()).then_some(seg)
	}
}

/// The last part of a path.
fn base(path: &str) -> &str {
	path
		.trim_end_matches('/')
		.rsplit('/')
		.next()
		.unwrap_or(path)
}

/// Starship's change symbols, in its order: conflicts `=`, stashes `$`,
/// deletions `✘`, other unstaged `!`, other staged `+`, untracked `?`.
fn changes(v: &Vcs) -> String {
	let mut s = String::new();
	for (on, symbol) in [
		(v.conflicted > 0, '='),
		(v.stashes > 0, '$'),
		(v.staged_deleted + v.unstaged_deleted > 0, '✘'),
		(v.unstaged > v.unstaged_deleted, '!'),
		(v.staged > v.staged_deleted, '+'),
		(v.untracked > 0, '?'),
	] {
		if on {
			s.push(symbol);
		}
	}
	s
}

/// Starship's arrows: `⇕` diverged, `⇡` ahead, `⇣` behind.
const fn arrows(v: &Vcs) -> &'static str {
	match (v.ahead > 0, v.behind > 0) {
		(true, true) => "⇕",
		(true, false) => "⇡",
		(false, true) => "⇣",
		(false, false) => "",
	}
}
