//! Composition: layer stacks (sublayers with offsets) and prim indices that
//! order every opinion on a prim by LIVRPS strength — local opinions, then
//! inherits, variants, references, payloads (all loaded), and specializes
//! weakest of all — recursively, with ancestral arcs carried down to
//! descendants as Pcp does.
//!
//! A prim index is a tree of nodes: each a site (layer stack and path in
//! it) reached by an arc from its parent node. Siblings are ordered by arc
//! type, then by the namespace depth that introduced them (deeper is
//! stronger), then as authored; the strength order is a depth-first walk,
//! specializes moved last. Variant selections are looked up in the whole
//! index (strongest first) once every other arc has been expanded; without
//! an authored selection a variant set contributes nothing (USD's fallback
//! is no variant). Instanceable prims compose their descendants from their
//! arcs only: local opinions below an instance are ignored, as USD's
//! prototypes do.

use std::{borrow::Cow, rc::Rc};

use aiden_hash::{HashMap, HashSet};

use super::{
	layer::{Elem, Layer, ListOp, Name, Names, PrimSpec, Reference, Value, field, parse_path},
	parse_layer,
};
use crate::{
	Input,
	usdz::{Asset, Resolver, anchor},
};

/// Most nodes one prim index holds (runaway or hostile arcs stop there).
const MAX_NODES: usize = 512;

/// Deepest chain of arcs (and sublayers).
const MAX_ARC_DEPTH: usize = 48;

/// Deepest namespace composed (hostile paths must not exhaust the stack).
pub const MAX_DEPTH: usize = 256;

/// Maps a layer's time codes onto its parent's: `offset + scale · t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMap {
	/// Added after scaling.
	pub offset: f64,
	/// Multiplies the layer's times.
	pub scale:  f64,
}

impl TimeMap {
	/// Times unchanged.
	pub const IDENTITY: Self = Self { offset: 0.0, scale: 1.0 };

	/// This map after `inner` (inner maps first).
	pub fn then(self, inner: Self) -> Self {
		Self { offset: self.offset + self.scale * inner.offset, scale: self.scale * inner.scale }
	}

	/// The layer time showing at stage time `t`.
	pub fn to_layer(self, t: f64) -> f64 {
		if self.scale == 0.0 {
			t - self.offset
		} else {
			(t - self.offset) / self.scale
		}
	}
}

/// A parsed layer and where it came from.
pub struct Loaded {
	/// Its specs.
	pub layer: Layer,
	/// Its identifier: relative asset paths anchor to it.
	pub id:    String,
	/// Time codes per second.
	tcps:      f64,
}

/// A layer and its sublayers, strongest first, each with its time map.
pub struct Stack {
	/// (layer, time map to the stack's root).
	pub layers: Vec<(u32, TimeMap)>,
}

/// How a node joins the prim index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArcKind {
	/// The stage's own opinions.
	Root,
	/// `inherits`.
	Inherit,
	/// A selected variant.
	Variant,
	/// `references`.
	Reference,
	/// `payload`.
	Payload,
	/// `specializes`.
	Specialize,
}

impl ArcKind {
	/// Rank among sibling arcs (LIVRPS).
	const fn rank(self) -> u8 {
		match self {
			Self::Root => 0,
			Self::Inherit => 1,
			Self::Variant => 2,
			Self::Reference => 3,
			Self::Payload => 4,
			Self::Specialize => 5,
		}
	}
}

/// "No parent".
const NONE: u32 = u32::MAX;

/// One site of a prim index.
#[derive(Clone, Debug)]
pub struct Node {
	/// Its layer stack.
	pub stack: u32,
	/// The prim's path in that stack (variant selections included).
	site:      Vec<Elem>,
	/// The prim specs at the site: (layer, spec, time map to the stage).
	pub specs: Vec<(u32, u32, TimeMap)>,
	/// How it joined.
	pub arc:   ArcKind,
	/// Namespace depth of the prim whose arc introduced it.
	depth:     u32,
	/// Introduction order among its siblings.
	order:     u32,
	/// Parent node (NONE for the root).
	parent:    u32,
	/// Child nodes.
	children:  Vec<u32>,
	/// The arc maps paths under `src` (this node's namespace) …
	src:       Vec<Name>,
	/// … to paths under `dst` (the parent node's namespace).
	dst:       Vec<Name>,
	/// Its time map to the stage.
	time:      TimeMap,
	/// Local opinions below an instance: ignored.
	inert:     bool,
	/// Direct arcs at this level evaluated.
	expanded:  bool,
	/// Variant sets at this level evaluated.
	variants:  bool,
}

