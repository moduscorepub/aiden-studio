//! Hosted Carlys ([`crate::daemon::omp::OmpRequest::Agent`]): one omp agent per
//! actor and window key, held by a client's omp session, parked when its
//! holder goes and adopted by the next.

use super::*;

/// The user's omp gateway and the hosted Carlys.
#[cfg(hosts)]
pub(super) struct Agents {
	/// The user's `omp auth-gateway stdio`, shared by every client's omp
	/// session posts (`None` until the first).
	#[cfg(hosts)]
	pub(super) omp:            Option<aiden_git::omp::Omp>,
	/// Builds the gateway's omp command (the user's omp; tests stand one in).
	#[cfg(hosts)]
	pub(super) omp_launcher:   aiden_git::omp::Launcher,
	/// Hosted Carlys someone holds.
	#[cfg(hosts)]
	pub(super) carlys:         HashMap<CompanionKey, Hosted>,
	/// Hosted Carlys whose holder went, for a reconnect to adopt.
	#[cfg(hosts)]
	pub(super) parked_carlys:  park::Parked<CompanionKey, Hosted>,
	/// Builds hosted Carlys' omp command (tests stand one in).
	#[cfg(hosts)]
	pub(super) companion_launcher: aiden_companion::Launcher,
	/// Where hosted Carlys keep their files (`None`: no config or cache
	/// folder).
	#[cfg(hosts)]
	pub(super) companion_dirs:     Option<CompanionDirs>,
}

/// Most omp sessions one client may hold a hosted Companion through.
#[cfg(hosts)]
pub(super) const MAX_COMPANION_SESSIONS: usize = 1;

/// Most live hosted Carlys per daemon: each holds an omp child of hundreds
/// of megabytes until it idles out.
#[cfg(hosts)]
pub(super) const MAX_HOSTED: usize = 8;

/// How long a hosted Companion nobody holds stays parked.
#[cfg(hosts)]
pub(super) const COMPANION_PARK: Duration = Duration::from_mins(10);

/// Most parked hosted Carlys (the oldest is retired first).
#[cfg(hosts)]
pub(super) const COMPANION_PARKED: usize = 8;

/// Most bytes of a hosted Companion's replies kept for a reconnect.
#[cfg(hosts)]
pub(super) const COMPANION_BACKLOG: usize = 1 << 20;

/// A hosted Companion's key: who acts and the window key.
#[cfg(hosts)]
pub(super) type CompanionKey = (crate::daemon::identity::Actor, String);

/// A hosted Companion ([`crate::daemon::omp::OmpRequest::Agent`]).
#[cfg(hosts)]
pub(super) struct Hosted {
	/// Her thread.
	pub(super) worker:  aiden_companion::worker::Worker,
	/// The client and omp session holding her.
	pub(super) holder:  (u64, u64),
	/// The last reply number sent.
	pub(super) seq:     u64,
	/// The replies sent, for a reconnect to pick up after what it saw.
	pub(super) backlog: park::Backlog,
}

/// Where hosted Carlys keep their files: the memory (`config/companion`) and
/// Aiden's Companion cache folder (`cache/Aiden/companion`).
#[cfg(hosts)]
#[derive(Clone, Debug)]
pub(super) struct CompanionDirs {
	/// The memory workspace.
	pub(super) workspace: PathBuf,
	/// The cache folder.
	pub(super) cache:     PathBuf,
}

/// Sends hosted Companion's `reply` to her holder: a
/// [`Reply::Events`](aiden_companion::remote::Reply::Events) gets the next
/// number and is kept in her backlog.
#[cfg(hosts)]
pub(super) fn companion_deliver(
	hosted: &mut Hosted,
	tx: &Outbox,
	mut reply: aiden_companion::remote::Reply,
) {
	let numbered = if let aiden_companion::remote::Reply::Events { seq, .. } = &mut reply {
		hosted.seq += 1;
		*seq = hosted.seq;
		Some(hosted.seq)
	} else {
		None
	};
	let json = match serde_json::to_string(&crate::daemon::omp::OmpReply::Agent(reply)) {
		Ok(json) => json,
		Err(error) => {
			tracing::warn!(%error, "cannot encode a Companion reply");
			return;
		},
	};
	if let Some(seq) = numbered {
		hosted.backlog.push(seq, Bytes::from(json.clone()));
	}
	queue(tx, &Reply::Omp { id: hosted.holder.1, json });
}

/// Sends a window that (re)opened hosted Companion what it missed: her replies
/// after `seen`, or for a new window process (`None`) only the host calls
/// still waiting on a window (replaying answered ones would run tools
/// twice; the conversation shows again through her history).
#[cfg(hosts)]
pub(super) fn companion_catch_up(hosted: &mut Hosted, tx: &Outbox, seen: Option<u64>) {
	use aiden_companion::{Event, remote::Reply as CompanionReply};

	let Some(seen) = seen else {
		drop(hosted.worker.take());
		let calls = hosted.worker.pending_calls();
		if !calls.is_empty() {
			let events = calls.into_iter().map(Event::Call).collect();
			let state = hosted.worker.state();
			companion_deliver(hosted, tx, CompanionReply::Events { seq: 0, events, state });
		}
		return;
	};
	let id = hosted.holder.1;
	for (_, json) in hosted.backlog.after(seen) {
		if let Ok(json) = std::str::from_utf8(json) {
			queue(tx, &Reply::Omp { id, json: json.to_owned() });
		}
	}
}

