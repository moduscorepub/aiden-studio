//! The window's [`Backend`]: native instances and window entries here
//! reach this machine's panes, settings and clipboard. A request is queued
//! from the script's hook and answered on the window's next turn
//! ([`poll`], subscribed to [`Capability::Caps`]), with the
//! whole window at hand; directory work runs on its own thread. A remote
//! host's pane is its daemon's to serve, never this window's files: the
//! query goes to that daemon ([`crate::daemon::client::Client::cap_call`]),
//! which authorizes it again against its own catalog and approvals.

use std::{
	cell::{Cell, RefCell},
	collections::HashMap,
	rc::Rc,
};

use serde_json::{Map, Value as Json, json};
use aiden_extensions::replica::cap::{Reply, Signal};

use super::{Backend, Job, QUEUE_MAX, Query};
use crate::{
	session::hosts,
	view::{
		Aiden,
		services::{self, Capability},
	},
};

/// Directory work in flight: its answer and the reply waiting for it.
pub(super) type Flight = (flume::Receiver<Result<Json, String>>, Reply);

/// The window's queue of accepted requests and directory work in flight.
#[derive(Default)]
pub struct Window {
	queue:  RefCell<Vec<Job>>,
	flight: RefCell<Vec<Flight>>,
	wake:   RefCell<Option<aiden_thread::Wake>>,
	signal: Signal,
	/// Granted into the window's registry.
	ready:  Cell<bool>,
	/// Queries asked of a remote pane's daemon, by host and ticket.
	remote: RefCell<HashMap<(hosts::HostId, u64), Reply>>,
	ticket: Cell<u64>,
}

impl Backend for Window {
	fn submit(&self, job: Job) {
		if self.queue.borrow().len() + self.flight.borrow().len() >= QUEUE_MAX {
			job.reply
				.settle(Err("too many capability requests in flight".into()));
			return;
		}
		self.queue.borrow_mut().push(job);
		if let Some(wake) = &*self.wake.borrow() {
			wake.wake();
		}
	}

	fn signal(&self) -> &Signal {
		&self.signal
	}
}

/// Local jobs and remote tickets share one owner. A session transition may
/// invalidate a ticket even if the remote host never sent an answer.
pub(crate) fn install(app: &mut Aiden) {
	let wake = app.service_wake(Capability::Caps);
	set_wake(app, wake);
	let window = app.ui.root();
	services::after_views(app, window, &[Capability::Caps, Capability::Session], poll);
}

/// Hands the providers the window's wake and grants them into its registry
/// (once): `git`, `files`, `db`, `session`, `settings`, `clipboard`.
pub fn set_wake(app: &mut Aiden, wake: aiden_thread::Wake) {
	let backend = app.cap_backend.clone();
	*backend.wake.borrow_mut() = Some(wake);
	if !backend.ready.replace(true) {
		let backend: Rc<dyn Backend> = backend;
		super::grant(&app.capabilities, &backend);
	}
}

/// Answers what was asked since the last turn and what directory work
/// finished, then lets the instances read their replies.
pub fn poll(app: &mut Aiden) {
	let backend = app.cap_backend.clone();
	let jobs = std::mem::take(&mut *backend.queue.borrow_mut());
	let mut answered = !jobs.is_empty();
	for job in jobs {
		run(app, &backend, job);
	}
	for (reply, result) in land(&backend.flight) {
		reply.settle(result);
		answered = true;
	}
	for (host, ticket, result) in std::mem::take(&mut app.session.plugin.cap_answers) {
		if let Some(reply) = backend.remote.borrow_mut().remove(&(host, ticket)) {
			reply.settle(result.and_then(|v| serde_json::from_str(&v).map_err(|e| e.to_string())));
			answered = true;
		}
	}
	// A host that went takes its unanswered queries with it.
	let gone: Vec<(hosts::HostId, u64)> = backend
		.remote
		.borrow()
		.keys()
		.filter(|(host, _)| {
			!app
				.session
				.host(*host)
				.is_some_and(|h| h.link.client().is_some())
		})
		.copied()
		.collect();
	for key in gone {
		if let Some(reply) = backend.remote.borrow_mut().remove(&key) {
			reply.settle(Err("the host disconnected".into()));
			answered = true;
		}
	}
	if answered {
		backend.signal.publish(Some(&mut app.ui));
	}
}

