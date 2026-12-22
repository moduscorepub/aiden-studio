use std::fmt::Write as _;

use super::*;

/// A timestamp from RFC 3339 text.
fn at(text: &str) -> jiff::Timestamp {
	text.parse().unwrap()
}

/// `GET /repos/o/r/actions/workflows/ci.yml/runs?per_page=10`, trimmed to
/// the fields read (plus a few ignored ones).
const RUNS_JSON: &str = r#"{
  "total_count": 412,
  "workflow_runs": [
    {
      "id": 9001, "name": "CI", "run_number": 412, "run_attempt": 1,
      "status": "in_progress", "conclusion": null,
      "head_branch": "main", "event": "push",
      "created_at": "2026-12-01T10:00:00Z", "updated_at": "2026-12-01T10:01:00Z",
      "run_started_at": "2026-12-01T10:00:05Z",
      "html_url": "https://github.com/o/r/actions/runs/9001",
      "head_commit": { "id": "abc", "message": "fix" }
    },
    {
      "id": 9000, "run_number": 411, "status": "completed", "conclusion": "failure",
      "head_branch": "feature/x", "event": "pull_request",
      "created_at": "2026-11-30T09:00:00Z", "updated_at": "2026-11-30T09:04:10Z",
      "run_started_at": "2026-11-30T09:00:10Z",
      "html_url": "https://github.com/o/r/actions/runs/9000"
    },
    {
      "id": 8999, "run_number": 410, "status": "queued", "conclusion": null,
      "head_branch": null, "event": "schedule",
      "created_at": "2026-11-29T00:00:00Z", "updated_at": "2026-11-29T00:00:00Z",
      "html_url": "https://github.com/o/r/actions/runs/8999"
    }
  ]
}"#;

/// `GET /repos/o/r/actions/runs/9000/jobs`: a passing leg and a failed one.
const JOBS_JSON: &str = r#"{
  "total_count": 2,
  "jobs": [
    {
      "id": 501, "run_id": 9000, "name": "build (ubuntu-latest)",
      "status": "completed", "conclusion": "success",
      "started_at": "2026-11-30T09:00:20Z", "completed_at": "2026-11-30T09:02:20Z",
      "html_url": "https://github.com/o/r/actions/runs/9000/job/501",
      "steps": [
        { "name": "Set up job", "status": "completed", "conclusion": "success", "number": 1,
          "started_at": "2026-11-30T09:00:20Z", "completed_at": "2026-11-30T09:00:22Z" },
        { "name": "Run cargo test", "status": "completed", "conclusion": "success", "number": 2,
          "started_at": "2026-11-30T09:00:22Z", "completed_at": "2026-11-30T09:02:19Z" }
      ]
    },
    {
      "id": 502, "run_id": 9000, "name": "build (macos-14)",
      "status": "completed", "conclusion": "failure",
      "started_at": "2026-11-30T09:00:25Z", "completed_at": "2026-11-30T09:04:05Z",
      "html_url": "https://github.com/o/r/actions/runs/9000/job/502",
      "steps": [
        { "name": "Set up job", "status": "completed", "conclusion": "success", "number": 1,
          "started_at": "2026-11-30T09:00:25Z", "completed_at": "2026-11-30T09:00:27Z" },
        { "name": "Run cargo test", "status": "completed", "conclusion": "failure", "number": 2,
          "started_at": "2026-11-30T09:00:27Z", "completed_at": "2026-11-30T09:04:00Z" },
        { "name": "Upload", "status": "completed", "conclusion": "skipped", "number": 3,
          "started_at": null, "completed_at": null },
        { "name": "Post Run actions/checkout@v4", "status": "queued", "conclusion": null, "number": 4 }
      ]
    }
  ]
}"#;

#[test]
fn runs_page_reads_status_branch_and_durations() {
	let now = at("2026-12-01T10:02:05Z");
	let runs = parse_runs(RUNS_JSON.as_bytes(), now).unwrap();
	assert_eq!(runs.len(), 3);
	assert_eq!(runs[0], Run {
		id:      9001,
		number:  412,
		status:  Status::Running,
		branch:  "main".into(),
		event:   "push".into(),
		started: Some(at("2026-12-01T10:00:05Z")),
		// Running: counted to now.
		seconds: Some(120),
		url:     "https://github.com/o/r/actions/runs/9001".into(),
	});
	assert_eq!(runs[1].status, Status::Failure);
	assert_eq!(runs[1].branch, "feature/x");
	assert_eq!(runs[1].seconds, Some(240));
	assert_eq!(runs[2].status, Status::Queued);
	assert_eq!(runs[2].branch, "");
	// Never started: the creation time stands in, no duration yet.
	assert_eq!(runs[2].started, Some(at("2026-11-29T00:00:00Z")));
	assert_eq!(runs[2].seconds, None);
}

