//! The heartbeat: a periodic turn in which Companion goes through
//! `HEARTBEAT.md` and speaks up only when something needs the user.
//!
//! openclaw's contract: a reply that is just [`ACK`] (or [`NO_REPLY`]), or
//! that carries one at its start or end with at most [`ACK_SLACK`]
//! characters beside it, is an all-clear and stays silent; anything else is
//! an alert. Scheduling and run history belong to the task store.

use std::time::Duration;

/// The all-clear reply.
pub const ACK: &str = "HEARTBEAT_OK";

/// The other silent reply (also what a memory flush ends with).
pub const NO_REPLY: &str = "NO_REPLY";

/// Most characters an all-clear may carry beside [`ACK`].
pub const ACK_SLACK: usize = 300;

/// The default interval.
pub const DEFAULT_EVERY: Duration = Duration::from_mins(30);

/// The heartbeat's prompt for `checklist` (`HEARTBEAT.md`).
pub fn prompt(checklist: &str) -> String {
	format!(
		"[heartbeat] Go through the checklist below against the current state of Aiden (read the \
		 blocks it concerns). Recurring checks only; don't revive old tasks from earlier \
		 conversations. If nothing needs the user's attention, reply exactly {ACK}. Otherwise reply \
		 with only the alert, one or two short sentences, and no \
		 {ACK}.\n\n<checklist>\n{checklist}\n</checklist>"
	)
}

/// Whether `reply` is an all-clear (see the module docs).
pub fn is_ack(reply: &str) -> bool {
	let reply = reply.trim();
	if reply.is_empty() || reply == NO_REPLY {
		return true;
	}
	let rest = if let Some(rest) = reply.strip_prefix(ACK) {
		rest
	} else if let Some(rest) = reply.strip_suffix(ACK) {
		rest
	} else {
		return false;
	};
	rest.trim().chars().count() <= ACK_SLACK
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn acks_are_silent_and_alerts_are_not() {
		for silent in [
			"HEARTBEAT_OK",
			"  NO_REPLY ",
			"",
			"HEARTBEAT_OK — all builds green.",
			"Nothing new. HEARTBEAT_OK",
		] {
			assert!(is_ack(silent), "{silent:?} is an all-clear");
		}
		for alert in [
			"The release build in tab 2 failed: missing symbol `foo`.",
			"Build failed. HEARTBEAT_OK is not the answer here, the tests in `cargo` broke",
			&format!("HEARTBEAT_OK {}", "x".repeat(ACK_SLACK + 1)),
		] {
			assert!(!is_ack(alert), "{alert:?} is an alert");
		}
	}
}
