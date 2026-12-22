//! ureq agents whose name lookups run on the blocking pool.
//!
//! ureq's own resolver looks a name up on a fresh `std::thread` whenever a
//! request has a deadline, and panics when the OS refuses that thread (out of
//! memory or thread slots). [`Resolver`] queues the lookup on
//! [`blocking`](crate::blocking) instead, whose threads are reused: no
//! thread starts per request, and a refused one only makes the lookup wait.

use std::io;

use ureq::{
	Agent,
	config::Config,
	http::Uri,
	unversioned::{
		resolver::{self, DefaultResolver, ResolvedSocketAddrs},
		transport::{DefaultConnector, NextTimeout, time::Duration},
	},
};

use crate::{Qos, blocking};

/// An agent with ureq's own connector (TCP, proxies, TLS) and [`Resolver`].
pub fn agent(config: Config) -> Agent {
	Agent::with_parts(config, DefaultConnector::default(), Resolver)
}

/// ureq's [`DefaultResolver`], with the lookup a deadline bounds run on the
/// blocking pool.
#[derive(Clone, Copy, Debug, Default)]
pub struct Resolver;

impl resolver::Resolver for Resolver {
	fn resolve(
		&self,
		uri: &Uri,
		config: &Config,
		timeout: NextTimeout,
	) -> Result<ResolvedSocketAddrs, ureq::Error> {
		// Without a deadline ureq looks up on the calling thread.
		if timeout.after.is_not_happening() {
			return DefaultResolver::default().resolve(uri, config, timeout);
		}
		let (uri, config) = (uri.clone(), config.clone());
		let unbounded = NextTimeout { after: Duration::NotHappening, ..timeout };
		let (sender, receiver) = flume::bounded(1);
		blocking::run(Qos::User, move || {
			// The caller gave up at its deadline while the lookup was queued.
			if !sender.is_disconnected() {
				let _ = sender.send(DefaultResolver::default().resolve(&uri, &config, unbounded));
			}
		})?;
		match receiver.recv_timeout(*timeout.after) {
			Ok(resolved) => resolved,
			Err(flume::RecvTimeoutError::Timeout) => Err(ureq::Error::Timeout(timeout.reason)),
			Err(flume::RecvTimeoutError::Disconnected) => {
				Err(io::Error::other("the name lookup ended without an answer").into())
			},
		}
	}
}
