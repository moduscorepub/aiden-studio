//! Repository automation over the git block's read engine and shared mutation
//! worker.

use std::{
	path::PathBuf,
	time::{Duration, Instant},
};

use mlua::{AnyUserData, Lua, Table, UserData, UserDataMethods, Value};
use serde_json::{Value as Json, json};
use aiden_git::{
	GitConfig, Repo,
	model::{Scope, Snapshot, Working, WorkingFile},
	ops::Op,
	read,
	repos::{Opening, Place},
};

use super::{Shared, app_id, borrow, lua_id, resolve_spec};
use crate::{plugins::pending, session::hosts, view::Aiden};

/// The scoped repository API shared by plugins and Companion.
pub(super) struct GitCx<'a> {
	/// The window holding shared repository workers.
	pub(super) app: Shared<'a>,
}

impl UserData for GitCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("repo", |lua, cx, target: Value| background(lua, cx, target, Read::Repo));
		methods.add_method("status", |lua, cx, repo: Value| background(lua, cx, repo, Read::Status));
		methods.add_method("log", |lua, cx, (repo, opts): (Value, Option<Table>)| {
			let limit = option::<usize>(opts.as_ref(), "limit")?.unwrap_or(50);
			if limit > aiden_git::repo::MAX_LIMIT {
				return Err(mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_git.git_log_limit_must_be_at_most").into_owned(),
				));
			}
			background(lua, cx, repo, Read::Log { limit, path: option(opts.as_ref(), "path")? })
		});
		methods.add_method("diff", |lua, cx, (repo, opts): (Value, Option<Table>)| {
			let rev: Option<String> = option(opts.as_ref(), "rev")?;
			let staged = option::<bool>(opts.as_ref(), "staged")?.unwrap_or(false);
			if staged && rev.is_some() {
				return Err(mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_git.git_diff_takes_staged_or_rev_not")
						.into_owned(),
				));
			}
			background(lua, cx, repo, Read::Diff { path: option(opts.as_ref(), "path")?, rev, staged })
		});
		methods
			.add_method("branches", |lua, cx, repo: Value| background(lua, cx, repo, Read::Branches));
		methods.add_method("stage", |lua, cx, (repo, paths): (Value, Vec<String>)| {
			mutate(lua, cx, repo, Op::Stage(paths))
		});
		methods.add_method("unstage", |lua, cx, (repo, paths): (Value, Vec<String>)| {
			mutate(lua, cx, repo, Op::Unstage(paths))
		});
		methods.add_method(
			"commit",
			|lua, cx, (repo, message, opts): (Value, String, Option<Table>)| {
				let (summary, body) = message.split_once('\n').unwrap_or((&message, ""));
				mutate(lua, cx, repo, Op::Commit {
					summary: summary.to_owned(),
					body:    body.trim_start_matches('\n').to_owned(),
					amend:   option::<bool>(opts.as_ref(), "amend")?.unwrap_or(false),
					push:    false,
				})
			},
		);
		methods.add_method(
			"checkout",
			|lua, cx, (repo, name, opts): (Value, String, Option<Table>)| {
				let op = if option::<bool>(opts.as_ref(), "detached")?.unwrap_or(false) {
					Op::CheckoutDetached(name)
				} else {
					Op::Checkout(name)
				};
				mutate(lua, cx, repo, op)
			},
		);
		methods.add_method(
			"create_branch",
			|lua, cx, (repo, name, opts): (Value, String, Option<Table>)| {
				mutate(lua, cx, repo, Op::CreateBranch { name, at: option(opts.as_ref(), "at")? })
			},
		);
		methods.add_method("stash_push", |lua, cx, (repo, opts): (Value, Option<Table>)| {
			mutate(lua, cx, repo, Op::Stash(option(opts.as_ref(), "message")?))
		});
		methods.add_method("stash_pop", |lua, cx, (repo, opts): (Value, Option<Table>)| {
			mutate(lua, cx, repo, Op::StashPop(option::<usize>(opts.as_ref(), "index")?.unwrap_or(0)))
		});
		methods.add_method("open", |lua, cx, (repo, opts): (Value, Option<Table>)| {
			let mut app = borrow(&cx.app)?;
			let dir = Place::local(directory(&app, repo)?);
			let how =
				option::<String>(opts.as_ref(), "how")?.unwrap_or_else(|| String::from("default"));
			let how = crate::plugins::how(&how, app.session.focus_id()).ok_or_else(|| {
				mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_git.unknown_git_block_placement").into_owned(),
				)
			})?;
			pending::hold(lua, &mut app, "git open", Some(deadline()), move |app, _| {
				match app.session.repos.open(&dir) {
					Opening::Finding => None,
					Opening::Failed(error) => Some(Err(error)),
					Opening::Open(root) => {
						let id = app.session.new_git(root, how);
						app.render();
						Some(Ok(json!(lua_id(id))))
					},
				}
			})
		});
	}
}

