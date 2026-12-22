//! The push worker: threads running the [`Machine`] against the real
//! gateway, hosts and secret store, so the window never waits on the
//! network, a host's answer or a keychain.
//!
//! The window says what it wants whenever that changes ([`Worker::want`]);
//! only the newest counts. A run that failed is repeated after its backoff,
//! and what arrives meanwhile waits for that run rather than hurrying it.
//! The grants held and the hand-overs the hosts acknowledged come back
//! whenever they change ([`Worker::poll`]).
//!
//! A press on a live activity's button ([`Worker::answer`]) is posted from
//! a thread of its own, so no run stands before it: the user answered a
//! program that stands still until it hears, and a system that started the
//! app for the press alone gives it seconds. It reads the grant's key from
//! the store, as the first thread keeps it there. [`News::answered`] says
//! when the post ended, so the window can let the system suspend the app
//! again.

use std::{io, time::Instant};

use flume::{Receiver, RecvTimeoutError, Sender};
use aiden_secrets::Secrets;
use aiden_thread::{Builder, Qos, Wake};

use super::{Held, Machine, Pressed, Pushing, Want, gateway::Http};
use crate::daemon::client::Client;

/// What changed at the worker since the window last asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
	/// Every grant held now, when that changed.
	pub keys:     Option<Vec<Held>>,
	/// Every hand-over the hosts acknowledged, when that changed.
	pub pushing:  Option<Vec<Pushing>>,
	/// How many answers ([`Worker::answer`]) ended their post, sent or not.
	pub answered: u32,
}

/// The running worker; dropping it ends its threads.
#[derive(Debug)]
pub struct Worker {
	/// What the window wants, newest last.
	wants:   Sender<Want<Client>>,
	/// The presses on live activities' buttons, oldest first.
	answers: Sender<Pressed>,
	/// What changed, run by run and answer by answer.
	news:    Receiver<News>,
}

impl Worker {
	/// Starts the worker on `secrets`; `wake` wakes the window when
	/// something changed.
	///
	/// # Errors
	/// A thread could not start.
	pub fn start(secrets: Secrets, wake: Wake) -> io::Result<Self> {
		let (wants, wanted) = flume::unbounded();
		let (answers, pressed) = flume::unbounded();
		let (tx, news) = flume::unbounded();
		let (told, store, woken) = (tx.clone(), secrets.clone(), wake.clone());
		Builder::new("aiden-push", Qos::Utility).spawn(move || work(&wanted, &tx, secrets, &wake))?;
		Builder::new("aiden-push-answers", Qos::User)
			.spawn(move || answer(&pressed, &told, &store, &woken))?;
		Ok(Self { wants, answers, news })
	}

	/// Tells the worker what the window wants now.
	pub fn want(&self, want: Want<Client>) {
		let _ = self.wants.send(want);
	}

	/// Has the worker post the answer `pressed` gave; [`News::answered`]
	/// counts it once the post ended.
	pub fn answer(&self, pressed: Pressed) {
		let _ = self.answers.send(pressed);
	}

	/// What changed since the last poll: the newest of each, and every
	/// answer that ended.
	pub fn poll(&self) -> News {
		let mut news = News::default();
		for later in self.news.try_iter() {
			news.keys = later.keys.or(news.keys);
			news.pushing = later.pushing.or(news.pushing);
			news.answered += later.answered;
		}
		news
	}
}

/// The answers' loop: posts each press as it comes, stamped then; ends
/// when the [`Worker`] goes.
fn answer(pressed: &Receiver<Pressed>, news: &Sender<News>, secrets: &Secrets, wake: &Wake) {
	let mut net = Http::default();
	for press in pressed {
		// From what is stored now: the grant may have been minted since
		// the last press.
		let mut machine = Machine::new(secrets.clone());
		let at = u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or_default();
		match machine.answer(&press, at, &mut net) {
			Ok(()) => tracing::info!("a live activity's answer is on its way to its host"),
			Err(error) => tracing::warn!(%error, "a live activity's answer was not sent"),
		}
		if news.send(News { answered: 1, ..News::default() }).is_err() {
			return;
		}
		wake.wake();
	}
}

/// The registration loop; ends when the [`Worker`] goes.
fn work(wants: &Receiver<Want<Client>>, news: &Sender<News>, secrets: Secrets, wake: &Wake) {
	tracing::debug!("push worker started");
	let mut machine = Machine::new(secrets);
	let mut net = Http::default();
	let mut want = None;
	let mut retry_at: Option<Instant> = None;
	loop {
		match retry_at {
			Some(at) => match wants.recv_deadline(at) {
				Ok(next) => {
					want = Some(next);
					continue;
				},
				Err(RecvTimeoutError::Timeout) => {},
				Err(RecvTimeoutError::Disconnected) => return,
			},
			None => match wants.recv() {
				Ok(next) => want = Some(next),
				Err(_) => return,
			},
		}
		if let Some(newest) = wants.try_iter().last() {
			want = Some(newest);
		}
		let Some(now) = &want else {
			continue;
		};
		let step = machine.run(now, &mut net);
		retry_at = step.retry.map(|wait| Instant::now() + wait);
		if step.keys.is_some() || step.pushing.is_some() {
			let told = News { keys: step.keys, pushing: step.pushing, answered: 0 };
			if news.send(told).is_err() {
				return;
			}
			wake.wake();
		}
	}
}
