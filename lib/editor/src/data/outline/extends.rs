//! `tsconfig.json` / `jsconfig.json` `extends`: the `compilerOptions` a
//! config inherits from its base configs on disk, read off the UI thread.
//!
//! A relative `extends` resolves against the config's folder (`.json`
//! added when missing); a package name resolves through `node_modules`
//! folders up the tree (`pkg`, `pkg.json`, `pkg/tsconfig.json`). Bases
//! extend bases; a later entry of an `extends` array and a nearer config
//! win.

use std::{
	path::{Path, PathBuf},
	sync::Arc,
};

use flume::{Receiver, TryRecvError};
use aiden_data::{Format, NodeId, Tree, Value};
use aiden_thread::Wake;

use crate::data::background;

/// How many bases deep `extends` is followed.
const MAX_DEPTH: usize = 8;

/// An option a base config sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Inherited {
	/// The option's key.
	pub key:     String,
	/// Its value there.
	pub value:   Value,
	/// The value as written there (`true`, `"ES2022"`).
	pub literal: String,
	/// The config setting it.
	pub from:    PathBuf,
}

/// The inherited options of one config.
#[derive(Default)]
pub struct Extends {
	waker:   Wake,
	/// The `extends` entries and folder last resolved.
	asked:   Option<(Vec<String>, PathBuf)>,
	/// Resolving.
	reading: Option<Receiver<Vec<Inherited>>>,
	/// The options, base order.
	options: Arc<Vec<Inherited>>,
	/// Their keys (what the rows list).
	keys:    Vec<String>,
}

impl Extends {
	/// An empty state waking the window with `waker`.
	pub fn new(waker: Wake) -> Self {
		Self { waker, ..Self::default() }
	}

	/// Whether file `path` is a TypeScript or JavaScript project config.
	pub fn applies(path: &str) -> bool {
		let name = Path::new(path)
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or("");
		(name.starts_with("tsconfig") || name.starts_with("jsconfig"))
			&& Path::new(name)
				.extension()
				.is_some_and(|e| e.eq_ignore_ascii_case("json"))
	}

	/// Follows `tree`'s `extends` (file `path`) when it changed.
	pub fn update(&mut self, tree: &Tree, path: &str) {
		if !Self::applies(path) {
			return;
		}
		let entries = entries(tree);
		let dir = Path::new(path).parent().map_or_default(Path::to_path_buf);
		if self
			.asked
			.as_ref()
			.is_some_and(|(e, d)| *e == entries && *d == dir)
		{
			return;
		}
		self.asked = Some((entries.clone(), dir.clone()));
		if entries.is_empty() {
			self.reading = None;
			self.options = Arc::default();
			self.keys.clear();
			return;
		}
		self.reading = Some(background(&self.waker, move || {
			let mut out = Vec::new();
			for e in &entries {
				if let Some(base) = resolve(&dir, e) {
					collect(&base, 0, &mut out);
				}
			}
			out
		}));
	}

	/// Applies a finished read; true when the options changed.
	pub fn poll(&mut self) -> bool {
		let Some(rx) = &self.reading else {
			return false;
		};
		match rx.try_recv() {
			Ok(options) => {
				self.reading = None;
				self.keys = options.iter().map(|o| o.key.clone()).collect();
				self.options = Arc::new(options);
				true
			},
			Err(TryRecvError::Disconnected) => {
				self.reading = None;
				false
			},
			Err(TryRecvError::Empty) => false,
		}
	}

	/// Whether no read is out.
	pub const fn settled(&self) -> bool {
		self.reading.is_none()
	}

	/// The inherited options' keys.
	pub fn keys(&self) -> &[String] {
		&self.keys
	}

	/// Inherited option `i`.
	pub fn get(&self, i: usize) -> Option<&Inherited> {
		self.options.get(i)
	}

	/// Where `extends` entry `spec` of the config in `dir` points.
	pub fn target(dir: &Path, spec: &str) -> Option<PathBuf> {
		resolve(dir, spec)
	}
}

/// The `extends` entries of a config's root.
fn entries(tree: &Tree) -> Vec<String> {
	let Some(id) = tree.child(NodeId::ROOT, "extends") else {
		return Vec::new();
	};
	match &tree.node(id).value {
		Value::Str(s) => vec![s.clone()],
		Value::List => tree
			.node(id)
			.children
			.iter()
			.filter_map(|&c| match &tree.node(c).value {
				Value::Str(s) => Some(s.clone()),
				_ => None,
			})
			.collect(),
		_ => Vec::new(),
	}
}

/// The config file `spec` names from a config in `dir`.
fn resolve(dir: &Path, spec: &str) -> Option<PathBuf> {
	let relative =
		spec.starts_with("./") || spec.starts_with("../") || Path::new(spec).is_absolute();
	if relative {
		let p = dir.join(spec);
		return [p.clone(), p.with_extension("json")]
			.into_iter()
			.chain(std::iter::once(p.join("tsconfig.json")))
			.find(|c| c.is_file());
	}
	for base in dir.ancestors() {
		let p = base.join("node_modules").join(spec);
		let found =
			[p.clone(), PathBuf::from(format!("{}.json", p.display())), p.join("tsconfig.json")]
				.into_iter()
				.find(|c| c.is_file());
		if found.is_some() {
			return found;
		}
	}
	None
}

/// Adds the options config `path` sets (after its own bases') to `out`,
/// later ones replacing earlier ones of the same key.
fn collect(path: &Path, depth: usize, out: &mut Vec<Inherited>) {
	if depth >= MAX_DEPTH {
		return;
	}
	let Ok(text) = std::fs::read_to_string(path) else {
		return;
	};
	let tree = aiden_data::parse(Format::Jsonc, &text);
	let dir = path.parent().unwrap_or_else(|| Path::new(""));
	for e in entries(&tree) {
		if let Some(base) = resolve(dir, &e) {
			collect(&base, depth + 1, out);
		}
	}
	let Some(opts) = tree.child(NodeId::ROOT, "compilerOptions") else {
		return;
	};
	for &c in &tree.node(opts).children {
		let node = tree.node(c);
		let Some(key) = node.name() else {
			continue;
		};
		let literal = text.get(node.span.clone()).unwrap_or("").to_owned();
		let item = Inherited {
			key: key.to_owned(),
			value: node.value.clone(),
			literal,
			from: path.to_path_buf(),
		};
		match out.iter_mut().find(|o| o.key == key) {
			Some(o) => *o = item,
			None => out.push(item),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn configs_are_named_so() {
		assert!(Extends::applies("web/tsconfig.json"));
		assert!(Extends::applies("tsconfig.build.json"));
		assert!(Extends::applies("jsconfig.json"));
		assert!(!Extends::applies("package.json"));
	}
}