#[test]
fn jobs_page_reads_jobs_steps_and_ids() {
	let jobs = parse_jobs(JOBS_JSON.as_bytes(), at("2026-12-01T00:00:00Z")).unwrap();
	assert_eq!(jobs.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [501, 502]);
	let (_, failed) = &jobs[1];
	assert_eq!(failed.name, "build (macos-14)");
	assert_eq!(failed.status, Status::Failure);
	assert_eq!(failed.seconds, Some(220));
	assert_eq!(failed.url, "https://github.com/o/r/actions/runs/9000/job/502");
	assert_eq!(failed.log, None);
	let steps: Vec<_> = failed
		.steps
		.iter()
		.map(|s| (s.number, s.name.as_str(), s.status, s.seconds))
		.collect();
	assert_eq!(steps, [
		(1, "Set up job", Status::Success, Some(2)),
		(2, "Run cargo test", Status::Failure, Some(213)),
		(3, "Upload", Status::Skipped, None),
		(4, "Post Run actions/checkout@v4", Status::Queued, None),
	]);
	assert_eq!(jobs[0].1.status, Status::Success);
}

#[test]
fn unexpected_answers_are_errors() {
	let now = at("2026-12-01T00:00:00Z");
	assert!(parse_runs(br#"{"message":"Not Found"}"#, now).is_err());
	assert!(parse_jobs(b"<html>", now).is_err());
}

#[test]
fn statuses_and_conclusions_map_to_states() {
	let cases = [
		(Some("queued"), None, Status::Queued),
		(Some("waiting"), None, Status::Queued),
		(Some("pending"), None, Status::Queued),
		(Some("requested"), None, Status::Queued),
		(None, None, Status::Queued),
		(Some("in_progress"), None, Status::Running),
		(Some("completed"), Some("success"), Status::Success),
		(Some("completed"), Some("neutral"), Status::Success),
		(Some("completed"), Some("failure"), Status::Failure),
		(Some("completed"), Some("timed_out"), Status::Failure),
		(Some("completed"), Some("startup_failure"), Status::Failure),
		(Some("completed"), None, Status::Failure),
		(Some("completed"), Some("cancelled"), Status::Cancelled),
		(Some("completed"), Some("skipped"), Status::Skipped),
		(Some("completed"), Some("stale"), Status::Skipped),
		(Some("completed"), Some("action_required"), Status::Queued),
	];
	for (state, conclusion, expected) in cases {
		assert_eq!(super::state(state, conclusion), expected, "{state:?} {conclusion:?}");
	}
}

#[test]
fn log_excerpt_ends_at_the_failure_without_stamps_or_colors() {
	let mut log = String::from("\u{feff}2026-11-30T09:00:27.1000000Z ##[group]Run cargo test\n");
	log.push_str("2026-11-30T09:00:27.1000000Z \u{1b}[36;1mcargo test\u{1b}[0m\n");
	log.push_str("2026-11-30T09:00:27.2000000Z ##[endgroup]\n");
	for i in 0..30 {
		let _ = writeln!(log, "2026-11-30T09:01:{:02}.0000000Z test t{i} ... ok", i % 60);
	}
	log.push_str("2026-11-30T09:03:59.0000000Z \u{1b}[31mtest parse ... FAILED\u{1b}[0m\n");
	log.push_str("2026-11-30T09:03:59.5000000Z ##[debug]noise\n");
	log.push_str("2026-11-30T09:04:00.0000000Z ##[error]Process completed with exit code 101.\n");
	log.push_str("2026-11-30T09:04:01.0000000Z Post job cleanup.\n");
	let excerpt = log_excerpt(&log).unwrap();
	let lines: Vec<&str> = excerpt.lines().collect();
	assert_eq!(lines.len(), LOG_LINES);
	assert_eq!(lines[LOG_LINES - 1], "Error: Process completed with exit code 101.");
	assert_eq!(lines[LOG_LINES - 2], "test parse ... FAILED");
	assert_eq!(lines[0], "test t12 ... ok");
	assert!(!excerpt.contains("Post job cleanup"));
	assert!(!excerpt.contains('\u{1b}'));
}

#[test]
fn short_logs_keep_everything_up_to_the_first_error() {
	let log = "2026-11-30T09:00:00Z ##[group]Run make\n\n2026-11-30T09:00:01Z make: *** [all] \
	           Error 2\n2026-11-30T09:00:02Z ##[error]boom\n2026-11-30T09:00:03Z after\n";
	assert_eq!(log_excerpt(log).unwrap(), "Run make\n\nmake: *** [all] Error 2\nError: boom");
	assert_eq!(log_excerpt("2026-11-30T09:00:00Z ##[endgroup]\n\n"), None);
}

/// `git ls-remote --tags https://github.com/actions/checkout`, abridged:
/// lightweight tags and annotated ones with their peeled commits.
const LS_REMOTE: &str = "\
aaaa000000000000000000000000000000000001\trefs/tags/v1
bbbb000000000000000000000000000000000002\trefs/tags/v4
cccc000000000000000000000000000000000003\trefs/tags/v4^{}
dddd000000000000000000000000000000000004\trefs/tags/v4.2.2
eeee000000000000000000000000000000000005\trefs/tags/v4.2.2^{}
ffff000000000000000000000000000000000006\trefs/tags/v4.10.0
1111000000000000000000000000000000000007\trefs/tags/v5.0.0-beta.1
2222000000000000000000000000000000000008\trefs/tags/v5.0.0
3333000000000000000000000000000000000009\trefs/tags/nightly
4444000000000000000000000000000000000010\trefs/tags/v2.0
";

#[test]
fn ls_remote_tags_prefer_peeled_commits_newest_first() {
	let tags = parse_tags(LS_REMOTE);
	let names: Vec<&str> = tags.iter().map(|(name, _)| name.as_str()).collect();
	assert_eq!(names, [
		"v5.0.0",
		"v5.0.0-beta.1",
		"v4.10.0",
		"v4.2.2",
		"v4",
		"v2.0",
		"v1",
		"nightly"
	]);
	let sha = |name: &str| tags.iter().find(|(tag, _)| tag == name).unwrap().1.as_str();
	// Annotated: the commit, not the tag object.
	assert_eq!(sha("v4"), "cccc000000000000000000000000000000000003");
	assert_eq!(sha("v4.2.2"), "eeee000000000000000000000000000000000005");
	// Lightweight: the commit it names.
	assert_eq!(sha("v1"), "aaaa000000000000000000000000000000000001");
}

#[test]
fn peeled_lines_win_in_any_order() {
	let out = "c\trefs/tags/v1^{}\nt\trefs/tags/v1\n";
	assert_eq!(parse_tags(out), [("v1".to_owned(), "c".to_owned())]);
}

#[test]
fn malformed_repositories_are_refused_before_git_runs() {
	for repo in ["", "o", "o/", "/r", "o/r/x", "-o/r", "o/r?x", "https://github.com/o/r"] {
		assert!(matches!(tags(repo), Err(ActionsError::Repo(_))), "{repo}");
	}
}

#[test]
fn offline_runs_answer_from_the_cache_only() {
	let dir = std::env::temp_dir().join(format!(
		"git-actions-{}-{}",
		std::process::id(),
		jiff::Timestamp::now().as_nanosecond()
	));
	let fetch = Fetch { cache: &dir, max_age: Duration::from_secs(60), online: false };
	assert!(matches!(
		runs("o", "r", "ci.yml", None, fetch),
		Err(ActionsError::Net(NetError::Offline))
	));
	let cache = |url: &str, body: &str| {
		let path = dir
			.join("github")
			.join(format!("{:016x}", aiden_hash::stable_hash(url.as_bytes())));
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, body).unwrap();
	};
	cache("https://api.github.com/repos/o/r/actions/workflows/ci.yml/runs?per_page=10", RUNS_JSON);
	cache("https://api.github.com/repos/o/r/actions/runs/9001/jobs?per_page=100", JOBS_JSON);
	let runs = runs("o", "r", "ci.yml", None, fetch).unwrap();
	let _ = fs::remove_dir_all(&dir);
	assert_eq!(runs.repo.as_deref(), Some("o/r"));
	assert_eq!(runs.runs.len(), 3);
	assert_eq!(runs.jobs.len(), 2);
	assert!(!runs.signed_in);
}
