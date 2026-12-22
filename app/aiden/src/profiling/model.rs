//! The profile model: interned frames, weighted call stacks, and the call
//! trees and function tables a flame graph is drawn from.

use std::{collections::HashMap, ops::Range};

use super::symbol;

/// What a profile says about its recording.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
	/// The process's name.
	pub process:       String,
	/// Its id.
	pub pid:           u32,
	/// Its executable, when the tool said.
	pub path:          Option<String>,
	/// What sampled it: `sample`, `perf`, `dbghelp`.
	pub tool:          String,
	/// Time between samples in µs (0: unknown).
	pub interval_us:   u64,
	/// How long it was sampled in ms (0: unknown).
	pub duration_ms:   u64,
	/// Stack weights are elapsed microseconds rather than sample counts.
	pub time_weighted: bool,
	/// When sampling started, as the tool wrote it.
	pub started:       Option<String>,
}

/// A function (or a bare code address) stacks pass through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
	/// Its name, demangled.
	pub name:   String,
	/// The binary it is in ([`Profile::modules`] index).
	pub module: Option<u32>,
	/// A blocking wait (a thread parked in the kernel): [`Shape::hide_idle`]
	/// drops the samples that end in one.
	pub idle:   bool,
}

/// Samples that caught a thread in the same call stack, or their elapsed time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
	/// The thread ([`Profile::threads`] index).
	pub thread: u32,
	/// Its frames in [`Profile::calls`], outermost first.
	calls:      Range<u32>,
	/// Sample count, or microseconds when [`Meta::time_weighted`] is true.
	pub weight: u64,
}

/// A recorded profile: every distinct call stack of every thread with how
/// many samples caught it.
#[derive(Clone, Debug, Default)]
pub struct Profile {
	/// About the recording.
	pub meta:    Meta,
	/// The binaries frames are in.
	pub modules: Vec<String>,
	/// Every function seen.
	pub frames:  Vec<Frame>,
	/// Thread names.
	pub threads: Vec<String>,
	/// The stacks.
	pub stacks:  Vec<Stack>,
	/// Every stack's frames, back to back.
	calls:       Vec<u32>,
}

/// How a [`Tree`] or a function table shows a profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shape {
	/// One thread alone; `None`: every thread, each under a node of its own.
	pub thread:    Option<u32>,
	/// Leaves out samples that caught a thread parked in a blocking wait.
	pub hide_idle: bool,
	/// Bottom up: the innermost functions at the root, their callers under
	/// them.
	pub inverted:  bool,
}

/// What a [`Tree`] node stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Label {
	/// Every sample shown.
	Root,
	/// A thread ([`Profile::threads`] index).
	Thread(u32),
	/// A function ([`Profile::frames`] index).
	Frame(u32),
}

/// One node of a [`Tree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
	/// What it stands for.
	pub label:    Label,
	/// Its parent (the root is its own).
	pub parent:   u32,
	/// Levels under the root.
	pub depth:    u32,
	/// Samples through it.
	pub total:    u64,
	/// Samples that ended in it (self time).
	pub own:      u64,
	/// Samples left of it on its level: its left edge, the root's width
	/// being [`Node::total`] of node 0.
	pub start:    u64,
	/// Its children, heaviest first (the flame graph's left-heavy order).
	pub children: Vec<u32>,
}

/// A call tree of a [`Profile`] in a [`Shape`]; node 0 is the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
	/// The nodes, parents before children.
	pub nodes:  Vec<Node>,
	/// What it shows.
	pub shape:  Shape,
	/// Samples left out as idle.
	pub hidden: u64,
	/// The deepest node's depth.
	pub depth:  u32,
}

/// One function's share of a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
	/// The function ([`Profile::frames`] index).
	pub frame: u32,
	/// Samples that ended in it.
	pub own:   u64,
	/// Samples with it anywhere on the stack (once per stack however often
	/// it recurses).
	pub total: u64,
}

impl Profile {
	/// `stack`'s frames, outermost first.
	pub fn calls(&self, stack: &Stack) -> &[u32] {
		&self.calls[stack.calls.start as usize..stack.calls.end as usize]
	}

	/// Total sample count, or microseconds when [`Meta::time_weighted`] is true.
	pub fn samples(&self) -> u64 {
		self.stacks.iter().map(|s| s.weight).sum()
	}

	/// The samples of each thread, by [`Profile::threads`] index.
	pub fn thread_samples(&self) -> Vec<u64> {
		let mut samples = vec![0; self.threads.len()];
		for stack in &self.stacks {
			samples[stack.thread as usize] += stack.weight;
		}
		samples
	}

