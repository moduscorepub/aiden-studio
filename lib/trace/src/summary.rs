//! Summaries: what a background profile keeps of its window instead of a
//! trace ([`crate::profile::start_summary`]).
//!
//! A summary records what a profile records (every span of our targets and
//! the stacks the sampler takes of the threads that ran), but its writer
//! folds them in memory as they come, so a window of seconds costs a few
//! hash-map updates per span and sample and no file: per thread role, each
//! span callsite's calls, total and self time, and each distinct stack's
//! samples, merged by function once the window ends ([`Summary`]). Events,
//! span fields and counters are not recorded.
//!
//! Threads sharing a name up to a trailing number (a pool's `frag-planner-0`
//! … `frag-planner-3`) add up under one role (`frag-planner-*`).

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use aiden_hash::HashMap;
use tracing::Metadata;

use crate::{
	profile::{Kind, Mark},
	sample::Samples,
};

/// How often stacks are sampled: a sample stands for this much of a
/// thread's running time.
pub const SAMPLE_INTERVAL: Duration = crate::sample::INTERVAL;

/// What a summary recording saw ([`crate::profile::Summarizing::wait`]).
#[derive(Clone, Debug, Default)]
pub struct Summary {
	/// How long it recorded.
	pub wall:    Duration,
	/// The call frames [`Stack::frames`] name by index.
	pub frames:  Vec<Frame>,
	/// One entry per thread role, by name.
	pub threads: Vec<Thread>,
}

/// A function stacks ran in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Frame {
	/// Its symbol, demangled; the offset in its module (`0x1a2b`) where the
	/// module has no symbols (a shipped executable), or the address outside
	/// every module.
	pub function: Box<str>,
	/// The module's file name (`aiden`, `libsystem_kernel.dylib`); empty
	/// outside every module.
	pub module:   Box<str>,
}

/// One thread role's time.
#[derive(Clone, Debug, Default)]
pub struct Thread {
	/// The thread's name with a trailing number folded into `*`
	/// (`frag-planner-*`, `thread *`); the UI thread is `main`.
	pub name:    String,
	/// Stack samples taken: one per [`SAMPLE_INTERVAL`] the thread ran.
	pub samples: u64,
	/// The samples whose innermost frame is not a blocking wait ([`waits`]).
	pub busy:    u64,
	/// Spans that closed during the recording, by callsite, most self time
	/// first.
	pub spans:   Vec<Span>,
	/// Distinct stacks, most samples first.
	pub stacks:  Vec<Stack>,
}

/// One span callsite's time.
#[derive(Clone, Debug)]
pub struct Span {
	/// Its target (`aiden_ui::frame`).
	pub target: &'static str,
	/// Its name (`style`).
	pub name:   &'static str,
	/// Times it was entered and left.
	pub count:  u64,
	/// Time inside it.
	pub total:  Duration,
	/// [`Self::total`] minus the time of spans nested in it.
	pub own:    Duration,
}

/// A stack and how often it was sampled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
	/// Indices into [`Summary::frames`], outermost first.
	pub frames:  Vec<u32>,
	/// Samples that caught it.
	pub samples: u64,
}

/// Whether `function` is a blocking wait: a stack ending there is a thread
/// waiting (for an event, a lock, a timer), not working.
///
/// Covers the Apple and Linux names; Windows stacks carry offsets, not
/// names, and never match.
pub fn waits(function: &str) -> bool {
	const WAITS: &[&str] = &[
		// Apple: Mach messages (run loops), condition variables and
		// semaphores, sleeps, kqueues, poll and select.
		"mach_msg2_trap",
		"mach_msg_trap",
		"mach_msg_overwrite_trap",
		"semaphore_wait_trap",
		"semaphore_timedwait_trap",
		"__psynch_cvwait",
		"__psynch_mutexwait",
		"__semwait_signal",
		"__ulock_wait",
		"__ulock_wait2",
		"__workq_kernreturn",
		"kevent",
		"kevent64",
		"kevent_id",
		"kevent_qos",
		"__select",
		"__pselect",
		"poll",
		"__sigsuspend",
		// Linux: std parks through `syscall(SYS_futex)`; epoll, poll and
		// sleeps.
		"syscall",
		"__futex_abstimed_wait_common",
		"__futex_abstimed_wait_common64",
		"epoll_wait",
		"epoll_pwait",
		"epoll_pwait2",
		"ppoll",
		"select",
		"nanosleep",
		"clock_nanosleep",
		"__clock_nanosleep",
		"pthread_cond_wait",
		"pthread_cond_timedwait",
	];
	WAITS.contains(&function)
}

