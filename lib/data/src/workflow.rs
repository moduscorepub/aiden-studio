//! GitHub Actions workflows (`.github/workflows/*.yml`).
//!
//! The model read from a YAML [`Tree`], matrix expansion, cron schedules
//! and `if` conditions in words, `${{ }}` and actionlint-style checks, and
//! the runs a host fetched for a view ([`Runs`], [`Tags`]).

use std::ops::Range;

use crate::{NodeId, Tree, schema::Severity};

mod cron;
mod expr;
mod lint;
mod read;
#[cfg(test)]
mod tests;

/// A `workflow_dispatch` input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
	/// Its name.
	pub name:        String,
	/// `description`.
	pub description: Option<String>,
	/// `required`.
	pub required:    bool,
	/// `default`, as text.
	pub default:     Option<String>,
	/// `type` (`string`, `choice`, `boolean`, `number`, `environment`).
	pub kind:        String,
	/// `options` of a choice.
	pub options:     Vec<String>,
}

/// An event under `on`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
	/// The event (`push`, `pull_request`, `schedule`, `workflow_dispatch`).
	pub event:    String,
	/// `branches` (with `branches-ignore` entries prefixed `!`).
	pub branches: Vec<String>,
	/// `tags` (with `tags-ignore` entries prefixed `!`).
	pub tags:     Vec<String>,
	/// `paths` (with `paths-ignore` entries prefixed `!`).
	pub paths:    Vec<String>,
	/// A schedule's cron expression (one trigger per `- cron:` entry).
	pub cron:     Option<String>,
	/// `workflow_dispatch` inputs.
	pub inputs:   Vec<Input>,
	/// Its node (the event's member or list item).
	pub node:     NodeId,
}

/// `strategy.matrix`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matrix {
	/// Its axes and their values as text, in file order (`include` and
	/// `exclude` excluded).
	pub axes:    Vec<(String, Vec<String>)>,
	/// Every key a leg can have (axes, then keys only `include` adds).
	pub keys:    Vec<String>,
	/// How many legs it expands to after `exclude` and `include`.
	pub legs:    usize,
	/// The matrix comes from an expression (`${{ fromJSON(…) }}`): legs and
	/// keys are unknown.
	pub dynamic: bool,
}

/// A `uses:` reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
	/// The text as written (`actions/checkout@v4`).
	pub text:   String,
	/// `owner/repo` (empty for local and docker references).
	pub repo:   String,
	/// A path inside the repository (`owner/repo/path@ref`).
	pub path:   Option<String>,
	/// The ref after `@` (`v4`, `main`, a SHA).
	pub at:     String,
	/// `./local/action` or a reusable workflow in this repository.
	pub local:  bool,
	/// `docker://…`.
	pub docker: bool,
	/// The `uses` scalar's node.
	pub node:   NodeId,
}

/// A step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
	/// `name`.
	pub name:      Option<String>,
	/// `id`.
	pub id:        Option<String>,
	/// `uses`.
	pub uses:      Option<Action>,
	/// `run`.
	pub run:       Option<String>,
	/// `shell`.
	pub shell:     Option<String>,
	/// `if`.
	pub condition: Option<String>,
	/// Its node (the list item).
	pub node:      NodeId,
}

/// A job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
	/// Its id (the key under `jobs`).
	pub id:          String,
	/// `name`.
	pub name:        Option<String>,
	/// `needs`.
	pub needs:       Vec<String>,
	/// `runs-on` labels (a group or expression as written).
	pub runs_on:     Vec<String>,
	/// `strategy.matrix`.
	pub matrix:      Option<Matrix>,
	/// `if`.
	pub condition:   Option<String>,
	/// `environment` (its name).
	pub environment: Option<String>,
	/// `uses`: a reusable workflow call.
	pub uses:        Option<Action>,
	/// Its steps.
	pub steps:       Vec<Step>,
	/// Its node (the member under `jobs`).
	pub node:        NodeId,
}

/// A workflow file's model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workflow {
	/// `name`.
	pub name:        Option<String>,
	/// Its triggers, in file order.
	pub triggers:    Vec<Trigger>,
	/// Its jobs, in file order.
	pub jobs:        Vec<Job>,
	/// `permissions` (scope and level; `read-all`/`write-all` as one entry
	/// with an empty scope).
	pub permissions: Vec<(String, String)>,
	/// `secrets.*` names referenced anywhere, sorted.
	pub secrets:     Vec<String>,
	/// `vars.*` names referenced anywhere, sorted.
	pub vars:        Vec<String>,
}

impl Workflow {
	/// Reads the workflow in `tree` (a YAML tree); what is missing or
	/// malformed is left out (lint reports it).
	pub fn read(tree: &Tree) -> Self {
		read::workflow(tree)
	}

	/// The jobs by `needs` depth: each column's job indices, file order
	/// within a column (cycles broken at the first repeated job).
	pub fn columns(&self) -> Vec<Vec<usize>> {
		read::columns(self)
	}

