//! The core segments: the facts every style formats itself (`os_icon`, `dir`,
//! `vcs`, `context`, `time`, `direnv`, `virtualenv`, `anaconda`,
//! `node_version`, `go_version`, `rust_version`), and the elements the looks
//! draw from the shell's own state (listed for the designer; never computed).

use std::{
	collections::HashMap,
	path::{Component, Path, PathBuf},
	sync::LazyLock,
	time::Duration,
};

use parking_lot::Mutex;
use aiden_term::prompt_bar::model::{Context, Dir, Vcs};

use crate::{CoreFact, Cx, Family, Out, Segment, Watch, cx::Stamp};

/// The core family's segments, in the order the designer lists them.
pub(crate) fn all() -> Vec<&'static dyn Segment> {
	vec![
		&OS_ICON,
		&DIR,
		&VCS,
		&CONTEXT,
		&TIME,
		&State(STATUS),
		&State(DURATION),
		&State(JOBS),
		&State(VI_MODE),
		&DIRENV,
		&VIRTUALENV,
		&ANACONDA,
		&NODE_VERSION,
		&GO_VERSION,
		&RUST_VERSION,
	]
}

/// The elements the looks draw from [`aiden_term::ShellState`].
#[cfg(test)]
pub(crate) const STATE_ELEMENTS: [&str; 4] = [STATUS.name, DURATION.name, JOBS.name, VI_MODE.name];

/// A core segment: its metadata and the functions that compute it.
pub(crate) struct Core {
	name:      &'static str,
	title_key: &'static str,
	about_key: &'static str,
	watch:     Watch,
	compute:   fn(&Cx<'_>) -> Out,
	sample:    fn() -> Out,
}

impl Segment for Core {
	fn name(&self) -> &'static str {
		self.name
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.title_key)
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.about_key)
	}

	fn family(&self) -> Family {
		Family::Core
	}

	fn watch(&self) -> Watch {
		self.watch
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		(self.compute)(cx)
	}

	fn sample(&self) -> Out {
		(self.sample)()
	}
}

/// An element drawn from the shell's state: in the catalog for the
/// designer, with nothing to compute.
pub(crate) struct State(Meta);

/// A state element's metadata.
pub(crate) struct Meta {
	name:      &'static str,
	title_key: &'static str,
	about_key: &'static str,
}

impl Segment for State {
	fn name(&self) -> &'static str {
		self.0.name
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.0.title_key)
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.0.about_key)
	}

	fn family(&self) -> Family {
		Family::Core
	}

	fn watch(&self) -> Watch {
		Watch::NONE
	}

	fn compute(&self, _: &Cx<'_>) -> Out {
		Out::Hidden
	}

	fn sample(&self) -> Out {
		Out::Hidden
	}
}

const STATUS: Meta = Meta {
	name:      "status",
	title_key: "core.exit_status",
	about_key: "core.the_last_command_s_exit_status_and_a_pipeline_s_hidden_after",
};
const DURATION: Meta = Meta {
	name:      "command_execution_time",
	title_key: "core.command_duration",
	about_key: "core.how_long_the_last_command_took_shown_when_it_took_a_few_seco",
};
const JOBS: Meta = Meta {
	name:      "background_jobs",
	title_key: "core.background_jobs",
	about_key: "core.jobs_running_in_the_background_of_the_shell_hidden_when_ther",
};
const VI_MODE: Meta = Meta {
	name:      "vi_mode",
	title_key: "core.vi_mode",
	about_key: "core.zsh_s_vi_keymap_insert_normal_visual_hidden_in_other_shells",
};

// ---------------------------------------------------------------------------
// os_icon
// ---------------------------------------------------------------------------

pub(crate) static OS_ICON: Core = Core {
	name:      "os_icon",
	title_key: "core.os_icon",
	about_key: "core.the_logo_of_the_operating_system_linux_of_its_distribution",
	watch:     Watch::NONE,
	compute:   |cx| Out::Core(CoreFact::Os(cx.host().os.clone())),
	sample:    || Out::Core(CoreFact::Os(String::from("macos"))),
};

// ---------------------------------------------------------------------------
// dir
// ---------------------------------------------------------------------------

