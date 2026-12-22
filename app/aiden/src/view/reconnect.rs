//! Carries the window's daemon sessions over to a host's new connection:
//! each host the session attached afresh
//! ([`crate::session::Outbox::take_reattached`]) hands its client to every
//! owner keeping sessions there.

use super::Aiden;

/// Hands each freshly attached host's client to every owner that keeps
/// daemon sessions on it, so none waits on a connection that is gone.
pub fn poll(app: &mut Aiden) {
	for host in app.session.out.take_reattached() {
		let Some(client) = app
			.session
			.host(host)
			.and_then(|h| h.link.client())
			.cloned()
		else {
			continue;
		};
		super::companion::brain::reattach(app, host, &client);
		super::notebook::reattach(app, host, &client);
		super::procs::reattach(app, host, &client);
		super::profiler::reattach(app, host, &client);
		super::screen::reattach(app, host, &client);
		super::tabcard::reattach(app, host, &client);
		super::widgets::reattach(app, host, &client);
		super::sqlite::reattach(app, host, &client);
		crate::filetree::reattach(&mut app.session, host, &client);
	}
}
