//! VM-owned SQLite connections shared by plugins and Companion. Every database
//! operation runs on the engine's ordered worker, never the window thread.

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

use mlua::{Lua, Table, UserData, UserDataMethods};
use serde_json::{Value as Json, json};
use aiden_db::sqlite::{
	Db,
	conn::{OpenOptions, Rows, Source, Target},
	ops::{Engine, Event, Op, Reply, Ticket},
};

use super::{Shared, borrow};
use crate::{
	plugins::pending,
	session::hosts,
	view::{self, Aiden},
};

/// The scoped database namespace exposed as `cx.db`.
pub(super) struct DbCx<'a> {
	/// The window whose wake drives worker completions.
	pub(super) app: Shared<'a>,
}

/// A connection's explicit write opt-in, not a caller-controlled handle field.
struct Database {
	/// The connection's ordered engine: in process, or the host's session.
	db:       Box<dyn Engine>,
	/// True only when `open` explicitly received `read_only = false`.
	writable: bool,
	/// Replies drained from the worker that their calls haven't taken yet.
	replies:  RefCell<HashMap<Ticket, Reply>>,
}

impl Database {
	/// The reply to `ticket` once it landed.
	fn reply(&self, ticket: Ticket) -> Option<Reply> {
		let mut replies = self.replies.borrow_mut();
		for (landed, event) in self.db.drain() {
			if let Event::Done(reply) = event {
				replies.insert(landed, *reply);
			}
		}
		replies.remove(&ticket)
	}
}

/// Connections live until their owning Lua VM is dropped.
#[derive(Clone, Default)]
struct Databases(Rc<RefCell<Connections>>);

/// The VM-local connection identities and their workers.
#[derive(Default)]
struct Connections {
	/// Last issued id; Luau numbers represent these exactly.
	next: u64,
	/// Only successfully opened connections are visible.
	open: HashMap<u64, Rc<Database>>,
}

/// Gets this VM's database registry without retaining its Lua state.
fn databases(lua: &Lua) -> Databases {
	if let Some(dbs) = lua.app_data_ref::<Databases>() {
		return dbs.clone();
	}
	let dbs = Databases::default();
	lua.set_app_data(dbs.clone());
	dbs
}

/// Resolves an opaque connection id in the VM that opened it.
fn database(lua: &Lua, id: u64) -> mlua::Result<Rc<Database>> {
	databases(lua)
		.0
		.borrow()
		.open
		.get(&id)
		.cloned()
		.ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_db.db_unknown_connection_in_this_vm").into_owned(),
			)
		})
}

