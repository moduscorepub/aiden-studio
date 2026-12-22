//! What the looks draw a bar from: the shell's state and the values Aiden's
//! segments computed, merged into one set of facts, with the values for
//! another directory than the screen's left out.

use std::collections::BTreeMap;

pub(crate) use super::model::{Context, Dir, Vcs};
use super::model::{Generic, ShellState, Values};

/// The facts a bar draws.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
	/// `macos`, `windows`, a BSD, `android`, or Linux's `/etc/os-release` ID.
	pub os:         String,
	/// The working directory.
	pub dir:        Dir,
	/// The git work tree the directory is in.
	pub vcs:        Option<Vcs>,
	/// The last command line's exit status.
	pub status:     i64,
	/// Every command's status, when the last command line was a pipeline.
	pub pipestatus: Vec<i64>,
	/// Seconds the last command line took; `None` when none ran.
	pub duration:   Option<f64>,
	/// Background jobs.
	pub jobs:       u32,
	/// direnv is active.
	pub direnv:     bool,
	/// `$VIRTUAL_ENV`.
	pub venv:       String,
	/// The conda environment's name.
	pub conda:      String,
	/// The project's Node version.
	pub node:       String,
	/// The project's Go version.
	pub go:         String,
	/// The project's Rust version.
	pub rust:       String,
	/// Who and where.
	pub context:    Context,
	/// `HH:MM:SS` when the prompt was drawn.
	pub time:       String,
	/// zsh's vi state: `insert`, `normal`, `visual` or `overtype`.
	pub vi:         String,
}

impl Facts {
	/// The facts of `state` and `values` for a screen in directory `cwd` (its
	/// OSC 7 path; empty when unknown): values computed for another directory
	/// lose what depends on it, and the directory comes from `cwd` and the
	/// shell's `HOME` instead, as it does while the values have none. Returns
	/// the generic segments to draw too.
	pub(crate) fn new(
		state: &ShellState,
		values: &Values,
		cwd: &str,
	) -> (Self, BTreeMap<String, Vec<Generic>>) {
		let core = &values.core;
		let fresh = cwd.is_empty() || same_dir(&values.cwd, cwd);
		let dir = match &core.dir {
			Some(dir) if fresh => dir.clone(),
			_ => {
				let cwd = if cwd.is_empty() { &values.cwd } else { cwd };
				dir_of(cwd, state.env.get("HOME").map(String::as_str))
			},
		};
		let mut facts = Self {
			os: core.os.clone(),
			dir,
			vcs: core.vcs.clone(),
			status: i64::from(state.status),
			pipestatus: state.pipestatus.iter().map(|&s| i64::from(s)).collect(),
			#[expect(clippy::cast_precision_loss, reason = "milliseconds of a command")]
			duration: state.duration_ms.map(|ms| ms as f64 / 1000.0),
			jobs: state.jobs,
			direnv: core.direnv,
			venv: core.venv.clone(),
			conda: core.conda.clone(),
			node: core.node.clone(),
			go: core.go.clone(),
			rust: core.rust.clone(),
			context: core.context.clone(),
			time: core.time.clone(),
			vi: state.vi.clone(),
		};
		facts.context.root |= state.uid == Some(0);
		let mut extra = values.extra.clone();
		if !fresh {
			facts.vcs = None;
			facts.node.clear();
			facts.go.clear();
			facts.rust.clear();
			extra.retain(|name, _| !values.cwd_dependent.contains(name));
		}
		(facts, extra)
	}
}

/// Whether paths `a` and `b` name the same directory (a trailing `/` aside).
fn same_dir(a: &str, b: &str) -> bool {
	let trim = |p: &str| -> String {
		let t = p.trim_end_matches('/');
		if t.is_empty() {
			p.to_owned()
		} else {
			t.to_owned()
		}
	};
	trim(a) == trim(b)
}

/// The directory `cwd` as the facts carry it: under `home` from `~`, else from
/// `/`; what needs the filesystem (anchors, the repository) unknown.
fn dir_of(cwd: &str, home: Option<&str>) -> Dir {
	let home = home
		.map(|h| h.trim_end_matches('/'))
		.filter(|h| !h.is_empty());
	let (root, rest) = match home.and_then(|h| cwd.strip_prefix(h)) {
		Some(rest) if rest.is_empty() || rest.starts_with('/') => ("~", rest),
		_ => ("/", cwd),
	};
	Dir {
		root: root.to_owned(),
		parts: rest
			.split('/')
			.filter(|p| !p.is_empty())
			.map(str::to_owned)
			.collect(),
		..Dir::default()
	}
}
