//! Aiden's native capabilities for plugin UIs and window entries
//! ([`aiden_extensions::replica::cap`]): one provider per resource (`git`,
//! `files`, `db`, `session`, `settings`, `clipboard`), the same typed and
//! bounded surface for every consumer. A provider checks the caller's lease
//! (its approved scope, `<name>.write` and a user's gesture for writes, the
//! pane it is mounted for) and turns a call into one [`Query`]; a
//! [`Backend`] runs it where the resource lives: the window for this
//! machine's panes ([`window`]), the daemon for a browser connection's
//! ([`daemon`]). Nothing reaches a shell, a path outside the pane's
//! directory, a SQL statement or another connection's clipboard.
//!
//! `board` and `procs` are their features' own providers
//! (`view::board::cap`, `view::procs::cap`) under the same leases.

use std::{
	path::{Component, Path},
	rc::Rc,
};

use serde_json::{Value as Json, json};
use aiden_extensions::replica::cap::{Access, Capability, Caps, Reply, Signal};

#[cfg(hosts)]
pub mod daemon;
pub mod io;
pub mod window;

/// Largest text a provider reads, writes or copies.
pub const TEXT_MAX: usize = 1 << 20;
/// Most paths one stage or unstage names.
const PATHS_MAX: usize = 256;
/// Longest relative path.
const PATH_MAX: usize = 4096;
/// Most rows one `db` page returns.
pub const DB_ROWS_MAX: usize = 200;
/// Most requests one backend holds at once.
pub const QUEUE_MAX: usize = 64;

pub use aiden_extensions::replica::cap::SETTINGS;

/// One typed, bounded request a provider accepted. Its JSON form travels
/// to the daemon that owns a remote pane, which validates it again.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
	/// The pane's repository: branch, counts and changed paths.
	GitStatus,
	/// `git add` these repository-relative paths.
	GitStage(Vec<String>),
	/// Unstage these repository-relative paths.
	GitUnstage(Vec<String>),
	/// A directory's entries, relative to the pane's directory.
	FilesList(String),
	/// A text file's first `max` bytes.
	FilesRead {
		/// The file, relative to the pane's directory.
		path: String,
		/// Most bytes.
		max:  usize,
	},
	/// Replace a text file's contents.
	FilesWrite {
		/// The file, relative to the pane's directory.
		path: String,
		/// Its new text.
		text: String,
	},
	/// A SQLite file's tables and views.
	DbTables(String),
	/// A page of a table's rows, read only.
	DbRows {
		/// The SQLite file, relative to the pane's directory.
		path:  String,
		/// The table or view, by its exact name.
		table: String,
		/// Rows to skip.
		from:  usize,
		/// Most rows.
		rows:  usize,
	},
	/// The panes on the lease's connection.
	SessionPanes,
	/// The [`SETTINGS`] as they are.
	SettingsGet,
	/// Change one of the [`SETTINGS`].
	SettingsSet {
		/// The key.
		key:   String,
		/// Its new value.
		value: Json,
	},
	/// Put text on the lease's connection's clipboard.
	Copy(String),
}

