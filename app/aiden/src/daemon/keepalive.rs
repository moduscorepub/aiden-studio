//! Sandbox-scoped keepalive driven only by recent omp output.

use std::time::{Duration, Instant};

use aiden_compute::Error;

const INTERVAL: Duration = Duration::from_secs(300);
const BUSY: Duration = Duration::from_secs(120);

/// The next keeper action, independent of network and daemon state.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
	/// Recent omp output warrants a renewed lease.
	Extend,
	/// No active omp output: leave the existing timeout untouched.
	Idle,
	/// Self-keepalive is unsupported or the sandbox was discarded.
	Stop,
}

/// Decides whether recent omp output warrants extending the machine lease.
pub(super) fn decide(
	now: Instant,
	output: impl IntoIterator<Item = Instant>,
	last: Option<&Result<(), Error>>,
) -> Decision {
	if matches!(last, Some(Err(Error::Unauthorized | Error::NotFound))) {
		return Decision::Stop;
	}
	if output
		.into_iter()
		.any(|at| now.saturating_duration_since(at) <= BUSY)
	{
		Decision::Extend
	} else {
		Decision::Idle
	}
}

/// Starts only when remote boot installed sandbox-scoped credentials.
/// The callback samples the daemon's current omp panes without sharing panes.
pub(super) fn start(sample: impl Fn() -> Option<Decision> + Send + 'static) {
	let path = crate::files::hub::expand_home("~/.config/aiden/machine.json");
	let bytes = match std::fs::read(path) {
		Ok(bytes) => bytes,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
		Err(error) => {
			tracing::debug!(%error, "cannot read machine keepalive credentials");
			return;
		},
	};
	let credentials: super::remote::boot::Keepalive = match serde_json::from_slice(&bytes) {
		Ok(credentials) => credentials,
		Err(error) => {
			tracing::debug!(%error, "cannot decode machine keepalive credentials");
			return;
		},
	};
	let client = aiden_compute::Keepalive::new(
		credentials.api,
		credentials.sandbox,
		credentials.token,
		Duration::from_secs(30),
	);
	if let Err(error) =
		aiden_thread::Builder::new("aiden-machine-keeper", aiden_thread::Qos::Background).spawn(
			move || {
				let mut last = None;
				loop {
					if decide(Instant::now(), [], last.as_ref()) == Decision::Stop {
						tracing::info!(
							"machine keepalive stopped: sandbox absent or self-keepalive unsupported"
						);
						break;
					}
					std::thread::sleep(INTERVAL);
					let Some(decision) = sample() else { break };
					if decision == Decision::Extend {
						let result = client.extend(900);
						if let Err(error) = &result
							&& !matches!(error, Error::Unauthorized | Error::NotFound)
						{
							tracing::debug!(%error, "machine keepalive failed");
						}
						last = Some(result);
					}
				}
			},
		) {
		tracing::debug!(%error, "cannot start machine keeper");
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn decision_table() {
		let now = Instant::now();
		assert_eq!(decide(now, [now], None), Decision::Extend);
		// An unrepresentable past instant is long ago, hence not busy.
		let boundary = now.checked_sub(BUSY);
		assert_eq!(
			decide(now, boundary, None),
			if boundary.is_some() {
				Decision::Extend
			} else {
				Decision::Idle
			},
		);
		let idle = now.checked_sub(BUSY + Duration::from_secs(1));
		assert_eq!(decide(now, idle, None), Decision::Idle);
		assert_eq!(decide(now, [], None), Decision::Idle);
		for error in [Error::Unauthorized, Error::NotFound] {
			assert_eq!(decide(now, [now], Some(&Err(error))), Decision::Stop);
		}
		assert_eq!(decide(now, [now], Some(&Ok(()))), Decision::Extend);
		let transient = Err(Error::Unreachable("offline".into()));
		assert_eq!(decide(now, [now], Some(&transient)), Decision::Extend);
		assert_eq!(decide(now, [], Some(&transient)), Decision::Idle);
	}
}