	/// How many job runs one triggering event makes (matrix legs summed;
	/// dynamic matrices count once).
	pub fn runs_per_event(&self) -> usize {
		self
			.jobs
			.iter()
			.map(|job| {
				job.matrix
					.as_ref()
					.map_or(1, |m| if m.dynamic { 1 } else { m.legs })
			})
			.sum()
	}
}

/// A five-field cron expression in words, in UTC (`Mondays 06:00 UTC`,
/// `every 15 minutes`, `daily 03:30 UTC`); `None` when it does not parse.
pub fn cron_words(expr: &str) -> Option<String> {
	cron::words(expr)
}

/// The next `n` times `expr` fires after `after`.
pub fn cron_next(expr: &str, after: jiff::Timestamp, n: usize) -> Vec<jiff::Timestamp> {
	cron::next(expr, after, n)
}

/// A common `if` condition in words (`only on tags`, `only on push`,
/// `only on main`, `when a previous job failed`); `None` when it is not one
/// of the forms it knows.
pub fn if_words(expr: &str) -> Option<String> {
	expr::if_words(expr)
}

/// The oldest supported major of an action whose `at` is older than it
/// (`actions/upload-artifact@v3` → `v4`).
///
/// That is the first major that runs on node20 or newer: a tag that
/// certainly exists (newer majors may too; the tags feed knows the newest).
/// `None` when supported, a branch or SHA, or not a curated action.
pub fn deprecated(action: &Action) -> Option<&'static str> {
	lint::deprecated(action)
}

/// A problem of a workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
	/// The bytes at fault in the text.
	pub span:     Range<usize>,
	/// What is wrong, in a sentence (`matrix.toolchain isn't in build's
	/// matrix`).
	pub message:  String,
	/// How bad.
	pub severity: Severity,
	/// A fix: the replacement for `span`, with its label.
	pub fix:      Option<(String, String)>,
}

/// Every problem of `workflow`, read from `tree` parsed from `text`, in
/// file order.
///
/// The checks: unknown or cyclic `needs` (with the closest job id), duplicate
/// step ids, `${{ }}` that does not parse or names a context that is not there
/// (`matrix.x` outside the matrix keys, `steps.x` not defined earlier,
/// `needs.x` not needed, unknown contexts), third-party actions pinned to a
/// branch, deprecated action versions and `::set-output`/`::save-state`,
/// unknown GitHub-hosted runner labels (with the closest label).
pub fn lint(workflow: &Workflow, tree: &Tree, text: &str) -> Vec<Problem> {
	lint::lint(workflow, tree, text)
}

/// A run's or job's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
	/// Waiting to start.
	Queued,
	/// Running.
	Running,
	/// Succeeded.
	Success,
	/// Failed.
	Failure,
	/// Cancelled.
	Cancelled,
	/// Skipped (an `if` was false).
	Skipped,
}

/// A workflow run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
	/// Its id.
	pub id:      u64,
	/// Its number (`#412`).
	pub number:  u64,
	/// Its state.
	pub status:  Status,
	/// The branch it ran on.
	pub branch:  String,
	/// The event that started it.
	pub event:   String,
	/// When it started.
	pub started: Option<jiff::Timestamp>,
	/// How long it took (or has run).
	pub seconds: Option<u64>,
	/// Its page.
	pub url:     String,
}

/// A step of a job run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepRun {
	/// Its 1-based number.
	pub number:  u32,
	/// Its name as the run shows it.
	pub name:    String,
	/// Its state.
	pub status:  Status,
	/// How long it took.
	pub seconds: Option<u64>,
}

/// A job of the latest run (one per matrix leg).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRun {
	/// Its name as the run shows it (`build (macos-14)`).
	pub name:    String,
	/// The job id it belongs to, when known.
	pub job:     Option<String>,
	/// Its state.
	pub status:  Status,
	/// How long it took.
	pub seconds: Option<u64>,
	/// Its steps.
	pub steps:   Vec<StepRun>,
	/// The excerpt of its failed step's log (the last lines before the
	/// failure), when fetched.
	pub log:     Option<String>,
	/// Its page.
	pub url:     String,
}

/// What a host fetched about a workflow's runs: pushed to the view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runs {
	/// The repository (`owner/repo`); `None`: not a GitHub repository.
	pub repo:      Option<String>,
	/// The latest runs, newest first (at most 10).
	pub runs:      Vec<Run>,
	/// The latest run's jobs.
	pub jobs:      Vec<JobRun>,
	/// The host has a GitHub token (logs need one).
	pub signed_in: bool,
}

/// The tags of an action's repository (newest first), with their commits:
/// what Update and Pin to SHA write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
	/// `owner/repo`.
	pub repo: String,
	/// Tag and commit SHA, newest version first.
	pub tags: Vec<(String, String)>,
}
