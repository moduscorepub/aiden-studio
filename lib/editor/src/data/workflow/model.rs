//! The workflow form's logic apart from the DOM: the graph's geometry,
//! which runs belong to which job and step, action versions and the
//! splices that update them, trigger and step edits, the `gh` command line.

use std::path::{Path, PathBuf};

use aiden_data::{
	EditError, Format, New, NodeId, Op, Splice, Tree, Value,
	workflow::{Action, Job, JobRun, Runs, Status, Step, StepRun, Trigger, Workflow, deprecated},
};

use crate::data::form::model::splice;

/// The repository a workflow file belongs to: the folder holding
/// `.github/workflows`.
pub fn repo_root(path: &Path) -> Option<PathBuf> {
	let workflows = path.parent()?;
	let github = workflows.parent()?;
	(workflows.file_name()? == "workflows" && github.file_name()? == ".github")
		.then(|| github.parent().map(Path::to_path_buf))
		.flatten()
}

/// `text` quoted for a POSIX shell when it needs it.
pub fn shell_quote(text: &str) -> String {
	let plain = !text.is_empty()
		&& text
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b"-_./:@%+=,".contains(&b));
	if plain {
		text.to_owned()
	} else {
		format!("'{}'", text.replace('\'', "'\\''"))
	}
}

/// The command line that dispatches workflow `file` on `branch` with
/// `inputs` (empty values left out).
pub fn gh_command(file: &str, branch: &str, inputs: &[(String, String)]) -> String {
	let mut cmd = format!("gh workflow run {} --ref {}", shell_quote(file), shell_quote(branch));
	for (k, v) in inputs.iter().filter(|(_, v)| !v.is_empty()) {
		cmd.push_str(" -f ");
		cmd.push_str(&shell_quote(&format!("{k}={v}")));
	}
	cmd
}

/// How an action's version reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
	/// A tag or a commit: fine.
	Current,
	/// A branch (`main`, `master`): moves under the workflow.
	Branch,
	/// A deprecated major: the current one.
	Deprecated(&'static str),
}

/// Whether `at` is a full commit SHA.
pub fn is_sha(at: &str) -> bool {
	at.len() == 40 && at.bytes().all(|b| b.is_ascii_hexdigit())
}

/// How action `action`'s version reads.
pub fn version(action: &Action) -> Version {
	if let Some(major) = deprecated(action) {
		return Version::Deprecated(major);
	}
	let at = action.at.as_str();
	let tagged = at
		.strip_prefix('v')
		.unwrap_or(at)
		.starts_with(|c: char| c.is_ascii_digit());
	if action.local || action.docker || at.is_empty() || tagged || is_sha(at) {
		Version::Current
	} else {
		Version::Branch
	}
}

/// The newest major version among an action's tags (`v4.2.2` → `v4`),
/// pre-releases aside.
pub fn newest_major(tags: &[(String, String)]) -> Option<String> {
	tags.iter().find_map(|(tag, _)| {
		let v = tag.strip_prefix('v')?;
		let major = v.split('.').next()?;
		let release =
			!v.contains('-') && major.bytes().all(|b| b.is_ascii_digit()) && !major.is_empty();
		release.then(|| format!("v{major}"))
	})
}

/// What `uses:` reads with `at` as the ref.
pub fn uses_text(action: &Action, at: &str) -> String {
	match &action.path {
		Some(path) => format!("{}/{path}@{at}", action.repo),
		None => format!("{}@{at}", action.repo),
	}
}