/// Files that make a directory a project's: such a part of a path is never
/// shortened (p10k's anchors).
const ANCHORS: [&str; 23] = [
	".bzr",
	".citc",
	".git",
	".hg",
	".node-version",
	".python-version",
	".go-version",
	".ruby-version",
	".lua-version",
	".java-version",
	".perl-version",
	".php-version",
	".tool-versions",
	".mise.toml",
	".shorten_folder_marker",
	".svn",
	".terraform",
	"CVS",
	"Cargo.toml",
	"composer.json",
	"go.mod",
	"package.json",
	"stack.yaml",
];

/// Paths longer than this many characters get [`Dir::short`].
const SHORT_OVER: usize = 80;

pub(crate) static DIR: Core = Core {
	name:      "dir",
	title_key: "core.directory",
	about_key: "core.the_working_directory_shortened_around_project_roots_when_lo",
	watch:     Watch { cwd: true, prompt: true, ..Watch::NONE },
	compute:   |cx| Out::Core(CoreFact::Dir(dir(cx.cwd(), cx.home()))),
	sample:    || {
		Out::Core(CoreFact::Dir(Dir {
			root: String::from("~"),
			parts: vec![String::from("projects"), String::from("aiden")],
			anchors: vec![1],
			repo: Some(1),
			..Dir::default()
		}))
	},
};

/// Whether `path` is absolute in its shell's flavor: a POSIX `/…` path from a
/// remote shell counts as absolute on a Windows host, where `Path` says no.
fn rooted(path: &Path) -> bool {
	path.is_absolute() || path.to_str().is_some_and(|s| s.starts_with('/'))
}

/// The `dir` fact of `cwd`.
fn dir(cwd: &Path, home: Option<&Path>) -> Dir {
	let home = home.filter(|h| rooted(h) && h.parent().is_some());
	let under_home = home.and_then(|h| cwd.strip_prefix(h).ok().map(|rel| (h, rel)));
	let (root, base, rel) = if let Some((home, rel)) = under_home {
		(String::from("~"), home.to_path_buf(), rel.to_path_buf())
	} else if cfg!(windows)
		&& let Some(posix) = cwd.to_str().filter(|s| s.starts_with('/'))
	{
		// A remote shell's POSIX path: `Path` on Windows reads its `/` as `\`
		// and the badge showed `/\home\user`, so it is split as POSIX.
		let rel = posix
			.split('/')
			.filter(|p| !p.is_empty())
			.collect::<PathBuf>();
		(String::from("/"), PathBuf::from("/"), rel)
	} else {
		let mut root = PathBuf::new();
		let mut rel = PathBuf::new();
		for c in cwd.components() {
			if matches!(c, Component::Prefix(_) | Component::RootDir) {
				root.push(c);
			} else {
				rel.push(c);
			}
		}
		let text = root.to_string_lossy().into_owned();
		let text = if text.is_empty() {
			String::from("/")
		} else {
			text
		};
		(text, root, rel)
	};
	let sep = if cfg!(windows) && root != "/" {
		"\\"
	} else {
		"/"
	};
	let parts: Vec<String> = rel
		.iter()
		.map(|p| p.to_string_lossy().into_owned())
		.collect();
	let mut dirs = Vec::with_capacity(parts.len());
	let mut acc = base.clone();
	for part in &parts {
		acc.push(part);
		dirs.push(acc.clone());
	}
	let anchors = (0..dirs.len())
		.filter(|&i| ANCHORS.iter().any(|m| exists(&dirs[i].join(m))))
		.collect();
	let repo = repo_top(cwd).and_then(|top| {
		dirs
			.iter()
			.position(|d| *d == top)
			.and_then(|i| i64::try_from(i).ok())
			.or_else(|| base.starts_with(&top).then_some(-1))
	});
	let joined =
		parts.iter().map(|p| p.chars().count()).sum::<usize>() + parts.len().saturating_sub(1);
	let full = match parts.len() {
		0 => root.chars().count(),
		_ if root.ends_with(['/', '\\']) => root.chars().count() + joined,
		_ => root.chars().count() + 1 + joined,
	};
	let short = if full > SHORT_OVER {
		shorten(&base, &parts, &dirs)
	} else {
		Vec::new()
	};
	Dir { root, parts, sep: sep.to_owned(), anchors, repo, writable: writable(cwd), short }
}

/// Whether `path` exists (a dangling link counts, as in a glob).
fn exists(path: &Path) -> bool {
	std::fs::symlink_metadata(path).is_ok()
}