	/// The binary `frame` is in.
	pub fn module(&self, frame: u32) -> Option<&str> {
		let module = self.frames.get(frame as usize)?.module?;
		self.modules.get(module as usize).map(String::as_str)
	}

	/// Whether `stack` is shown in `shape`.
	fn shows(&self, stack: &Stack, shape: Shape) -> bool {
		if shape.thread.is_some_and(|t| t != stack.thread) {
			return false;
		}
		!(shape.hide_idle && self.idle(stack))
	}

	/// Whether `stack` ends in a blocking wait.
	fn idle(&self, stack: &Stack) -> bool {
		self
			.calls(stack)
			.last()
			.is_some_and(|&f| self.frames[f as usize].idle)
	}

	/// The call tree of the stacks `shape` shows: every thread under the
	/// root unless one is picked, then the calls top down (or, inverted,
	/// the innermost functions first and their callers under them).
	/// Siblings are ordered heaviest first.
	pub fn tree(&self, shape: Shape) -> Tree {
		let _span = tracing::debug_span!("profile_tree", stacks = self.stacks.len()).entered();
		let mut nodes = vec![Node {
			label:    Label::Root,
			parent:   0,
			depth:    0,
			total:    0,
			own:      0,
			start:    0,
			children: Vec::new(),
		}];
		let mut index: HashMap<(u32, Label), u32> = HashMap::new();
		let mut hidden = 0;
		let mut path: Vec<Label> = Vec::new();
		for stack in &self.stacks {
			if shape.thread.is_some_and(|t| t != stack.thread) {
				continue;
			}
			if shape.hide_idle && self.idle(stack) {
				hidden += stack.weight;
				continue;
			}
			path.clear();
			let calls = self.calls(stack).iter().map(|&f| Label::Frame(f));
			if shape.inverted {
				path.extend(calls.rev());
			} else {
				path.extend(calls);
			}
			if shape.thread.is_none() {
				let thread = Label::Thread(stack.thread);
				if shape.inverted {
					path.push(thread);
				} else {
					path.insert(0, thread);
				}
			}
			let mut at = 0u32;
			nodes[0].total += stack.weight;
			for &label in &path {
				let next = *index.entry((at, label)).or_insert_with(|| {
					let id = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
					let depth = nodes[at as usize].depth + 1;
					nodes.push(Node {
						label,
						parent: at,
						depth,
						total: 0,
						own: 0,
						start: 0,
						children: Vec::new(),
					});
					nodes[at as usize].children.push(id);
					id
				});
				nodes[next as usize].total += stack.weight;
				at = next;
			}
			nodes[at as usize].own += stack.weight;
		}
		// Heaviest first, ties in a stable order; then each child's left edge.
		let mut depth = 0;
		for i in 0..nodes.len() {
			let mut children = std::mem::take(&mut nodes[i].children);
			children.sort_by(|&a, &b| {
				let (a, b) = (&nodes[a as usize], &nodes[b as usize]);
				b.total.cmp(&a.total).then(a.label.cmp(&b.label))
			});
			let mut start = nodes[i].start;
			for &c in &children {
				let child = &mut nodes[c as usize];
				child.start = start;
				start += child.total;
				depth = depth.max(child.depth);
			}
			nodes[i].children = children;
		}
		Tree { nodes, shape, hidden, depth }
	}

	/// Every function the stacks `shape` shows pass through, the most self
	/// time first.
	pub fn functions(&self, shape: Shape) -> Vec<Function> {
		let mut own = vec![0u64; self.frames.len()];
		let mut total = vec![0u64; self.frames.len()];
		// The stack each function was last counted in: recursion counts once.
		let mut seen = vec![usize::MAX; self.frames.len()];
		for (i, stack) in self.stacks.iter().enumerate() {
			if !self.shows(stack, shape) {
				continue;
			}
			let calls = self.calls(stack);
			if let Some(&leaf) = calls.last() {
				own[leaf as usize] += stack.weight;
			}
			for &f in calls {
				if seen[f as usize] != i {
					seen[f as usize] = i;
					total[f as usize] += stack.weight;
				}
			}
		}
		let mut functions: Vec<Function> = (0..self.frames.len())
			.filter(|&f| total[f] > 0)
			.map(|f| Function {
				frame: u32::try_from(f).unwrap_or(u32::MAX),
				own:   own[f],
				total: total[f],
			})
			.collect();
		functions.sort_by(|a, b| {
			b.own
				.cmp(&a.own)
				.then(b.total.cmp(&a.total))
				.then(a.frame.cmp(&b.frame))
		});
		functions
	}

