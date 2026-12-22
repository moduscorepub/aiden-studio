//! Relayed control lines: `aiden ctl` in a pane of this machine's daemon
//! drives the window showing it. The daemon relays each line
//! ([`crate::daemon::client::Update::ControlCall`]) only to windows that
//! said they run them ([`Session::enable_control_routes`]); the session
//! sends it as a [`aiden_harness::control::Request`] along the window's
//! control source ([`crate::daemon::ctl::PANE`]) and sends the window's
//! reply line back.

use aiden_harness::control::Request;

use super::{
	Session,
	hosts::{HostId, LOCAL},
};
use crate::daemon::client::Client;

impl Session {
	/// Takes relayed control lines from this machine's daemon, now and on
	/// every later attach; never from another host's. The view calls it
	/// once it runs control lines and adds the lines it returns as its
	/// window's control source (`None` once they flow already).
	#[cfg(desktop)]
	pub(crate) fn enable_control_routes(&mut self) -> Option<flume::Receiver<Request>> {
		let lines = self.daemon.enable_control_routes()?;
		if let Some(client) = self.host(LOCAL).and_then(|h| h.link.client()) {
			client.take_controls();
		}
		Some(lines)
	}

	/// Tells this machine's daemon, as host `host` attaches through
	/// `client`, that this window runs control lines when it does.
	pub(super) fn offer_controls(&self, host: HostId, client: &Client) {
		if host == LOCAL && self.daemon.control_calls.is_some() {
			client.take_controls();
		}
	}

	/// Sends control line `line` host `host`'s daemon relayed through
	/// `client` as call `call` over connection `conn` to the window, and
	/// wakes it; its reply goes back while `client` still holds
	/// that connection (a reconnected daemon numbers calls afresh). Only
	/// this machine's daemon drives this window: another host's is dropped.
	pub(super) fn hear_control_call(
		&self,
		host: HostId,
		client: &Client,
		(call, conn): (u64, u64),
		line: String,
	) {
		if host != LOCAL {
			tracing::warn!(host, call, "dropped a control line from a remote host");
			return;
		}
		let Some(calls) = &self.daemon.control_calls else {
			let why = "the window does not run commands yet".to_owned();
			client.answer_control(call, aiden_harness::control::reply(Err(why)));
			return;
		};
		let (reply, answer) = flume::bounded::<String>(1);
		let answering = client.clone();
		let spawned = aiden_thread::Builder::new("aiden-control-answer", aiden_thread::Qos::User)
			.spawn(move || {
				if let Ok(reply) = answer.recv()
					&& answering.conn_id() == conn
				{
					answering.answer_control(call, reply);
				}
			});
		if let Err(error) = spawned {
			tracing::warn!(%error, call, "could not start a control answer thread");
			let why = aiden_i18n::tr!(
				"cli.session_control.the_window_could_not_take_the_command",
				error = aiden_i18n::Arg::display(&error),
			);
			client.answer_control(call, aiden_harness::control::reply(Err(why)));
			return;
		}
		if calls.send(Request { line, reply }).is_err() {
			let why = "the window no longer runs commands".to_owned();
			client.answer_control(call, aiden_harness::control::reply(Err(why)));
			return;
		}
		// The harness owns the request queue, not a document consumer.
		if let Some(bus) = &self.wakes.bus {
			bus.wake_window();
		} else {
			self.wakes.wake.wake();
		}
	}
}
