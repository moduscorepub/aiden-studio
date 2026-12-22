//! Discovery: omp drafts a project's cloud environment on a fresh machine
//! while the user watches.
//!
//! [`prepare`] picks what a discovery sends of its checkout: the default
//! branch's tip only (no uncommitted work, nothing past the tip, no ignored
//! files), and renders the prompt ([`render`], `prompts/discover.md`). The
//! job ([`super::job::Mode::Discover`]) starts a base-template machine with
//! the model sign-ins and no conversations, in a tab of one pane ([`plan`]);
//! apply writes the prompt to [`PROMPT_FILE`] and types [`TYPED`] there, so
//! omp starts on it. omp writes [`DRAFT_FILE`]; a [`Poller`] reads it through
//! the machine's envd every [`POLL`] off the UI thread, and [`Pickup`] says
//! what the window does with each read (open the Cloud environment sheet
//! once, say why an invalid draft is invalid once per content, stop after
//! the sheet saved it).

use std::{
	io,
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	thread,
	time::{Duration, Instant},
};

use flume::Receiver;
use sha2::{Digest as _, Sha256};
use aiden_git::{GitConfig, Repo};
use aiden_thread::Wake;

use super::{
	build,
	environment::{Definition, ProjectKey},
	tab::{Layout, Plan, PlanPane, Root},
};
use crate::limits::Limits;

/// The prompt, its placeholders (`{{project}}`, `{{dir}}`, `{{definition}}`,
/// `{{log}}`) unfilled and its Fix section between [`FIX_BEGIN`] and
/// [`FIX_END`].
const TEMPLATE: &str = include_str!("prompts/discover.md");

/// The line opening the prompt's Fix section.
const FIX_BEGIN: &str = "<!-- fix -->\n";

/// The line closing the prompt's Fix section.
const FIX_END: &str = "<!-- /fix -->\n";

/// Where apply writes the rendered prompt, under the machine user's home.
pub const PROMPT_FILE: &str = ".config/aiden/discover.md";

/// What the discovery pane's shell is typed: omp with the prompt as its
/// first message (`@file` keeps it whole; omp expands the `~`).
pub const TYPED: &str = "omp @~/.config/aiden/discover.md";

/// Where omp writes the draft on the machine.
pub const DRAFT_FILE: &str = "/home/user/.config/aiden/environment.draft.json";

/// How often the draft is read.
pub const POLL: Duration = Duration::from_secs(3);

/// How many lines of a failed build's log the Fix prompt carries.
pub const LOG_LINES: usize = 200;

/// How often a waiting poller looks whether it should stop.
const TICK: Duration = Duration::from_millis(250);

/// The prompt for project `project` checked out at `dir` on the machine;
/// with `fix`, the saved definition and its failed build's log (the last
/// [`LOG_LINES`] lines go), asking to fix `setup`.
pub fn render(project: &ProjectKey, dir: &str, fix: Option<(&Definition, &str)>) -> String {
	let (definition, log) = fix.map_or_default(|(definition, log)| {
		let json = serde_json::to_string_pretty(definition)
			.expect("serializing strings and a string map cannot fail");
		(fenced(&json, "json"), fenced(tail(log, LOG_LINES), "text"))
	});
	let template = section(TEMPLATE, fix.is_some());
	fill(&template, &[
		("project", project.0.as_str()),
		("dir", dir),
		("definition", &definition),
		("log", &log),
	])
}

/// `template` with its Fix section kept (`fix`) or dropped; the markers go
/// either way.
fn section(template: &str, fix: bool) -> String {
	let (Some(begin), Some(end)) = (template.find(FIX_BEGIN), template.find(FIX_END)) else {
		return template.to_owned();
	};
	let mut out = String::with_capacity(template.len());
	out.push_str(&template[..begin]);
	if fix {
		out.push_str(&template[begin + FIX_BEGIN.len()..end]);
	}
	out.push_str(&template[end + FIX_END.len()..]);
	out
}

/// `template` with each `{{name}}` of `values` replaced in one pass (what
/// a value says is never read as a placeholder); unknown names stay.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
	let extra: usize = values.iter().map(|(_, value)| value.len()).sum();
	let mut out = String::with_capacity(template.len() + extra);
	let mut rest = template;
	while let Some(at) = rest.find("{{") {
		out.push_str(&rest[..at]);
		let after = &rest[at + 2..];
		let found = after.find("}}").and_then(|end| {
			let name = &after[..end];
			values
				.iter()
				.find(|(key, _)| *key == name)
				.map(|(_, value)| (end, *value))
		});
		if let Some((end, value)) = found {
			out.push_str(value);
			rest = &after[end + 2..];
		} else {
			out.push_str("{{");
			rest = after;
		}
	}
	out.push_str(rest);
	out
}

