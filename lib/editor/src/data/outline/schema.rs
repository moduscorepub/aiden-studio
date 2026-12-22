//! The outline's JSON Schema, found, fetched and checked off the UI thread.
//!
//! The schema is the one the file declares, else the `SchemaStore` catalog's
//! entry for its name; the documents its references reach are fetched too,
//! and each version of the file is validated.
//!
//! Remote documents come through [`aiden_data::net::get`] only, with the
//! [`Net`] the host allows: offline (headless sessions) only cached copies
//! answer, and nothing is fetched without a cache folder. Schemas named by
//! a local path are always read.

use std::{
	path::{Path, PathBuf},
	sync::Arc,
	time::Duration,
};

use flume::{Receiver, TryRecvError};
use serde_json::Value as Json;
use aiden_data::{
	NodeId, Seg, Tree, Value,
	net::{Fetch, get},
	schema::{
		Info, Problem, Schema,
		catalog::{CATALOG_URL, Catalog, declared},
	},
};
use aiden_hash::HashMap;
use aiden_thread::Wake;

use super::model::{ROOT_HASH, SegRef, path_hash, step};
use crate::data::{Net, background};

/// How long a cached catalog answers.
const CATALOG_AGE: Duration = Duration::from_hours(7 * 24);
/// How long a cached schema answers.
const SCHEMA_AGE: Duration = Duration::from_hours(24);
/// Most documents a schema's references may pull in.
const MAX_DOCS: usize = 48;
/// Maps deeper than this get no `Add option…` row.
const OPTION_DEPTH: usize = 4;
/// Most maps asked about unset properties per check.
const OPTION_MAPS: usize = 400;

/// A validation's answer for one version.
#[derive(Debug, Default)]
pub struct Checked {
	/// Every problem, in document order.
	pub problems: Vec<Problem>,
	/// Problems by their path's hash (indices into `problems`).
	pub by_hash:  HashMap<u64, Vec<u32>>,
	/// The document as JSON (what `describe` reads).
	pub instance: Arc<Json>,
	/// Maps (by path hash) with properties the schema names but they lack,
	/// and how many.
	pub options:  HashMap<u64, u32>,
}

/// Where the schema stands.
#[derive(Default)]
pub struct SchemaState {
	waker:         Wake,
	/// The source chosen: a URL or a path.
	source:        Option<String>,
	/// The toolbar chip's label.
	label:         Option<String>,
	/// The compiled schema.
	schema:        Option<Arc<Schema>>,
	/// Fetching and compiling `source`.
	loading:       Option<Receiver<Option<Arc<Schema>>>>,
	/// The catalog, once read.
	catalog:       Option<Arc<Catalog>>,
	/// Reading the catalog.
	cataloging:    Option<Receiver<Option<Catalog>>>,
	/// The catalog was asked for already (answered or failed).
	catalog_asked: bool,
	/// The file's path and what may be fetched, as last shown.
	path:          String,
	net:           Net,
	/// The newest good tree (validated when the schema arrives).
	latest:        Option<Arc<Tree>>,
	/// Validating a tree.
	checking:      Option<Receiver<Checked>>,
	/// A newer tree to validate once the running check ends.
	queued:        bool,
	/// The last validation.
	checked:       Option<Checked>,
}

impl SchemaState {
	/// A schema state waking the window with `waker`.
	pub fn new(waker: Wake) -> Self {
		Self { waker, ..Self::default() }
	}

	/// Takes the good `tree` of `text` (file `path`, fetching as `net`
	/// allows): picks the schema and queues a check.
	pub fn update(&mut self, tree: &Arc<Tree>, text: &str, path: &str, net: &Net) {
		if self.path != path || self.net != *net {
			path.clone_into(&mut self.path);
			self.net = net.clone();
			self.catalog_asked = false;
			self.catalog = None;
		}
		self.latest = Some(Arc::clone(tree));
		let dir = Path::new(path).parent();
		let source = declared(tree, text, dir).map(|s| (label_of(&s), s));
		match source {
			Some((label, url)) => self.choose(url, label),
			None => self.use_catalog(),
		}
		self.check();
	}

	/// Uses the catalog's entry for the file, reading the catalog first.
	fn use_catalog(&mut self) {
		if let Some(catalog) = &self.catalog {
			match catalog.lookup(Path::new(&self.path)) {
				Some(entry) => {
					let (url, label) = (entry.url.clone(), label_of(&entry.name));
					self.choose(url, label);
				},
				None => self.forget(),
			}
			return;
		}
		if self.catalog_asked || self.cataloging.is_some() {
			return;
		}
		let Some(cache) = self.net.cache.clone() else {
			return;
		};
		self.catalog_asked = true;
		let online = self.net.online;
		self.cataloging = Some(background(&self.waker, move || {
			let fetch = Fetch { cache: &cache, max_age: CATALOG_AGE, online };
			match get(CATALOG_URL, fetch) {
				Ok(bytes) => Catalog::parse(&bytes)
					.inspect_err(|error| tracing::warn!(%error, "SchemaStore catalog unreadable"))
					.ok(),
				Err(error) => {
					tracing::debug!(%error, "no SchemaStore catalog");
					None
				},
			}
		}));
	}