/// The top of the git work tree holding `dir`.
#[cfg_attr(
	wasm,
	expect(clippy::missing_const_for_fn, reason = "no git on the web: the body is a stub")
)]
fn repo_top(dir: &Path) -> Option<PathBuf> {
	#[cfg(native)]
	{
		aiden_vcs::git::discover_info(dir)
			.ok()
			.flatten()
			.map(|info| info.repo_root)
	}
	#[cfg(wasm)]
	{
		let _ = dir;
		None
	}
}

/// Whether this user may create files in `dir`.
fn writable(dir: &Path) -> bool {
	#[cfg(unix)]
	{
		use std::os::unix::ffi::OsStrExt;
		let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
			return true;
		};
		// SAFETY: `path` is a NUL-terminated string alive for the call.
		unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
	}
	#[cfg(not(unix))]
	{
		std::fs::metadata(dir).map_or(true, |m| !m.permissions().readonly())
	}
}

/// Shortened parts by directory, valid while the directories' stamps hold.
type ShortCache = HashMap<PathBuf, (Vec<Stamp>, Vec<String>)>;

/// [`shorten`]'s results: they change only when a directory on the way does.
static SHORT: LazyLock<Mutex<ShortCache>> = LazyLock::new(Mutex::default);

/// p10k's `truncate_to_unique`: each part's shortest prefix (from its first
/// character after any leading dots) that no sibling directory shares.
fn shorten(base: &Path, parts: &[String], dirs: &[PathBuf]) -> Vec<String> {
	let cwd = dirs.last().cloned().unwrap_or_else(|| base.to_path_buf());
	let stamps: Vec<Stamp> = std::iter::once(base)
		.chain(dirs.iter().map(PathBuf::as_path))
		.map(Stamp::of)
		.collect();
	if let Some((cached, short)) = SHORT.lock().get(&cwd)
		&& *cached == stamps
	{
		return short.clone();
	}
	let mut parent = base.to_path_buf();
	let mut short = Vec::with_capacity(parts.len());
	for part in parts {
		let siblings: Vec<String> = std::fs::read_dir(&parent).map_or_default(|entries| {
			entries
				.flatten()
				.filter(|e| e.path().is_dir())
				.map(|e| e.file_name().to_string_lossy().into_owned())
				.collect()
		});
		let chars: Vec<char> = part.chars().collect();
		let lead = chars.iter().take_while(|&&c| c == '.').count();
		let unique = (lead + 1..chars.len()).find_map(|k| {
			let prefix: String = chars[..k].iter().collect();
			(siblings.iter().filter(|s| s.starts_with(&prefix)).count() == 1).then_some(prefix)
		});
		short.push(unique.unwrap_or_else(|| part.clone()));
		parent.push(part);
	}
	let mut cache = SHORT.lock();
	if cache.len() >= 64 {
		cache.clear();
	}
	cache.insert(cwd, (stamps, short.clone()));
	short
}

// ---------------------------------------------------------------------------
// vcs
// ---------------------------------------------------------------------------

/// How long `git status` may take (a large work tree is slow; the bar keeps
/// its previous value meanwhile).
#[cfg(native)]
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) static VCS: Core = Core {
	name:      "vcs",
	title_key: "core.git_status",
	about_key: "core.the_branch_or_tag_or_commit_its_distance_from_the_upstream_a",
	watch:     Watch { cwd: true, files: &[".git"], prompt: true, ..Watch::NONE },
	compute:   |cx| Out::Core(CoreFact::Vcs(vcs(cx))),
	sample:    || {
		Out::Core(CoreFact::Vcs(Some(Vcs {
			branch: String::from("main"),
			commit: String::from("4d2c9b1e8f0a7c3d5e6b9a1f2c4e8d7b0a3f5c19"),
			remote: String::from("main"),
			remote_url: String::from("git@github.com:aiden/aiden.git"),
			ahead: 1,
			unstaged: 2,
			untracked: 1,
			..Vcs::default()
		})))
	},
};