/// The splices that point `action` at `at`, with `comment` (`v4.2.2`)
/// after it on the same line; a version comment already there goes when
/// there is no new one.
pub fn retarget(
	tree: &Tree,
	text: &str,
	action: &Action,
	at: &str,
	comment: Option<&str>,
) -> Vec<Splice> {
	let node = tree.node(action.node);
	let mut out = vec![Splice { range: node.span.clone(), text: uses_text(action, at) }];
	let old = node.comments.after.as_ref().or_else(|| {
		// The trailing comment may sit on the step's `uses` entry.
		node
			.parent
			.and_then(|p| tree.node(p).comments.after.as_ref())
			.filter(|c| c.span.start >= node.span.end)
	});
	let line_end = text[node.span.end..]
		.find('\n')
		.map_or(text.len(), |i| node.span.end + i);
	match (old, comment) {
		(Some(c), Some(new)) if c.span.start <= line_end => {
			out.push(Splice { range: c.span.clone(), text: format!("# {new}") });
		},
		(Some(c), None) if c.span.start <= line_end && looks_like_version(&c.text) => {
			let mut start = c.span.start;
			while start > node.span.end && text.as_bytes()[start - 1] == b' ' {
				start -= 1;
			}
			out.push(Splice { range: start..c.span.end, text: String::new() });
		},
		(_, Some(new)) => {
			out.push(Splice { range: node.span.end..node.span.end, text: format!(" # {new}") });
		},
		_ => {},
	}
	out.sort_by_key(|s| s.range.start);
	out
}

/// Whether a comment reads as a version (`v4.2.2`).
fn looks_like_version(comment: &str) -> bool {
	let t = comment.trim();
	t.strip_prefix('v')
		.unwrap_or(t)
		.starts_with(|c: char| c.is_ascii_digit())
}

/// The latest run's jobs that ran `job` (one per matrix leg).
pub fn job_runs<'a>(runs: &'a Runs, job: &Job) -> Vec<&'a JobRun> {
	runs
		.jobs
		.iter()
		.filter(|r| match &r.job {
			Some(id) => *id == job.id,
			None => runs_job(&r.name, job),
		})
		.collect()
}

/// Whether a job run named `run` (as GitHub names it) ran `job`: its
/// `name:` (else its id), a matrix leg `name (a, b)`, a reusable workflow's
/// job `name / callee`; a name holding `${{ }}` matches on its text before
/// the first expression.
pub fn runs_job(run: &str, job: &Job) -> bool {
	let name = job.name.as_deref().unwrap_or(&job.id).trim();
	let under = |base: &str| {
		run == base
			|| run
				.strip_prefix(base)
				.is_some_and(|rest| rest.starts_with(" (") || rest.starts_with(" / "))
	};
	match name.find("${{") {
		Some(at) => {
			let fixed = name[..at].trim_end();
			!fixed.is_empty() && run.starts_with(fixed)
		},
		None => under(name),
	}
}

/// How bad a state is, for summing legs (worst wins).
const fn weight(status: Status) -> u8 {
	match status {
		Status::Skipped => 0,
		Status::Success => 1,
		Status::Queued => 2,
		Status::Running => 3,
		Status::Cancelled => 4,
		Status::Failure => 5,
	}
}

/// The state and longest duration of a job's legs.
pub fn summary(legs: &[&JobRun]) -> Option<(Status, Option<u64>)> {
	let status = legs.iter().map(|r| r.status).max_by_key(|s| weight(*s))?;
	Some((status, legs.iter().filter_map(|r| r.seconds).max()))
}

/// The run of `steps[index]` among a job run's `runs`: by name as GitHub
/// shows it, else by position among the job's own steps.
pub fn step_run<'a>(steps: &[Step], index: usize, runs: &'a [StepRun]) -> Option<&'a StepRun> {
	let step = steps.get(index)?;
	let names = step_names(step);
	if let Some(r) = runs
		.iter()
		.find(|r| names.iter().any(|n| *n == r.name.trim()))
	{
		return Some(r);
	}
	let own: Vec<&StepRun> = runs
		.iter()
		.filter(|r| {
			r.name != "Set up job" && r.name != "Complete job" && !r.name.starts_with("Post ")
		})
		.collect();
	(own.len() == steps.len()).then(|| own[index])
}

/// The names GitHub gives `step`'s run.
fn step_names(step: &Step) -> Vec<String> {
	let mut names = Vec::new();
	if let Some(n) = &step.name {
		names.push(n.trim().to_owned());
	}
	if let Some(a) = &step.uses {
		names.push(format!("Run {}", a.text));
	}
	if let Some(r) = &step.run {
		names.push(format!("Run {}", first_line(r)));
	}
	names
}