impl UserData for DbCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("open", |lua, cx, (path, opts): (String, Option<Table>)| {
			let read_only = opts
				.as_ref()
				.map(|o| o.get::<Option<bool>>("read_only"))
				.transpose()?
				.flatten()
				.unwrap_or(true);
			let mut app = borrow(&cx.app)?;
			let path = PathBuf::from(path);
			let path = if path.is_absolute() {
				path
			} else {
				app.session
					.focused()
					.map_or_else(crate::session::home_dir, |p| p.dir.path.clone())
					.join(path)
			};
			let host = app
				.session
				.focused()
				.map_or(hosts::LOCAL, |p| hosts::host_of(p.id));
			let dbs = databases(lua);
			let id = {
				let mut connections = dbs.0.borrow_mut();
				if connections.next >= (1_u64 << 53) - 1 {
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_db.db_connection_ids_exhausted").into_owned(),
					));
				}
				connections.next += 1;
				connections.next
			};
			let engine: Box<dyn Engine> = if hosts::on_this_machine(host) {
				Box::new(Db::spawn(app.sqlite.wake()))
			} else {
				let name = app
					.session
					.host(host)
					.map_or("The host", |h| h.name.as_str());
				match app.session.screen_client(host) {
					Some(client) if client.runs_sqlite() => {
						// A block id of its own, clear of any database block's.
						Box::new(client.sqlite_session(u64::MAX - id))
					},
					Some(_) => {
						let old = view::hosts::too_old(name, "open databases there");
						return Err(mlua::Error::runtime(format!("{}. {}", old.title, old.detail)));
					},
					None => return Err(mlua::Error::runtime(format!("db: {name} isn't connected"))),
				}
			};
			let db = Rc::new(Database {
				db:       engine,
				writable: !read_only,
				replies:  RefCell::default(),
			});
			// Each engine quotes on its own thread: this one as the settings say.
			let opened = db.db.submit(Op::Open {
				target:  Target::File { path, read_only },
				options: OpenOptions::default(),
				quotes:  app.session.settings.sqlite.quotes,
				project: None,
			});
			pending::hold(lua, &mut app, "db.open", None, move |_, _| {
				db.reply(opened).map(|reply| match reply {
					Reply::Opened(Ok(_)) => {
						dbs.0.borrow_mut().open.insert(id, Rc::clone(&db));
						Ok(json!(id))
					},
					Reply::Opened(Err(error)) => Err(error),
					_ => Err(
						aiden_i18n::tr!("cli.plugins_cx_db.db_the_engine_answered_something_else")
							.into_owned(),
					),
				})
			})
		});
		methods.add_method("tables", |lua, cx, id: u64| {
			let db = database(lua, id)?;
			let op = Op::Rows {
				sql:      String::from(
					"SELECT name FROM main.sqlite_schema WHERE type IN ('table', 'view') AND \
					 substr(name, 1, 7) != 'sqlite_' ORDER BY name",
				),
				limit:    None,
				readonly: false,
			};
			let mut app = borrow(&cx.app)?;
			hold(lua, &mut app, db, op, |reply| {
				let rows = rows(reply)?;
				Ok(Json::Array(rows.rows.into_iter().flatten().map(cell).collect()))
			})
		});
		methods.add_method("schema", |lua, cx, (id, table): (u64, String)| {
			let db = database(lua, id)?;
			let sql = format!(
				"SELECT sql FROM main.sqlite_schema WHERE type IN ('table', 'view') AND name = {}",
				aiden_db::sqlite::ident::string(&table),
			);
			let mut app = borrow(&cx.app)?;
			hold(lua, &mut app, db, Op::Value { sql }, move |reply| {
				let Reply::Value(value) = reply else {
					return Err(
						aiden_i18n::tr!("cli.plugins_cx_db.db_the_engine_answered_something_else")
							.into_owned(),
					);
				};
				let value = value?;
				if value.is_null() {
					Err(aiden_i18n::tr!(
						"cli.plugins_cx_db.db_no_table_or_view",
						table = aiden_i18n::Arg::display(&table),
					))
				} else {
					Ok(cell(value))
				}
			})
		});
		methods.add_method("query", |lua, cx, (id, sql, opts): (u64, String, Option<Table>)| {
			let limit = opts
				.as_ref()
				.map(|o| o.get::<Option<u64>>("limit"))
				.transpose()?
				.flatten()
				.unwrap_or(1000);
			let db = database(lua, id)?;
			let op = Op::Rows { sql, limit: Some(limit), readonly: true };
			let mut app = borrow(&cx.app)?;
			hold(lua, &mut app, db, op, |reply| rows(reply).map(result))
		});
		methods.add_method("exec", |lua, cx, (id, sql): (u64, String)| {
			let db = database(lua, id)?;
			if !db.writable {
				return Err(mlua::Error::runtime("db.exec requires open(path, {read_only = false})"));
			}
			let op = Op::ExecClean { sql, source: Source::User };
			let mut app = borrow(&cx.app)?;
			hold(lua, &mut app, db, op, |reply| match reply {
				Reply::Landed(landed) => landed.result.map(|_| Json::Null),
				_ => Err(
					aiden_i18n::tr!("cli.plugins_cx_db.db_the_engine_answered_something_else")
						.into_owned(),
				),
			})
		});
	}
}

/// Sends `op` to `db`'s worker and keeps the worker alive until `finish`
/// settles its reply into the requesting VM.
fn hold(
	lua: &Lua,
	app: &mut Aiden,
	db: Rc<Database>,
	op: Op,
	mut finish: impl FnMut(Reply) -> Result<Json, String> + 'static,
) -> mlua::Result<mlua::AnyUserData> {
	let ticket = db.db.submit(op);
	pending::hold(lua, app, "db", None, move |_, _| db.reply(ticket).map(&mut finish))
}

/// The rows an [`Op::Rows`] read.
fn rows(reply: Reply) -> Result<Rows, String> {
	match reply {
		Reply::Rows(rows) => rows,
		_ => Err(
			aiden_i18n::tr!("cli.plugins_cx_db.db_the_engine_answered_something_else").into_owned(),
		),
	}
}

/// Encodes cells losslessly across the JSON-to-Luau awaitable bridge.
fn cell(value: aiden_db::sqlite::Value) -> Json {
	match value {
		aiden_db::sqlite::Value::Null => Json::Null,
		aiden_db::sqlite::Value::Integer(n) if n.unsigned_abs() > (1_u64 << 53) => {
			json!({"integer": n.to_string()})
		},
		aiden_db::sqlite::Value::Integer(n) => json!(n),
		aiden_db::sqlite::Value::Real(n) if !n.is_finite() => json!({"real": n.to_string()}),
		aiden_db::sqlite::Value::Real(n) => json!(n),
		aiden_db::sqlite::Value::Text(s) => Json::String(s),
		aiden_db::sqlite::Value::Blob(bytes) => json!({"blob": bytes}),
	}
}

/// The public query result: positional rows aligned with column names.
fn result(rows: Rows) -> Json {
	json!({
		"columns": rows.columns,
		"rows": rows.rows.into_iter().map(|row| row.into_iter().map(cell).collect::<Vec<_>>())
			.collect::<Vec<_>>(),
	})
}

#[cfg(all(test, desktop))]
mod tests {
	use std::time::Duration;

