//! A plugin's window half messaging its host half on any host
//! (`cx.hosts:send`): the window hands the message to the host's daemon (or
//! this machine's plugins here, [`crate::session::Session::plugin_message`]),
//! the plugin's `message` hooks there answer, and the answer settles the
//! call's awaitable ([`crate::plugins::pending`]). So a window plugin
//! reaches every host's host half, and what runs there (its processes, its
//! panes), without a block parked on each host.

use std::{
	sync::atomic::{AtomicU64, Ordering},
	time::{Duration, Instant},
};

use mlua::{AnyUserData, Lua};

use crate::{session::hosts::HostId, view::Aiden};

/// Sends `data` (JSON) to plugin `plugin`'s host half on host `host`: an
/// awaitable of what its `message` hooks answer, failing with why when the
/// host can't take it, no hook answers, or none does within `timeout_ms`.
pub fn send(
	lua: &Lua,
	app: &mut Aiden,
	host: HostId,
	plugin: &str,
	data: String,
	timeout_ms: u64,
) -> mlua::Result<AnyUserData> {
	static NEXT: AtomicU64 = AtomicU64::new(1);
	let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
	let mut failed = app.session.plugin_message(host, plugin, ticket, data).err();
	let deadline = Instant::now() + Duration::from_millis(timeout_ms);
	super::pending::hold(lua, app, "send", Some(deadline), move |app, _| {
		if let Some(why) = failed.take() {
			return Some(Err(why));
		}
		take(&mut app.session.plugin.message_answers, host, ticket).map(|answer| {
			answer.and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string()))
		})
	})
}

/// The answer to call `ticket` on host `host`, taken out of `answers`.
fn take(
	answers: &mut Vec<(HostId, u64, Result<String, String>)>,
	host: HostId,
	ticket: u64,
) -> Option<Result<String, String>> {
	let at = answers
		.iter()
		.position(|&(h, t, _)| h == host && t == ticket)?;
	Some(answers.remove(at).2)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::session::{MESSAGE_ANSWERS_MAX as ANSWERS_MAX, keep_answer as keep};

	/// An answer reaches only its own call, once; ones nobody waits for
	/// any more don't pile up.
	#[test]
	fn answers_reach_their_call_once() {
		let (a, b): (HostId, HostId) = (1, 2);
		let mut answers = Vec::new();
		keep(&mut answers, a, 7, Ok(String::from("{\"status\":0}")));
		keep(&mut answers, b, 7, Err(String::from("no handler")));
		assert_eq!(take(&mut answers, a, 8), None);
		assert_eq!(take(&mut answers, b, 7), Some(Err(String::from("no handler"))));
		assert_eq!(take(&mut answers, a, 7), Some(Ok(String::from("{\"status\":0}"))));
		assert_eq!(take(&mut answers, a, 7), None);
		for ticket in 0..100 {
			keep(&mut answers, a, ticket, Ok(String::new()));
		}
		assert_eq!(answers.len(), ANSWERS_MAX);
		assert_eq!(take(&mut answers, a, 99), Some(Ok(String::new())));
		assert_eq!(take(&mut answers, a, 0), None, "the oldest went");
	}
}
