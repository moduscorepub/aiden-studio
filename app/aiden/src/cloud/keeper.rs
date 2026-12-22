//! Lists Aiden sandboxes and extends only machines the window is connected to.

use std::{
	collections::BTreeMap,
	io,
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
	},
	time::Duration,
};

use flume::{Receiver, RecvTimeoutError, Sender};
use aiden_compute::{Sandbox, State};
use aiden_thread::Wake;

use super::{
	machines::{Machine, ProviderId},
	provider::Provider,
};

const TICK: Duration = Duration::from_secs(60);

enum Job {
	Connected(Vec<String>),
	PauseAfter(u32),
	Discard(String),
	Refresh,
}

/// Pure reconciliation decisions for a successful provider list.
#[derive(Debug, PartialEq, Eq)]
pub struct Decisions {
	/// Connected sandbox IDs present in the provider list; extend these only.
	pub extend: Vec<String>,
	/// Saved IDs absent from this provider's list; forget these local records.
	pub drop:   Vec<String>,
}

/// Reconciles only records belonging to `provider`; a failed list must never
/// call this function with an invented empty list.
pub fn decisions(
	saved: &[Machine],
	provider: &ProviderId,
	listed: &[String],
	connected: &[String],
) -> Decisions {
	let mut extend = Vec::new();
	for id in connected {
		if listed.contains(id) && !extend.contains(id) {
			extend.push(id.clone());
		}
	}
	let drop = saved
		.iter()
		.filter(|m| &m.provider == provider && !listed.contains(&m.sandbox))
		.map(|m| m.sandbox.clone())
		.collect();
	Decisions { extend, drop }
}

/// Background E2B lifecycle keeper; dropping it stops the worker.
#[derive(Debug)]
pub struct Keeper {
	jobs:       Sender<Job>,
	lists:      Receiver<(u64, Vec<Sandbox>)>,
	generation: Arc<AtomicU64>,
}

impl Keeper {
	/// Starts a worker that publishes successful lists and wakes the window.
	///
	/// # Errors
	/// The operating system could not start the thread.
	pub fn start(provider: Provider, wake: Wake) -> io::Result<Self> {
		let (jobs, rx) = flume::unbounded();
		let (tx, lists) = flume::unbounded();
		let generation = Arc::new(AtomicU64::new(0));
		let worker_generation = generation.clone();
		aiden_thread::Builder::new("aiden-cloud-keeper", aiden_thread::Qos::Background)
			.spawn(move || run(&provider, &rx, &tx, &wake, &worker_generation))?;
		Ok(Self { jobs, lists, generation })
	}

	/// Replaces the sandbox IDs whose timeout should be extended.
	pub fn set_connected(&self, ids: Vec<String>) {
		let _ = self.jobs.send(Job::Connected(ids));
	}

	/// Updates idle expiration for subsequent extensions, clamped to
	/// preferences' bounds.
	pub fn set_pause_after_min(&self, minutes: u32) {
		let _ = self.jobs.send(Job::PauseAfter(minutes.clamp(5, 120)));
	}

	/// Best-effort permanent deletion followed by an immediate list.
	pub fn discard(&self, id: &str) {
		self.generation.fetch_add(1, Ordering::SeqCst);
		let _ = self.jobs.send(Job::Discard(id.to_owned()));
	}

	/// Invalidates queued and in-flight lists and requests an immediate fresh
	/// list.
	pub fn refresh(&self) {
		self.generation.fetch_add(1, Ordering::SeqCst);
		let _ = self.jobs.send(Job::Refresh);
	}

	/// Returns the newest successful list since the previous poll.
	pub fn poll(&self) -> Option<Vec<Sandbox>> {
		let mut latest = None;
		while let Ok((generation, list)) = self.lists.try_recv() {
			if generation == self.generation.load(Ordering::SeqCst) {
				latest = Some(list);
			}
		}
		latest
	}
}