/// A typed option from a Lua options table.
fn option<T: mlua::FromLua>(opts: Option<&Table>, key: &str) -> mlua::Result<Option<T>> {
	opts.map_or(Ok(None), |opts| opts.get(key))
}

/// Resolves a repo descriptor, local pane id/spec, or path without running git.
fn directory(app: &Aiden, target: Value) -> mlua::Result<PathBuf> {
	let pane = |id| {
		if hosts::host_of(id) != hosts::LOCAL {
			return Err(mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_git.git_operates_on_local_repositories").into_owned(),
			));
		}
		let pane = app.session.pane(id).ok_or_else(|| {
			mlua::Error::runtime(aiden_i18n::tr!("cli.plugins_cx_git.git_no_such_pane").into_owned())
		})?;
		Ok(pane
			.git()
			.map_or_else(|| pane.dir.path.clone(), |g| g.root.clone()))
	};
	match target {
		Value::Integer(id) => pane(app_id(id)),
		Value::Number(id)
			if id.is_finite() && id.fract() == 0.0 && id >= 0.0 && id <= (1u64 << 53) as f64 =>
		{
			pane(app_id(id as i64))
		},
		Value::Table(repo) => directory(app, Value::String(repo.get::<mlua::LuaString>("root")?)),
		Value::String(text) => {
			let text = text.to_str()?;
			if let Some(id) = resolve_spec(&app.session, &text) {
				return pane(id);
			}
			if text.starts_with('@') || text.is_empty() {
				return Err(mlua::Error::runtime(aiden_i18n::tr!(
					"cli.plugins_cx_git.git_no_repository_or_pane",
					text = aiden_i18n::Arg::display(&text),
				)));
			}
			let path = PathBuf::from(text.as_ref());
			if path.is_absolute() {
				Ok(path)
			} else {
				if app
					.session
					.focused()
					.is_some_and(|p| hosts::host_of(p.id) != hosts::LOCAL)
				{
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_git.relative_git_paths_need_a_local_pane")
							.into_owned(),
					));
				}
				let base = app
					.session
					.focused()
					.map_or_else(|| app.session.start_dir(), |p| p.dir.path.clone());
				Ok(base.join(path))
			}
		},
		_ => Err(mlua::Error::runtime(
			aiden_i18n::tr!("cli.plugins_cx_git.git_expects_a_repository_path_pane_id").into_owned(),
		)),
	}
}

/// Bounds repository discovery and worker startup, not the git mutation itself.
fn deadline() -> Instant {
	Instant::now() + Duration::from_secs(120)
}

/// One background read through the git block engine.
enum Read {
	Repo,
	Status,
	Log { limit: usize, path: Option<String> },
	Diff { path: Option<String>, rev: Option<String>, staged: bool },
	Branches,
}