/// `text` as one path component: letters, digits, `-` and `_` kept, the
/// rest `_`.
#[cfg(hosts)]
pub(super) fn sanitized(text: &str) -> String {
	text
		.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || c == '-' {
				c
			} else {
				'_'
			}
		})
		.collect()
}

/// The folder of `actor`'s hosted Carlys' state: their principal, method
/// and user.
#[cfg(hosts)]
pub(super) fn actor_dir(actor: &crate::daemon::identity::Actor) -> String {
	sanitized(&format!("{}-{:?}-{}", actor.principal, actor.method, actor.user))
}

impl Daemon {
	/// Hands client `from`'s omp session `id` a request for its hosted
	/// Companion: [`Request::Open`](aiden_companion::remote::Request::Open) holds
	/// her ([`Self::companion_open`]); the rest go to her worker when this
	/// session holds her, and are dropped otherwise.
	#[cfg(hosts)]
	pub(super) fn companion_request(
		&mut self,
		from: u64,
		id: u64,
		mut request: aiden_companion::remote::Request,
	) {
		use aiden_companion::remote::Request as CompanionRequest;

		// A browser or phone without an override inherits this host's
		// selector. An explicit @smol is different from leaving it unset.
		let selector = match &mut request {
			CompanionRequest::Open(open) => Some(&mut open.model),
			CompanionRequest::SetModel(model) => Some(model),
			_ => None,
		};
		if let Some(model) = selector
			&& model.is_empty()
			&& let Some(dirs) = &self.agents.companion_dirs
		{
			let config = dirs
				.workspace
				.parent()
				.expect("Companion lives under the host config");
			crate::settings::Settings::load_from(config)
				.companion
				.model()
				.clone_into(model);
		}
		if let CompanionRequest::Open(open) = request {
			self.companion_open(from, id, open);
			return;
		}
		if let Some(hosted) = self
			.agents
			.carlys
			.values()
			.find(|hosted| hosted.holder == (from, id))
		{
			hosted.worker.send(request);
		} else {
			tracing::warn!(from, id, "a Companion request from a session not holding her");
		}
	}

	/// Client `from`'s omp session `id` holds the hosted Companion of its user
	/// and window key: the one held elsewhere when `open.take` says so (the
	/// old holder hears [`Reply::Taken`](aiden_companion::remote::Reply)), else
	/// the parked one, else a new one (at most [`MAX_HOSTED`] live). The
	/// window then hears what it missed: the replies after `open.seen`, or
	/// for a new window process only the host calls still unanswered.
	#[cfg(hosts)]
	pub(super) fn companion_open(&mut self, from: u64, id: u64, open: aiden_companion::remote::Open) {
		use aiden_companion::remote::{Reply as CompanionReply, Request as CompanionRequest, State};

		use crate::daemon::omp::OmpReply;

		let Some(client) = self.clients.get(&from) else {
			return;
		};
		let tx = client.conn.tx.clone();
		let say = |reply: CompanionReply| send_omp(&tx, id, &OmpReply::Agent(reply));
		if !client.conn.kind.is_window() {
			say(CompanionReply::Failed(String::from("Only windows talk to Companion")));
			return;
		}
		let key: CompanionKey = (client.conn.identity.actor(), client.key.window.clone());
		let Some(dirs) = self.agents.companion_dirs.clone() else {
			say(CompanionReply::Failed(String::from("This host has no folder to keep Companion's files in")));
			return;
		};
		let workspace = dirs.workspace.display().to_string();
		let held_elsewhere = self
			.agents
			.carlys
			.iter()
			.filter(|(held, hosted)| hosted.holder.0 == from && hosted.holder.1 != id && **held != key)
			.count();
		if held_elsewhere >= MAX_COMPANION_SESSIONS {
			say(CompanionReply::Failed(String::from("This window already holds a Companion")));
			return;
		}
		let seen = open.seen;
		if let Some(hosted) = self.agents.carlys.get_mut(&key) {
			if hosted.holder.0 != from {
				if !open.take {
					say(CompanionReply::Elsewhere);
					return;
				}
				if let Some(old) = self.clients.get(&hosted.holder.0) {
					send_omp(&old.conn.tx, hosted.holder.1, &OmpReply::Agent(CompanionReply::Taken));
				}
			}
			hosted.holder = (from, id);
			let state = hosted.worker.state();
			say(CompanionReply::Opened { workspace, fresh: false, state });
			companion_catch_up(hosted, &tx, seen);
			hosted.worker.send(CompanionRequest::Open(open));
			self.companion_events(&key);
			return;
		}
		if let Some((mut hosted, backlog)) = self.agents.parked_carlys.adopt(&key) {
			let missed = seen.is_some_and(|seen| {
				seen < hosted.seq
					&& backlog
						.after(seen)
						.next()
						.is_none_or(|(at, _)| *at != seen + 1)
			});
			if backlog.overflowed() || missed {
				// What the window missed is gone: she starts over.
				retire(vec![hosted]);
			} else {
				hosted.backlog = backlog;
				hosted.holder = (from, id);
				hosted.worker.set_lease(true);
				let state = hosted.worker.state();
				say(CompanionReply::Opened { workspace, fresh: false, state });
				companion_catch_up(&mut hosted, &tx, seen);
				hosted.worker.send(CompanionRequest::Open(open));
				self.agents.carlys.insert(key.clone(), hosted);
				self.companion_events(&key);
				return;
			}
		}
		if self.agents.carlys.len() >= MAX_HOSTED {
			say(CompanionReply::Failed(String::from("Too many Companion windows on this host")));
			return;
		}
		match self.companion_spawn(&key, &dirs, open) {
			Ok(worker) => {
				worker.set_lease(true);
				say(CompanionReply::Opened { workspace, fresh: true, state: State::default() });
				self.agents.carlys.insert(key, Hosted {
					worker,
					holder: (from, id),
					seq: 0,
					backlog: park::Backlog::new(COMPANION_BACKLOG),
				});
			},
			Err(error) => say(CompanionReply::Failed(aiden_i18n::tr!(
				"daemon.server_companion.start_companion",
				error = aiden_i18n::Arg::display(&error),
			))),
		}
	}