/// An opinion on a prim: a spec and how it got there.
#[derive(Clone, Copy, Debug)]
pub struct Opinion {
	/// The layer.
	pub layer: u32,
	/// The prim spec in it.
	pub spec:  u32,
	/// The index node it came through.
	pub node:  u32,
	/// Its time map to the stage.
	pub time:  TimeMap,
}

/// A composed prim: its nodes and its opinions, strongest first.
#[derive(Clone, Debug)]
pub struct Index {
	/// Nodes; 0 is the root.
	pub nodes:    Vec<Node>,
	/// Every spec, strongest first.
	pub opinions: Vec<Opinion>,
}

/// A relationship target or connection source in stage namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
	/// The prim.
	pub prim: Vec<Name>,
	/// The property, if the path names one.
	pub prop: Option<Box<str>>,
}

/// A resolved attribute value and the layer that authored it (asset paths
/// anchor there).
pub struct Attr<'s> {
	/// The value.
	pub value: Cow<'s, Value>,
	/// The authoring layer.
	pub layer: u32,
}

/// Layers, stacks and composition state of one stage.
pub struct Stage<'r, 'a> {
	/// Finds layers and assets.
	resolver:     &'r Resolver<'a>,
	/// Interned names.
	pub names:    Names,
	/// Layers by number.
	pub layers:   Vec<Loaded>,
	/// Layer number by identifier (None: unavailable).
	layer_ids:    HashMap<String, Option<u32>>,
	/// Layer stacks by number; 0 the root's.
	stacks:       Vec<Stack>,
	/// Stack by root layer.
	stack_of:     HashMap<u32, u32>,
	/// Files to fetch.
	pub requires: Vec<String>,
	/// Arcs and layers that could not be used.
	pub skipped:  usize,
	/// The stage time sampled values show (`startTimeCode`), or None: the
	/// earliest sample.
	pub time:     Option<f64>,
	/// Prim indices looked up by path.
	cache:        HashMap<Vec<Name>, Option<Rc<Index>>>,
}

impl<'r, 'a> Stage<'r, 'a> {
	/// A stage whose root layer `layer` (identified as `id`) is parsed.
	pub fn new(resolver: &'r Resolver<'a>, names: Names, layer: Layer, id: &str) -> Self {
		let mut stage = Self {
			resolver,
			names,
			layers: Vec::new(),
			layer_ids: HashMap::default(),
			stacks: Vec::new(),
			stack_of: HashMap::default(),
			requires: Vec::new(),
			skipped: 0,
			time: None,
			cache: HashMap::default(),
		};
		stage.time = field(layer.meta(), "startTimeCode").and_then(Value::real);
		let tcps = rate(&layer);
		stage.layers.push(Loaded { layer, id: id.to_owned(), tcps });
		stage.layer_ids.insert(id.to_owned(), Some(0));
		stage.stack(0);
		stage
	}

	/// The root layer's metadata.
	pub fn root_meta(&self) -> &super::layer::Fields {
		self.layers[0].layer.meta()
	}

	/// The layer `id` names, loaded on first use; None (requires or skipped
	/// counted) when unavailable.
	fn load(&mut self, id: &str) -> Option<u32> {
		if id.is_empty() {
			self.skipped += 1;
			return None;
		}
		if let Some(&known) = self.layer_ids.get(id) {
			return known;
		}
		let loaded = match self.resolver.fetch(id) {
			Asset::Found { id: real, bytes } => match self.layer_ids.get(&real) {
				Some(&known) => known,
				None => match parse_layer(&bytes, Input::Complete, &mut self.names) {
					Ok((layer, skipped)) => {
						self.skipped += skipped;
						let tcps = rate(&layer);
						let n = self.layers.len() as u32;
						self.layers.push(Loaded { layer, id: real.clone(), tcps });
						self.layer_ids.insert(real, Some(n));
						Some(n)
					},
					Err(error) => {
						tracing::debug!(%error, layer = %real, "usd layer unreadable");
						self.skipped += 1;
						self.layer_ids.insert(real, None);
						None
					},
				},
			},
			Asset::Absent => {
				self.skipped += 1;
				None
			},
			Asset::Unknown(path) => {
				if !self.requires.contains(&path) {
					self.requires.push(path);
				}
				None
			},
		};
		self.layer_ids.insert(id.to_owned(), loaded);
		loaded
	}