/// A script's first line.
pub fn first_line(script: &str) -> &str {
	script
		.lines()
		.find(|l| !l.trim().is_empty())
		.unwrap_or_default()
		.trim()
}

/// `line` cut into plain text and `${{ … }}` expressions (true), in order.
pub fn expressions(line: &str) -> Vec<(bool, &str)> {
	let mut out = Vec::new();
	let mut rest = line;
	while let Some(start) = rest.find("${{") {
		if start > 0 {
			out.push((false, &rest[..start]));
		}
		let end = rest[start..]
			.find("}}")
			.map_or(rest.len(), |e| start + e + 2);
		out.push((true, &rest[start..end]));
		rest = &rest[end..];
	}
	if !rest.is_empty() {
		out.push((false, rest));
	}
	out
}

/// A duration as a card shows it: `41s`, `1m 02s`, `4m 12s`, `1h 03m`.
pub fn duration(seconds: u64) -> String {
	match seconds {
		0..60 => format!("{seconds}s"),
		60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
		_ => format!("{}h {:02}m", seconds / 3600, seconds % 3600 / 60),
	}
}

/// The runner line of a job's card: a matrix axis it runs on, short
/// (`macos · windows · ubuntu`), else its labels.
pub fn runs_on(job: &Job) -> String {
	if let Some(axis) = job
		.runs_on
		.iter()
		.find_map(|l| {
			l.trim()
				.strip_prefix("${{")
				.and_then(|l| l.strip_suffix("}}"))
		})
		.and_then(|e| e.trim().strip_prefix("matrix."))
		&& let Some((_, values)) = job
			.matrix
			.as_ref()
			.and_then(|m| m.axes.iter().find(|(k, _)| k == axis))
	{
		let mut short: Vec<&str> = values
			.iter()
			.map(|v| v.split('-').next().unwrap_or(v))
			.collect();
		short.dedup();
		return short.join(" · ");
	}
	job.runs_on.join(", ")
}

/// A card's place in the graph (px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
	/// Left edge.
	pub x: f32,
	/// Top edge.
	pub y: f32,
}

/// The graph's geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
	/// A card's width.
	pub card_w:  f32,
	/// A card's height.
	pub card_h:  f32,
	/// The gap between columns.
	pub col_gap: f32,
	/// The gap between cards of a column.
	pub row_gap: f32,
}

/// Where each job's card goes (by job index; jobs in no column stay
/// `None`) and the graph's size: columns side by side, each centred on
/// the tallest.
pub fn layout(jobs: usize, columns: &[Vec<usize>], grid: Grid) -> (Vec<Option<Place>>, f32, f32) {
	let tallest = columns.iter().map(Vec::len).max().unwrap_or(0) as f32;
	let height = (tallest * grid.card_h + (tallest - 1.0).max(0.0) * grid.row_gap).max(0.0);
	let mut places = vec![None; jobs];
	for (c, column) in columns.iter().enumerate() {
		let n = column.len() as f32;
		let own = n * grid.card_h + (n - 1.0).max(0.0) * grid.row_gap;
		let top = (height - own) / 2.0;
		for (r, &job) in column.iter().enumerate() {
			if let Some(slot) = places.get_mut(job) {
				*slot = Some(Place {
					x: c as f32 * (grid.card_w + grid.col_gap),
					y: top + r as f32 * (grid.card_h + grid.row_gap),
				});
			}
		}
	}
	let cols = columns.len() as f32;
	let width = (cols * grid.card_w + (cols - 1.0).max(0.0) * grid.col_gap).max(0.0);
	(places, width, height)
}