/// Runs a potentially expensive read off the window thread.
fn background(
	lua: &Lua,
	cx: &GitCx<'_>,
	target: Value,
	request: Read,
) -> mlua::Result<AnyUserData> {
	let mut app = borrow(&cx.app)?;
	let dir = directory(&app, target)?;
	let config = app.session.repos.settings().git_config();
	let (sender, receiver) = flume::unbounded();
	aiden_thread::Builder::new("git-api-read", aiden_thread::Qos::User)
		.spawn(move || {
			let answer = read_at(dir, config, request).map_err(|e| e.to_string());
			let _ = sender.send(answer);
		})
		.map_err(mlua::Error::external)?;
	pending::hold(lua, &mut app, "git read", Some(deadline()), move |_, _| {
		match receiver.try_recv() {
			Ok(answer) => Some(answer),
			Err(flume::TryRecvError::Empty) => None,
			Err(error) => Some(Err(error.to_string())),
		}
	})
}

/// Uses the existing git read/diff engines, including configured identity and
/// encoding.
fn read_at(dir: PathBuf, config: GitConfig, request: Read) -> Result<Json, aiden_git::GitError> {
	let repo = Repo::open(&dir, config)?;
	Ok(match request {
		Read::Repo => repo_json(&read::snapshot(&repo, 0)?),
		Read::Status => {
			let (working, operation) = read::status(&repo)?;
			json!({"staged": files(&working, |f| f.staged.is_some()),
				"unstaged": files(&working, |f| f.unstaged.is_some()),
				"conflicts": files(&working, |f| f.conflict.is_some()),
				"operation": operation.map(|op| op.kind.as_str())})
		},
		Read::Log { limit, path } => {
			let commits = match path {
				Some(path) => read::file_history(&repo, &path, limit)?,
				None => read::snapshot(&repo, limit)?.commits,
			};
			json!(commits)
		},
		Read::Branches => json!(read::snapshot(&repo, 0)?.branches),
		Read::Diff { path, rev, staged } => {
			let scope = match rev {
				Some(rev) => Scope::Commit(repo.vcs()?.resolve_ref(&rev)?.ok_or_else(|| {
					aiden_git::GitError::Invalid(aiden_i18n::tr!(
						"cli.plugins_cx_git.unknown_revision",
						rev = aiden_i18n::Arg::display(&rev),
					))
				})?),
				None if staged => Scope::Staged,
				None => Scope::Unstaged,
			};
			Json::String(read::patch_path(&repo, &scope, path.as_deref(), usize::MAX)?)
		},
	})
}

/// The repository's human-facing identity and upstream state.
fn repo_json(snap: &Snapshot) -> Json {
	let branch = snap.branches.iter().find(|b| b.current);
	json!({"root": snap.path, "branch": snap.head.branch(), "head": snap.head.oid(),
		"upstream": branch.and_then(|b| b.upstream.as_deref()),
		"ahead": branch.map_or_default(|b| b.ahead), "behind": branch.map_or_default(|b| b.behind),
		"operation": snap.operation.as_ref().map(|op| op.kind.as_str())})
}

/// Status files retain both sides and rename/conflict details.
fn files(working: &Working, include: impl Fn(&WorkingFile) -> bool) -> Vec<Json> {
	working
		.files
		.iter()
		.filter(|f| include(f))
		.map(|f| {
			json!({"path": f.path, "old_path": f.old_path,
			"staged": f.staged.map(|c| c.as_str()), "unstaged": f.unstaged.map(|c| c.as_str()),
			"staged_stat": f.staged_stat, "unstaged_stat": f.unstaged_stat,
			"conflict": f.conflict.map(|c| c.as_str())})
		})
		.collect()
}

/// Sends mutations through the same serialized worker, journal and refresh as
/// git blocks.
fn mutate(lua: &Lua, cx: &GitCx<'_>, target: Value, op: Op) -> mlua::Result<AnyUserData> {
	let mut app = borrow(&cx.app)?;
	let dir = Place::local(directory(&app, target)?);
	let mut op = Some(op);
	let mut receiver = None;
	let starting = Instant::now();
	pending::hold(lua, &mut app, "git mutation", None, move |app, now| {
		if receiver.is_none() {
			let root = match app.session.repos.open(&dir) {
				Opening::Finding => {
					return (now.duration_since(starting) > Duration::from_secs(120)).then(|| {
						Err(
							aiden_i18n::tr!("cli.plugins_cx_git.git_repository_discovery_timed_out")
								.into_owned(),
						)
					});
				},
				Opening::Failed(error) => return Some(Err(error)),
				Opening::Open(root) => root,
			};
			let repo = app.session.repos.get_mut(&root)?;
			if !repo.ready {
				return (now.duration_since(starting) > Duration::from_secs(120)).then(|| {
					Err(
						aiden_i18n::tr!("cli.plugins_cx_git.git_repository_loading_timed_out")
							.into_owned(),
					)
				});
			}
			match repo.run_observed(op.take().expect("mutation queued once")) {
				Ok(answer) => receiver = Some(answer),
				Err(error) => return Some(Err(error)),
			}
			app.render();
		}
		match receiver.as_ref()?.try_recv() {
			Ok(answer) => Some(answer.map(Json::String)),
			Err(flume::TryRecvError::Empty) => None,
			Err(error) => Some(Err(error.to_string())),
		}
	})
}