	/// Drops the schema (the file names none any more).
	fn forget(&mut self) {
		self.source = None;
		self.label = None;
		self.schema = None;
		self.loading = None;
		self.checked = None;
		self.checking = None;
	}

	/// Uses the schema at `url`, fetching it unless it is the one in use.
	fn choose(&mut self, url: String, label: String) {
		if self.source.as_deref() == Some(url.as_str()) {
			return;
		}
		self.forget();
		let remote = url.starts_with("http://") || url.starts_with("https://");
		let cache = self.net.cache.clone();
		if remote && cache.is_none() {
			return;
		}
		self.source = Some(url.clone());
		self.label = Some(label);
		let online = self.net.online;
		tracing::debug!(%url, "loading schema");
		self.loading = Some(background(&self.waker, move || load(&url, cache.as_deref(), online)));
	}

	/// Validates the newest tree unless a check runs (then once it ends).
	fn check(&mut self) {
		let (Some(schema), Some(tree)) = (self.schema.clone(), self.latest.clone()) else {
			return;
		};
		if self.checking.is_some() {
			self.queued = true;
			return;
		}
		self.queued = false;
		self.checking = Some(background(&self.waker, move || validate(&schema, &tree)));
	}

	/// Applies finished work; true when what the outline shows changed.
	pub fn poll(&mut self) -> bool {
		let mut changed = false;
		if let Some(rx) = &self.cataloging {
			match rx.try_recv() {
				Ok(catalog) => {
					self.cataloging = None;
					if let Some(catalog) = catalog {
						self.catalog = Some(Arc::new(catalog));
						self.use_catalog();
						changed = true;
					}
				},
				Err(TryRecvError::Disconnected) => self.cataloging = None,
				Err(TryRecvError::Empty) => {},
			}
		}
		if let Some(rx) = &self.loading {
			match rx.try_recv() {
				Ok(schema) => {
					self.loading = None;
					match schema {
						Some(schema) => {
							self.schema = Some(schema);
							self.check();
						},
						None => self.label = None,
					}
					changed = true;
				},
				Err(TryRecvError::Disconnected) => {
					self.loading = None;
					self.label = None;
					changed = true;
				},
				Err(TryRecvError::Empty) => {},
			}
		}
		if let Some(rx) = &self.checking {
			match rx.try_recv() {
				Ok(checked) => {
					self.checking = None;
					self.checked = Some(checked);
					changed = true;
					if self.queued {
						self.check();
					}
				},
				Err(TryRecvError::Disconnected) => self.checking = None,
				Err(TryRecvError::Empty) => {},
			}
		}
		changed
	}

	/// Whether nothing is out.
	pub const fn settled(&self) -> bool {
		self.cataloging.is_none() && self.loading.is_none() && self.checking.is_none()
	}

	/// The toolbar chip: the schema's label and the problem count.
	pub fn chip(&self) -> Option<(String, usize)> {
		let label = self.label.clone()?;
		self.schema.as_ref()?;
		Some((label, self.checked.as_ref().map_or(0, |c| c.problems.len())))
	}

	/// The last validation.
	pub const fn checked(&self) -> Option<&Checked> {
		self.checked.as_ref()
	}

	/// The problems at the path hashed `hash`.
	pub fn problems(&self, hash: u64) -> impl Iterator<Item = &Problem> {
		self
			.checked
			.as_ref()
			.and_then(|c| c.by_hash.get(&hash).map(|ix| (c, ix)))
			.into_iter()
			.flat_map(|(c, ix)| ix.iter().map(|&i| &c.problems[i as usize]))
	}

	/// What the schema says about the value at `path`.
	pub fn describe(&self, path: &[Seg]) -> Option<Info> {
		let schema = self.schema.as_ref()?;
		let instance = self.checked.as_ref().map(|c| Arc::clone(&c.instance));
		let instance = instance.unwrap_or_else(|| Arc::new(Json::Null));
		Some(schema.describe(&instance, path))
	}

	/// Whether a schema is in use.
	pub const fn active(&self) -> bool {
		self.schema.is_some()
	}
}