/// The connectors: an SVG path from each needed job's card to the card
/// needing it (right edge to left edge, an S between columns).
pub fn edges(workflow: &Workflow, places: &[Option<Place>], grid: Grid) -> Vec<String> {
	let mut out = Vec::new();
	for (j, job) in workflow.jobs.iter().enumerate() {
		let Some(to) = places.get(j).copied().flatten() else {
			continue;
		};
		for need in &job.needs {
			let Some(from) = workflow
				.jobs
				.iter()
				.position(|x| x.id == *need)
				.and_then(|i| places.get(i).copied().flatten())
			else {
				continue;
			};
			let (x1, y1) = (from.x + grid.card_w, from.y + grid.card_h / 2.0);
			let (x2, y2) = (to.x, to.y + grid.card_h / 2.0);
			if (y1 - y2).abs() < 0.5 {
				out.push(format!("M{x1} {y1}H{x2}"));
			} else {
				let mid = f32::midpoint(x1, x2);
				out.push(format!("M{x1} {y1}C{mid} {y1} {mid} {y2} {x2} {y2}"));
			}
		}
	}
	out
}

/// The 1-based line of byte `offset` in `text`.
pub fn line_of(text: &str, offset: usize) -> usize {
	// Pieces between line breaks: one more than the breaks.
	text.as_bytes()[..offset.min(text.len())]
		.split(|&b| b == b'\n')
		.count()
}

/// Branch filters as one editable line (`main, release/*`).
pub fn branches_text(branches: &[String]) -> String {
	branches.join(", ")
}

/// A branch filter line read back.
pub fn parse_branches(text: &str) -> Vec<String> {
	text
		.split(',')
		.map(str::trim)
		.filter(|b| !b.is_empty())
		.map(str::to_owned)
		.collect()
}

/// `items` as a YAML flow list, quoting what plain scalars can't hold.
pub fn flow_list(items: &[String]) -> String {
	let quoted: Vec<String> = items
		.iter()
		.map(|i| {
			let plain = !i.is_empty()
				&& !i.starts_with(['*', '&', '!', '|', '>', '\'', '"', '%', '@', '`', '-', '?', '#'])
				&& !i.contains([',', '[', ']', '{', '}', ':', '#'])
				&& i.trim() == i;
			if plain {
				i.clone()
			} else {
				format!("\"{}\"", i.replace('\\', "\\\\").replace('"', "\\\""))
			}
		})
		.collect();
	format!("[{}]", quoted.join(", "))
}

/// Applies `op` to `text` and parses the result again (YAML).
fn step(tree: &Tree, text: &str, op: &Op<'_>) -> Result<(String, Tree), EditError> {
	let new = aiden_data::apply(text, &aiden_data::edit(tree, text, op)?);
	let tree = aiden_data::parse(Format::Yaml, &new);
	if tree.errors.is_empty() {
		Ok((new, tree))
	} else {
		Err(EditError::Broken)
	}
}

/// The splices that make `trigger` filter `branches` (none: no filter).
///
/// # Errors
///
/// [`EditError::Unsupported`] for a trigger written as a bare event name
/// (no map to hold filters), and what the edit refuses.
pub fn set_branches(
	tree: &Tree,
	text: &str,
	trigger: &Trigger,
	branches: &[String],
) -> Result<Vec<Splice>, EditError> {
	let node = tree.get(trigger.node).ok_or(EditError::Missing)?;
	if node.key.is_none() {
		return Err(EditError::Unsupported("the event has no filters to set"));
	}
	let list = flow_list(branches);
	let (text2, tree2, at) = match &node.value {
		Value::Map => (text.to_owned(), tree.clone(), trigger.node),
		Value::Null => {
			let (t, tr) = step(tree, text, &Op::Set { node: trigger.node, value: New::Map })?;
			let path = tree.path(trigger.node);
			let at = tr.find(&path).ok_or(EditError::Missing)?;
			(t, tr, at)
		},
		_ => return Err(EditError::Unsupported("the event has no filters to set")),
	};
	let existing = tree2.child(at, "branches");
	let new = match (existing, branches.is_empty()) {
		(Some(b), true) => step(&tree2, &text2, &Op::Remove { node: b })?.0,
		(Some(b), false) => step(&tree2, &text2, &Op::Set { node: b, value: New::Literal(&list) })?.0,
		(None, true) => text2,
		(None, false) => {
			step(&tree2, &text2, &Op::Insert {
				parent: at,
				index:  0,
				key:    Some("branches"),
				value:  New::Literal(&list),
			})?
			.0
		},
	};
	Ok(if new == text {
		Vec::new()
	} else {
		vec![splice(text, &new)]
	})
}

