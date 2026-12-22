//! Local-machine process inventory, signals and sampled profiles for every
//! window VM.

use std::{collections::HashSet, time::Duration};

use mlua::{Lua, Table, UserData, UserDataMethods};
use serde_json::{Value, json};
use aiden_procs::Proc;
use aiden_extensions::api::json as lua_json;
use web_time::Instant;

use super::{Shared, borrow, lua_id};
use crate::{
	plugins::{ops::procs::signal, pending},
	session::{
		hosts,
		procs::{Column, ProcsBlock},
	},
	view::{Aiden, procs, profiler, read::Caps},
};

/// The scoped local process manager exposed as `cx.procs`.
pub(super) struct ProcsCx<'a> {
	/// The window whose sampler and profile blocks the call uses.
	pub(super) app: Shared<'a>,
}

/// A checked inventory request; text filters are case-insensitive substrings.
#[derive(Default)]
struct Query {
	block:  ProcsBlock,
	name:   Option<String>,
	user:   Option<String>,
	cwd:    Option<String>,
	limit:  usize,
	pid:    Option<u32>,
	parent: Option<u32>,
}

impl Query {
	fn parse(options: Option<Table>) -> mlua::Result<Self> {
		let mut query = Self { block: ProcsBlock::new(), limit: 100, ..Self::default() };
		if let Some(options) = options {
			if options.contains_key("port")? {
				return Err(mlua::Error::runtime(
					aiden_i18n::tr!(
						"cli.plugins_cx_procs.port_filtering_is_unavailable_the_sampler_has"
					)
					.into_owned(),
				));
			}
			if let Some(sort) = options.get::<Option<String>>("sort")? {
				query.block.sort = Column::from_code(&sort).ok_or_else(|| {
					mlua::Error::runtime(aiden_i18n::tr!(
						"cli.plugins_cx_procs.unknown_process_sort",
						sort = aiden_i18n::Arg::display(&sort),
					))
				})?;
				query.block.descending = query.block.sort.descends();
			}
			query.block.descending = options
				.get::<Option<bool>>("descending")?
				.unwrap_or(query.block.descending);
			query.block.tree = options.get::<Option<bool>>("tree")?.unwrap_or(false);
			query.limit = options.get::<Option<usize>>("limit")?.unwrap_or(100);
			if !(1..=5000).contains(&query.limit) {
				return Err(mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_procs.process_limit_must_be").into_owned(),
				));
			}
			query.name = options
				.get::<Option<String>>("name")?
				.map(|s| s.to_lowercase());
			query.user = options
				.get::<Option<String>>("user")?
				.map(|s| s.to_lowercase());
			query.cwd = options
				.get::<Option<String>>("cwd")?
				.map(|s| s.to_lowercase());
		}
		Ok(query)
	}

	fn matches(&self, p: &Proc) -> bool {
		let has = |text: &str, filter: &Option<String>| {
			filter
				.as_ref()
				.is_none_or(|filter| text.to_lowercase().contains(filter))
		};
		self.pid.is_none_or(|pid| pid == p.pid)
			&& self.parent.is_none_or(|parent| p.parent == Some(parent))
			&& has(&p.name, &self.name)
			&& self
				.user
				.as_ref()
				.is_none_or(|_| p.user.as_deref().is_some_and(|s| has(s, &self.user)))
			&& self.cwd.as_ref().is_none_or(|_| {
				p.cwd
					.as_ref()
					.is_some_and(|s| has(&s.to_string_lossy(), &self.cwd))
			})
	}

	fn rows(&self, processes: &[Proc]) -> Vec<procs::table::Row> {
		procs::table::arrange_selected(
			processes,
			self.block,
			procs::table::Selection {
				matched:  processes.iter().map(|p| self.matches(p)).collect(),
				filtered: true,
			},
			&HashSet::new(),
		)
	}
}

/// One process's complete sampled details, without copying its command before
/// serialization.
fn process(p: &Proc) -> Value {
	json!({
		"pid": p.pid, "parent": p.parent, "name": p.name, "executable": p.exe,
		"cwd": p.cwd, "command": p.cmd, "user": p.user,
		"state": format!("{:?}", p.state).to_lowercase(), "cpu": p.cpu,
		"memory": p.memory, "gpu": p.gpu, "gpu_memory": p.gpu_memory,
		"threads": p.threads, "started": p.started,
		"disk_read": p.disk_read, "disk_write": p.disk_write,
	})
}

