use std::collections::VecDeque;

use super::*;
use crate::testutil::{Rng, random_changes};

/// A sequenced change as the hub broadcasts it.
#[derive(Clone)]
struct Edited {
	version: u64,
	origin:  usize,
	seq:     u64,
	changes: ChangeSet,
}

/// One window: its text, sync state and message queues.
struct Replica {
	text: String,
	sync: Client,
	/// Client → hub, in order.
	up:   VecDeque<(u64, u64, ChangeSet)>,
	/// Hub → client, in order.
	down: VecDeque<Edited>,
}

/// The hub: authority text, sequencer, log and per-client dedupe.
struct Hub {
	text:      String,
	server:    Server,
	log:       Vec<Edited>,
	last_seq:  Vec<u64>,
	/// Base of the last change received per client (bases only grow).
	last_base: Vec<u64>,
}

impl Hub {
	fn receive(
		&mut self,
		origin: usize,
		base: u64,
		seq: u64,
		changes: &ChangeSet,
		replicas: &mut [Replica],
	) {
		self.last_base[origin] = base;
		if seq <= self.last_seq[origin] {
			return; // a re-send of a change already sequenced (the replay acks it)
		}
		let (version, c) = self.server.receive(base, changes).expect("valid change");
		c.apply_to_string(&mut self.text);
		self.last_seq[origin] = seq;
		let msg = Edited { version, origin, seq, changes: c };
		self.log.push(msg.clone());
		for r in replicas.iter_mut() {
			r.down.push_back(msg.clone());
		}
	}
}

fn deliver(me: usize, r: &mut Replica, msg: &Edited) {
	if msg.origin == me {
		assert_eq!(r.sync.inflight_seq(), Some(msg.seq));
		r.sync.ack(msg.version);
	} else {
		let local = r
			.sync
			.remote(msg.version, &msg.changes)
			.expect("a replica in step takes every change");
		local.apply_to_string(&mut r.text);
	}
}

#[test]
fn clients_and_server_converge_under_random_interleavings() {
	for seed in 0..60 {
		let mut rng = Rng::new(seed);
		let start = rng.text_below(40);
		let n = 2 + rng.below(3);
		let mut hub = Hub {
			text:      start.clone(),
			server:    Server::new(start.len()),
			log:       Vec::new(),
			last_seq:  vec![0; n],
			last_base: vec![0; n],
		};
		let mut reps: Vec<Replica> = (0..n)
			.map(|_| Replica {
				text: start.clone(),
				sync: Client::new(0),
				up:   VecDeque::new(),
				down: VecDeque::new(),
			})
			.collect();
		for _ in 0..400 {
			let i = rng.below(n);
			match rng.below(6) {
				0 | 1 => {
					let r = &mut reps[i];
					let cs = random_changes(&r.text, &mut rng);
					cs.apply_to_string(&mut r.text);
					r.sync.local(&cs);
				},
				2 => {
					let r = &mut reps[i];
					if let Some(out) = r.sync.send() {
						r.up.push_back((out.base, out.seq, out.changes.clone()));
					}
				},
				3 => {
					if let Some((base, seq, cs)) = reps[i].up.pop_front() {
						hub.receive(i, base, seq, &cs, &mut reps);
					}
				},
				4 => {
					if let Some(msg) = reps[i].down.pop_front() {
						deliver(i, &mut reps[i], &msg);
					}
				},
				_ if rng.one_in(8) => {
					// Reconnect: both directions lose what was in transit; the
					// hub replays what the client has not seen, the client
					// re-sends its change in flight.
					let r = &mut reps[i];
					r.up.clear();
					r.down.clear();
					let acked = r.sync.version();
					r.down
						.extend(hub.log.iter().filter(|m| m.version > acked).cloned());
					if let Some(out) = r.sync.resend_from_acked() {
						r.up.push_back((out.base, out.seq, out.changes.clone()));
					}
				},
				_ => {},
			}
			hub.server
				.trim(hub.last_base.iter().copied().min().unwrap());
		}
		// Quiesce.
		loop {
			let mut busy = false;
			for i in 0..n {
				let r = &mut reps[i];
				if let Some(out) = r.sync.send() {
					r.up.push_back((out.base, out.seq, out.changes.clone()));
				}
				loop {
					let Some((base, seq, cs)) = reps[i].up.pop_front() else {
						break;
					};
					hub.receive(i, base, seq, &cs, &mut reps);
					busy = true;
				}
			}
			for (i, r) in reps.iter_mut().enumerate() {
				while let Some(msg) = r.down.pop_front() {
					deliver(i, r, &msg);
					busy = true;
				}
			}
			if !busy && reps.iter().all(|r| r.sync.is_synced()) {
				break;
			}
		}
		for r in &reps {
			assert_eq!(r.text, hub.text, "seed {seed}");
			assert_eq!(r.sync.version(), hub.server.version());
		}
	}
}

#[test]
fn a_remote_change_against_another_text_leaves_the_replica_untouched() {
	let mut c = Client::new(0);
	c.local(&ChangeSet::insert(4, 4, "!"));
	let out = c.send().expect("pending goes out");
	assert_eq!(out.seq, 1);
	assert!(c.remote(1, &ChangeSet::insert(7, 0, "x")).is_none(), "base 7 does not fit base 4");
	assert_eq!(c.version(), 0, "an unfit change is not taken");
	assert_eq!(c.inflight(), Some(&ChangeSet::insert(4, 4, "!")));
	let fit = c
		.remote(1, &ChangeSet::insert(4, 0, "x"))
		.expect("same base");
	assert_eq!(fit, ChangeSet::insert(5, 0, "x"));
	assert_eq!(c.version(), 1);
}

#[test]
fn server_rejects_bad_bases_and_passes_current_changes_through() {
	let mut s = Server::new(3);
	let cs = ChangeSet::insert(3, 1, "x");
	assert_eq!(
		s.receive(0, &cs),
		Ok((1, cs.clone())),
		"a change at the current version is unchanged"
	);
	assert_eq!(s.receive(5, &cs), Err(OtError::Future { base: 5, version: 1 }));
	assert_eq!(s.receive(1, &cs), Err(OtError::BaseLen { expected: 4, actual: 3 }));
	let (v, c) = s.receive(0, &ChangeSet::insert(3, 1, "y")).unwrap();
	assert_eq!(v, 2);
	assert_eq!(c, ChangeSet::insert(4, 2, "y"), "the later change loses the tie");
	s.trim(2);
	assert_eq!(s.receive(1, &ChangeSet::new(4)), Err(OtError::Stale { base: 1, oldest: 2 }));
}