/// The `on` node.
fn on_node(tree: &Tree) -> Option<NodeId> {
	tree
		.child(NodeId::ROOT, "on")
		.or_else(|| tree.child(NodeId::ROOT, "true"))
}

/// The splices that add trigger `event` (`push`, `workflow_dispatch`).
///
/// # Errors
///
/// [`EditError::Missing`] without an `on`, and what the edit refuses.
pub fn add_trigger(tree: &Tree, text: &str, event: &str) -> Result<Vec<Splice>, EditError> {
	let on = on_node(tree).ok_or(EditError::Missing)?;
	let node = tree.node(on);
	match &node.value {
		Value::Map => {
			let index = node.children.len();
			aiden_data::edit(tree, text, &Op::Insert {
				parent: on,
				index,
				key: Some(event),
				value: New::Null,
			})
		},
		Value::List => {
			let index = node.children.len();
			aiden_data::edit(tree, text, &Op::Insert {
				parent: on,
				index,
				key: None,
				value: New::Str(event),
			})
		},
		Value::Str(old) => {
			let list = flow_list(&[old.clone(), event.to_owned()]);
			aiden_data::edit(tree, text, &Op::Set { node: on, value: New::Literal(&list) })
		},
		_ => Err(EditError::Missing),
	}
}

/// The splices that set a schedule trigger's cron expression.
///
/// # Errors
///
/// [`EditError::Missing`] when the trigger has no `cron`.
pub fn set_cron(
	tree: &Tree,
	text: &str,
	trigger: &Trigger,
	cron: &str,
) -> Result<Vec<Splice>, EditError> {
	let node = tree.child(trigger.node, "cron").ok_or(EditError::Missing)?;
	aiden_data::edit(tree, text, &Op::Set { node, value: New::Str(cron) })
}

/// The splices that append a step to `job`: `uses: <action>` or
/// `run: <script>`.
///
/// # Errors
///
/// What the edit refuses.
pub fn add_step(
	tree: &Tree,
	text: &str,
	job: &Job,
	key: &str,
	value: &str,
) -> Result<Vec<Splice>, EditError> {
	let item = serde_json::json!({ key: value });
	if let Some(steps) = tree.child(job.node, "steps") {
		let index = tree.node(steps).children.len();
		return aiden_data::edit(tree, text, &Op::Insert {
			parent: steps,
			index,
			key: None,
			value: New::Json(&item),
		});
	}
	let list = serde_json::Value::Array(vec![item]);
	let index = tree.node(job.node).children.len();
	aiden_data::edit(tree, text, &Op::Insert {
		parent: job.node,
		index,
		key: Some("steps"),
		value: New::Json(&list),
	})
}

/// The splices that add job `id` running on `ubuntu-latest` with a
/// checkout step.
///
/// # Errors
///
/// [`EditError::Missing`] without `jobs`, and what the edit refuses.
pub fn add_job(tree: &Tree, text: &str, id: &str) -> Result<Vec<Splice>, EditError> {
	let jobs = tree.child(NodeId::ROOT, "jobs").ok_or(EditError::Missing)?;
	let index = tree.node(jobs).children.len();
	let job = serde_json::json!({
		"runs-on": "ubuntu-latest",
		"steps": [{ "uses": "actions/checkout@v4" }],
	});
	aiden_data::edit(tree, text, &Op::Insert {
		parent: jobs,
		index,
		key: Some(id),
		value: New::Json(&job),
	})
}

#[cfg(test)]
mod tests {
	use aiden_data::workflow::Matrix;

	use super::*;

	#[test]
	fn run_workflow_builds_a_gh_command() {
		assert_eq!(gh_command("ci.yml", "main", &[]), "gh workflow run ci.yml --ref main");
		let inputs = [
			("level".into(), "debug".into()),
			("note".into(), "it's ok".into()),
			("empty".into(), String::new()),
		];
		assert_eq!(
			gh_command("ci.yml", "release/1.0", &inputs),
			"gh workflow run ci.yml --ref release/1.0 -f level=debug -f 'note=it'\\''s ok'"
		);
		assert_eq!(repo_root(Path::new("/r/.github/workflows/ci.yml")), Some(PathBuf::from("/r")));
		assert_eq!(repo_root(Path::new("/r/workflows/ci.yml")), None);
	}