fn run(
	provider: &Provider,
	jobs: &Receiver<Job>,
	lists: &Sender<(u64, Vec<Sandbox>)>,
	wake: &Wake,
	generation: &AtomicU64,
) {
	let mut connected: Vec<String> = Vec::new();
	let mut pause_after_min = provider.pause_after_min;
	let metadata = BTreeMap::from([("aiden".to_owned(), "1".to_owned())]);
	loop {
		let list_generation = generation.load(Ordering::SeqCst);
		match provider
			.client
			.list(&metadata, &[State::Running, State::Paused])
		{
			Ok(machines) => {
				for id in &connected {
					if machines.iter().any(|m| m.sandbox_id == *id)
						&& let Err(error) = provider
							.client
							.set_timeout(id, u64::from(pause_after_min) * 60)
					{
						tracing::debug!(sandbox = %id, %error, "cloud timeout extension failed");
					}
				}
				if lists.send((list_generation, machines)).is_ok() {
					wake.wake();
				}
			},
			Err(error) => tracing::debug!(%error, "cloud list failed"),
		}
		let deadline = std::time::Instant::now() + TICK;
		loop {
			let remaining = deadline.saturating_duration_since(std::time::Instant::now());
			if remaining.is_zero() {
				break;
			}
			match jobs.recv_timeout(remaining) {
				Ok(Job::Connected(ids)) => connected = ids,
				Ok(Job::PauseAfter(minutes)) => pause_after_min = minutes,
				Ok(Job::Discard(id)) => {
					connected.retain(|connected| connected != &id);
					if let Err(error) = provider.client.kill(&id) {
						tracing::debug!(sandbox = %id, %error, "cloud discard failed");
					}
					break;
				},
				Ok(Job::Refresh) | Err(RecvTimeoutError::Timeout) => break,
				Err(RecvTimeoutError::Disconnected) => return,
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{
		super::{
			machines::{Sent, SentCheckout, SentPane, SentTab},
			tab::Layout,
		},
		*,
	};

	fn machine(provider: ProviderId, id: &str) -> Machine {
		Machine {
			provider,
			sandbox: id.into(),
			host: "host".into(),
			name: "root".into(),
			checkouts: vec![SentCheckout {
				root: "/root".into(),
				dir:  "~/root".into(),
				sent: Sent {
					branch:   None,
					head:     "head".into(),
					index:    "index".into(),
					worktree: "worktree".into(),
				},
			}],
			tab: SentTab {
				name:   None,
				color:  None,
				layout: Layout::Pane(0),
				focus:  0,
				panes:  vec![SentPane {
					cwd:          "/root".into(),
					dir:          "~/root".into(),
					conversation: None,
					local_file:   None,
					remote_file:  None,
				}],
			},
		}
	}

	#[test]
	fn refresh_and_discard_invalidate_queued_and_in_flight_lists() {
		let (jobs, requests) = flume::unbounded();
		let (published, lists) = flume::unbounded();
		let keeper = Keeper { jobs, lists, generation: Arc::new(AtomicU64::new(0)) };
		published.send((0, Vec::new())).unwrap();
		keeper.refresh();
		assert!(matches!(requests.try_recv(), Ok(Job::Refresh)));
		// Simulate a request that started before refresh finishing afterward.
		published.send((0, Vec::new())).unwrap();
		assert!(keeper.poll().is_none());
		published.send((1, Vec::new())).unwrap();
		assert_eq!(keeper.poll(), Some(Vec::new()));
		published.send((1, Vec::new())).unwrap();
		keeper.discard("sandbox");
		assert!(matches!(requests.try_recv(), Ok(Job::Discard(_))));
		published.send((1, Vec::new())).unwrap();
		assert!(keeper.poll().is_none());
		published.send((2, Vec::new())).unwrap();
		assert_eq!(keeper.poll(), Some(Vec::new()));
	}

	#[test]
	fn extends_connected_existing_and_drops_only_this_providers_gone() {
		let provider = ProviderId::Aiden;
		let other = ProviderId::SelfHosted { api: "https://api.example".into() };
		let saved = [
			machine(provider.clone(), "running"),
			machine(provider.clone(), "gone"),
			machine(provider.clone(), "paused"),
			machine(other, "other-gone"),
		];
		let listed = vec!["running".into(), "paused".into(), "unconnected".into()];
		let connected = vec!["running".into(), "gone".into(), "running".into()];
		assert_eq!(decisions(&saved, &provider, &listed, &connected), Decisions {
			extend: vec!["running".into()],
			drop:   vec!["gone".into()],
		});
		assert_eq!(decisions(&saved, &provider, &[], &[]).drop, vec!["running", "gone", "paused"]);
	}
}