#[cfg(test)]
mod tests {
	use std::time::{SystemTime, UNIX_EPOCH};

	use aiden_git::{
		notes::Notes,
		repo::{Quiet, RepoSession},
	};
	use aiden_thread::Later;

	use super::*;

	/// A repository with its own identity and configuration, removed after the
	/// test.
	struct Fixture(Repo);

	impl Fixture {
		fn new() -> Self {
			let unique = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap()
				.as_nanos();
			let dir =
				std::env::temp_dir().join(format!("aiden-git-api-{}-{unique}", std::process::id()));
			let config = GitConfig {
				identity: Some(aiden_git::Identity {
					name:  String::from("Test"),
					email: String::from("test@example.com"),
				}),
				..GitConfig::default()
			};
			let root = aiden_git::ops::init(&config, &dir, "main").unwrap();
			let repo = Repo { root, config };
			repo.git(&["config", "commit.gpgsign", "false"]).unwrap();
			Self(repo)
		}

		fn read(&self, request: Read) -> Json {
			read_at(self.0.root.clone(), self.0.config.clone(), request).unwrap()
		}

		fn write(&self, path: &str, text: &str) {
			std::fs::write(self.0.root.join(path), text).unwrap();
		}
	}

	impl Drop for Fixture {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0.root);
		}
	}

	#[test]
	fn git_namespace_validates_targets_options_and_registry_for_both_callers() {
		let lua = Lua::new();
		let session = crate::session::Session::new(
			crate::settings::Settings::default(),
			PathBuf::from("/tmp"),
			true,
		);
		let mut app = Aiden::new(session);
		for caller in
			[super::super::Caller::Plugin(String::from("git-test")), super::super::Caller::Companion {
				origin: aiden_companion::Origin::Task(aiden_companion::schedule::TaskId(0)),
				turn:   1,
			}] {
			super::super::scoped(&lua, &mut app, &caller, |cx| {
				lua.globals().set("cx", cx)?;
				lua.load(
					r#"
					assert(cx.git ~= nil)
					local ok, err = pcall(function() cx.git:repo(999999) end)
					assert(not ok and string.find(tostring(err), "no such pane", 1, true))
					ok, err = pcall(function() cx.git:log(".", {limit=100001}) end)
					assert(not ok and string.find(tostring(err), "at most 100000", 1, true))
					ok, err = pcall(function() cx.git:diff(".", {staged=true, rev="HEAD"}) end)
					assert(not ok and string.find(tostring(err), "not both", 1, true))
					ok, err = pcall(function() cx.git:open(".", {how="diagonal"}) end)
					assert(not ok and string.find(tostring(err), "placement", 1, true))
				"#,
				)
				.exec()
			})
			.unwrap();
		}
	}

	#[test]
	fn git_reads_preserve_literal_paths_both_status_sides_and_unborn_history() {
		let f = Fixture::new();
		assert_eq!(f.read(Read::Repo)["branch"], "main");
		assert_eq!(f.read(Read::Log { limit: 50, path: None }), json!([]));
		let path = "line\n[one].txt";
		f.write(path, "first\n");
		let unstaged = f.read(Read::Status);
		assert_eq!(unstaged["unstaged"][0]["path"], path);
		let patch = f.read(Read::Diff { path: Some(path.into()), staged: false, rev: None });
		assert!(patch.as_str().unwrap().contains("+first"));
		aiden_git::ops::execute(&f.0, &Op::Stage(vec![path.into()])).unwrap();
		let staged = f.read(Read::Diff { path: Some(path.into()), staged: true, rev: None });
		assert!(staged.as_str().unwrap().contains("+first"));
		f.write(path, "second\n");
		let status = f.read(Read::Status);
		assert_eq!(status["staged"][0]["path"], path);
		assert_eq!(status["unstaged"][0]["path"], path);
		assert_eq!(status["staged"][0]["staged"], "added");
		assert!(status["conflicts"].as_array().unwrap().is_empty());
	}

	#[test]
	fn git_shared_worker_commits_amends_switches_and_stashes_with_fresh_reads() {
		let f = Fixture::new();
		let mut session =
			RepoSession::open(f.0.root.clone(), f.0.config.clone(), None, &Later::default());
		let mut notes = Notes::default();
		let start = Instant::now();
		while !session.ready {
			assert!(start.elapsed() < Duration::from_secs(15));
			session.poll(&mut notes, Quiet::default());
			std::thread::sleep(Duration::from_millis(5));
		}
		let run = |session: &mut RepoSession, notes: &mut Notes, op| {
			let result = session.run_observed(op).unwrap();
			let start = Instant::now();
			loop {
				session.poll(notes, Quiet::default());
				match result.try_recv() {
					Ok(result) => return result,
					Err(error) => assert!(matches!(error, flume::TryRecvError::Empty), "{error}"),
				}
				assert!(start.elapsed() < Duration::from_secs(15));
				std::thread::sleep(Duration::from_millis(5));
			}
		};
		f.write("a.txt", "base\n");
		run(&mut session, &mut notes, Op::Stage(vec!["a.txt".into()])).unwrap();
		run(&mut session, &mut notes, Op::Commit {
			summary: "base".into(),
			body:    "full message".into(),
			amend:   false,
			push:    false,
		})
		.unwrap();
		run(&mut session, &mut notes, Op::Commit {
			summary: "amended".into(),
			body:    String::new(),
			amend:   true,
			push:    false,
		})
		.unwrap();
		let log = f.read(Read::Log { limit: 1, path: Some("a.txt".into()) });
		assert_eq!(log[0]["subject"], "amended");
		let patch = f.read(Read::Diff {
			path:   Some("a.txt".into()),
			staged: false,
			rev:    Some("HEAD".into()),
		});
		assert!(patch.as_str().unwrap().contains("+base"));
		run(&mut session, &mut notes, Op::CreateBranch { name: "topic".into(), at: None }).unwrap();
		assert_eq!(f.read(Read::Repo)["branch"], "topic");
		run(&mut session, &mut notes, Op::Checkout("main".into())).unwrap();
		assert_eq!(f.read(Read::Branches).as_array().unwrap().len(), 2);
		f.write("a.txt", "changed\n");
		f.write("untracked.txt", "untracked\n");
		run(&mut session, &mut notes, Op::Stash(Some("saved".into()))).unwrap();
		assert!(
			f.read(Read::Status)["unstaged"]
				.as_array()
				.unwrap()
				.is_empty()
		);
		run(&mut session, &mut notes, Op::StashPop(0)).unwrap();
		assert_eq!(f.read(Read::Status)["unstaged"].as_array().unwrap().len(), 2);
		run(&mut session, &mut notes, Op::Stage(vec!["a.txt".into()])).unwrap();
		run(&mut session, &mut notes, Op::Unstage(vec!["a.txt".into()])).unwrap();
		assert!(
			f.read(Read::Status)["staged"]
				.as_array()
				.unwrap()
				.is_empty()
		);
		assert!(run(&mut session, &mut notes, Op::Checkout("missing".into())).is_err());
		assert!(
			read_at(f.0.root.clone(), f.0.config.clone(), Read::Diff {
				path:   None,
				staged: false,
				rev:    Some("missing".into()),
			})
			.is_err()
		);
	}
}