	/// The layer asset path `asset` written in layer `from` names: anchored
	/// to `from`, else — a search path (`dir/file.usd`, not `./` or `../`)
	/// the viewer could not read there — anchored to the root layer, as
	/// USD's resolver searches.
	fn load_asset(&mut self, from: u32, asset: &str) -> Option<u32> {
		let from_id = self.layers[from as usize].id.clone();
		let pending = self.requires.len();
		let found = self.load(&anchor(&from_id, asset));
		if found.is_some() || from == 0 || self.requires.len() != pending || !search_path(asset) {
			return found;
		}
		let root = anchor(&self.layers[0].id, asset);
		if root == anchor(&from_id, asset) {
			return None;
		}
		let found = self.load(&root);
		if found.is_some() {
			// The first try's absence lost nothing.
			self.skipped = self.skipped.saturating_sub(1);
		}
		found
	}

	/// The layer stack rooted at `root`, built on first use.
	fn stack(&mut self, root: u32) -> u32 {
		if let Some(&s) = self.stack_of.get(&root) {
			return s;
		}
		let mut layers = Vec::new();
		self.collect(root, TimeMap::IDENTITY, &mut layers, 0);
		let id = self.stacks.len() as u32;
		self.stacks.push(Stack { layers });
		self.stack_of.insert(root, id);
		id
	}

	/// Adds `layer` and its sublayers (strongest first) to `out`.
	fn collect(&mut self, layer: u32, map: TimeMap, out: &mut Vec<(u32, TimeMap)>, depth: usize) {
		if depth > MAX_ARC_DEPTH || out.iter().any(|&(l, _)| l == layer) {
			return;
		}
		out.push((layer, map));
		let loaded = &self.layers[layer as usize];
		let meta = loaded.layer.meta();
		let subs: Vec<Box<str>> = field(meta, "subLayers")
			.and_then(Value::tokens)
			.map_or_default(Cow::into_owned);
		let offsets = match field(meta, "subLayerOffsets") {
			Some(Value::Offsets(o)) => o.clone(),
			_ => Vec::new(),
		};
		let tcps = loaded.tcps;
		for (i, sub) in subs.iter().enumerate() {
			let Some(l) = self.load_asset(layer, sub) else {
				continue;
			};
			let (offset, scale) = offsets.get(i).copied().unwrap_or((0.0, 1.0));
			let ratio = tcps / self.layers[l as usize].tcps;
			let m = map.then(TimeMap { offset, scale: scale * ratio });
			self.collect(l, m, out, depth + 1);
		}
	}

	/// The prim spec of an opinion.
	pub fn spec(&self, layer: u32, spec: u32) -> &PrimSpec {
		&self.layers[layer as usize].layer.specs[spec as usize]
	}

	/// The specs at `site` in `stack`, each with its time map after `time`.
	fn specs_at(&self, stack: u32, site: &[Elem], time: TimeMap) -> Vec<(u32, u32, TimeMap)> {
		let mut out = Vec::new();
		for &(layer, map) in &self.stacks[stack as usize].layers {
			let l = &self.layers[layer as usize].layer;
			let mut spec = Some(0u32);
			for e in site {
				spec = spec.and_then(|s| match *e {
					Elem::Prim(n) => l.children.get(&(s, n)).copied(),
					Elem::Variant(set, v) => l.find_variant(s, set, v),
				});
			}
			if let Some(spec) = spec {
				out.push((layer, spec, time.then(map)));
			}
		}
		out
	}

	/// The pseudo-root's index.
	pub fn root_index(&self) -> Index {
		let specs = self.specs_at(0, &[], TimeMap::IDENTITY);
		let node = Node {
			stack: 0,
			site: Vec::new(),
			specs,
			arc: ArcKind::Root,
			depth: 0,
			order: 0,
			parent: NONE,
			children: Vec::new(),
			src: Vec::new(),
			dst: Vec::new(),
			time: TimeMap::IDENTITY,
			inert: false,
			expanded: true,
			variants: true,
		};
		let mut index = Index { nodes: vec![node], opinions: Vec::new() };
		index.opinions = opinions(&index);
		index
	}