/// A chip label from a schema's URL or catalog name: `tsconfig schema`.
fn label_of(source: &str) -> String {
	let last = source
		.trim_end_matches('/')
		.rsplit(['/', '\\'])
		.next()
		.unwrap_or(source);
	let last = last.split(['?', '#']).next().unwrap_or(last);
	let mut name = last;
	for ext in [".json", ".schema", ".yaml", ".yml"] {
		name = name.strip_suffix(ext).unwrap_or(name);
	}
	let name = if name.is_empty() { last } else { name };
	aiden_i18n::tr!("data_outline.schema_label", name = name)
}

/// Fetches and compiles the schema at `url` with the documents its
/// references reach.
fn load(url: &str, cache: Option<&Path>, online: bool) -> Option<Arc<Schema>> {
	let doc = fetch_json(url, cache, online)?;
	let mut schema = Schema::new(doc, url)
		.inspect_err(|error| tracing::warn!(%error, %url, "schema unusable"))
		.ok()?;
	let mut tried = Vec::new();
	while tried.len() < MAX_DOCS {
		let missing: Vec<String> = schema
			.missing()
			.into_iter()
			.filter(|m| !tried.contains(m))
			.collect();
		if missing.is_empty() {
			break;
		}
		for uri in missing {
			if let Some(doc) = fetch_json(&uri, cache, online)
				&& let Err(error) = schema.add(&uri, doc)
			{
				tracing::debug!(%error, %uri, "referenced schema unusable");
			}
			tried.push(uri);
		}
	}
	Some(Arc::new(schema))
}

/// The JSON document at `url`: a remote one through the cache, a local one
/// from disk.
fn fetch_json(url: &str, cache: Option<&Path>, online: bool) -> Option<Json> {
	let remote = url.starts_with("http://") || url.starts_with("https://");
	let bytes = if remote {
		let fetch = Fetch { cache: cache?, max_age: SCHEMA_AGE, online };
		get(url, fetch)
			.inspect_err(|error| tracing::debug!(%error, %url, "schema not fetched"))
			.ok()?
	} else {
		let path = url
			.strip_prefix("file://")
			.map_or_else(|| PathBuf::from(url), PathBuf::from);
		std::fs::read(&path)
			.inspect_err(|error| tracing::debug!(%error, %url, "schema not read"))
			.ok()?
	};
	serde_json::from_slice(&bytes)
		.or_else(|_| {
			// Schemas written as JSONC or YAML read through aiden-data.
			let text = String::from_utf8_lossy(&bytes);
			let lower = url.to_ascii_lowercase();
			let format = if lower
				.rsplit('.')
				.next()
				.is_some_and(|e| e == "yaml" || e == "yml")
			{
				aiden_data::Format::Yaml
			} else {
				aiden_data::Format::Jsonc
			};
			let tree = aiden_data::parse(format, &text);
			if tree.errors.is_empty() {
				Ok(tree.to_json(NodeId::ROOT))
			} else {
				Err(())
			}
		})
		.ok()
}

/// Validates `tree` against `schema` and finds the maps with unset
/// properties.
fn validate(schema: &Schema, tree: &Tree) -> Checked {
	let instance = tree.to_json(NodeId::ROOT);
	let problems = schema.validate(&instance);
	let mut by_hash: HashMap<u64, Vec<u32>> = HashMap::default();
	for (i, p) in problems.iter().enumerate() {
		by_hash
			.entry(path_hash(&p.path))
			.or_default()
			.push(i as u32);
	}
	let mut options = HashMap::default();
	let mut asked = 0;
	let mut stack = vec![(NodeId::ROOT, ROOT_HASH, 0usize)];
	let mut path = Vec::new();
	while let Some((id, hash, depth)) = stack.pop() {
		let node = tree.node(id);
		if node.value != Value::Map || depth > OPTION_DEPTH || asked >= OPTION_MAPS {
			continue;
		}
		asked += 1;
		path.clear();
		path.extend(tree.path(id));
		let info = schema.describe(&instance, &path);
		let unset = info
			.properties
			.iter()
			.filter(|p| tree.child(id, &p.name).is_none())
			.count();
		if unset > 0 {
			options.insert(hash, unset as u32);
		}
		for (i, &c) in node.children.iter().enumerate() {
			let seg = tree.node(c).name().map_or(SegRef::Index(i), SegRef::Key);
			stack.push((c, step(hash, seg), depth + 1));
		}
	}
	Checked { problems, by_hash, instance: Arc::new(instance), options }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn labels_name_the_schema() {
		assert_eq!(label_of("https://json.schemastore.org/tsconfig.json"), "tsconfig schema");
		assert_eq!(label_of("tsconfig.json"), "tsconfig schema");
		assert_eq!(label_of("./schemas/app.schema.json"), "app schema");
	}
}