/// The last `n` lines of `text`, without its trailing newlines.
fn tail(text: &str, n: usize) -> &str {
	let text = text.trim_end_matches('\n');
	if n == 0 {
		return "";
	}
	let mut start = text.len();
	for _ in 0..n {
		match text[..start].rfind('\n') {
			Some(at) => start = at,
			None => return text,
		}
	}
	&text[start + 1..]
}

/// `text` in a Markdown code block of `lang` whose fence is longer than
/// any run of backticks inside it.
fn fenced(text: &str, lang: &str) -> String {
	let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
	let fence = "`".repeat(longest.max(2) + 1);
	format!("{fence}{lang}\n{text}\n{fence}")
}

/// What a discovery sends of its checkout, found on the job's thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
	/// The project.
	pub project: ProjectKey,
	/// Its local default branch: the upstream's HEAD branch, else the
	/// checked-out one.
	pub branch:  String,
	/// That branch's tip, the only commit that travels.
	pub commit:  String,
	/// The rendered prompt.
	pub prompt:  String,
}

/// What a discovery of `project`, checked out at `root` and landing at
/// `dir` on the machine, sends: its default branch's tip and the prompt
/// (with `fix`, the saved definition and its failed build's log).
///
/// # Errors
/// No default branch, or git failed.
pub fn prepare(
	root: &Path,
	dir: &str,
	project: ProjectKey,
	fix: Option<(&Definition, &str)>,
	git: &GitConfig,
) -> Result<Prepared, String> {
	let (_, branch) = build::default_branch(root).map_err(|error| error.to_string())?;
	let repo = Repo::open(root, git.clone()).map_err(|error| error.to_string())?;
	let commit = repo
		.git(&["rev-parse", "--verify", &format!("refs/heads/{branch}^{{commit}}")])
		.map_err(|error| {
			aiden_i18n::tr!(
				"daemon.cloud_discover.has_no_commit",
				branch = aiden_i18n::Arg::display(&branch),
				error = aiden_i18n::Arg::display(&error),
			)
		})?
		.trim()
		.to_owned();
	let prompt = render(&project, dir, fix);
	Ok(Prepared { project, branch, commit, prompt })
}

/// The tab a discovery opens on the machine: one pane at the checkout
/// `root` (which lands where a Send puts it, under `home`'s relative path).
pub fn plan(root: &Path, home: Option<&Path>) -> Plan {
	let dir = super::destination(root, home);
	Plan {
		name:     None,
		color:    None,
		limits:   Limits::NONE,
		layout:   Layout::Pane(0),
		focus:    0,
		roots:    vec![Root { path: root.to_owned(), dir: dir.clone() }],
		panes:    vec![PlanPane { id: 0, cwd: root.to_owned(), root: Some(0), dir }],
		programs: Vec::new(),
	}
}

/// A discovery's machine, for the window that follows its draft.
#[derive(Clone, Debug)]
pub struct Discovered {
	/// The project whose environment omp drafts.
	pub project: ProjectKey,
	/// Its checkout here.
	pub root:    PathBuf,
	/// The machine's envd, which reads the draft.
	pub envd:    aiden_compute::SandboxRef,
}

/// What a read of the draft holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Draft {
	/// Nothing usable yet: empty, or cut short while omp writes it.
	Pending,
	/// Not a definition a machine can use, and why.
	Invalid(String),
	/// A definition that validates.
	Valid(Definition),
}

/// Reads the draft's bytes: exactly a [`Definition`]'s keys (an unknown
/// one is refused) that [`Definition::validate`] accepts.
pub fn parse(bytes: &[u8]) -> Draft {
	match serde_json::from_slice::<Definition>(bytes) {
		Err(error) if error.is_eof() => Draft::Pending,
		Err(error) => Draft::Invalid(error.to_string()),
		Ok(definition) => match definition.validate() {
			Ok(()) => Draft::Valid(definition),
			Err(error) => Draft::Invalid(error.to_string()),
		},
	}
}