fn run(app: &mut Aiden, backend: &Window, job: Job) {
	let Job { query, plugin, entry, host, pane, reply } = job;
	let result = match &query {
		q if q.in_pane_dir() => {
			let Some(pane) = pane else {
				return reply.settle(Err("a window slot has no directory".into()));
			};
			let id = hosts::host_of(pane);
			if u64::from(id) != host {
				Err(String::from("resource is on another connection"))
			} else if !hosts::on_this_machine(id) {
				return remote(app, backend, (id, pane), &plugin, &entry, &query, reply);
			} else {
				match local_dir(app, host, pane) {
					Some(dir) => return spawn(backend, query, dir, reply),
					None => Err(String::from("the pane's directory is not on this machine")),
				}
			}
		},
		Query::SessionPanes => Ok(panes(app, host)),
		Query::SettingsGet => Ok(crate::settings::viewer_projection(&app.session.settings)),
		Query::SettingsSet { key, value } => {
			let mut changes = Map::new();
			changes.insert(key.clone(), value.clone());
			crate::plugins::ops::settings::set_many(app, &changes).map(|()| json!(true))
		},
		Query::Copy(text) => {
			app.ui.copy(text.clone());
			Ok(json!(true))
		},
		_ => Err("not a window request".into()),
	};
	reply.settle(result);
}

/// The directory work that finished, with its replies.
pub(super) fn land(flight: &RefCell<Vec<Flight>>) -> Vec<(Reply, Result<Json, String>)> {
	let mut flight = flight.borrow_mut();
	let mut landed = Vec::new();
	let mut i = 0;
	while i < flight.len() {
		let result = match flight[i].0.try_recv() {
			Ok(result) => result,
			Err(flume::TryRecvError::Disconnected) => Err(String::from("capability work ended")),
			Err(flume::TryRecvError::Empty) => {
				i += 1;
				continue;
			},
		};
		let (_, reply) = flight.swap_remove(i);
		landed.push((reply, result));
	}
	landed
}

/// Pane `pane`'s directory when it is on this machine and on the lease's
/// connection: a remote host's pane, or one whose shell moved to another
/// machine (`ssh`), has none here.
fn local_dir(app: &Aiden, host: u64, pane: u64) -> Option<std::path::PathBuf> {
	let id = hosts::host_of(pane);
	if u64::from(id) != host || !hosts::on_this_machine(id) {
		return None;
	}
	let p = app.session.pane(pane)?;
	p.dir.host.is_none().then(|| p.dir.path.clone())
}

/// The panes on connection `host`: their ids, titles, directories and
/// programs, never their screens.
fn panes(app: &Aiden, host: u64) -> Json {
	let rows: Vec<Json> = app
		.session
		.panes
		.iter()
		.filter(|p| u64::from(hosts::host_of(p.id)) == host)
		.map(|p| {
			json!({
				"pane": p.id, "title": p.label(), "cwd": p.dir.path.to_string_lossy(),
				"program": p.program_name(), "busy": p.busy(),
			})
		})
		.collect();
	json!({ "panes": rows })
}

/// Asks the daemon of remote host `id` that owns `pane` (tagged) to run
/// `query` for `plugin`'s entry `entry`; the answer lands on a later turn.
fn remote(
	app: &Aiden,
	backend: &Window,
	(id, pane): (hosts::HostId, u64),
	plugin: &str,
	entry: &str,
	query: &Query,
	reply: Reply,
) {
	let Some(client) = app.session.host(id).and_then(|h| h.link.client()) else {
		return reply.settle(Err("the host is not connected".into()));
	};
	let Ok(json) = serde_json::to_string(query) else {
		return reply.settle(Err("unencodable query".into()));
	};
	let ticket = backend.ticket.get() + 1;
	backend.ticket.set(ticket);
	if !client.cap_call(ticket, plugin, entry, hosts::native(pane), json) {
		return reply.settle(Err("this host's Aiden is too old to serve plugin capabilities".into()));
	}
	backend.remote.borrow_mut().insert((id, ticket), reply);
}

/// Runs a directory request on its own thread; its answer lands on a later
/// turn.
fn spawn(backend: &Window, query: Query, dir: std::path::PathBuf, reply: Reply) {
	let (tx, rx) = flume::bounded(1);
	let wake = backend.wake.borrow().clone();
	let spawned =
		aiden_thread::Builder::new("plugin-cap", aiden_thread::Qos::User).spawn(move || {
			let _ = tx.send(super::io::run(&query, &dir));
			if let Some(wake) = wake {
				wake.wake();
			}
		});
	match spawned {
		Ok(_) => backend.flight.borrow_mut().push((rx, reply)),
		Err(error) => reply.settle(Err(error.to_string())),
	}
}