	/// A new hosted Companion for `key`, her state in her actor's folder of
	/// `dirs`, her wake noting [`Note::Companion`].
	#[cfg(hosts)]
	pub(super) fn companion_spawn(
		&self,
		key: &CompanionKey,
		dirs: &CompanionDirs,
		open: aiden_companion::remote::Open,
	) -> io::Result<aiden_companion::worker::Worker> {
		let name = if key.1.is_empty() {
			"main"
		} else {
			key.1.as_str()
		};
		let hosted = aiden_companion::worker::Hosted {
			launcher:  Arc::clone(&self.agents.companion_launcher),
			workspace: dirs.workspace.clone(),
			state:     dirs
				.cache
				.join("hosted")
				.join(actor_dir(&key.0))
				.join(sanitized(name)),
			schedule:  dirs.workspace.join("schedule.json"),
			runs:      dirs.cache.join("runs.json"),
			lease:     dirs
				.cache
				.join("owners")
				.join(format!("{}.lock", sanitized(name))),
			idle:      aiden_companion::IDLE,
		};
		let notes = Arc::clone(&self.notes);
		let woken = key.clone();
		let wake = aiden_thread::Wake::new(move || {
			notes.send(Note::Companion(woken.clone()));
		});
		aiden_companion::worker::Worker::spawn(hosted, open, wake)
	}

	/// Sends the holder of hosted Companion `key` what her worker queued, each
	/// [`Reply::Events`](aiden_companion::remote::Reply::Events) numbered and
	/// kept in her backlog.
	#[cfg(hosts)]
	pub(super) fn companion_events(&mut self, key: &CompanionKey) {
		let Some(hosted) = self.agents.carlys.get_mut(key) else {
			return;
		};
		let Some(client) = self.clients.get(&hosted.holder.0) else {
			return;
		};
		for reply in hosted.worker.take() {
			companion_deliver(hosted, &client.conn.tx, reply);
		}
	}

	/// Lets go of the hosted Carlys whose holder `held` says: each parks
	/// (`park`) for a reconnect to adopt, releasing her lease, or is retired.
	#[cfg(hosts)]
	pub(super) fn companion_release(&mut self, held: impl Fn((u64, u64)) -> bool, park: bool) {
		for (key, mut hosted) in self
			.agents
			.carlys
			.extract_if(|_, hosted| held(hosted.holder))
		{
			if !park {
				retire(vec![hosted]);
				continue;
			}
			hosted.worker.set_lease(false);
			// Only what was dropped while parked loses a resume: start the
			// parked backlog from what the live one kept.
			let mut backlog = park::Backlog::new(COMPANION_BACKLOG);
			for (seq, bytes) in hosted.backlog.after(0) {
				backlog.push(*seq, bytes.clone());
			}
			hosted.backlog = park::Backlog::new(0);
			if let Some(old) = self.agents.parked_carlys.park(key, hosted, backlog) {
				retire(vec![old]);
			}
		}
	}

	/// Retires hosted Carlys parked past [`COMPANION_PARK`]: dropping a worker
	/// reaps her omp.
	#[cfg(hosts)]
	pub(super) fn sweep_carlys(&mut self) {
		if !self.agents.parked_carlys.is_empty() {
			retire(self.agents.parked_carlys.sweep(Instant::now()));
		}
	}
}
