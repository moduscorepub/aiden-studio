//! Rate-limits failed authentication per source network.
//!
//! After
//! [`MAX_FAILURES`] failures within [`WINDOW`], new connections from that
//! network are refused until the window passes. An IPv4 address is its own
//! network; IPv6 sources count per `/64` (one host can pick a fresh address
//! in its prefix for every attempt), IPv4-mapped IPv6 as IPv4. Above that,
//! [`GLOBAL_FAILURES`] failures within [`WINDOW`] from anywhere refuse every
//! new connection until the window passes: a botnet spread over many
//! networks is slowed as a whole, at the price of locking everyone out
//! while it lasts.
//!
//! A node runtime also counts a refused node by its id ([`Source::Node`]):
//! peers behind one NAT share an address. Ids cost nothing to make, so for
//! them the global budget is the real bound.

use std::{
	collections::HashMap,
	net::IpAddr,
	time::{Duration, Instant},
};

/// Failures a network may have within [`WINDOW`].
pub const MAX_FAILURES: u32 = 5;
/// Failures everyone together may have within [`WINDOW`].
pub const GLOBAL_FAILURES: u32 = 256;
/// How long failures count.
pub const WINDOW: Duration = Duration::from_secs(60);
/// Networks tracked at most (the oldest are forgotten beyond it).
pub const MAX_TRACKED: usize = 4096;

/// Where failures come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
	/// A direct connection's address.
	Ip(IpAddr),
	/// A node's id, proven by its handshake.
	Node(crate::NodeId),
}

impl From<IpAddr> for Source {
	fn from(ip: IpAddr) -> Self {
		Self::Ip(ip)
	}
}

/// What failures from `source` count against.
///
/// The IPv4 address, the IPv6
/// `/64`, or the node's id. A relayed peer's synthetic address
/// ([`crate::relay::is_relayed_ip`]) counts as itself: it stands for one
/// node, and every relayed peer shares its `/64`.
pub fn network(source: Source) -> Source {
	match source {
		Source::Ip(ip) if crate::relay::is_relayed_ip(ip) => Source::Ip(ip.to_canonical()),
		Source::Ip(ip) => Source::Ip(match ip.to_canonical() {
			IpAddr::V4(v4) => IpAddr::V4(v4),
			IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) & !u128::from(u64::MAX)).into()),
		}),
		Source::Node(id) => Source::Node(id),
	}
}

/// Failures by network, and in total.
#[derive(Debug, Default)]
pub struct Limiter {
	/// Failure count and when the first counted one happened, by network.
	failures: HashMap<Source, (u32, Instant)>,
	/// Every failure's count and since when.
	global:   Option<(u32, Instant)>,
}

impl Limiter {
	/// Whether the global budget is spent at `now`, refusing everyone.
	pub fn exhausted(&mut self, now: Instant) -> bool {
		match self.global {
			Some((_, since)) if now.duration_since(since) >= WINDOW => {
				self.global = None;
				false
			},
			Some((count, _)) => count >= GLOBAL_FAILURES,
			None => false,
		}
	}

	/// Whether a connection from `source` is refused at `now`.
	pub fn blocked(&mut self, source: Source, now: Instant) -> bool {
		if self.exhausted(now) {
			return true;
		}
		let net = network(source);
		match self.failures.get(&net) {
			Some(&(_, since)) if now.duration_since(since) >= WINDOW => {
				self.failures.remove(&net);
				false
			},
			Some(&(count, _)) => count >= MAX_FAILURES,
			None => false,
		}
	}

	/// Counts a failure at `now` against the global budget.
	fn fail_globally(&mut self, now: Instant) {
		let global = self.global.get_or_insert((0, now));
		if now.duration_since(global.1) >= WINDOW {
			*global = (0, now);
		}
		global.0 = global.0.saturating_add(1);
	}

	/// Counts a failure from `source` at `now`.
	pub fn fail(&mut self, source: Source, now: Instant) {
		self.fail_globally(now);
		let net = network(source);
		if self.failures.len() >= MAX_TRACKED && !self.failures.contains_key(&net) {
			self
				.failures
				.retain(|_, &mut (_, since)| now.duration_since(since) < WINDOW);
			if self.failures.len() >= MAX_TRACKED
				&& let Some(oldest) = self
					.failures
					.iter()
					.min_by_key(|(_, (_, since))| *since)
					.map(|(source, _)| *source)
			{
				self.failures.remove(&oldest);
			}
		}
		let entry = self.failures.entry(net).or_insert((0, now));
		if now.duration_since(entry.1) >= WINDOW {
			*entry = (0, now);
		}
		entry.0 = entry.0.saturating_add(1);
	}

	/// Forgets `source`'s network's failures (it authenticated).
	pub fn succeed(&mut self, source: Source) {
		self.failures.remove(&network(source));
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The address `text` as a source.
	fn ip(text: &str) -> Source {
		Source::Ip(text.parse().expect("ip"))
	}

	#[test]
	fn repeated_failures_block_an_address_for_the_window() {
		let mut limiter = Limiter::default();
		let (bad, good) = (ip("10.0.0.1"), ip("10.0.0.2"));
		let t0 = Instant::now();
		for _ in 0..MAX_FAILURES - 1 {
			limiter.fail(bad, t0);
		}
		assert!(!limiter.blocked(bad, t0), "one failure short");
		limiter.fail(bad, t0);
		assert!(limiter.blocked(bad, t0 + Duration::from_secs(1)));
		assert!(!limiter.blocked(good, t0), "others are unaffected");
		assert!(!limiter.blocked(bad, t0 + WINDOW), "the window passes");
		limiter.fail(bad, t0 + WINDOW);
		assert!(!limiter.blocked(bad, t0 + WINDOW), "counting starts over");
		limiter.succeed(bad);
		assert!(limiter.failures.is_empty());
	}

	#[test]
	fn ipv6_addresses_in_one_prefix_share_a_limit() {
		let mut limiter = Limiter::default();
		let t0 = Instant::now();
		for i in 0..MAX_FAILURES {
			limiter.fail(ip(&format!("2001:db8:1:2::{:x}", i + 1)), t0);
		}
		assert!(limiter.blocked(ip("2001:db8:1:2:ffff:1:2:3"), t0), "a new address in the same /64");
		assert!(!limiter.blocked(ip("2001:db8:1:3::1"), t0), "the next /64 is another network");
		// IPv4-mapped sources count as the IPv4 address.
		for _ in 0..MAX_FAILURES {
			limiter.fail(ip("::ffff:192.0.2.7"), t0);
		}
		assert!(limiter.blocked(ip("192.0.2.7"), t0));
		assert!(!limiter.blocked(ip("192.0.2.8"), t0), "IPv4 counts per address");
	}

	#[test]
	fn failures_from_everywhere_exhaust_a_global_budget() {
		let mut limiter = Limiter::default();
		let t0 = Instant::now();
		for i in 0..GLOBAL_FAILURES {
			let [a, b] = u16::try_from(i).expect("small").to_be_bytes();
			limiter.fail(IpAddr::from([198, 51, a, b]).into(), t0);
		}
		let stranger = ip("203.0.113.1");
		assert!(limiter.blocked(stranger, t0), "the budget is spent for everyone");
		assert!(
			limiter.blocked(Source::Node(crate::NodeId::Hybrid([7; 32])), t0),
			"nodes counted by id too"
		);
		assert!(!limiter.blocked(stranger, t0 + WINDOW), "until the window passes");
	}
}