/// The `vcs` fact: one `git status`, the operation in progress from the git
/// directory's files, the upstream's remote from its config; the tag (when
/// detached) and HEAD's subject are cached per commit.
#[cfg_attr(
	wasm,
	expect(clippy::missing_const_for_fn, reason = "no git on the web: the body is a stub")
)]
fn vcs(cx: &Cx<'_>) -> Option<Vcs> {
	#[cfg(wasm)]
	{
		let _ = cx;
		None
	}
	#[cfg(native)]
	{
		let info = aiden_vcs::git::discover_info(cx.cwd()).ok()??;
		let (gd, common) = (&info.git_dir, &info.common_dir);
		cx.depend(&gd.join("HEAD"));
		cx.depend(&gd.join("index"));
		cx.depend(&common.join("logs/refs/stash"));
		let out = cx.run_fresh(
			"git",
			&["--no-optional-locks", "status", "--porcelain=v2", "--branch", "--show-stash"],
			STATUS_TIMEOUT,
		)?;
		let (mut vcs, upstream) = parse_status(&out);
		action(gd).clone_into(&mut vcs.action);
		if vcs.branch.is_empty() && !vcs.commit.is_empty() {
			let deps = [common.join("packed-refs"), common.join("refs/tags")];
			let deps: Vec<&Path> = deps.iter().map(PathBuf::as_path).collect();
			vcs.tag = cx
				.run_keyed("git", &["describe", "--tags", "--exact-match", &vcs.commit], &deps)
				.unwrap_or_default();
		}
		if !vcs.commit.is_empty() {
			let subject = cx
				.run("git", &["log", "-1", "--format=%s", &vcs.commit])
				.unwrap_or_default();
			vcs.wip = has_wip(&subject);
		}
		if !upstream.is_empty() {
			let name = if vcs.branch.is_empty() {
				None
			} else {
				cx.read(&common.join("config"))
					.and_then(|config| remote_of(&config, &vcs.branch))
			};
			match &name {
				Some((name, url)) if upstream.starts_with(&format!("{name}/")) => {
					upstream[name.len() + 1..].clone_into(&mut vcs.remote);
					vcs.remote_url.clone_from(url);
				},
				_ => {
					upstream
						.split_once('/')
						.map_or(&*upstream, |(_, b)| b)
						.clone_into(&mut vcs.remote);
					if let Some((_, url)) = name {
						vcs.remote_url = url;
					}
				},
			}
		}
		Some(vcs)
	}
}

/// `git status --porcelain=v2 --branch --show-stash` → the facts it holds
/// and the upstream (`origin/main`).
#[cfg(native)]
fn parse_status(out: &str) -> (Vcs, String) {
	let mut vcs = Vcs::default();
	let mut upstream = String::new();
	let num = |s: &str| s.trim_start_matches(['+', '-']).parse().unwrap_or(0);
	for line in out.lines() {
		if let Some(header) = line.strip_prefix("# ") {
			let (key, value) = header.split_once(' ').unwrap_or((header, ""));
			match key {
				"branch.oid" if value != "(initial)" => value.clone_into(&mut vcs.commit),
				"branch.head" if value != "(detached)" => value.clone_into(&mut vcs.branch),
				"branch.upstream" => value.clone_into(&mut upstream),
				"branch.ab" => {
					let mut ab = value.split(' ');
					vcs.ahead = ab.next().map_or_default(num);
					vcs.behind = ab.next().map_or_default(num);
				},
				"stash" => vcs.stashes = num(value),
				_ => {},
			}
			continue;
		}
		let mut fields = line.splitn(3, ' ');
		match (fields.next(), fields.next()) {
			(Some("1" | "2"), Some(xy)) => {
				let mut xy = xy.chars();
				let (x, y) = (xy.next().unwrap_or('.'), xy.next().unwrap_or('.'));
				if x != '.' {
					vcs.staged += 1;
					vcs.staged_deleted += u32::from(x == 'D');
				}
				if y != '.' {
					vcs.unstaged += 1;
					vcs.unstaged_deleted += u32::from(y == 'D');
				}
			},
			(Some("u"), _) => vcs.conflicted += 1,
			(Some("?"), _) => vcs.untracked += 1,
			_ => {},
		}
	}
	(vcs, upstream)
}

/// The operation in progress in git directory `gd`, named as gitstatus
/// names it.
#[cfg(native)]
fn action(gd: &Path) -> &'static str {
	let is_dir = |p: &str| gd.join(p).is_dir();
	let is_file = |p: &str| gd.join(p).is_file();
	if is_dir("rebase-merge") {
		if is_file("rebase-merge/interactive") {
			"rebase-i"
		} else {
			"rebase-m"
		}
	} else if is_dir("rebase-apply") {
		if is_file("rebase-apply/rebasing") {
			"rebase"
		} else if is_file("rebase-apply/applying") {
			"am"
		} else {
			"am/rebase"
		}
	} else if is_file("MERGE_HEAD") {
		"merge"
	} else if is_file("CHERRY_PICK_HEAD") {
		if is_dir("sequencer") {
			"cherry-seq"
		} else {
			"cherry-pick"
		}
	} else if is_file("REVERT_HEAD") {
		if is_dir("sequencer") {
			"revert-seq"
		} else {
			"revert"
		}
	} else if is_file("BISECT_LOG") {
		"bisect"
	} else {
		""
	}
}