/// What the window does after a read of the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
	/// Nothing; read again.
	Wait,
	/// Say why the draft is invalid (the user can ask omp to fix it).
	Notify(String),
	/// Open the Cloud environment sheet with this definition.
	Open(Definition),
	/// Stop reading.
	Stop,
}

/// What became of a discovery's draft so far: the sheet opens once, an
/// invalid draft is reported once per content, and reading stops once the
/// sheet saved it.
#[derive(Debug, Default)]
pub struct Pickup {
	/// The sheet opened with a valid draft.
	opened: bool,
	/// The sheet saved it.
	saved:  bool,
	/// The SHA-256 of the invalid draft last reported.
	told:   Option<[u8; 32]>,
}

impl Pickup {
	/// A read of the draft: its bytes, `None` while there is no file.
	pub fn saw(&mut self, read: Option<&[u8]>) -> Next {
		if self.saved {
			return Next::Stop;
		}
		let Some(bytes) = read else {
			return Next::Wait;
		};
		match parse(bytes) {
			Draft::Pending => Next::Wait,
			Draft::Invalid(why) => {
				let seen = digest(bytes);
				if self.told == Some(seen) {
					Next::Wait
				} else {
					self.told = Some(seen);
					Next::Notify(why)
				}
			},
			Draft::Valid(_) if self.opened => Next::Wait,
			Draft::Valid(definition) => {
				self.opened = true;
				Next::Open(definition)
			},
		}
	}

	/// The sheet saved the draft: every later read says [`Next::Stop`].
	pub const fn saved(&mut self) {
		self.saved = true;
	}
}

/// The SHA-256 of `bytes`.
fn digest(bytes: &[u8]) -> [u8; 32] {
	Sha256::digest(bytes).into()
}

/// Reads a machine's draft every [`POLL`] on a thread of its own, reporting
/// each read that differs from the one before and waking the window.
/// Dropping it stops the thread.
#[derive(Debug)]
pub struct Poller {
	/// Set to stop.
	stop:  Arc<AtomicBool>,
	/// The reads: the draft's bytes, `None` while there is no file.
	reads: Receiver<Option<Vec<u8>>>,
}

impl Poller {
	/// Starts reading [`DRAFT_FILE`] on machine `envd` through `client`.
	///
	/// # Errors
	/// The thread could not start.
	pub fn start(
		client: aiden_compute::Client,
		envd: aiden_compute::SandboxRef,
		wake: Wake,
	) -> io::Result<Self> {
		let stop = Arc::new(AtomicBool::new(false));
		let (tx, reads) = flume::unbounded();
		let flag = Arc::clone(&stop);
		aiden_thread::Builder::new("aiden-cloud-draft", aiden_thread::Qos::User).spawn(
			move || {
				// The SHA-256 of the last read reported (`None` inside: no file).
				let mut last: Option<Option<[u8; 32]>> = None;
				while !flag.load(Ordering::Relaxed) {
					match client.read_file(&envd, DRAFT_FILE) {
						Ok(read) => {
							let seen = read.as_deref().map(digest);
							if last != Some(seen) {
								last = Some(seen);
								if tx.send(read).is_err() {
									return;
								}
								wake.wake();
							}
						},
						// A paused or busy machine answers again later.
						Err(error) => tracing::debug!(%error, "cannot read the environment draft"),
					}
					let until = Instant::now() + POLL;
					while !flag.load(Ordering::Relaxed) && Instant::now() < until {
						thread::sleep(TICK);
					}
				}
			},
		)?;
		Ok(Self { stop, reads })
	}

	/// The reads since the last call, oldest first.
	pub fn poll(&self) -> Vec<Option<Vec<u8>>> {
		self.reads.try_iter().collect()
	}
}

impl Drop for Poller {
	fn drop(&mut self) {
		self.stop.store(true, Ordering::Relaxed);
	}
}

#[cfg(test)]
mod tests {
	use std::{fs, process::Command};

	use super::*;
	use crate::cloud::{capture::Capture, environment::Size, job::Mode};

	fn project() -> ProjectKey {
		ProjectKey(String::from("github.com/team/pi"))
	}

	fn definition() -> Definition {
		Definition {
			dir:         String::from("~/work/pi"),
			size:        Size::Default,
			setup:       String::from("make build"),
			maintenance: String::from("make deps"),
			start:       String::new(),
			env:         [(String::from("CI"), String::from("1"))].into(),
			notes:       String::from("Run make test."),
		}
	}

