//! State a client left behind, parked for its reconnect to adopt: each
//! entry keeps what it sent while nobody listened ([`Backlog`]) and is
//! retired once its time to live runs out or newer entries push it out.

use std::{
	collections::{HashMap, VecDeque},
	hash::Hash,
	time::{Duration, Instant},
};

use bytes::Bytes;

/// Output sent while nobody listened: `(seq, bytes)` pairs, oldest first,
/// bounded by a byte cap.
#[derive(Debug)]
pub struct Backlog {
	/// The kept pairs, oldest first.
	ring:       VecDeque<(u64, Bytes)>,
	/// Bytes in `ring`.
	size:       usize,
	/// The most bytes kept.
	cap:        usize,
	/// Whether anything was dropped: adoption must then answer Lost.
	overflowed: bool,
}

impl Backlog {
	/// An empty backlog keeping at most `cap` bytes.
	pub const fn new(cap: usize) -> Self {
		Self { ring: VecDeque::new(), size: 0, cap, overflowed: false }
	}

	/// Keeps `bytes` sent as `seq`, dropping the oldest pairs past the cap.
	pub fn push(&mut self, seq: u64, bytes: Bytes) {
		self.size += bytes.len();
		self.ring.push_back((seq, bytes));
		while self.size > self.cap {
			let Some((_, old)) = self.ring.pop_front() else {
				break;
			};
			self.size -= old.len();
			self.overflowed = true;
		}
	}

	/// The kept pairs sent after `seen`, oldest first.
	pub fn after(&self, seen: u64) -> impl Iterator<Item = &(u64, Bytes)> {
		self.ring.iter().filter(move |(seq, _)| *seq > seen)
	}

	/// Whether the cap dropped output, so a resume would miss some.
	pub const fn overflowed(&self) -> bool {
		self.overflowed
	}
}

/// One parked entry.
#[derive(Debug)]
struct Entry<T> {
	/// The parked value.
	value:   T,
	/// What it sent since parking.
	backlog: Backlog,
	/// When it was parked.
	at:      Instant,
}

/// Values parked by key, each for at most `ttl`, at most `cap` at once.
#[derive(Debug)]
pub struct Parked<K: Eq + Hash, T> {
	/// The entries.
	entries: HashMap<K, Entry<T>>,
	/// How long an entry waits for adoption.
	ttl:     Duration,
	/// The most entries kept.
	cap:     usize,
}

impl<K: Eq + Hash + Clone, T> Parked<K, T> {
	/// An empty lot keeping entries `ttl` long, at most `cap` of them.
	pub fn new(ttl: Duration, cap: usize) -> Self {
		Self { entries: HashMap::new(), ttl, cap }
	}

	/// Parks `value` under `key` with its `backlog`; returns what the caller
	/// must retire: a value `key` already held, else the oldest entry when
	/// the cap is exceeded.
	pub fn park(&mut self, key: K, value: T, backlog: Backlog) -> Option<T> {
		let entry = Entry { value, backlog, at: Instant::now() };
		if let Some(old) = self.entries.insert(key, entry) {
			return Some(old.value);
		}
		if self.entries.len() <= self.cap {
			return None;
		}
		let oldest = self
			.entries
			.iter()
			.min_by_key(|(_, e)| e.at)
			.map(|(k, _)| k.clone())?;
		self.entries.remove(&oldest).map(|e| e.value)
	}

	/// Parks `value` under `key` like [`Self::park`], except that past the
	/// cap the oldest entry `precious` doesn't hold for goes first, the
	/// oldest of all only when every entry is precious.
	pub fn park_sparing(
		&mut self,
		key: K,
		value: T,
		backlog: Backlog,
		precious: impl Fn(&T) -> bool,
	) -> Option<T> {
		let entry = Entry { value, backlog, at: Instant::now() };
		if let Some(old) = self.entries.insert(key, entry) {
			return Some(old.value);
		}
		if self.entries.len() <= self.cap {
			return None;
		}
		let victim = self
			.entries
			.iter()
			.filter(|(_, e)| !precious(&e.value))
			.min_by_key(|(_, e)| e.at)
			.or_else(|| self.entries.iter().min_by_key(|(_, e)| e.at))
			.map(|(k, _)| k.clone())?;
		self.entries.remove(&victim).map(|e| e.value)
	}