/// Whether a commit subject holds the word `wip` or `WIP`.
#[cfg(native)]
fn has_wip(subject: &str) -> bool {
	subject
		.split(|c: char| !c.is_alphanumeric())
		.any(|word| word == "wip" || word == "WIP")
}

/// The remote branch `branch` tracks, by name, and that remote's URL, from
/// a git config file.
#[cfg(native)]
fn remote_of(config: &str, branch: &str) -> Option<(String, String)> {
	let mut section = (String::new(), String::new());
	let mut name = None;
	let mut urls = Vec::new();
	for line in config.lines() {
		let line = line.trim();
		if let Some(header) = line.strip_prefix('[') {
			let header = header.split(']').next().unwrap_or_default();
			section = match header.split_once(' ') {
				Some((sect, sub)) => (sect.to_lowercase(), sub.trim().trim_matches('"').to_owned()),
				None => (header.to_lowercase(), String::new()),
			};
			continue;
		}
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		let (key, value) = (key.trim().to_lowercase(), value.trim().trim_matches('"'));
		match (section.0.as_str(), key.as_str()) {
			("branch", "remote") if section.1 == branch => name = Some(value.to_owned()),
			("remote", "url") => urls.push((section.1.clone(), value.to_owned())),
			_ => {},
		}
	}
	let name = name?;
	let url = urls
		.into_iter()
		.find(|(n, _)| *n == name)
		.map_or_default(|(_, u)| u);
	Some((name, url))
}

// ---------------------------------------------------------------------------
// context, time
// ---------------------------------------------------------------------------

pub(crate) static CONTEXT: Core = Core {
	name:      "context",
	title_key: "core.user_and_host",
	about_key: "core.user_host_most_styles_show_it_only_for_root_over_ssh_or_unde",
	watch:     Watch {
		env: &["USER", "LOGNAME", "SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY", "SUDO_COMMAND"],
		..Watch::NONE
	},
	compute:   |cx| Out::Core(CoreFact::Context(context(cx))),
	sample:    || {
		Out::Core(CoreFact::Context(Context {
			user: String::from("you"),
			host: String::from("studio"),
			..Context::default()
		}))
	},
};

/// The `context` fact.
fn context(cx: &Cx<'_>) -> Context {
	let set = |k: &str| cx.env(k).is_some_and(|v| !v.is_empty());
	let user = ["USER", "LOGNAME"]
		.into_iter()
		.find_map(|k| cx.env(k).filter(|v| !v.is_empty()))
		.map_or_else(|| cx.host().user.clone(), str::to_owned);
	Context {
		user,
		host: cx.host().hostname.clone(),
		root: cx.state().uid == Some(0),
		ssh: set("SSH_CONNECTION") || set("SSH_CLIENT") || set("SSH_TTY"),
		sudo: set("SUDO_COMMAND"),
	}
}

pub(crate) static TIME: Core = Core {
	name:      "time",
	title_key: "core.time",
	about_key: "core.the_time_of_day_updated_every_second",
	watch:     Watch { every: Some(Duration::from_secs(1)), prompt: true, ..Watch::NONE },
	compute:   |_| {
		Out::Core(CoreFact::Time(
			aiden_time::clock::zoned()
				.strftime("%H:%M:%S")
				.to_string(),
		))
	},
	sample:    || Out::Core(CoreFact::Time(String::from("09:41:00"))),
};

// ---------------------------------------------------------------------------
// direnv, virtualenv, anaconda
// ---------------------------------------------------------------------------

pub(crate) static DIRENV: Core = Core {
	name:      "direnv",
	title_key: "core.direnv",
	about_key: "core.shown_while_direnv_has_loaded_an_environment",
	watch:     Watch { env: &["DIRENV_DIR"], ..Watch::NONE },
	compute:   |cx| {
		if cx.env("DIRENV_DIR").is_some_and(|v| !v.is_empty()) {
			Out::Core(CoreFact::Direnv(true))
		} else {
			Out::Hidden
		}
	},
	sample:    || Out::Core(CoreFact::Direnv(true)),
};