	/// Samples that end in a blocking wait among those of `thread` (every
	/// thread: `None`).
	pub fn idle_samples(&self, thread: Option<u32>) -> u64 {
		self
			.stacks
			.iter()
			.filter(|s| thread.is_none_or(|t| t == s.thread) && self.idle(s))
			.map(|s| s.weight)
			.sum()
	}
}

impl Tree {
	/// The nodes from the root down to `node`.
	pub fn path(&self, node: u32) -> Vec<u32> {
		let mut path = vec![node];
		let mut at = node;
		while at != 0 {
			at = self.nodes[at as usize].parent;
			path.push(at);
		}
		path.reverse();
		path
	}

	/// The labels from under the root down to `node`: where it is, to find
	/// it again in another tree of the same profile ([`Tree::find`]).
	pub fn labels(&self, node: u32) -> Vec<Label> {
		self
			.path(node)
			.into_iter()
			.skip(1)
			.map(|n| self.nodes[n as usize].label)
			.collect()
	}

	/// The node at `labels` ([`Tree::labels`]), or the deepest one on the
	/// way there.
	pub fn find(&self, labels: &[Label]) -> u32 {
		let mut at = 0;
		for label in labels {
			let next = self.nodes[at as usize]
				.children
				.iter()
				.copied()
				.find(|&c| self.nodes[c as usize].label == *label);
			match next {
				Some(next) => at = next,
				None => break,
			}
		}
		at
	}
}

/// Builds a [`Profile`] as a parser reads it: frames and threads are
/// interned by name, names demangled once.
pub struct Builder {
	/// The profile so far.
	profile: Profile,
	/// Frames by raw symbol and module.
	frames:  HashMap<(String, Option<u32>), u32>,
	/// Modules by name.
	modules: HashMap<String, u32>,
	/// Threads by name.
	threads: HashMap<String, u32>,
}

impl Builder {
	/// An empty profile described by `meta`.
	pub fn new(meta: Meta) -> Self {
		Self {
			profile: Profile { meta, ..Profile::default() },
			frames:  HashMap::new(),
			modules: HashMap::new(),
			threads: HashMap::new(),
		}
	}

	/// What the profile says about its recording, to fill in as a header
	/// is read.
	pub const fn meta_mut(&mut self) -> &mut Meta {
		&mut self.profile.meta
	}

	/// The frame for `symbol` (raw, demangled here) in `module`.
	pub fn frame(&mut self, symbol: &str, module: Option<&str>) -> u32 {
		let module = module.filter(|m| !m.is_empty()).map(|m| self.module(m));
		if let Some(&id) = self.frames.get(&(symbol.to_owned(), module)) {
			return id;
		}
		let id = u32::try_from(self.profile.frames.len()).unwrap_or(u32::MAX);
		let name = symbol::demangle(symbol).into_owned();
		let idle = symbol::is_idle(&name);
		self.profile.frames.push(Frame { name, module, idle });
		self.frames.insert((symbol.to_owned(), module), id);
		id
	}

	/// The module named `name`.
	fn module(&mut self, name: &str) -> u32 {
		if let Some(&id) = self.modules.get(name) {
			return id;
		}
		let id = u32::try_from(self.profile.modules.len()).unwrap_or(u32::MAX);
		self.profile.modules.push(name.to_owned());
		self.modules.insert(name.to_owned(), id);
		id
	}

	/// The thread named `name`.
	pub fn thread(&mut self, name: &str) -> u32 {
		if let Some(&id) = self.threads.get(name) {
			return id;
		}
		let id = u32::try_from(self.profile.threads.len()).unwrap_or(u32::MAX);
		self.profile.threads.push(name.to_owned());
		self.threads.insert(name.to_owned(), id);
		id
	}

	/// Adds `weight` samples of `thread` in `calls` (frames, outermost
	/// first); empty stacks and weightless ones are skipped.
	pub fn stack(&mut self, thread: u32, calls: &[u32], weight: u64) {
		if calls.is_empty() || weight == 0 {
			return;
		}
		let start = u32::try_from(self.profile.calls.len()).unwrap_or(u32::MAX);
		self.profile.calls.extend_from_slice(calls);
		let end = u32::try_from(self.profile.calls.len()).unwrap_or(u32::MAX);
		self
			.profile
			.stacks
			.push(Stack { thread, calls: start..end, weight });
	}

	/// The profile.
	pub fn finish(self) -> Profile {
		self.profile
	}
}