/// A summary being folded ([`crate::profile`]'s summary writer).
pub(crate) struct Builder {
	/// When it started ([`crate::profile::now`]): earlier marks and stacks
	/// belong to a previous recording.
	from:  u64,
	/// Each thread's spans, by thread id.
	lanes: HashMap<u64, Lane>,
	/// Thread names by id: a lane's own, else the sampler's.
	names: HashMap<u64, Arc<str>>,
	/// Each thread's sampled stacks, by thread id.
	trees: HashMap<u64, Tree>,
}

/// One thread's spans.
#[derive(Default)]
struct Lane {
	/// Spans entered and not left yet, innermost last.
	open: Vec<Open>,
	/// Spans left, by callsite ([`key`]).
	done: HashMap<usize, Time>,
}

/// A span entered.
struct Open {
	meta:   &'static Metadata<'static>,
	/// When ([`crate::profile::now`]).
	at:     u64,
	/// Time (ns) of the spans nested in it so far.
	nested: u64,
}

/// A callsite's time so far (ns).
struct Time {
	meta:  &'static Metadata<'static>,
	count: u64,
	total: u64,
	own:   u64,
}

/// One thread's stacks as a call tree: shared prefixes stored once, each
/// sample counted at its innermost node.
#[derive(Default)]
struct Tree {
	/// Node ids (from 1) by parent node (0 for none) and address.
	nodes: HashMap<(u32, usize), u32>,
	/// Each node's parent and address, by id − 1.
	links: Vec<(u32, usize)>,
	/// Samples ending at each node, by id − 1.
	hits:  Vec<u64>,
}

impl Builder {
	/// A summary starting at `from` ([`crate::profile::now`]).
	pub(crate) fn new(from: u64) -> Self {
		Self { from, lanes: HashMap::default(), names: HashMap::default(), trees: HashMap::default() }
	}

	/// Folds thread `tid`'s (called `name`) marks, oldest first.
	pub(crate) fn marks(&mut self, tid: u64, name: &str, marks: &[Mark]) {
		if self.names.get(&tid).is_none_or(|known| **known != *name) {
			self.names.insert(tid, name.into());
		}
		let lane = self.lanes.entry(tid).or_default();
		for mark in marks.iter().filter(|mark| mark.at >= self.from) {
			match mark.kind {
				Kind::Begin(meta, _) => lane.open.push(Open { meta, at: mark.at, nested: 0 }),
				// A span entered before the summary started is not timed.
				Kind::End(_) => {
					let Some(open) = lane.open.pop() else {
						continue;
					};
					let total = mark.at.saturating_sub(open.at);
					if let Some(parent) = lane.open.last_mut() {
						parent.nested += total;
					}
					let time = lane.done.entry(key(open.meta)).or_insert(Time {
						meta:  open.meta,
						count: 0,
						total: 0,
						own:   0,
					});
					time.count += 1;
					time.total += total;
					time.own += total.saturating_sub(open.nested);
				},
				Kind::Event(..) | Kind::Counter(..) => {},
			}
		}
	}

	/// Folds the stacks `samples` took.
	pub(crate) fn samples(&mut self, samples: &Samples) {
		for (tid, name) in &samples.names {
			self
				.names
				.entry(*tid)
				.or_insert_with(|| name.as_str().into());
		}
		for stack in samples.stacks.iter().filter(|s| s.at >= self.from) {
			let tree = self.trees.entry(stack.tid).or_default();
			let mut parent = 0;
			// Outermost first.
			for &address in samples.frames_of(stack).iter().rev() {
				let next = u32::try_from(tree.links.len() + 1).unwrap_or(u32::MAX);
				parent = *tree.nodes.entry((parent, address)).or_insert_with(|| {
					tree.links.push((parent, address));
					tree.hits.push(0);
					next
				});
			}
			if let Some(hits) = parent
				.checked_sub(1)
				.and_then(|i| tree.hits.get_mut(i as usize))
			{
				*hits += 1;
			}
		}
	}

	/// The samples taken of thread `tid` so far.
	#[cfg(test)]
	pub(crate) fn sampled(&self, tid: u64) -> u64 {
		self
			.trees
			.get(&tid)
			.map_or(0, |tree| tree.hits.iter().sum())
	}