	use mlua::{AnyUserData, Value};
	use aiden_extensions::{
		clock::Clock,
		vm::{Awaitable, Context, Owner, Profile, Setup, Vm},
	};

	use crate::{
		daemon::{client::Client, wire},
		plugins::cx::{self, Caller},
		session::Session,
		settings::Settings,
		view::Aiden,
	};

	/// A window with the host `box` over an in-process daemon (at `level`)
	/// and its focused pane.
	fn remote(dir: &std::path::Path, level: u32) -> Aiden {
		let socket = crate::daemon::private_socket(dir);
		let path = socket.clone();
		aiden_thread::Builder::new("aiden-daemon", aiden_thread::Qos::User)
			.spawn(move || crate::daemon::serve(&path))
			.expect("spawn");
		let deadline = web_time::Instant::now() + Duration::from_secs(5);
		let (client, welcome) = loop {
			match Client::connect_to(&socket) {
				Ok(attached) => break attached,
				Err(error) => {
					assert!(web_time::Instant::now() < deadline, "no daemon: {error}");
					std::thread::sleep(Duration::from_millis(5));
				},
			}
		};
		client.pretend_level(level);
		let mut app = Aiden::new(Session::new(Settings::default(), dir.to_path_buf(), true));
		let host = app
			.session
			.attach_client("box", client, welcome)
			.expect("the host attaches");
		app.session.switch_host(host);
		app
	}

	/// Runs `code` in `vm` (it returns the call's awaitable) and waits for
	/// its outcome.
	fn call(vm: &Vm, app: &mut Aiden, code: &str) -> Result<Value, String> {
		let caller = Caller::Plugin(String::from("test"));
		let awaited = cx::scoped(vm.lua(), app, &caller, |cx| {
			vm.lua().globals().set("cx", cx)?;
			vm.lua().load(code).eval::<AnyUserData>()
		});
		let data = match awaited {
			Ok(data) => data,
			Err(error) => return Err(error.to_string()),
		};
		let id = data.borrow::<Awaitable>().expect("awaitable").id;
		let deadline = web_time::Instant::now() + Duration::from_secs(10);
		loop {
			crate::plugins::pending::poll(app);
			if let Some(outcome) = vm.outcome(id) {
				return outcome;
			}
			assert!(web_time::Instant::now() < deadline, "`{code}` never settled");
			std::thread::sleep(Duration::from_millis(5));
		}
	}

	fn vm(dir: &std::path::Path) -> Vm {
		Vm::new(Setup {
			context: Context::Window,
			owner:   Owner {
				id: String::from("test"),
				name: String::from("Test"),
				dir: dir.to_path_buf(),
				..Owner::default()
			},
			data:    dir.join("data"),
			wake:    aiden_thread::Wake::Noop,
			clock:   Clock::default(),
			profile: Profile::Plugin,
		})
		.expect("VM")
	}

	/// With the focused pane on a host, `cx.db.open` opens there through
	/// the host's session and queries it.
	#[test]
	fn db_open_uses_the_focused_panes_host() {
		let dir = tempfile::tempdir().expect("tmp");
		let mut app = remote(dir.path(), wire::SQLITE_LEVEL);
		let vm = vm(dir.path());
		let path = dir.path().join("a.db");
		std::fs::write(&path, b"").expect("empty database file");
		let open = format!("return cx.db:open({:?}, {{read_only = false}})", path.to_string_lossy());
		let Value::Integer(id) = call(&vm, &mut app, &open).expect("opens on the host") else {
			panic!("a connection id");
		};
		call(
			&vm,
			&mut app,
			&aiden_i18n::tr!(
				"cli.plugins_cx_db.return_cx_db_exec_create_table_t",
				id = aiden_i18n::Arg::display(&id),
			),
		)
		.expect("writes");
		let Value::Table(rows) = call(
			&vm,
			&mut app,
			&aiden_i18n::tr!(
				"cli.plugins_cx_db.return_cx_db_query_select_a_from",
				id = aiden_i18n::Arg::display(&id),
			),
		)
		.expect("queries") else {
			panic!("a result table");
		};
		let first: mlua::Table = rows
			.get::<mlua::Table>("rows")
			.expect("rows")
			.get(1)
			.expect("row");
		assert_eq!(first.get::<i64>(1).expect("cell"), 7);
		assert!(path.metadata().expect("db file").len() > 0, "the host wrote the database");
	}

	/// A host too old for SQLite sessions fails with the too-old text.
	#[test]
	fn db_open_on_a_host_too_old_says_so() {
		let dir = tempfile::tempdir().expect("tmp");
		let mut app = remote(dir.path(), wire::SQLITE_LEVEL - 1);
		let vm = vm(dir.path());
		let error = call(&vm, &mut app, "return cx.db:open('/srv/a.db')").expect_err("too old");
		assert!(
			error.contains("runs an older Aiden") && error.contains("open databases there"),
			"{error}"
		);
	}
}
