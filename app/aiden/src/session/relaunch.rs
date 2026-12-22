//! Restarts a command line asks for (`aiden restart`): a window that starts
//! Aiden again when asked tells this machine's daemon so
//! ([`Session::enable_relaunch`]), which tells it when a restart comes
//! ([`crate::daemon::client::Update::Relaunch`]); the view then restarts
//! Aiden ([`Outbox::take_relaunch`]).
//!
//! The same daemon carries what its tray asks of a window: to quit when
//! the user stops the sessions there
//! ([`crate::daemon::client::Update::Quit`], [`Outbox::take_quit`]), and
//! to show something ([`crate::daemon::client::Update::Show`],
//! [`Outbox::take_shows`]).

use super::{
	Session,
	hosts::{HostId, LOCAL},
};
use crate::daemon::{client::Client, wire::Show};

impl Session {
	/// Has this machine's daemon, now and on every later attach, tell this
	/// window about restarts. The view calls it once it can start Aiden
	/// again (a desktop window).
	#[cfg(desktop)]
	pub(crate) fn enable_relaunch(&mut self) {
		if !self.daemon.enable_relaunch() {
			return;
		}
		if let Some(client) = self.host(LOCAL).and_then(|h| h.link.client()) {
			client.offer_relaunch();
		}
	}

	/// Tells this machine's daemon, as host `host` attaches through
	/// `client`, that this window starts Aiden again when a restart asks,
	/// when it does.
	pub(super) fn offer_relaunch(&self, host: HostId, client: &Client) {
		if host == LOCAL && self.daemon.relaunches {
			client.offer_relaunch();
		}
	}

	/// Host `host`'s daemon asked for a restart: only this machine's
	/// restarts the window.
	pub(super) const fn hear_relaunch(&mut self, host: HostId) {
		if host == LOCAL && self.daemon.relaunches {
			self.out.relaunch = true;
		}
	}

	/// Host `host`'s daemon stops for its user: this machine's has the
	/// window quit ([`Outbox::take_quit`]) and is not redialled once it is
	/// gone ([`Session::daemon_stopped`]).
	pub(super) const fn hear_quit(&mut self, host: HostId) {
		if host == LOCAL {
			self.out.quit = true;
			self.daemon.stopped = true;
		}
	}

	/// Whether this machine's daemon said it stops for its user: the window
	/// neither redials nor starts it again when the connection ends.
	pub(super) const fn daemon_stopped(&self) -> bool {
		self.daemon.stopped
	}

	/// Host `host`'s daemon asks the window to show `what` for its tray:
	/// only this machine's does.
	pub(super) fn hear_show(&mut self, host: HostId, what: Show) {
		if host == LOCAL {
			self.out.shows.push(what);
		}
	}
}