	fn action(text: &str, node: NodeId) -> Action {
		let (head, at) = text.split_once('@').unwrap();
		let mut parts = head.splitn(3, '/');
		let repo = format!("{}/{}", parts.next().unwrap(), parts.next().unwrap());
		Action {
			text: text.into(),
			repo,
			path: parts.next().map(str::to_owned),
			at: at.into(),
			local: false,
			docker: false,
			node,
		}
	}

	#[test]
	fn versions_read_as_branch_or_current() {
		let n = NodeId::ROOT;
		assert_eq!(version(&action("dtolnay/rust-toolchain@master", n)), Version::Branch);
		assert_eq!(version(&action("Swatinem/rust-cache@v2", n)), Version::Current);
		assert_eq!(
			version(&action("actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683", n)),
			Version::Current
		);
		assert_eq!(
			uses_text(&action("github/codeql-action/init@v3", n), "v4"),
			"github/codeql-action/init@v4"
		);
		let tags = [
			("v5.0.0-beta.1".into(), "a".into()),
			("v4.2.2".into(), "b".into()),
			("v4".into(), "b".into()),
		];
		assert_eq!(newest_major(&tags).as_deref(), Some("v4"));
		assert_eq!(newest_major(&[]), None);
	}

	#[test]
	fn update_and_pin_rewrite_the_ref_and_its_comment() {
		let text = "steps:\n  - uses: actions/checkout@v3\n  - uses: actions/cache@abc # v1.0.0\n";
		let tree = aiden_data::parse(Format::Yaml, text);
		let node = |i: usize| {
			let steps = tree.child(NodeId::ROOT, "steps").unwrap();
			tree.child(tree.node(steps).children[i], "uses").unwrap()
		};
		let sha = "11bd71901bbe5b1630ceea73d27597364c9af683";
		let pinned =
			retarget(&tree, text, &action("actions/checkout@v3", node(0)), sha, Some("v4.2.2"));
		assert_eq!(
			aiden_data::apply(text, &pinned),
			format!(
				"steps:\n  - uses: actions/checkout@{sha} # v4.2.2\n  - uses: actions/cache@abc # \
				 v1.0.0\n"
			)
		);
		let updated = retarget(&tree, text, &action("actions/cache@abc", node(1)), "v4", None);
		assert_eq!(
			aiden_data::apply(text, &updated),
			"steps:\n  - uses: actions/checkout@v3\n  - uses: actions/cache@v4\n"
		);
		let repinned =
			retarget(&tree, text, &action("actions/cache@abc", node(1)), "def", Some("v4.1.0"));
		assert_eq!(
			aiden_data::apply(text, &repinned),
			"steps:\n  - uses: actions/checkout@v3\n  - uses: actions/cache@def # v4.1.0\n"
		);
	}

	fn job(id: &str, name: Option<&str>) -> Job {
		Job {
			id:          id.into(),
			name:        name.map(str::to_owned),
			needs:       Vec::new(),
			runs_on:     vec!["${{ matrix.os }}".into()],
			matrix:      Some(Matrix {
				axes:    vec![("os".into(), vec![
					"macos-14".into(),
					"windows-latest".into(),
					"ubuntu-24.04".into(),
				])],
				keys:    vec!["os".into()],
				legs:    3,
				dynamic: false,
			}),
			condition:   None,
			environment: None,
			uses:        None,
			steps:       Vec::new(),
			node:        NodeId::ROOT,
		}
	}

	fn job_run(name: &str, job: Option<&str>, status: Status, seconds: u64) -> JobRun {
		JobRun {
			name: name.into(),
			job: job.map(str::to_owned),
			status,
			seconds: Some(seconds),
			steps: Vec::new(),
			log: None,
			url: String::new(),
		}
	}