	fn git(root: &Path, args: &[&str]) -> String {
		let output = Command::new("git")
			.current_dir(root)
			.args(args)
			.output()
			.unwrap();
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
		String::from_utf8(output.stdout).unwrap().trim().to_owned()
	}

	#[test]
	fn the_prompt_names_the_project_and_its_directory_without_the_fix_section() {
		let prompt = render(&project(), "~/work/pi", None);
		assert!(prompt.starts_with(
			"You are setting up a cloud environment for github.com/team/pi, checked out at \
			 `~/work/pi`"
		));
		assert!(prompt.contains(r#""dir": "~/work/pi","#), "the schema names the directory");
		assert!(prompt.contains("~/.config/aiden/environment.draft.json"));
		assert!(prompt.contains("jq -e"));
		for gone in ["{{", "}}", "<!--", "## Fix", "failed build"] {
			assert!(!prompt.contains(gone), "{gone:?} in the prompt");
		}
	}

	#[test]
	fn the_fix_prompt_carries_the_definition_and_the_last_lines_of_the_log() {
		let log = (0..300)
			.map(|n| format!("line {n}"))
			.collect::<Vec<_>>()
			.join("\n")
			+ "\n";
		let definition = definition();
		let prompt = render(&project(), "~/work/pi", Some((&definition, &log)));
		assert!(prompt.contains("## Fix the failed build"));
		let json = serde_json::to_string_pretty(&definition).unwrap();
		assert!(prompt.contains(&format!("```json\n{json}\n```")), "{prompt}");
		assert!(prompt.contains(r#""setup": "make build""#));
		assert!(prompt.contains("```text\nline 100\n"), "the tail starts 200 lines from the end");
		assert!(prompt.contains("\nline 299\n```"));
		assert!(!prompt.contains("\nline 99\n"));
		assert!(!prompt.contains("<!--") && !prompt.contains("{{"));
		// A value is never read as a placeholder, and a fence in the log
		// can't close its block.
		let sneaky = "echo {{dir}}\n```\ndone";
		let prompt = render(&project(), "~/pi", Some((&definition, sneaky)));
		assert!(prompt.contains("````text\necho {{dir}}\n```\ndone\n````"), "{prompt}");
	}

	#[test]
	fn tails_keep_the_last_lines() {
		assert_eq!(tail("a\nb\nc\n\n", 2), "b\nc");
		assert_eq!(tail("a\nb", 5), "a\nb");
		assert_eq!(tail("a\nb", 0), "");
		assert_eq!(tail("", 3), "");
	}

	#[test]
	fn drafts_are_definitions_that_validate() {
		let valid = serde_json::to_vec(&definition()).unwrap();
		assert_eq!(parse(&valid), Draft::Valid(definition()));
		let unknown = br#"{"dir":"~/pi","size":"small","setup":"make","secret":"x"}"#;
		let Draft::Invalid(why) = parse(unknown) else {
			panic!("an unknown key is refused");
		};
		assert!(why.starts_with("unknown field `secret`"), "{why}");
		let empty = br#"{"dir":"~/pi","size":"small","setup":"  "}"#;
		assert_eq!(parse(empty), Draft::Invalid(String::from("environment setup must not be empty")));
		let relative = br#"{"dir":"pi","size":"large","setup":"make"}"#;
		assert_eq!(
			parse(relative),
			Draft::Invalid(String::from("environment directory must be absolute or home-relative"))
		);
		let size = br#"{"dir":"~/pi","size":"huge","setup":"make"}"#;
		assert!(matches!(parse(size), Draft::Invalid(why) if why.contains("unknown variant `huge`")));
		// omp still writing it.
		assert_eq!(parse(b""), Draft::Pending);
		assert_eq!(parse(br#"{"dir":"~/pi","#), Draft::Pending);
	}

	#[test]
	fn the_pickup_opens_once_reports_each_invalid_draft_once_and_stops_once_saved() {
		let mut pickup = Pickup::default();
		assert_eq!(pickup.saw(None), Next::Wait, "no draft yet");
		assert_eq!(pickup.saw(Some(b"{".as_slice())), Next::Wait, "half written");
		let bad: &[u8] = br#"{"dir":"~/pi","size":"small","setup":""}"#;
		assert_eq!(
			pickup.saw(Some(bad)),
			Next::Notify(String::from("environment setup must not be empty"))
		);
		assert_eq!(pickup.saw(Some(bad)), Next::Wait, "the same content is reported once");
		let other: &[u8] = br#"{"dir":"pi","size":"small","setup":"make"}"#;
		assert!(matches!(pickup.saw(Some(other)), Next::Notify(_)), "new content, new report");
		let good = serde_json::to_vec(&definition()).unwrap();
		assert_eq!(pickup.saw(Some(good.as_slice())), Next::Open(definition()));
		assert_eq!(pickup.saw(Some(good.as_slice())), Next::Wait, "the sheet opens once");
		let mut revised = definition();
		revised.setup = String::from("make all");
		let revised = serde_json::to_vec(&revised).unwrap();
		assert_eq!(pickup.saw(Some(revised.as_slice())), Next::Wait);
		pickup.saved();
		for read in [None, Some(good.as_slice()), Some(bad)] {
			assert_eq!(pickup.saw(read), Next::Stop);
		}
	}

	#[test]
	fn a_discovery_sends_the_default_branch_tip_alone() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		git(root, &["init", "--object-format=sha1", "-b", "main"]);
		git(root, &["config", "user.name", "Test"]);
		git(root, &["config", "user.email", "test@example.invalid"]);
		git(root, &["config", "commit.gpgsign", "false"]);
		fs::write(root.join(".gitignore"), ".env\n").unwrap();
		fs::write(root.join("source"), "main\n").unwrap();
		git(root, &["add", ".gitignore", "source"]);
		git(root, &["commit", "-m", "main"]);
		let main = git(root, &["rev-parse", "HEAD"]);
		git(root, &["remote", "add", "origin", "https://github.com/team/pi.git"]);
		git(root, &["update-ref", "refs/remotes/origin/main", &main]);
		git(root, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
		// Work elsewhere: a feature branch with a commit, uncommitted
		// changes, an untracked file and an ignored one.
		git(root, &["checkout", "-b", "feature"]);
		fs::write(root.join("source"), "feature\n").unwrap();
		git(root, &["commit", "-am", "feature"]);
		fs::write(root.join("source"), "uncommitted\n").unwrap();
		fs::write(root.join("untracked"), "new\n").unwrap();
		fs::write(root.join(".env"), "TOKEN=secret\n").unwrap();

		let prepared =
			prepare(root, "~/pi", project(), None, &GitConfig::default()).expect("prepared");
		assert_eq!(prepared.branch, "main");
		assert_eq!(prepared.commit, main);
		assert_eq!(prepared.project, project());
		assert_eq!(prepared.prompt, render(&project(), "~/pi", None));

		let capture =
			Capture::tip(root, &prepared.branch, &prepared.commit, GitConfig::default()).unwrap();
		let checkout = &capture.checkout;
		assert_eq!(checkout.branch.as_deref(), Some("main"));
		assert_eq!(checkout.head.as_deref(), Some(main.as_str()));
		let tree = |commit: &str| git(root, &["rev-parse", &format!("{commit}^{{tree}}")]);
		assert_eq!(tree(&checkout.index), tree(&main), "no staged work");
		assert_eq!(tree(&checkout.worktree), tree(&main), "no working-tree or ignored files");
		assert_eq!(git(root, &["rev-parse", &format!("{}^", checkout.index)]), main);
		assert_eq!(checkout.remote.as_ref().map(|r| r.name.as_str()), Some("origin"));
		// The user's checkout is as it was.
		assert_eq!(git(root, &["symbolic-ref", "--short", "HEAD"]), "feature");
		assert_eq!(fs::read_to_string(root.join("source")).unwrap(), "uncommitted\n");

		// One pane at the checkout; no conversations, the sign-ins, the base
		// template.
		let home = root.parent().unwrap();
		let plan = plan(root, Some(home));
		let dir = format!("~/{}", root.file_name().unwrap().to_string_lossy());
		assert_eq!(plan.roots, vec![Root { path: root.to_owned(), dir: dir.clone() }]);
		assert_eq!(plan.panes, vec![PlanPane { id: 0, cwd: root.to_owned(), root: Some(0), dir }]);
		assert_eq!(plan.layout, Layout::Pane(0));
		assert!(plan.programs.is_empty());
		let mode = Mode::Discover { fix: false };
		assert!(!mode.conversations());
		assert!(mode.sign_ins(false));
		assert!(!mode.environments());
		assert!(Mode::Send.conversations() && Mode::Send.environments());
		assert!(!Mode::Send.sign_ins(false) && Mode::Send.sign_ins(true));
	}
}