	/// The index of child `name` of the prim `parent` indexes (at namespace
	/// `depth`), or None when no opinion defines it. Below an instance
	/// (`instance`), local opinions are ignored.
	pub fn child(
		&mut self,
		parent: &Index,
		name: Name,
		depth: u32,
		instance: bool,
	) -> Option<Index> {
		let mut nodes = Vec::with_capacity(parent.nodes.len());
		for n in &parent.nodes {
			let mut site = Vec::with_capacity(n.site.len() + 1);
			site.extend_from_slice(&n.site);
			site.push(Elem::Prim(name));
			let specs = n
				.specs
				.iter()
				.filter_map(|&(l, s, m)| {
					self.layers[l as usize]
						.layer
						.children
						.get(&(s, name))
						.map(|&c| (l, c, m))
				})
				.collect();
			nodes.push(Node {
				site,
				specs,
				inert: n.inert || (instance && n.arc == ArcKind::Root),
				expanded: false,
				variants: false,
				..n.clone()
			});
		}
		let mut index = Index { nodes, opinions: Vec::new() };
		self.complete(&mut index, depth);
		prune(&mut index);
		index.opinions = opinions(&index);
		if index.opinions.is_empty() {
			return None;
		}
		Some(index)
	}

	/// Expands every arc of the index until nothing changes: direct arcs
	/// first, then variant selections (strongest node first).
	fn complete(&mut self, index: &mut Index, depth: u32) {
		loop {
			let mut i = 0;
			while i < index.nodes.len() {
				if !index.nodes[i].expanded {
					index.nodes[i].expanded = true;
					self.expand(index, i, depth);
				}
				i += 1;
			}
			let order = strength(&index.nodes);
			let mut added = false;
			for &i in &order {
				let i = i as usize;
				if index.nodes[i].variants {
					continue;
				}
				index.nodes[i].variants = true;
				if self.expand_variants(index, &order, i, depth) {
					added = true;
					break;
				}
			}
			if !added {
				return;
			}
		}
	}

	/// The composed list op `key` (paths or tokens) over `specs`, weakest
	/// first.
	fn compose_tokens(&self, specs: &[(u32, u32, TimeMap)], key: &str) -> Vec<Box<str>> {
		let mut list = Vec::new();
		for &(l, s, _) in specs.iter().rev() {
			match field(&self.spec(l, s).fields, key) {
				Some(Value::TokenOp(op) | Value::PathOp(op)) => op.apply(&mut list, |a, b| a == b),
				Some(Value::Tokens(t) | Value::Paths(t)) => list.clone_from(t),
				Some(Value::Token(t) | Value::Path(t)) => list = vec![t.clone()],
				_ => {},
			}
		}
		list
	}

	/// The composed references (or payloads) over `specs`, each with the
	/// layer that authored it.
	fn compose_refs(&self, specs: &[(u32, u32, TimeMap)], key: &str) -> Vec<(Reference, u32)> {
		let mut list: Vec<(Reference, u32)> = Vec::new();
		for &(l, s, _) in specs.iter().rev() {
			if let Some(Value::RefOp(op)) = field(&self.spec(l, s).fields, key) {
				let op = op.clone().map(|r| (r, l));
				op.apply(&mut list, |a, b| a.0.asset == b.0.asset && a.0.path == b.0.path);
			}
		}
		list
	}

	/// Adds the direct inherits, specializes, references and payloads of
	/// node `i`.
	fn expand(&mut self, index: &mut Index, i: usize, depth: u32) {
		if index.nodes[i].specs.is_empty() {
			return;
		}
		let specs = index.nodes[i].specs.clone();
		let here = strip(&index.nodes[i].site);
		for (key, kind) in [("inheritPaths", ArcKind::Inherit), ("specializes", ArcKind::Specialize)]
		{
			for path in self.compose_tokens(&specs, key) {
				let Some(target) = parse_path(&path, &mut self.names) else {
					self.skipped += 1;
					continue;
				};
				let site = anchor_path(&here, target.up, target.absolute, &target.elems);
				self.class_arc(index, i, kind, site, depth);
			}
		}
		for (key, kind) in [("references", ArcKind::Reference), ("payload", ArcKind::Payload)] {
			for (reference, layer) in self.compose_refs(&specs, key) {
				self.reference_arc(index, i, kind, &reference, layer, depth);
			}
		}
	}

	/// An inherit or specialize arc from node `i` to `site` in its stack,
	/// plus the implied inherit of the same class in the root layer stack.
	fn class_arc(&self, index: &mut Index, i: usize, kind: ArcKind, site: Vec<Elem>, depth: u32) {
		let node = &index.nodes[i];
		let (stack, time, dst) = (node.stack, node.time, strip(&node.site));
		let src = strip(&site);
		if stack != 0 && kind == ArcKind::Inherit {
			// A class a referenced asset inherits can be overridden by the
			// stage's own layers (implied inherit).
			if let Some(mapped) = map_path(index, i, &src, true) {
				let root_dst = strip(&index.nodes[0].site);
				let implied: Vec<Elem> = mapped.iter().map(|&n| Elem::Prim(n)).collect();
				if implied != index.nodes[0].site {
					self.add(index, 0, kind, 0, implied, mapped, root_dst, TimeMap::IDENTITY, depth);
				}
			}
		}
		self.add(index, i, kind, stack, site, src, dst, time, depth);
	}