/// Whether an inventory returns its first match or a capped list.
enum Selection {
	One,
	List,
}

/// Holds a request while the shared background sampler takes the sample
/// that answers it (`Procs::request_snapshot`).
fn inventory(
	lua: &Lua,
	app: &mut Aiden,
	query: Query,
	selection: Selection,
) -> mlua::Result<mlua::AnyUserData> {
	let Some(answer) = procs::Procs::request_snapshot(app) else {
		return Err(mlua::Error::runtime(
			aiden_i18n::tr!("cli.plugins_cx_procs.process_sampling_is_unavailable_on_this_platform")
				.into_owned(),
		));
	};
	let mut rated = crate::view::procs::Rated::default();
	pending::hold(
		lua,
		app,
		"process inventory",
		Some(Instant::now() + Duration::from_secs(10)),
		move |app, now| {
			if !rated.ready(app, hosts::LOCAL, now) {
				return None;
			}
			let snapshot = app
				.procs
				.latest_snapshot(hosts::LOCAL)
				.filter(|s| s.seq >= answer)?;
			let rows = query.rows(&snapshot.procs);
			if matches!(selection, Selection::One) {
				return Some(Ok(rows
					.first()
					.map_or(Value::Null, |row| process(&snapshot.procs[row.at]))));
			}
			let total = rows.len();
			let processes: Vec<Value> = rows
				.iter()
				.take(query.limit)
				.map(|row| {
					let mut p = process(&snapshot.procs[row.at]);
					p["depth"] = json!(row.depth);
					p["context"] = json!(row.context);
					p
				})
				.collect();
			Some(Ok(json!({ "local": true, "sample": snapshot.seq, "total": total,
				"more": total.saturating_sub(processes.len()), "processes": processes })))
		},
	)
}

/// A positive process id, never a process group or truncated Luau number.
fn pid(value: i64) -> mlua::Result<u32> {
	u32::try_from(value)
		.ok()
		.filter(|pid| *pid > 0)
		.ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_procs.requires_a_positive_u32_process_id")
					.into_owned(),
			)
		})
}