pub(crate) static VIRTUALENV: Core = Core {
	name:      "virtualenv",
	title_key: "core.python_virtualenv",
	about_key: "core.the_active_python_virtual_environment_hidden_when_none_is_ac",
	watch:     Watch { env: &["VIRTUAL_ENV", "VIRTUAL_ENV_PROMPT"], ..Watch::NONE },
	compute:   |cx| match cx.env("VIRTUAL_ENV").filter(|v| !v.is_empty()) {
		Some(venv) => Out::Core(CoreFact::Venv(venv.to_owned())),
		None => Out::Hidden,
	},
	sample:    || Out::Core(CoreFact::Venv(String::from("/home/you/projects/aiden/.venv"))),
};

pub(crate) static ANACONDA: Core = Core {
	name:      "anaconda",
	title_key: "core.conda_environment",
	about_key: "core.the_active_conda_environment_hidden_when_none_is_active",
	watch:     Watch {
		env: &["CONDA_PREFIX", "CONDA_ENV_PATH", "CONDA_PROMPT_MODIFIER"],
		..Watch::NONE
	},
	compute:   |cx| conda(cx).map_or(Out::Hidden, |name| Out::Core(CoreFact::Conda(name))),
	sample:    || Out::Core(CoreFact::Conda(String::from("base"))),
};

/// The active conda environment's name: conda's prompt modifier without its
/// parentheses, else the prefix's last component (oh-my-posh exports the
/// modifier `false` to keep conda's own prompt away).
fn conda(cx: &Cx<'_>) -> Option<String> {
	let prefix = ["CONDA_PREFIX", "CONDA_ENV_PATH"]
		.into_iter()
		.find_map(|k| cx.env(k).filter(|v| !v.is_empty()))?;
	let modifier: String = cx
		.env("CONDA_PROMPT_MODIFIER")
		.unwrap_or_default()
		.chars()
		.filter(|c| !matches!(c, '(' | ')' | ' '))
		.collect();
	if !modifier.is_empty() && modifier != "false" {
		return Some(modifier);
	}
	let prefix = prefix.trim_end_matches(['/', '\\']);
	Some(
		prefix
			.rsplit(['/', '\\'])
			.next()
			.unwrap_or(prefix)
			.to_owned(),
	)
}

// ---------------------------------------------------------------------------
// node_version, go_version, rust_version
// ---------------------------------------------------------------------------

/// Files that pick a tool's version for a project (version managers).
const PICKERS: [&str; 2] = [".tool-versions", ".mise.toml"];

pub(crate) static NODE_VERSION: Core = Core {
	name:      "node_version",
	title_key: "core.node_js_version",
	about_key: "core.the_version_of_node_inside_a_project_with_a_package_json",
	watch:     Watch {
		cwd: true,
		files: &["package.json", ".nvmrc", ".node-version", ".tool-versions", ".mise.toml"],
		..Watch::NONE
	},
	compute:   |cx| {
		let Some(project) = cx.find_up("package.json") else {
			return Out::Hidden;
		};
		let deps = deps(cx, &project, &[".nvmrc", ".node-version"]);
		let deps: Vec<&Path> = deps.iter().map(PathBuf::as_path).collect();
		cx.run_keyed("node", &["--version"], &deps)
			.and_then(|out| node_version(&out))
			.map_or(Out::Hidden, |v| Out::Core(CoreFact::Node(v)))
	},
	sample:    || Out::Core(CoreFact::Node(String::from("22.11.0"))),
};

pub(crate) static GO_VERSION: Core = Core {
	name:      "go_version",
	title_key: "core.go_version",
	about_key: "core.the_version_of_go_inside_a_go_module_or_under_gopath",
	watch:     Watch {
		cwd: true,
		env: &["GOPATH", "GOTOOLCHAIN"],
		files: &["go.mod", "go.work", ".go-version", ".tool-versions", ".mise.toml"],
		..Watch::NONE
	},
	compute:   |cx| {
		let project = cx.find_up("go.mod");
		if project.is_none() && !in_gopath(cx) {
			return Out::Hidden;
		}
		let manifest = project.unwrap_or_else(|| cx.cwd().join("go.mod"));
		let deps = deps(cx, &manifest, &["go.work", ".go-version"]);
		let deps: Vec<&Path> = deps.iter().map(PathBuf::as_path).collect();
		cx.run_keyed("go", &["version"], &deps)
			.and_then(|out| go_version(&out))
			.map_or(Out::Hidden, |v| Out::Core(CoreFact::Go(v)))
	},
	sample:    || Out::Core(CoreFact::Go(String::from("1.23.4"))),
};