	/// A reference or payload arc from node `i`.
	fn reference_arc(
		&mut self,
		index: &mut Index,
		i: usize,
		kind: ArcKind,
		reference: &Reference,
		layer: u32,
		depth: u32,
	) {
		let node = &index.nodes[i];
		let (stack, time, dst) = (node.stack, node.time, strip(&node.site));
		let (target_stack, tcps) = if reference.asset.is_empty() {
			(stack, 1.0)
		} else {
			let from_rate = self.layers[layer as usize].tcps;
			let Some(l) = self.load_asset(layer, &reference.asset) else {
				return;
			};
			(self.stack(l), from_rate / self.layers[l as usize].tcps)
		};
		let site = if reference.path.is_empty() {
			self.default_prim(target_stack)
		} else {
			parse_path(&reference.path, &mut self.names).map(|p| p.elems)
		};
		let Some(site) = site.filter(|s| !s.is_empty()) else {
			self.skipped += 1;
			return;
		};
		let time = time.then(TimeMap { offset: reference.offset, scale: reference.scale * tcps });
		let src = strip(&site);
		if !self.add(index, i, kind, target_stack, site, src, dst, time, depth) {
			self.skipped += 1;
		}
	}

	/// The default prim of a stack's root layer (`defaultPrim`, else its
	/// first root prim).
	fn default_prim(&mut self, stack: u32) -> Option<Vec<Elem>> {
		let &(root, _) = self.stacks[stack as usize].layers.first()?;
		let layer = &self.layers[root as usize].layer;
		if let Some(name) = field(layer.meta(), "defaultPrim").and_then(Value::text) {
			let path = format!("/{}", name.trim_start_matches('/'));
			parse_path(&path, &mut self.names).map(|p| p.elems)
		} else {
			let first = layer.specs[0].children.iter().find(|&&c| {
				field(&layer.specs[c as usize].fields, "specifier").and_then(Value::text)
					!= Some("class")
			})?;
			Some(vec![Elem::Prim(layer.specs[*first as usize].name)])
		}
	}

	/// Adds a node under `parent` unless it would loop or has no specs;
	/// returns whether it was added.
	#[expect(clippy::too_many_arguments, reason = "a node's whole description")]
	fn add(
		&self,
		index: &mut Index,
		parent: usize,
		arc: ArcKind,
		stack: u32,
		site: Vec<Elem>,
		src: Vec<Name>,
		dst: Vec<Name>,
		time: TimeMap,
		depth: u32,
	) -> bool {
		if index.nodes.len() >= MAX_NODES {
			return false;
		}
		let mut at = parent as u32;
		let mut chain = 0;
		while at != NONE {
			let n = &index.nodes[at as usize];
			if n.stack == stack && n.site == site {
				return false;
			}
			chain += 1;
			if chain > MAX_ARC_DEPTH {
				return false;
			}
			at = n.parent;
		}
		let specs = self.specs_at(stack, &site, time);
		if specs.is_empty() {
			return false;
		}
		let id = index.nodes.len() as u32;
		let order = index.nodes[parent].children.len() as u32;
		let inert = index.nodes[parent].inert;
		index.nodes.push(Node {
			stack,
			site,
			specs,
			arc,
			depth,
			order,
			parent: parent as u32,
			children: Vec::new(),
			src,
			dst,
			time,
			inert,
			expanded: false,
			variants: false,
		});
		index.nodes[parent].children.push(id);
		true
	}

	/// Adds the selected variants of node `i`'s variant sets; returns
	/// whether any was added.
	fn expand_variants(&self, index: &mut Index, order: &[u32], i: usize, depth: u32) -> bool {
		if index.nodes[i].specs.is_empty() {
			return false;
		}
		let specs = index.nodes[i].specs.clone();
		let mut added = false;
		for set in self.compose_tokens(&specs, "variantSetNames") {
			let Some(selection) = self.selection(index, order, &set) else {
				continue;
			};
			let (Some(set), Some(variant)) = (self.names.get(&set), self.names.get(&selection)) else {
				continue;
			};
			let node = &index.nodes[i];
			let mut site = node.site.clone();
			site.push(Elem::Variant(set, variant));
			let (stack, time) = (node.stack, node.time);
			let path = strip(&node.site);
			added |=
				self.add(index, i, ArcKind::Variant, stack, site, path.clone(), path, time, depth);
		}
		added
	}