	/// Takes the value parked under `key` with its backlog.
	pub fn adopt(&mut self, key: &K) -> Option<(T, Backlog)> {
		self.entries.remove(key).map(|e| (e.value, e.backlog))
	}

	/// The backlog of the value parked under `key`, to keep its output.
	#[cfg(test)]
	pub fn backlog(&mut self, key: &K) -> Option<&mut Backlog> {
		self.entries.get_mut(key).map(|e| &mut e.backlog)
	}

	/// The value parked under `key` and its backlog, for a parked value
	/// that keeps producing output (a kernel running on).
	pub fn get_mut(&mut self, key: &K) -> Option<(&mut T, &mut Backlog)> {
		self
			.entries
			.get_mut(key)
			.map(|e| (&mut e.value, &mut e.backlog))
	}

	/// Removes and returns the values parked longer than the ttl at `now`.
	pub fn sweep(&mut self, now: Instant) -> Vec<T> {
		let ttl = self.ttl;
		let expired: Vec<K> = self
			.entries
			.iter()
			.filter(|(_, e)| now.saturating_duration_since(e.at) >= ttl)
			.map(|(k, _)| k.clone())
			.collect();
		expired
			.iter()
			.filter_map(|k| self.entries.remove(k))
			.map(|e| e.value)
			.collect()
	}

	/// How many values are parked.
	#[cfg(test)]
	pub fn len(&self) -> usize {
		self.entries.len()
	}

	/// Whether nothing is parked.
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn adopt_returns_the_value_and_the_backlog_after_seen() {
		let mut lot = Parked::new(Duration::from_secs(60), 4);
		let mut backlog = Backlog::new(1024);
		for seq in 1..=3 {
			backlog.push(seq, Bytes::from(vec![seq as u8]));
		}
		assert!(lot.park("a", 7, backlog).is_none());
		let (value, backlog) = lot.adopt(&"a").expect("parked");
		assert_eq!(value, 7);
		let seqs: Vec<u64> = backlog.after(1).map(|(seq, _)| *seq).collect();
		assert_eq!(seqs, [2, 3]);
		assert!(!backlog.overflowed());
		assert!(lot.adopt(&"a").is_none());
	}

	#[test]
	fn sweep_retires_entries_past_the_ttl() {
		let mut lot = Parked::new(Duration::from_secs(5), 4);
		lot.park("a", 1, Backlog::new(16));
		assert!(lot.sweep(Instant::now()).is_empty());
		assert_eq!(lot.sweep(Instant::now() + Duration::from_secs(6)), [1]);
		assert_eq!(lot.len(), 0);
	}

	#[test]
	fn the_cap_evicts_the_oldest() {
		let mut lot = Parked::new(Duration::from_secs(60), 2);
		lot.park("a", 1, Backlog::new(16));
		std::thread::sleep(Duration::from_millis(2));
		lot.park("b", 2, Backlog::new(16));
		std::thread::sleep(Duration::from_millis(2));
		assert_eq!(lot.park("c", 3, Backlog::new(16)), Some(1));
		assert_eq!(lot.len(), 2);
		assert!(lot.adopt(&"a").is_none());
	}

	#[test]
	fn sparing_evicts_the_oldest_ordinary_entry_first() {
		let mut lot = Parked::new(Duration::from_secs(60), 2);
		lot.park_sparing("a", 1, Backlog::new(16), |v| *v < 10);
		std::thread::sleep(Duration::from_millis(2));
		lot.park_sparing("b", 20, Backlog::new(16), |v| *v < 10);
		std::thread::sleep(Duration::from_millis(2));
		assert_eq!(lot.park_sparing("c", 3, Backlog::new(16), |v| *v < 10), Some(20));
		std::thread::sleep(Duration::from_millis(2));
		assert_eq!(lot.park_sparing("d", 4, Backlog::new(16), |v| *v < 10), Some(1));
		assert_eq!(lot.len(), 2);
	}

	#[test]
	fn overflow_is_flagged() {
		let mut backlog = Backlog::new(4);
		backlog.push(1, Bytes::from_static(b"abc"));
		assert!(!backlog.overflowed());
		backlog.push(2, Bytes::from_static(b"de"));
		assert!(backlog.overflowed());
		assert_eq!(backlog.after(0).map(|(seq, _)| *seq).collect::<Vec<_>>(), [2]);
	}
}