	#[test]
	fn legs_sum_to_the_worst_state_and_longest_time() {
		let runs = Runs {
			repo:      None,
			runs:      Vec::new(),
			jobs:      vec![
				job_run("build (macos-14)", None, Status::Failure, 252),
				job_run("build (ubuntu-24.04)", None, Status::Success, 200),
				job_run("lint", Some("lint"), Status::Success, 62),
				job_run("builder", None, Status::Success, 9),
			],
			signed_in: false,
		};
		let legs = job_runs(&runs, &job("build", None));
		assert_eq!(legs.len(), 2);
		assert_eq!(summary(&legs), Some((Status::Failure, Some(252))));
		assert_eq!(runs_on(&job("build", None)), "macos · windows · ubuntu");
		assert_eq!(duration(62), "1m 02s");
		assert_eq!(duration(252), "4m 12s");
		assert_eq!(duration(41), "41s");
	}

	#[test]
	fn job_runs_match_github_names_without_ids() {
		let named = |id: &str, name: Option<&str>| job(id, name);
		// No `name:`: the id; matrix legs list their values.
		assert!(runs_job("lint", &named("lint", None)));
		assert!(runs_job("test (macos-14, stable)", &named("test", None)));
		assert!(!runs_job("tests", &named("test", None)));
		assert!(!runs_job("test-e2e (macos-14)", &named("test", None)));
		// A `name:` replaces the id.
		assert!(runs_job("Build release (ubuntu-latest)", &named("build", Some("Build release"))));
		assert!(!runs_job("build (ubuntu-latest)", &named("build", Some("Build release"))));
		// Reusable workflows: `caller / callee`.
		assert!(runs_job("deploy / publish", &named("deploy", None)));
		// Expressions in the name: the text before them.
		assert!(runs_job("Test on macos-14", &named("test", Some("Test on ${{ matrix.os }}"))));
		let runs = Runs {
			repo:      None,
			runs:      Vec::new(),
			jobs:      vec![
				job_run("test (ubuntu-latest, stable)", None, Status::Success, 90),
				job_run("test (macos-14, stable)", None, Status::Failure, 241),
				job_run("deploy / publish", None, Status::Success, 30),
			],
			signed_in: true,
		};
		assert_eq!(job_runs(&runs, &named("test", None)).len(), 2);
		assert_eq!(job_runs(&runs, &named("deploy", None)).len(), 1);
	}

	#[test]
	fn step_runs_match_by_name_then_position() {
		let step = |uses: Option<&str>, run: Option<&str>, name: Option<&str>| Step {
			name:      name.map(str::to_owned),
			id:        None,
			uses:      uses.map(|u| action(u, NodeId::ROOT)),
			run:       run.map(str::to_owned),
			shell:     None,
			condition: None,
			node:      NodeId::ROOT,
		};
		let steps = [
			step(Some("actions/checkout@v4"), None, None),
			step(None, Some("\njust ci\n"), Some("Test")),
		];
		let sr = |n: u32, name: &str| StepRun {
			number:  n,
			name:    name.into(),
			status:  Status::Success,
			seconds: None,
		};
		let runs = [
			sr(1, "Set up job"),
			sr(2, "Run actions/checkout@v4"),
			sr(3, "Test"),
			sr(4, "Complete job"),
		];
		assert_eq!(step_run(&steps, 0, &runs).map(|r| r.number), Some(2));
		assert_eq!(step_run(&steps, 1, &runs).map(|r| r.number), Some(3));
		let renamed = [sr(1, "Set up job"), sr(2, "Checkout"), sr(3, "Tests"), sr(4, "Complete job")];
		assert_eq!(step_run(&steps, 1, &renamed).map(|r| r.number), Some(3));
	}

	#[test]
	fn the_graph_centres_columns_and_draws_connectors() {
		let grid = Grid { card_w: 130.0, card_h: 56.0, col_gap: 40.0, row_gap: 10.0 };
		let columns = vec![vec![0, 1], vec![2], vec![3]];
		let (places, w, h) = layout(4, &columns, grid);
		assert_eq!((w, h), (470.0, 122.0));
		assert_eq!(places[2], Some(Place { x: 170.0, y: 33.0 }));
		let mut wf = Workflow::default();
		for (id, needs) in [
			("lint", vec![]),
			("test", vec![]),
			("build", vec!["lint", "test"]),
			("release", vec!["build"]),
		] {
			let mut j = job(id, None);
			j.needs = needs.into_iter().map(str::to_owned).collect();
			wf.jobs.push(j);
		}
		let paths = edges(&wf, &places, grid);
		assert_eq!(paths.len(), 3);
		assert_eq!(paths[0], "M130 28C150 28 150 61 170 61");
		assert_eq!(paths[2], "M300 61H340");
	}

