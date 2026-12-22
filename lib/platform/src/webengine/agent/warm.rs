//! Connecting ahead of a page ([`Host::warm`]): the host's `preconnect` op
//! has a profile's network session look the server of an address up and
//! connect to it (TCP, and TLS for `https`) before a page of that profile
//! loads it, so the page's first request skips both. Hosts whose welcome
//! does not list the op are sent nothing.
//!
//! An origin is warmed at most once per profile in a while
//! ([`warm_due`](super::super::warm_due)): hovering the same link or typing
//! on in the same address asks once. A warm asked for before the host
//! welcomed the app waits for the welcome (the latest one only: older ones
//! are what the user moved on from).

use std::cell::RefCell;

use serde_json::json;

use super::{Answered, Host, wire};
use crate::webengine::{origin, warm_due};

thread_local! {
	/// The warm asked for before the host welcomed the app, on the main
	/// thread: profile, origin.
	static PENDING: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

impl Host {
	/// Has the host connect, in profile `profile`'s network session, to the
	/// server of `url` (`http` or `https`; other addresses are ignored) for
	/// a page of the profile about to load from it. Does nothing for an
	/// origin warmed in the profile a moment ago, or when the host has no
	/// `preconnect` op; before its welcome, the latest call waits for it.
	pub fn warm(&self, profile: &str, url: &str) {
		let Some(origin) = origin(url) else {
			return;
		};
		if self.ended() {
			return;
		}
		match self.preconnects.get() {
			Some(true) => self.preconnect(profile, &origin),
			Some(false) => {},
			None => PENDING.set(Some((profile.to_owned(), origin))),
		}
	}

	/// The host welcomed the app: the warm waiting for it goes, when the
	/// host has the op and serves.
	pub(super) fn warm_welcomed(&self) {
		if let Some((profile, origin)) = PENDING.take()
			&& self.preconnects.get() == Some(true)
			&& !self.ended()
		{
			self.preconnect(&profile, &origin);
		}
	}

	/// Sends `preconnect` for `origin` in `profile`, when it is due.
	fn preconnect(&self, profile: &str, origin: &str) {
		if !warm_due(profile, origin) {
			return;
		}
		tracing::debug!(origin, "web host preconnecting");
		let answered: Answered = Box::new(|answer: wire::Answer| {
			if let Err(fault) = answer {
				tracing::debug!(error = %fault.message, "web host did not preconnect");
			}
		});
		self.request(
			wire::op("preconnect", None, json!({ "url": origin, "profile": profile })),
			Some(answered),
		);
	}
}