	/// The selection for variant set `set`: the strongest authored one.
	fn selection(&self, index: &Index, order: &[u32], set: &str) -> Option<Box<str>> {
		for &n in order {
			let node = &index.nodes[n as usize];
			if node.inert {
				continue;
			}
			for &(l, s, _) in &node.specs {
				if let Some(choice) = field(&self.spec(l, s).fields, "variantSelection")
					.and_then(|d| d.entry(set))
					.and_then(Value::text)
				{
					return (!choice.is_empty()).then(|| choice.into());
				}
			}
		}
		None
	}

	/// The index of the prim at `path`, composed from the root (cached).
	pub fn prim_at(&mut self, path: &[Name]) -> Option<Rc<Index>> {
		if let Some(known) = self.cache.get(path) {
			return known.clone();
		}
		if path.len() > MAX_DEPTH {
			return None;
		}
		let found = match path.split_last() {
			None => Some(Rc::new(self.root_index())),
			Some((&name, parent)) => {
				let parent = self.prim_at(parent)?;
				let instance = !path.is_empty() && self.bool_meta(&parent, "instanceable");
				let instance = instance || parent.nodes.iter().any(|n| n.inert);
				self
					.child(&parent, name, path.len() as u32, instance)
					.map(Rc::new)
			},
		};
		self.cache.insert(path.to_vec(), found.clone());
		found
	}