impl Query {
	/// The capability name its lease must hold.
	pub const fn needs(&self) -> &'static str {
		match self {
			Self::GitStatus => "git",
			Self::GitStage(_) | Self::GitUnstage(_) => "git.write",
			Self::FilesList(_) | Self::FilesRead { .. } => "files",
			Self::FilesWrite { .. } => "files.write",
			Self::DbTables(_) | Self::DbRows { .. } => "db",
			Self::SessionPanes => "session",
			Self::SettingsGet => "settings",
			Self::SettingsSet { .. } => "settings.write",
			Self::Copy(_) => "clipboard",
		}
	}

	/// Whether its arguments keep to the bounds a provider would have
	/// enforced: what a daemon checks of a query another process sent.
	pub fn bounded(&self) -> bool {
		let path = |p: &str| relative(&json!({ "path": p }), "path", true).is_ok();
		match self {
			Self::GitStage(paths) | Self::GitUnstage(paths) => {
				!paths.is_empty()
					&& paths.len() <= PATHS_MAX
					&& paths.iter().all(|p| !p.is_empty() && path(p))
			},
			Self::FilesList(p) => path(p),
			Self::FilesRead { path: p, max } => !p.is_empty() && path(p) && *max <= TEXT_MAX,
			Self::FilesWrite { path: p, text } => !p.is_empty() && path(p) && text.len() <= TEXT_MAX,
			Self::DbTables(p) => !p.is_empty() && path(p),
			Self::DbRows { path: p, table, rows, .. } => {
				!p.is_empty()
					&& path(p)
					&& !table.is_empty()
					&& table.len() <= 128
					&& *rows <= DB_ROWS_MAX
			},
			Self::GitStatus | Self::SessionPanes | Self::SettingsGet => true,
			Self::SettingsSet { key, .. } => SETTINGS.contains(&key.as_str()),
			Self::Copy(text) => text.len() <= TEXT_MAX,
		}
	}

	/// Whether it runs in the pane's directory, on the machine that has it.
	pub const fn in_pane_dir(&self) -> bool {
		matches!(
			self,
			Self::GitStatus
				| Self::GitStage(_)
				| Self::GitUnstage(_)
				| Self::FilesList(_)
				| Self::FilesRead { .. }
				| Self::FilesWrite { .. }
				| Self::DbTables(_)
				| Self::DbRows { .. }
		)
	}
}

/// An accepted request and whose lease asked it.
pub struct Job {
	/// What to do.
	pub query:  Query,
	/// The lease's plugin.
	pub plugin: String,
	/// Its UI entry.
	pub entry:  String,
	/// The lease's connection.
	pub host:   u64,
	/// The pane the lease is mounted for.
	pub pane:   Option<u64>,
	/// The answer.
	pub reply:  Reply,
}

/// Where accepted requests run, on the side that owns the resources.
pub trait Backend {
	/// Run `job` now or later; its reply settles either way.
	fn submit(&self, job: Job);
	/// Published once answers landed.
	fn signal(&self) -> &Signal;
}

/// The reason for an unknown operation.
fn unknown(op: &str) -> String {
	format!("unknown call: {op}")
}

/// A relative path inside the pane's directory: no root, no `..`, no NUL.
fn relative(args: &Json, key: &str, empty: bool) -> Result<String, String> {
	let path = args.get(key).and_then(Json::as_str).unwrap_or_default();
	if path.is_empty() {
		return if empty {
			Ok(String::new())
		} else {
			Err(format!("{key} names no path"))
		};
	}
	let ok = path.len() <= PATH_MAX
		&& !path.contains('\0')
		&& Path::new(path)
			.components()
			.all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
	ok.then(|| path.to_owned())
		.ok_or_else(|| format!("{key} must be a relative path inside the pane's directory"))
}

/// The pane a directory request runs in.
fn pane(cx: &Access) -> Result<(), String> {
	cx.pane
		.map(|_| ())
		.ok_or_else(|| String::from("a window slot has no directory: mount it for a pane"))
}

/// What one resource accepts.
type Parse = fn(&Access, &str, &Json) -> Result<Query, String>;

fn git(cx: &Access, op: &str, args: &Json) -> Result<Query, String> {
	pane(cx)?;
	match op {
		"status" => Ok(Query::GitStatus),
		"stage" | "unstage" => {
			cx.write("git")?;
			let list = args
				.get("paths")
				.and_then(Json::as_array)
				.filter(|l| !l.is_empty() && l.len() <= PATHS_MAX)
				.ok_or_else(|| format!("{op} takes 1 to {PATHS_MAX} paths"))?;
			let paths = list
				.iter()
				.map(|p| relative(&json!({ "path": p }), "path", false))
				.collect::<Result<Vec<_>, _>>()?;
			Ok(if op == "stage" {
				Query::GitStage(paths)
			} else {
				Query::GitUnstage(paths)
			})
		},
		_ => Err(unknown(op)),
	}
}