impl UserData for ProcsCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("list", |lua, cx, options: Option<Table>| {
			let query = Query::parse(options)?;
			let mut app = borrow(&cx.app)?;
			inventory(lua, &mut app, query, Selection::List)
		});
		methods.add_method("find", |lua, cx, spec: mlua::Value| {
			let mut query = Query::parse(None)?;
			match spec {
				mlua::Value::Integer(n) => query.pid = Some(pid(n)?),
				mlua::Value::Number(n) if n.fract() == 0.0 && n > 0.0 && n <= f64::from(u32::MAX) => {
					query.pid = Some(n as u32);
				},
				mlua::Value::String(s) => query.name = Some(s.to_str()?.to_lowercase()),
				_ => {
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_procs.find_takes_a_process_name_or_positive")
							.into_owned(),
					));
				},
			}
			let mut app = borrow(&cx.app)?;
			inventory(lua, &mut app, query, Selection::One)
		});
		methods.add_method("children", |lua, cx, parent: i64| {
			let mut query = Query::parse(None)?;
			query.parent = Some(pid(parent)?);
			query.limit = 5000;
			let mut app = borrow(&cx.app)?;
			inventory(lua, &mut app, query, Selection::List)
		});
		methods.add_method("signal", |lua, cx, (id, name): (i64, String)| {
			let args = json!({ "pid": id, "signal": name });
			let mut app = borrow(&cx.app)?;
			let value = signal(&mut app, hosts::LOCAL, &args)
				.map_err(|error| mlua::Error::runtime(error.to_string()))?;
			lua_json::from_json(lua, &value)
		});
		methods.add_method("open", |_, cx, ()| {
			let mut app = borrow(&cx.app)?;
			let id = app.session.new_procs();
			app.render();
			Ok(lua_id(id))
		});
		methods.add_method("profile", |lua, cx, (id, options): (i64, Option<Table>)| {
			let pid = pid(id)?;
			let seconds = options
				.as_ref()
				.map(|o| o.get::<Option<u32>>("seconds"))
				.transpose()?
				.flatten()
				.unwrap_or(profiler::SECONDS);
			if !(1..=3600).contains(&seconds) {
				return Err(mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_procs.profile_seconds_must_be").into_owned(),
				));
			}
			let mut app = borrow(&cx.app)?;
			let name = app
				.procs
				.latest_snapshot(hosts::LOCAL)
				.and_then(|s| s.procs.iter().find(|p| p.pid == pid))
				.map_or_else(
					|| {
						aiden_i18n::tr!(
							"cli.plugins_cx_procs.process",
							pid = aiden_i18n::Arg::display(&pid),
						)
					},
					|p| p.name.clone(),
				);
			let pane =
				profiler::record_for(&mut app, crate::session::hosts::LOCAL, pid, &name, seconds)
					.map_err(mlua::Error::runtime)?;
			let deadline = Instant::now() + Duration::from_secs(u64::from(seconds) + 120);
			pending::hold(lua, &mut app, "process profile", Some(deadline), move |app, _| {
				if app.session.pane(pane).is_none() {
					return Some(Err(aiden_i18n::tr!(
						"cli.plugins_cx_procs.profile_block_closed",
						pane = aiden_i18n::Arg::display(&pane),
					)));
				}
				let mut value = profiler::read(app, pane, &Caps::default());
				match value["show"].as_str() {
					Some("ready") => {
						value["pane"] = json!(lua_id(pane));
						Some(Ok(value))
					},
					Some("failed") => Some(Err(value["error"].to_string())),
					Some("interrupted") => Some(Err(
						aiden_i18n::tr!("cli.plugins_cx_procs.profile_recording_interrupted")
							.into_owned(),
					)),
					_ => None,
				}
			})
		});
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fixture(pid: u32, parent: Option<u32>, name: &str, cpu: f32) -> Proc {
		Proc {
			pid,
			parent,
			name: name.into(),
			exe: None,
			cwd: Some("/work/aiden".into()),
			cmd: vec![],
			user: Some("alice".into()),
			state: aiden_procs::State::Running,
			cpu,
			memory: 0,
			gpu: None,
			gpu_memory: None,
			disk_read: 0,
			disk_write: 0,
			threads: None,
			started: 0,
			born: 0,
		}
	}

	#[test]
	fn procs_filters_preserve_ancestors_and_sort_siblings() {
		let processes = vec![
			fixture(1, None, "shell", 0.0),
			fixture(2, Some(1), "rustc", 20.0),
			fixture(3, Some(1), "rustc", 80.0),
		];
		let query = Query {
			block: ProcsBlock { tree: true, ..ProcsBlock::new() },
			name: Some("rust".into()),
			user: Some("ali".into()),
			cwd: Some("aiden".into()),
			limit: 2,
			..Query::default()
		};
		let rows = query.rows(&processes);
		assert_eq!(
			rows
				.iter()
				.map(|r| (processes[r.at].pid, r.depth, r.context))
				.collect::<Vec<_>>(),
			vec![(1, 0, true), (3, 1, false), (2, 1, false)]
		);
	}

	#[test]
	fn procs_children_are_immediate_and_missing_pid_is_empty() {
		let processes = vec![
			fixture(1, None, "shell", 0.0),
			fixture(2, Some(1), "cargo", 1.0),
			fixture(3, Some(2), "rustc", 80.0),
		];
		let query = Query { parent: Some(1), ..Query::default() };
		assert_eq!(
			query
				.rows(&processes)
				.iter()
				.map(|r| processes[r.at].pid)
				.collect::<Vec<_>>(),
			vec![2]
		);
		assert!(
			Query { pid: Some(9), ..Query::default() }
				.rows(&processes)
				.is_empty()
		);
	}

	#[test]
	fn procs_invalid_pid_and_options_are_rejected() {
		assert!(pid(0).is_err());
		assert!(pid(-1).is_err());
		assert!(pid(i64::from(u32::MAX) + 1).is_err());
		let lua = Lua::new();
		for json in [
			json!({ "sort": "bogus" }),
			json!({ "limit": 0 }),
			json!({ "limit": 5001 }),
			json!({ "port": 80 }),
		] {
			let mlua::Value::Table(options) = lua_json::from_json(&lua, &json).unwrap() else {
				panic!("expected table")
			};
			assert!(Query::parse(Some(options)).is_err());
		}
	}
}