	/// The summary, ending at `to` ([`crate::profile::now`]): spans by
	/// callsite and stacks by function, per thread role. Names every
	/// address ([`crate::sample::symbol`]), which takes a while for a
	/// window's thousands: call it off the threads that matter.
	pub(crate) fn finish(self, to: u64) -> Summary {
		let Self { from, lanes, names, trees } = self;
		let role_of = |tid: u64| {
			fold(
				&names
					.get(&tid)
					.map_or_else(|| format!("thread {tid}"), |name| name.to_string()),
			)
		};
		let mut roles: BTreeMap<String, Role> = BTreeMap::new();
		for (tid, lane) in lanes {
			let role = roles.entry(role_of(tid)).or_default();
			for (key, time) in lane.done {
				let into = role.spans.entry(key).or_insert(Time {
					meta:  time.meta,
					count: 0,
					total: 0,
					own:   0,
				});
				into.count += time.count;
				into.total += time.total;
				into.own += time.own;
			}
		}
		let mut frames = Frames::default();
		let mut path = Vec::new();
		for (tid, tree) in trees {
			let role = roles.entry(role_of(tid)).or_default();
			for (i, &hits) in tree.hits.iter().enumerate() {
				if hits == 0 {
					continue;
				}
				path.clear();
				let mut node = u32::try_from(i + 1).unwrap_or(u32::MAX);
				while let Some(&(parent, address)) =
					node.checked_sub(1).and_then(|i| tree.links.get(i as usize))
				{
					// Innermost first: the interrupted instruction's address
					// names itself, a return address its call (one byte
					// back).
					let address = if path.is_empty() {
						address
					} else {
						address.saturating_sub(1)
					};
					path.push(frames.of(address));
					node = parent;
				}
				path.reverse();
				*role.stacks.entry(path.clone()).or_default() += hits;
			}
		}
		let threads = roles
			.into_iter()
			.map(|(name, role)| role.thread(name, &frames.list))
			.collect();
		Summary { wall: Duration::from_nanos(to.saturating_sub(from)), frames: frames.list, threads }
	}
}

/// One thread role's spans and stacks while [`Builder::finish`] merges
/// them.
#[derive(Default)]
struct Role {
	spans:  HashMap<usize, Time>,
	stacks: HashMap<Vec<u32>, u64>,
}

impl Role {
	fn thread(self, name: String, frames: &[Frame]) -> Thread {
		let mut spans: Vec<Span> = self
			.spans
			.into_values()
			.map(|time| Span {
				target: time.meta.target(),
				name:   time.meta.name(),
				count:  time.count,
				total:  Duration::from_nanos(time.total),
				own:    Duration::from_nanos(time.own),
			})
			.collect();
		spans.sort_unstable_by(|a, b| b.own.cmp(&a.own).then(a.name.cmp(b.name)));
		let mut stacks: Vec<Stack> = self
			.stacks
			.into_iter()
			.map(|(frames, samples)| Stack { frames, samples })
			.collect();
		stacks.sort_unstable_by(|a, b| {
			b.samples
				.cmp(&a.samples)
				.then_with(|| a.frames.cmp(&b.frames))
		});
		let samples = stacks.iter().map(|s| s.samples).sum();
		let busy = stacks
			.iter()
			.filter(|s| {
				!s.frames
					.last()
					.and_then(|&i| frames.get(i as usize))
					.is_some_and(|frame| waits(&frame.function))
			})
			.map(|s| s.samples)
			.sum();
		Thread { name, samples, busy, spans, stacks }
	}
}

/// The call frames of a summary's stacks, each named once.
#[derive(Default)]
struct Frames {
	list:       Vec<Frame>,
	by_address: HashMap<usize, u32>,
	by_frame:   HashMap<Frame, u32>,
}

impl Frames {
	/// The index of the function at `address`, naming it the first time.
	fn of(&mut self, address: usize) -> u32 {
		if let Some(&i) = self.by_address.get(&address) {
			return i;
		}
		let frame = match crate::sample::symbol(address) {
			Some(symbol) => Frame {
				function: symbol
					.name
					.unwrap_or_else(|| format!("{:#x}", symbol.offset))
					.into(),
				module:   symbol.module.into(),
			},
			None => Frame { function: format!("{address:#x}").into(), module: "".into() },
		};
		let next = u32::try_from(self.list.len()).unwrap_or(u32::MAX);
		let i = *self.by_frame.entry(frame).or_insert_with_key(|frame| {
			self.list.push(frame.clone());
			next
		});
		self.by_address.insert(address, i);
		i
	}
}

/// A callsite's identity: its metadata is static.
fn key(meta: &'static Metadata<'static>) -> usize {
	std::ptr::from_ref(meta).addr()
}

/// `name` with a trailing number after `-`, `_`, `#` or a space folded into
/// `*`, so a pool's threads share one role.
fn fold(name: &str) -> String {
	let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
	if stem.len() < name.len() && stem.ends_with(['-', '_', '#', ' ']) {
		format!("{stem}*")
	} else {
		name.to_owned()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pools_fold_into_one_role() {
		assert_eq!(fold("frag-planner-3"), "frag-planner-*");
		assert_eq!(fold("thread 63485074"), "thread *");
		assert_eq!(fold("main"), "main");
		// A number that is the name's own (an address) stays.
		assert_eq!(fold("aiden-remote-100.97.175.76"), "aiden-remote-100.97.175.76");
		assert_eq!(fold("ipv6"), "ipv6");
	}
}