fn files(cx: &Access, op: &str, args: &Json) -> Result<Query, String> {
	pane(cx)?;
	match op {
		"list" => Ok(Query::FilesList(relative(args, "path", true)?)),
		"read" => Ok(Query::FilesRead {
			path: relative(args, "path", false)?,
			max:  args
				.get("max")
				.and_then(Json::as_u64)
				.map_or(256 << 10, |m| usize::try_from(m).unwrap_or(TEXT_MAX))
				.min(TEXT_MAX),
		}),
		"write" => {
			cx.write("files")?;
			let text = args
				.get("text")
				.and_then(Json::as_str)
				.ok_or("write takes text")?;
			if text.len() > TEXT_MAX {
				return Err(format!("text exceeds {TEXT_MAX} bytes"));
			}
			Ok(Query::FilesWrite { path: relative(args, "path", false)?, text: text.to_owned() })
		},
		_ => Err(unknown(op)),
	}
}

fn db(cx: &Access, op: &str, args: &Json) -> Result<Query, String> {
	pane(cx)?;
	match op {
		"tables" => Ok(Query::DbTables(relative(args, "path", false)?)),
		"rows" => {
			let table = args
				.get("table")
				.and_then(Json::as_str)
				.filter(|t| !t.is_empty() && t.len() <= 128)
				.ok_or("rows names a table")?;
			let number = |k: &str, default: u64, max: u64| {
				args
					.get(k)
					.and_then(Json::as_u64)
					.unwrap_or(default)
					.min(max)
			};
			Ok(Query::DbRows {
				path:  relative(args, "path", false)?,
				table: table.to_owned(),
				from:  usize::try_from(number("from", 0, 1 << 40)).unwrap_or(0),
				rows:  usize::try_from(number("rows", 50, DB_ROWS_MAX as u64).max(1)).unwrap_or(1),
			})
		},
		_ => Err(unknown(op)),
	}
}

fn session(_: &Access, op: &str, _: &Json) -> Result<Query, String> {
	match op {
		"panes" => Ok(Query::SessionPanes),
		_ => Err(unknown(op)),
	}
}

fn settings(cx: &Access, op: &str, args: &Json) -> Result<Query, String> {
	match op {
		"get" => Ok(Query::SettingsGet),
		"set" => {
			cx.write("settings")?;
			let key = args
				.get("key")
				.and_then(Json::as_str)
				.filter(|k| SETTINGS.contains(k))
				.ok_or_else(|| format!("set takes one of {}", SETTINGS.join(", ")))?;
			let value = args.get("value").cloned().unwrap_or(Json::Null);
			if !(value.is_string() || value.is_number() || value.is_boolean())
				|| value.as_str().is_some_and(|s| s.len() > 256)
			{
				return Err("a setting's value is a short string, number or boolean".into());
			}
			Ok(Query::SettingsSet { key: key.to_owned(), value })
		},
		_ => Err(unknown(op)),
	}
}

fn clipboard(cx: &Access, op: &str, args: &Json) -> Result<Query, String> {
	match op {
		"copy" => {
			if !cx.live() {
				return Err("capability revoked".into());
			}
			if !cx.gesture() {
				return Err("clipboard writes need a user gesture".into());
			}
			let text = args
				.get("text")
				.and_then(Json::as_str)
				.ok_or("copy takes text")?;
			if text.len() > TEXT_MAX {
				return Err(format!("text exceeds {TEXT_MAX} bytes"));
			}
			Ok(Query::Copy(text.to_owned()))
		},
		_ => Err(unknown(op)),
	}
}

/// One resource's provider over a backend.
struct Provider {
	parse:   Parse,
	backend: Rc<dyn Backend>,
}

impl Capability for Provider {
	fn call(&self, cx: &Access, op: &str, args: &Json, reply: Reply) {
		match (self.parse)(cx, op, args) {
			Ok(query) => self.backend.submit(Job {
				query,
				plugin: cx.plugin.clone(),
				entry: cx.entry.clone(),
				host: cx.host,
				pane: cx.pane,
				reply,
			}),
			Err(error) => reply.settle(Err(error)),
		}
	}

	fn signal(&self) -> &Signal {
		self.backend.signal()
	}
}

/// The resources these providers serve, by capability name.
const RESOURCES: &[(&str, Parse)] = &[
	("clipboard", clipboard),
	("db", db),
	("files", files),
	("git", git),
	("session", session),
	("settings", settings),
];

/// Grants every provider here into `caps`, running on `backend`.
pub fn grant(caps: &Caps, backend: &Rc<dyn Backend>) {
	for (name, parse) in RESOURCES {
		caps.grant(*name, Rc::new(Provider { parse: *parse, backend: backend.clone() }));
	}
}