	/// The strongest value of prim metadata `key`.
	pub fn meta<'s>(&'s self, index: &Index, key: &str) -> Option<&'s Value> {
		index
			.opinions
			.iter()
			.find_map(|o| field(&self.spec(o.layer, o.spec).fields, key))
	}

	/// A boolean prim metadata field (false when unauthored).
	pub fn bool_meta(&self, index: &Index, key: &str) -> bool {
		self.meta(index, key).and_then(Value::bool).unwrap_or(false)
	}

	/// The prim's type name (strongest non-empty).
	pub fn type_name<'s>(&'s self, index: &Index) -> &'s str {
		index
			.opinions
			.iter()
			.find_map(|o| {
				field(&self.spec(o.layer, o.spec).fields, "typeName")
					.and_then(Value::text)
					.filter(|t| !t.is_empty())
			})
			.unwrap_or("")
	}

	/// The resolved specifier: the strongest `def` or `class`, else `over`.
	pub fn specifier<'s>(&'s self, index: &Index) -> &'s str {
		index
			.opinions
			.iter()
			.find_map(|o| {
				field(&self.spec(o.layer, o.spec).fields, "specifier")
					.and_then(Value::text)
					.filter(|s| *s != "over")
			})
			.unwrap_or("over")
	}

	/// Whether every spec of the prim was read to its end (a streamed
	/// layer may stop inside one).
	pub fn is_complete(&self, index: &Index) -> bool {
		index
			.opinions
			.iter()
			.all(|o| self.spec(o.layer, o.spec).complete)
	}

	/// The prim's children names: weaker opinions' first, then the
	/// stronger ones' additions, sorted by the strongest `primOrder`.
	pub fn child_names(&self, index: &Index) -> Vec<Name> {
		let mut names: Vec<Name> = Vec::new();
		let mut seen = HashSet::default();
		for o in index.opinions.iter().rev() {
			let layer = &self.layers[o.layer as usize].layer;
			for &c in &layer.specs[o.spec as usize].children {
				let name = layer.specs[c as usize].name;
				if seen.insert(name) {
					names.push(name);
				}
			}
		}
		if let Some(order) = self.meta(index, "primOrder").and_then(Value::tokens) {
			let rank = |n: &Name| {
				let text = self.names.text(*n);
				order
					.iter()
					.position(|o| &**o == text)
					.unwrap_or(usize::MAX)
			};
			names.sort_by_key(rank);
		}
		names
	}

	/// The prim's property names (strongest opinion's first), deduplicated.
	pub fn property_names<'s>(&'s self, index: &Index) -> Vec<&'s str> {
		let mut out: Vec<&str> = Vec::new();
		for o in &index.opinions {
			for p in &self.spec(o.layer, o.spec).properties {
				if !out.contains(&&*p.name) {
					out.push(&p.name);
				}
			}
		}
		out
	}

	/// The value of attribute `name`: the strongest spec with a default or
	/// time samples gives its default, else its sample at the stage time
	/// (linear between samples), else its earliest sample. None when
	/// unauthored or blocked.
	pub fn attr<'s>(&'s self, index: &'s Index, name: &str) -> Option<Attr<'s>> {
		for o in &index.opinions {
			let Some(prop) = self.spec(o.layer, o.spec).property(name) else {
				continue;
			};
			if let Some(value) = field(&prop.fields, "default") {
				if *value == Value::Blocked {
					return None;
				}
				return Some(Attr { value: Cow::Borrowed(value), layer: o.layer });
			}
			if let Some(Value::Samples(samples)) = field(&prop.fields, "timeSamples")
				&& !samples.is_empty()
			{
				let value = self.sample(samples, o.time)?;
				return Some(Attr { value, layer: o.layer });
			}
		}
		None
	}

	/// The value of time samples at the stage time.
	fn sample<'s>(&self, samples: &'s [(f64, Value)], map: TimeMap) -> Option<Cow<'s, Value>> {
		let first = samples.first()?;
		let Some(t) = self.time.map(|t| map.to_layer(t)) else {
			return blocked(&first.1);
		};
		let after = samples.partition_point(|s| s.0 <= t);
		if after == 0 {
			return blocked(&first.1);
		}
		let (t0, v0) = &samples[after - 1];
		let Some((t1, v1)) = samples.get(after) else {
			return blocked(v0);
		};
		if *v0 == Value::Blocked || *t1 <= *t0 {
			return blocked(v0);
		}
		let k = (t - t0) / (t1 - t0);
		match v0.lerp(v1, k) {
			Some(v) => Some(Cow::Owned(v)),
			None => blocked(v0),
		}
	}

	/// Metadata `key` of property `name` (strongest spec having it).
	pub fn prop_meta<'s>(&'s self, index: &'s Index, name: &str, key: &str) -> Option<&'s Value> {
		index.opinions.iter().find_map(|o| {
			self
				.spec(o.layer, o.spec)
				.property(name)
				.and_then(|p| field(&p.fields, key))
		})
	}

	/// The composed targets of relationship `name` (or the sources of
	/// attribute `name`'s connections with `connections`), in stage
	/// namespace; targets an arc cannot map are dropped.
	pub fn targets(&mut self, index: &Index, name: &str, connections: bool) -> Vec<Target> {
		let key = if connections {
			"connectionPaths"
		} else {
			"targetPaths"
		};
		let mut list: Vec<Target> = Vec::new();
		for o in index.opinions.iter().rev() {
			let op = match self
				.spec(o.layer, o.spec)
				.property(name)
				.and_then(|p| field(&p.fields, key))
			{
				Some(Value::PathOp(op)) => op.clone(),
				Some(Value::Paths(paths)) => {
					ListOp { explicit: Some(paths.clone()), ..ListOp::default() }
				},
				Some(Value::Path(p)) => ListOp { explicit: Some(vec![p.clone()]), ..ListOp::default() },
				_ => continue,
			};
			let node = o.node as usize;
			let here = strip(&index.nodes[node].site);
			let mut map = |text: Box<str>| -> Option<Target> {
				let path = parse_path(&text, &mut self.names)?;
				let prop = path.property.map(Into::into);
				let local = strip(&anchor_path(&here, path.up, path.absolute, &path.elems));
				let prim = map_path(index, node, &local, false)?;
				Some(Target { prim, prop })
			};
			let mapped = ListOp {
				explicit:  op
					.explicit
					.map(|v| v.into_iter().filter_map(&mut map).collect()),
				added:     op.added.into_iter().filter_map(&mut map).collect(),
				prepended: op.prepended.into_iter().filter_map(&mut map).collect(),
				appended:  op.appended.into_iter().filter_map(&mut map).collect(),
				deleted:   op.deleted.into_iter().filter_map(&mut map).collect(),
				ordered:   op.ordered.into_iter().filter_map(&mut map).collect(),
			};
			mapped.apply(&mut list, |a, b| a == b);
		}
		list
	}
}

/// Whether `asset` is a search path: relative without `./` or `../`.
pub fn search_path(asset: &str) -> bool {
	let asset = asset.trim();
	!(asset.starts_with("./")
		|| asset.starts_with("../")
		|| asset.starts_with('/')
		|| asset.starts_with('\\')
		|| asset.contains(':')
		|| asset.starts_with('['))
}

/// A sample value, None when it blocks.
fn blocked(value: &Value) -> Option<Cow<'_, Value>> {
	(*value != Value::Blocked).then_some(Cow::Borrowed(value))
}

/// A layer's time codes per second (`timeCodesPerSecond`, else
/// `framesPerSecond`, else 24).
fn rate(layer: &Layer) -> f64 {
	let meta = layer.meta();
	field(meta, "timeCodesPerSecond")
		.or_else(|| field(meta, "framesPerSecond"))
		.and_then(Value::real)
		.filter(|r| *r > 0.0 && r.is_finite())
		.unwrap_or(24.0)
}