	#[test]
	fn expressions_split_out() {
		assert_eq!(expressions("just ci ${{ matrix.toolchain }} --x"), [
			(false, "just ci "),
			(true, "${{ matrix.toolchain }}"),
			(false, " --x")
		]);
		assert_eq!(first_line("\n  cargo build\n  cargo test\n"), "cargo build");
		assert_eq!(parse_branches(" main, release/* ,"), ["main", "release/*"]);
		assert_eq!(flow_list(&["main".into(), "*-rc".into()]), "[main, \"*-rc\"]");
	}

	fn trigger(tree: &Tree, event: &str) -> Trigger {
		let on = tree.child(NodeId::ROOT, "on").unwrap();
		Trigger {
			event:    event.into(),
			branches: Vec::new(),
			tags:     Vec::new(),
			paths:    Vec::new(),
			cron:     None,
			inputs:   Vec::new(),
			node:     tree.child(on, event).unwrap(),
		}
	}

	#[test]
	fn branch_filters_edit_in_place() {
		let text = "on:\n  push:\n    branches: [main]\n  pull_request:\njobs: {}\n";
		let tree = aiden_data::parse(Format::Yaml, text);
		let s =
			set_branches(&tree, text, &trigger(&tree, "push"), &["main".into(), "release/*".into()])
				.unwrap();
		assert_eq!(
			aiden_data::apply(text, &s),
			"on:\n  push:\n    branches: [main, release/*]\n  pull_request:\njobs: {}\n"
		);
		let s = set_branches(&tree, text, &trigger(&tree, "push"), &[]).unwrap();
		let out = aiden_data::apply(text, &s);
		assert!(!out.contains("branches"), "{out}");
		let s = set_branches(&tree, text, &trigger(&tree, "pull_request"), &["main".into()]).unwrap();
		let out = aiden_data::apply(text, &s);
		let back = aiden_data::parse(Format::Yaml, &out);
		assert!(back.errors.is_empty(), "{out}");
		let pr = back
			.child(back.child(NodeId::ROOT, "on").unwrap(), "pull_request")
			.unwrap();
		assert!(back.child(pr, "branches").is_some(), "{out}");
	}

	#[test]
	fn steps_and_jobs_are_added() {
		let text = "on: push\njobs:\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: \
		            actions/checkout@v4\n";
		let tree = aiden_data::parse(Format::Yaml, text);
		let lint = tree
			.child(tree.child(NodeId::ROOT, "jobs").unwrap(), "lint")
			.unwrap();
		let mut j = job("lint", None);
		j.node = lint;
		let s = add_step(&tree, text, &j, "run", "cargo clippy").unwrap();
		assert_eq!(
			aiden_data::apply(text, &s),
			"on: push\njobs:\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: \
			 actions/checkout@v4\n      - run: cargo clippy\n"
		);
		let s = add_job(&tree, text, "docs").unwrap();
		let out = aiden_data::apply(text, &s);
		let back = aiden_data::parse(Format::Yaml, &out);
		assert!(back.errors.is_empty(), "{out}");
		let docs = back
			.child(back.child(NodeId::ROOT, "jobs").unwrap(), "docs")
			.unwrap();
		assert_eq!(
			back.to_json(docs),
			serde_json::json!({"runs-on": "ubuntu-latest", "steps": [{"uses": "actions/checkout@v4"}]})
		);
		let s = add_trigger(&tree, text, "workflow_dispatch").unwrap();
		assert_eq!(
			aiden_data::apply(text, &s).lines().next(),
			Some("on: [push, workflow_dispatch]")
		);
	}
}