pub(crate) static RUST_VERSION: Core = Core {
	name:      "rust_version",
	title_key: "core.rust_version",
	about_key: "core.the_version_of_rustc_inside_a_cargo_project",
	watch:     Watch {
		cwd: true,
		env: &["RUSTUP_TOOLCHAIN", "RUSTUP_HOME"],
		files: &[
			"Cargo.toml",
			"rust-toolchain",
			"rust-toolchain.toml",
			".tool-versions",
			".mise.toml",
		],
		..Watch::NONE
	},
	compute:   |cx| {
		let Some(project) = cx.find_up("Cargo.toml") else {
			return Out::Hidden;
		};
		let mut deps = deps(cx, &project, &["rust-toolchain", "rust-toolchain.toml"]);
		for name in ["rust-toolchain", "rust-toolchain.toml"] {
			deps.extend(cx.find_up(name));
		}
		let rustup = cx
			.env("RUSTUP_HOME")
			.map(PathBuf::from)
			.or_else(|| cx.home().map(|h| h.join(".rustup")));
		deps.extend(rustup.map(|r| r.join("settings.toml")));
		let deps: Vec<&Path> = deps.iter().map(PathBuf::as_path).collect();
		cx.run_keyed("rustc", &["--version"], &deps)
			.and_then(|out| rust_version(&out))
			.map_or(Out::Hidden, |v| Out::Core(CoreFact::Rust(v)))
	},
	sample:    || Out::Core(CoreFact::Rust(String::from("1.85.0"))),
};

/// What a tool's version depends on for the project whose manifest is
/// `manifest`: the manifest, the project's own `pickers`, the version
/// managers' files, and the program's directory (a manager relinking it).
pub(super) fn deps(cx: &Cx<'_>, manifest: &Path, pickers: &[&str]) -> Vec<PathBuf> {
	let mut deps = vec![manifest.to_path_buf()];
	if let Some(project) = manifest.parent() {
		deps.extend(pickers.iter().chain(&PICKERS).map(|p| project.join(p)));
	}
	deps
		.into_iter()
		.chain(PICKERS.iter().filter_map(|p| cx.find_up(p)))
		.collect()
}

/// Whether the directory is inside GOPATH (`$GOPATH`, `~/go`, or what
/// `go env GOPATH` says).
fn in_gopath(cx: &Cx<'_>) -> bool {
	let gopath = match cx.env("GOPATH").filter(|p| !p.is_empty()) {
		Some(p) => p.to_owned(),
		None => match cx.home().map(|h| h.join("go")).filter(|p| p.is_dir()) {
			Some(p) => p.to_string_lossy().into_owned(),
			None => cx.run("go", &["env", "GOPATH"]).unwrap_or_default(),
		},
	};
	let sep = if cfg!(windows) { ';' } else { ':' };
	gopath
		.split(sep)
		.filter(|p| !p.is_empty())
		.any(|p| cx.cwd().starts_with(p))
}

/// `v22.11.0` → `22.11.0`.
fn node_version(out: &str) -> Option<String> {
	let v = out.lines().next()?.strip_prefix('v')?;
	v.starts_with(|c: char| c.is_ascii_digit())
		.then(|| v.to_owned())
}

/// `go version go1.23.4 darwin/arm64` → `1.23.4`.
fn go_version(out: &str) -> Option<String> {
	let v = out
		.strip_prefix("go version go")?
		.split_whitespace()
		.next()?;
	v.starts_with(|c: char| c.is_ascii_digit())
		.then(|| v.to_owned())
}

/// `rustc 1.85.0 (4d91de4e4 2025-02-17)` → `1.85.0`.
fn rust_version(out: &str) -> Option<String> {
	let v = out.strip_prefix("rustc ")?.split_whitespace().next()?;
	v.starts_with(|c: char| c.is_ascii_digit())
		.then(|| v.to_owned())
}

#[cfg(test)]
mod tests;
