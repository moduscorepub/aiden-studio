//! High-level Markdown task boards for Companion and window plugins.

use std::{
	path::PathBuf,
	sync::Arc,
	time::{Duration, Instant},
};

use mlua::{AnyUserData, Lua, Table, UserData, UserDataMethods, Value};
use serde_json::json;
use aiden_extensions::api::json as luajson;

use super::{Shared, app_id, borrow, lua_id};
use crate::{
	session::{
		file::{FileRef, Where},
		hosts,
	},
	view::{
		Aiden,
		board::{self, api},
	},
};

/// The scoped task-board namespace.
pub(super) struct BoardCx<'a> {
	/// The window the operation belongs to.
	pub(super) app: Shared<'a>,
}

impl UserData for BoardCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("open", |_, cx, (path, opts): (String, Option<Table>)| {
			let mut app = borrow(&cx.app)?;
			let path = path_in(&app, &path)?;
			let how = match opts
				.as_ref()
				.map(|t| t.get::<Option<String>>("how"))
				.transpose()?
				.flatten()
				.as_deref()
			{
				None | Some("default") => Where::Default,
				Some("beside") => Where::Beside,
				Some("tab") => Where::Tab,
				Some("below") => Where::Below,
				Some("pip") => Where::Pip,
				Some("preview") => Where::Preview,
				Some(_) => {
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_board.how_must_be_default_beside_below_tab")
							.into_owned(),
					));
				},
			};
			let file = FileRef { host: hosts::LOCAL, path };
			board::open_path(&mut app, &file, how)
				.map(lua_id)
				.ok_or_else(|| {
					mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_board.this_machine_is_not_attached")
							.into_owned(),
					)
				})
		});
		methods.add_method("boards", |lua, cx, ()| {
			let mut app = borrow(&cx.app)?;
			let mut opened = Vec::new();
			let mut dirs = std::collections::HashSet::new();
			for pane in &app.session.panes {
				if let Some(board) = pane.board() {
					opened.push(json!({"pane":lua_id(pane.id), "path":board.path, "open":true}));
				}
				if hosts::on_this_machine(hosts::host_of(pane.id)) {
					dirs.insert(pane.dir.path.clone());
				}
			}
			let (send, recv) = flume::bounded(1);
			let _ = aiden_thread::Builder::new("board-scan", aiden_thread::Qos::User)
				.spawn(move || {
					let mut seen: std::collections::HashSet<PathBuf> = opened
						.iter()
						.filter_map(|v| v["path"].as_str().map(PathBuf::from))
						.collect();
					for dir in dirs {
						let root = dir
							.ancestors()
							.find(|p| p.join(".git").exists())
							.unwrap_or(&dir);
						for dir in [&dir, root] {
							let Ok(entries) = std::fs::read_dir(dir) else {
								continue;
							};
							for entry in entries.flatten() {
								let path = entry.path();
								if !path
									.extension()
									.is_some_and(|e| e.eq_ignore_ascii_case("md"))
								{
									continue;
								}
								let path = std::fs::canonicalize(&path).unwrap_or(path);
								if seen.contains(&path) {
									continue;
								}
								let name = path
									.file_name()
									.unwrap_or_default()
									.to_string_lossy()
									.to_lowercase();
								let task = matches!(name.as_str(), "todo.md" | "tasks.md")
									|| name.contains("kanban");
								let is_board = task
									|| std::fs::read_to_string(&path).is_ok_and(|text| {
										text.contains("kanban-plugin:")
											|| aiden_board::Board::parse(&text).counts() != (0, 0)
									});
								if is_board && seen.insert(path.clone()) {
									opened.push(json!({"path":path, "open":false}));
								}
							}
						}
					}
					opened.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
					let _ = send.send(Ok(json!(opened)));
				})
				.inspect_err(|error| tracing::warn!(%error, "cannot start board-scan"));
			hold(lua, &mut app, recv)
		});
		methods.add_method("read", |lua, cx, (board, opts): (Value, Option<Table>)| {
			call(lua, cx, board, "read", options(opts)?)
		});
		methods.add_method("add", |lua, cx, (board, opts): (Value, Table)| {
			call(lua, cx, board, "add", options(Some(opts))?)
		});
		methods.add_method("move", |lua, cx, (card, lane, opts): (String, String, Option<Table>)| {
			let mut args = options(opts)?;
			args["card"] = json!(card);
			args["lane"] = json!(lane);
			card_call(lua, cx, "move", args)
		});
		methods.add_method("check", |lua, cx, (card, done): (String, bool)| {
			card_call(lua, cx, "check", json!({"card":card,"done":done}))
		});
		methods.add_method("edit", |lua, cx, (card, opts): (String, Table)| {
			let mut args = options(Some(opts))?;
			args["card"] = json!(card);
			card_call(lua, cx, "edit", args)
		});
		methods.add_method("remove", |lua, cx, card: String| {
			card_call(lua, cx, "remove", json!({"card":card}))
		});
		methods.add_method("add_lane", |lua, cx, (board, opts): (Value, Table)| {
			call(lua, cx, board, "add_lane", options(Some(opts))?)
		});
		methods.add_method(
			"rename_lane",
			|lua, cx, (board, lane, title): (Value, String, String)| {
				call(lua, cx, board, "rename_lane", json!({"lane":lane,"title":title}))
			},
		);
		methods.add_method("remove_lane", |lua, cx, (board, lane): (Value, String)| {
			call(lua, cx, board, "remove_lane", json!({"lane":lane}))
		});
	}
}