/// The prim names of a site (variant selections dropped).
pub fn strip(site: &[Elem]) -> Vec<Name> {
	site
		.iter()
		.filter_map(|e| match *e {
			Elem::Prim(n) => Some(n),
			Elem::Variant(..) => None,
		})
		.collect()
}

/// A path's prim elements anchored at `base` when relative.
fn anchor_path(base: &[Name], up: usize, absolute: bool, elems: &[Elem]) -> Vec<Elem> {
	let mut out: Vec<Elem> = if absolute {
		Vec::new()
	} else {
		base[..base.len().saturating_sub(up)]
			.iter()
			.map(|&n| Elem::Prim(n))
			.collect()
	};
	out.extend_from_slice(elems);
	out
}

/// `path` in node `node`'s namespace mapped to the stage's: through each
/// arc up to the root. Paths outside a reference's target are unmapped
/// (None) unless `lenient`; inherits, specializes and variants map them
/// unchanged.
pub fn map_path(index: &Index, node: usize, path: &[Name], lenient: bool) -> Option<Vec<Name>> {
	let mut p = path.to_vec();
	let mut at = node as u32;
	let mut steps = 0;
	while at != NONE {
		let n = &index.nodes[at as usize];
		if n.parent == NONE {
			return Some(p);
		}
		if p.starts_with(&n.src) {
			let mut mapped = n.dst.clone();
			mapped.extend_from_slice(&p[n.src.len()..]);
			p = mapped;
		} else if !(lenient
			|| matches!(n.arc, ArcKind::Inherit | ArcKind::Specialize | ArcKind::Variant))
		{
			return None;
		}
		at = n.parent;
		steps += 1;
		if steps > MAX_NODES {
			return None;
		}
	}
	Some(p)
}

/// Strength order: depth first from the root, siblings by arc type,
/// introducing depth (deeper first) and order; specializes subtrees last.
fn strength(nodes: &[Node]) -> Vec<u32> {
	let mut out = Vec::with_capacity(nodes.len());
	let mut late = Vec::new();
	let mut stack: Vec<(u32, bool)> = vec![(0, false)];
	while let Some((i, special)) = stack.pop() {
		let Some(node) = nodes.get(i as usize) else {
			continue;
		};
		if special {
			late.push(i);
		} else {
			out.push(i);
		}
		let mut children = node.children.clone();
		children.sort_by_key(|&c| {
			let c = &nodes[c as usize];
			(c.arc.rank(), std::cmp::Reverse(c.depth), c.order)
		});
		for &c in children.iter().rev() {
			let special = special || nodes[c as usize].arc == ArcKind::Specialize;
			stack.push((c, special));
		}
	}
	out.extend(late);
	out
}

/// The opinions of an index's nodes in strength order (inert nodes left
/// out).
fn opinions(index: &Index) -> Vec<Opinion> {
	let mut out = Vec::new();
	for n in strength(&index.nodes) {
		let node = &index.nodes[n as usize];
		if node.inert {
			continue;
		}
		out.extend(node.specs.iter().map(|&(layer, spec, time)| Opinion {
			layer,
			spec,
			node: n,
			time,
		}));
	}
	out
}

/// Drops nodes without specs whose subtrees have none either (their
/// descendants cannot gain any), renumbering the rest.
fn prune(index: &mut Index) {
	let n = index.nodes.len();
	let mut keep = vec![false; n];
	// Children always come after their parents: a reverse sweep sees every
	// subtree before its root.
	for i in (0..n).rev() {
		let node = &index.nodes[i];
		keep[i] = i == 0 || !node.specs.is_empty() || node.children.iter().any(|&c| keep[c as usize]);
	}
	if keep.iter().all(|&k| k) {
		return;
	}
	let mut remap = vec![NONE; n];
	let mut next = 0u32;
	for i in 0..n {
		if keep[i] {
			remap[i] = next;
			next += 1;
		}
	}
	let nodes = std::mem::take(&mut index.nodes);
	index.nodes = nodes
		.into_iter()
		.enumerate()
		.filter(|&(i, _)| keep[i])
		.map(|(_, mut node)| {
			node.parent = if node.parent == NONE {
				NONE
			} else {
				remap[node.parent as usize]
			};
			node.children = node
				.children
				.iter()
				.filter_map(|&c| Some(remap[c as usize]).filter(|&r| r != NONE))
				.collect();
			node
		})
		.collect();
}