#[cfg(test)]
mod tests {
	use std::cell::RefCell;

	use aiden_extensions::replica::cap::Inbox;

	use super::*;

	/// Collects what reaches it.
	#[derive(Default)]
	struct Record(RefCell<Vec<Query>>, Signal);
	impl Backend for Record {
		fn submit(&self, job: Job) {
			self.0.borrow_mut().push(job.query);
			job.reply.settle(Ok(Json::Null));
		}

		fn signal(&self) -> &Signal {
			&self.1
		}
	}

	fn call(caps: &Caps, cx: &Access, name: &str, op: &str, args: Json) -> Result<Json, String> {
		let inbox = Inbox::default();
		match caps.get(name) {
			Ok(cap) => cap.call(cx, op, &args, Reply::new(1, &inbox)),
			Err(error) => return Err(error),
		}
		inbox
			.borrow_mut()
			.pop()
			.map_or(Err("no answer".into()), |(_, r)| r)
	}

	#[test]
	fn providers_accept_only_typed_bounded_scoped_requests() {
		let record = Rc::new(Record::default());
		let backend: Rc<dyn Backend> = record.clone();
		let registry = Caps::default();
		grant(&registry, &backend);
		let names = ["git", "files", "db", "session", "settings", "clipboard"].map(String::from);
		let reader = Access::new("p", "main", 0, Some(5), names.to_vec());
		let caps = registry.lease(reader.clone());
		assert!(call(&caps, &reader, "git", "status", Json::Null).is_ok());
		assert!(call(&caps, &reader, "git", "run", json!({"args": ["push"]})).is_err(), "no raw git");
		assert!(
			call(&caps, &reader, "git", "stage", json!({"paths": ["a"]})).is_err(),
			"no git.write"
		);
		for path in ["../etc/passwd", "/etc/passwd", "a/../../b", ""] {
			assert!(
				call(&caps, &reader, "files", "read", json!({ "path": path })).is_err(),
				"{path:?} stays inside the pane's directory"
			);
		}
		assert!(call(&caps, &reader, "files", "write", json!({"path": "a", "text": "x"})).is_err());
		assert!(
			call(&caps, &reader, "db", "query", json!({"sql": "DELETE FROM t"})).is_err(),
			"no SQL"
		);
		assert!(
			call(&caps, &reader, "settings", "set", json!({"key": "theme", "value": "dark"})).is_err()
		);
		assert!(
			call(&caps, &reader, "clipboard", "copy", json!({"text": "x"})).is_err(),
			"no gesture"
		);
		reader.during_gesture(|| {
			assert!(call(&caps, &reader, "clipboard", "copy", json!({"text": "x"})).is_ok());
		});
		call(&caps, &reader, "db", "rows", json!({"path": "a.db", "table": "t", "rows": 100_000}))
			.unwrap();
		assert_eq!(
			record.0.borrow().last(),
			Some(&Query::DbRows {
				path:  "a.db".into(),
				table: "t".into(),
				from:  0,
				rows:  DB_ROWS_MAX,
			})
		);

		let slot = Access::new("p", "side", 0, None, names.to_vec());
		let caps = registry.lease(slot.clone());
		assert!(
			call(&caps, &slot, "files", "list", Json::Null).is_err(),
			"a window slot has no directory"
		);
		assert!(call(&caps, &slot, "session", "panes", Json::Null).is_ok());

		let writer = Access::new(
			"p",
			"main",
			0,
			Some(5),
			["files", "files.write", "settings", "settings.write"]
				.map(String::from)
				.to_vec(),
		);
		let caps = registry.lease(writer.clone());
		writer.during_gesture(|| {
			call(&caps, &writer, "files", "write", json!({"path": "notes/a.md", "text": "x"}))
				.unwrap();
			assert!(
				call(&caps, &writer, "settings", "set", json!({"key": "plugins", "value": false}))
					.is_err()
			);
			call(&caps, &writer, "settings", "set", json!({"key": "font_size", "value": 14})).unwrap();
		});
		assert!(call(&caps, &writer, "git", "status", Json::Null).is_err(), "git was not approved");
		writer.revoke();
		assert!(caps.get("files").is_err());
	}
}