/// Converts a Lua options table, retaining an empty object when absent.
fn options(opts: Option<Table>) -> mlua::Result<serde_json::Value> {
	let Some(table) = opts else {
		return Ok(json!({}));
	};
	let mut value = luajson::to_json(&Value::Table(table.clone()))?;
	for field in ["tags", "subtasks"] {
		if let Value::Table(items) = table.get::<Value>(field)?
			&& items.pairs::<Value, Value>().next().is_none()
		{
			value[field] = json!([]);
		}
	}
	Ok(value)
}

/// Resolves paths relative to the focused local pane, never a remote cwd.
fn path_in(app: &Aiden, text: &str) -> mlua::Result<PathBuf> {
	let path = PathBuf::from(text);
	let path = if path.is_absolute() {
		path
	} else {
		let pane = app.session.focused().ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_board.no_focused_pane_for_relative_board_path")
					.into_owned(),
			)
		})?;
		if !hosts::on_this_machine(hosts::host_of(pane.id)) {
			return Err(mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_board.use_an_absolute_local_board_path_from")
					.into_owned(),
			));
		}
		pane.dir.path.join(path)
	};
	Ok(std::fs::canonicalize(&path).unwrap_or(path))
}

/// Uses the card reference's owning board without asking for UI focus: the
/// mounted board whose model generation it names (on any host), else its
/// path on this machine.
fn card_call(
	lua: &Lua,
	cx: &BoardCx<'_>,
	op: &str,
	args: serde_json::Value,
) -> mlua::Result<AnyUserData> {
	let (path, epoch, _) = api::decode(&args["card"]).map_err(mlua::Error::runtime)?;
	let mounted = {
		let app = borrow(&cx.app)?;
		api::by_epoch(&app, epoch)
	};
	let spec = match mounted {
		Some(id) => Value::Integer(lua_id(id)),
		None => Value::String(lua.create_string(path.to_string_lossy().as_bytes())?),
	};
	call(lua, cx, spec, op, args)
}

/// The board pane `id` names.
fn board_pane(app: &Aiden, id: u64) -> mlua::Result<u64> {
	app.session
		.pane(id)
		.filter(|p| p.board().is_some())
		.map(|p| p.id)
		.ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_board.no_such_board_pane").into_owned(),
			)
		})
}

/// Runs mounted edits at once and holds the call until their save settles;
/// closed-file work stays off the window thread.
fn call(
	lua: &Lua,
	cx: &BoardCx<'_>,
	spec: Value,
	op: &str,
	args: serde_json::Value,
) -> mlua::Result<AnyUserData> {
	let mut app = borrow(&cx.app)?;
	// A pane id addresses its board on any host; a path, this machine's.
	let (mounted, path) = match spec {
		Value::Integer(id) => (Some(board_pane(&app, app_id(id))?), None),
		Value::Number(id) if id.fract() == 0.0 => (Some(board_pane(&app, app_id(id as i64))?), None),
		Value::String(text) => {
			let path = path_in(&app, &text.to_str()?)?;
			(api::pane(&app, &path), Some(path))
		},
		_ => {
			return Err(mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_board.board_must_be_a_path_or_board").into_owned(),
			));
		},
	};
	if let Some(id) = mounted {
		let op = op.to_string();
		// The operation's result while its save runs.
		let mut done: Option<serde_json::Value> = None;
		return crate::plugins::pending::hold(
			lua,
			&mut app,
			"board",
			Some(Instant::now() + Duration::from_secs(30)),
			move |app, _| {
				if app.session.pane(id).is_none() {
					return Some(Err(
						aiden_i18n::tr!("cli.plugins_cx_board.board_pane_closed").into_owned(),
					));
				}
				if let Some(value) = &done {
					return api::saved(app, id).map(|saved| saved.map(|()| value.clone()));
				}
				// The block's model is the provider's, shown or not; a block
				// opened by this call gets it at the next render.
				if app.boards.models.get(id).is_none() {
					app.render();
				}
				app.boards.models.get(id)?;
				match api::live(app, id, &op, &args) {
					Err(e) if e.starts_with("board has not loaded") => None,
					Err(e) => Some(Err(e)),
					Ok((value, false)) => Some(Ok(value)),
					Ok((value, true)) => {
						let saved = api::saved(app, id).map(|saved| saved.map(|()| value.clone()));
						done = Some(value);
						saved
					},
				}
			},
		);
	}
	let Some(path) = path else {
		return Err(mlua::Error::runtime(
			aiden_i18n::tr!("cli.plugins_cx_board.no_such_board_pane").into_owned(),
		));
	};
	let files = Arc::clone(&app.boards.files);
	let op = op.to_string();
	let (send, recv) = flume::bounded(1);
	let _ = aiden_thread::Builder::new("board-closed", aiden_thread::Qos::User)
		.spawn(move || {
			let result = api::closed(&mut files.lock(), &path, &op, &args);
			let _ = send.send(result);
		})
		.inspect_err(|error| tracing::warn!(%error, "cannot start board-closed"));
	hold(lua, &mut app, recv)
}

/// Settles a background file operation into the VM that requested it.
fn hold(
	lua: &Lua,
	app: &mut Aiden,
	recv: flume::Receiver<Result<serde_json::Value, String>>,
) -> mlua::Result<AnyUserData> {
	crate::plugins::pending::hold(
		lua,
		app,
		"board",
		Some(Instant::now() + Duration::from_secs(30)),
		move |_, _| match recv.try_recv() {
			Ok(value) => Some(value),
			Err(flume::TryRecvError::Empty) => None,
			Err(e) => Some(Err(e.to_string())),
		},
	)
}
