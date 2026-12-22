//! The session's half of bundled views (`view::bundled`): which connection a
//! host's view goes over, and frames coming back from it.
use super::{Session, hosts::HostId};
#[cfg(wasm)]
use crate::daemon::client::Client;

impl Session {
	/// The connection to `host` and its id at the daemon, while one stands.
	/// A view sends its model only over this route: the host whose data it
	/// shows.
	#[cfg(wasm)]
	pub(crate) fn bundled_route(&self, host: HostId) -> Option<(Client, u64)> {
		let client = self.host(host)?.link.client()?.clone();
		let conn = client.conn_id();
		Some((client, conn))
	}

	/// A bundled view's frame from `host`.
	pub(super) fn hear_bundled_frame(&mut self, host: HostId, view: u64, packet: &[u8]) {
		match aiden_extensions::replica::ViewFrame::decode(packet) {
			Ok(frame) => crate::view::bundled::deliver(host, view, frame),
			Err(error) => tracing::warn!(host, view, %error, "invalid bundled view frame"),
		}
	}
}
