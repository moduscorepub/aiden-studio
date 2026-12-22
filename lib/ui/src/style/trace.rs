//! Cascade traces ([`Document::cascade`]): the rules an element matches in
//! cascade order, with the declarations that won and those that lost, as a
//! devtools Styles pane shows them.
//!
//! The trace replays the engine's own cascade: the rules
//! [`super::sheet::match_rules`] returns, walked in the order the cascade's
//! `each_declaration` walks them (normal declarations, then `!important`
//! ones; presentational hints before the first author rule; the inline text
//! declarations, then the inline typed slots, last). A declaration applies
//! while it is the last to declare at least one of the longhands it covers
//! (a shorthand left `var()`-unresolved covers its longhands, `all` every
//! longhand) or, for a custom property, its name.

use std::collections::HashSet;

use aiden_hash::HashMap;

use super::{
	matching::Bloom,
	presentational_hints,
	sheet::{self, Matched, SheetOrigin},
};
use crate::{
	Document, NodeId,
	css::{self, CssWide, DeclValue, Declaration, Property, PseudoElement, Value},
};

/// What a traced declaration does for the element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeclStatus {
	/// It gives at least one of its longhands its cascaded value (in an
	/// ancestor's section: a value the element inherits).
	Applied,
	/// Declarations later in the cascade (in an ancestor's section, or
	/// nearer the element) set every longhand it covers.
	Overridden,
	/// In an ancestor's section: none of the longhands it covers inherits.
	NotInherited,
}

/// One declaration of a traced block as the engine holds it: a longhand
/// (shorthands expand at parse time), a shorthand `var()` left unresolved,
/// or a custom property.
#[derive(Clone, Debug, PartialEq)]
pub struct TracedDeclaration {
	/// The declaration.
	pub declaration: Declaration,
	/// What it does.
	pub status:      DeclStatus,
}

impl TracedDeclaration {
	/// The property name: a custom property's `--name`, else the property's.
	pub fn name(&self) -> &str {
		match &self.declaration.value {
			DeclValue::Custom { name, .. } => name,
			_ => self.declaration.property.name(),
		}
	}

	/// Whether it applies.
	pub fn applied(&self) -> bool {
		self.status == DeclStatus::Applied
	}
}

/// One matched style rule.
#[derive(Clone, Debug, PartialEq)]
pub struct TracedRule {
	/// The pseudo-element it styles (`None`: the element itself).
	pub pseudo:       Option<PseudoElement>,
	/// Its selector list (nested rules' `&` resolved).
	pub selectors:    Vec<css::Selector>,
	/// Per selector of `selectors`: whether it matches the element (for
	/// `pseudo`).
	pub matched:      Vec<bool>,
	/// Specificity `(ids, classes, types)` of its highest matching selector,
	/// the one the cascade orders it by.
	pub specificity:  (u32, u32, u32),
	/// From the built-in user-agent sheet (read-only).
	pub user_agent:   bool,
	/// Its cascade layer's dotted name (`theme.dark`; `None`: unlayered).
	pub layer:        Option<String>,
	/// Cascade rank (origin, then layer position), ordering it before
	/// specificity.
	pub(crate) rank:  u32,
	/// Its sheet's name ([`crate::SheetInfo::name`]).
	pub sheet:        String,
	/// 1-based line of its start in the sheet's source: the selector's, or
	/// for declarations after a nested rule or inside a nested `@media`, the
	/// first declaration's.
	pub line:         u32,
	/// Column of that start.
	pub column:       u32,
	/// The enclosing `@media` conditions.
	pub media:        Option<css::MediaQuery>,
	/// Its declarations, in source order.
	pub declarations: Vec<TracedDeclaration>,
}

/// What one ancestor declares that its descendants may inherit.
#[derive(Clone, Debug, PartialEq)]
pub struct InheritedTrace {
	/// The ancestor.
	pub node:   NodeId,
	/// Its inline style (empty when it declares no inherited property).
	pub inline: Vec<TracedDeclaration>,
	/// Its rules declaring at least one inherited property, highest priority
	/// first.
	pub rules:  Vec<TracedRule>,
}

/// The cascade of one element ([`Document::cascade`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cascade {
	/// The element's inline style (`element.style`) in cascade order: the
	/// text declarations, then the typed slots.
	pub inline:    Vec<TracedDeclaration>,
	/// SVG presentation attributes: declarations ranking above the
	/// user-agent rules and below every author rule.
	pub hints:     Vec<TracedDeclaration>,
	/// Matched rules, highest priority first: the element's, then those of
	/// each pseudo-element it has (a generated `::before`/`::after` box, a
	/// marker, a placeholder, a `::selection` style), in the order their
	/// first rule matched.
	pub rules:     Vec<TracedRule>,
	/// Ancestors with inherited declarations, nearest first.
	pub inherited: Vec<InheritedTrace>,
}

/// Where a declaration [`Cascade::setting`] lists comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TracedBlock<'a> {
	/// The inline style.
	Inline,
	/// Presentation attributes.
	Hints,
	/// A rule.
	Rule(&'a TracedRule),
}

impl Cascade {
	/// The element's own declarations (not its pseudo-elements') of longhand
	/// `property`, or of custom property `name` when given, highest priority
	/// first with their blocks: the Computed pane's per-property trace.
	pub fn setting(
		&self,
		property: Property,
		name: Option<&str>,
	) -> Vec<(TracedBlock<'_>, &TracedDeclaration)> {
		let covering = |d: &&TracedDeclaration| covers(&d.declaration, property, name);
		let mut out: Vec<(TracedBlock<'_>, &TracedDeclaration)> = Vec::new();
		// Within a block, later declarations win.
		out.extend(
			self
				.inline
				.iter()
				.rev()
				.filter(covering)
				.map(|d| (TracedBlock::Inline, d)),
		);
		let own = || self.rules.iter().filter(|r| r.pseudo.is_none());
		for rule in own().filter(|r| sheet::above_hints(r.rank)) {
			out.extend(
				rule
					.declarations
					.iter()
					.rev()
					.filter(covering)
					.map(|d| (TracedBlock::Rule(rule), d)),
			);
		}
		out.extend(
			self
				.hints
				.iter()
				.rev()
				.filter(covering)
				.map(|d| (TracedBlock::Hints, d)),
		);
		for rule in own().filter(|r| !sheet::above_hints(r.rank)) {
			out.extend(
				rule
					.declarations
					.iter()
					.rev()
					.filter(covering)
					.map(|d| (TracedBlock::Rule(rule), d)),
			);
		}
		// `!important` ones run in a later pass, by rank in reverse with
		// inline between the override's and the user's, so the highest
		// come first by rank (a stable sort keeps the order within a rank).
		out.sort_by_key(|(block, d)| match (d.declaration.important, block) {
			(false, _) => (true, 0),
			(true, TracedBlock::Rule(rule)) => (false, 2 * u64::from(rule.rank)),
			(true, _) => (false, sheet::INLINE_IMPORTANT),
		});
		out
	}
}

/// Whether `d` declares longhand `property` (custom property `name` when
/// given).
fn covers(d: &Declaration, property: Property, name: Option<&str>) -> bool {
	match (&d.value, name) {
		(DeclValue::Custom { name: n, .. }, Some(name)) => n == name,
		(DeclValue::Custom { .. }, None) | (_, Some(_)) => false,
		_ => longhands(d).contains(&property),
	}
}

/// The longhands declaration `d` declares in the cascade (none for custom
/// properties).
fn longhands(d: &Declaration) -> &[Property] {
	match &d.value {
		DeclValue::Custom { .. } => &[],
		// Every longhand but `all` itself ([`Trace::apply`] skips it).
		DeclValue::Value(Value::Wide(_)) if d.property == Property::All => Property::all_longhands(),
		// Typed shorthands never reach the cascade (they expand at parse
		// time); the cascade ignores them.
		DeclValue::Value(_) if d.property.is_shorthand() || d.property == Property::Custom => &[],
		_ if d.property.is_shorthand() => d.property.longhands(),
		_ => std::slice::from_ref(&d.property),
	}
}

/// One block of declarations being traced.
struct Run {
	/// Declarations in block order.
	decls: Vec<Declaration>,
	/// Rule blocks: the matched rule.
	rule:  Option<Matched>,
}

/// Index of the inline run in [`Trace::runs`].
const INLINE: usize = 0;
/// Index of the hints run.
const HINTS: usize = 1;
/// Index of the first rule run.
const RULES: usize = 2;

/// One element's (or pseudo-element's) traced cascade.
struct Trace {
	/// `[inline, hints, rules…]`, rules in ascending cascade priority.
	runs:      Vec<Run>,
	/// Per longhand: `(run, declaration)` of the last to declare it.
	longhands: Vec<Option<(usize, usize)>>,
	/// Per custom property name: its last declaration.
	customs:   HashMap<css::CssText, (usize, usize)>,
}

impl Trace {
	/// Replays the cascade of element `node` (or of its `pseudo`-element) over
	/// its `matched` rules.
	fn new(
		doc: &Document,
		node: NodeId,
		matched: &[Matched],
		pseudo: Option<PseudoElement>,
	) -> Self {
		let n = &doc.nodes[node];
		let (inline, rest) = match (pseudo, n.inline.as_deref()) {
			(None, Some(inline)) => {
				let typed = inline.slotted().filter_map(|property| {
					Some(Declaration {
						property,
						value: DeclValue::Value(inline.value(property)?),
						important: false,
					})
				});
				(inline.rest().iter().cloned().chain(typed).collect(), inline.rest().len())
			},
			_ => (Vec::new(), 0),
		};
		let hints = if pseudo.is_none() {
			presentational_hints(n).into_vec()
		} else {
			Vec::new()
		};
		let mut runs = Vec::with_capacity(matched.len() + RULES);
		runs.push(Run { decls: inline, rule: None });
		runs.push(Run { decls: hints, rule: None });
		runs.extend(
			matched
				.iter()
				.filter(|m| m.pseudo == pseudo && !m.rule.starting)
				.map(|m| Run { decls: m.rule.declarations().to_vec(), rule: Some(m.clone()) }),
		);
		let mut trace = Self {
			runs,
			longhands: vec![None; Property::LONGHAND_CAPACITY],
			customs: HashMap::default(),
		};
		let mut hints_due = true;
		for r in RULES..trace.runs.len() {
			if hints_due && trace.matched(r).rule.origin == SheetOrigin::Author {
				hints_due = false;
				trace.apply_run(HINTS, None);
			}
			trace.apply_run(r, Some(false));
		}
		if hints_due {
			trace.apply_run(HINTS, None);
		}
		trace.apply_inline(rest, false);
		for i in rest..trace.runs[INLINE].decls.len() {
			trace.apply((INLINE, i));
		}
		// `!important`: the ranks in reverse, inline between the override's
		// and the user's.
		let mut inline_due = true;
		let mut end = trace.runs.len();
		while end > RULES {
			let rank = trace.matched(end - 1).rule.rank.get();
			let mut start = end - 1;
			while start > RULES && trace.matched(start - 1).rule.rank.get() == rank {
				start -= 1;
			}
			if inline_due && trace.matched(start).rule.origin.above_inline() {
				inline_due = false;
				trace.apply_inline(rest, true);
			}
			for r in start..end {
				trace.apply_run(r, Some(true));
			}
			end = start;
		}
		if inline_due {
			trace.apply_inline(rest, true);
		}
		trace
	}

	/// The matched rule of rule run `r`.
	fn matched(&self, r: usize) -> &Matched {
		self.runs[r].rule.as_ref().expect("a rule run")
	}

	/// Applies the inline text declarations (the first `rest` of the inline
	/// run) of one importance.
	fn apply_inline(&mut self, rest: usize, important: bool) {
		for i in 0..rest {
			if self.runs[INLINE].decls[i].important == important {
				self.apply((INLINE, i));
			}
		}
	}

	/// Applies run `r`'s declarations (of one importance, when given).
	fn apply_run(&mut self, r: usize, important: Option<bool>) {
		for i in 0..self.runs[r].decls.len() {
			if important.is_none_or(|imp| self.runs[r].decls[i].important == imp) {
				self.apply((r, i));
			}
		}
	}

	/// Makes declaration `at` the latest for what it declares.
	fn apply(&mut self, at: (usize, usize)) {
		let d = &self.runs[at.0].decls[at.1];
		if let DeclValue::Custom { name, .. } = &d.value {
			self.customs.insert(name.clone(), at);
			return;
		}
		let all = d.property == Property::All;
		for &p in longhands(d) {
			if !(all && p == Property::All) {
				self.longhands[p.index()] = Some(at);
			}
		}
	}

	/// Whether declaration `at` is the latest for something it declares.
	fn won(&self, at: (usize, usize)) -> bool {
		let d = &self.runs[at.0].decls[at.1];
		if let DeclValue::Custom { name, .. } = &d.value {
			return self.customs.get(name) == Some(&at);
		}
		let covered = longhands(d);
		// Declarations the cascade ignores take nothing from others.
		covered.is_empty()
			|| covered
				.iter()
				.any(|&p| self.longhands[p.index()] == Some(at))
	}

	/// Statuses of run `r`'s declarations in the element's own cascade.
	fn own(&self, r: usize) -> Vec<DeclStatus> {
		(0..self.runs[r].decls.len())
			.map(|i| {
				if self.won((r, i)) {
					DeclStatus::Applied
				} else {
					DeclStatus::Overridden
				}
			})
			.collect()
	}

	/// Statuses of run `r`'s declarations for a descendant whose nearer
	/// elements declare `blocked`: what reaches it by inheritance.
	fn inherited(&self, r: usize, blocked: &Blocked) -> Vec<DeclStatus> {
		(0..self.runs[r].decls.len())
			.map(|i| {
				let at = (r, i);
				let d = &self.runs[r].decls[i];
				if let DeclValue::Custom { name, .. } = &d.value {
					return if self.customs.get(name) == Some(&at) && !blocked.customs.contains(name) {
						DeclStatus::Applied
					} else {
						DeclStatus::Overridden
					};
				}
				let mut inherited = longhands(d).iter().filter(|p| p.inherited()).peekable();
				if inherited.peek().is_none() {
					return DeclStatus::NotInherited;
				}
				if inherited
					.any(|&p| self.longhands[p.index()] == Some(at) && !blocked.longhands[p.index()])
				{
					DeclStatus::Applied
				} else {
					DeclStatus::Overridden
				}
			})
			.collect()
	}

	/// Run `r`'s declarations with `statuses`, consuming them.
	fn take(&mut self, r: usize, statuses: Vec<DeclStatus>) -> Vec<TracedDeclaration> {
		std::mem::take(&mut self.runs[r].decls)
			.into_iter()
			.zip(statuses)
			.map(|(declaration, status)| TracedDeclaration { declaration, status })
			.collect()
	}

	/// Rule run `r` as a traced rule of element `node`, its declarations with
	/// `statuses`.
	fn rule(
		&mut self,
		doc: &Document,
		node: NodeId,
		r: usize,
		statuses: Vec<DeclStatus>,
	) -> TracedRule {
		let declarations = self.take(r, statuses);
		let m = self.runs[r].rule.as_ref().expect("a rule run");
		let rule = &m.rule;
		let matched = rule.matching_selectors(doc, node, m.pseudo);
		let record = doc.styles.sheets.iter().find(|s| s.slot == rule.sheet);
		let sheet = record.map_or_default(|s| s.name.to_string());
		let layer = record
			.zip(rule.layer)
			.map(|(record, layer)| sheet::layer_name(record, layer));
		TracedRule {
			pseudo: m.pseudo,
			selectors: rule.source.to_vec(),
			matched,
			specificity: unpack(m.specificity),
			user_agent: rule.origin == SheetOrigin::UserAgent,
			layer,
			rank: rule.rank.get(),
			sheet,
			line: rule.line,
			column: rule.column,
			media: rule.media,
			declarations,
		}
	}

	/// The rule runs as traced rules with their own statuses, highest
	/// priority first.
	fn own_rules(&mut self, doc: &Document, node: NodeId) -> Vec<TracedRule> {
		(RULES..self.runs.len())
			.rev()
			.map(|r| {
				let statuses = self.own(r);
				self.rule(doc, node, r, statuses)
			})
			.collect()
	}
}

/// Unpacks [`css::pack_specificity`].
const fn unpack(packed: u32) -> (u32, u32, u32) {
	(packed >> 20, (packed >> 10) & 1023, packed & 1023)
}

/// What elements nearer the traced one declare: an ancestor's inherited
/// values do not get past them.
struct Blocked {
	/// Per longhand.
	longhands: Vec<bool>,
	/// Custom property names.
	customs:   HashSet<css::CssText>,
}

impl Blocked {
	fn new() -> Self {
		Self { longhands: vec![false; Property::LONGHAND_CAPACITY], customs: HashSet::default() }
	}

	/// Adds what `trace`'s element declares (`inherit`, and `unset` of an
	/// inherited longhand, let the parent's value through).
	fn add(&mut self, trace: &Trace) {
		for (i, at) in trace.longhands.iter().enumerate() {
			let Some((r, d)) = *at else { continue };
			let passes = match &trace.runs[r].decls[d].value {
				DeclValue::Value(Value::Wide(CssWide::Inherit)) => true,
				DeclValue::Value(Value::Wide(CssWide::Unset)) => Property::from_index(i).inherited(),
				_ => false,
			};
			self.longhands[i] |= !passes;
		}
		for (name, &(r, d)) in &trace.customs {
			if let DeclValue::Custom { value, .. } = &trace.runs[r].decls[d].value
				&& !matches!(value.trim(), "inherit" | "unset")
			{
				self.customs.insert(name.clone());
			}
		}
	}
}

impl Document {
	/// The cascade of element `node` as the engine runs it: its inline
	/// style, presentational hints and matched rules (its pseudo-elements'
	/// too) with each declaration's [`DeclStatus`], and what its ancestors
	/// declare that it inherits. A pseudo-element box (a generated `::before`
	/// child) traces its host's rules for that pseudo-element, with the host
	/// as its nearest ancestor. Empty for text and removed nodes.
	///
	/// Matches afresh (current element states and sheets), so it holds
	/// before the next restyle too; costs one selector match per ancestor.
	pub fn cascade(&self, node: NodeId) -> Cascade {
		let mut out = Cascade::default();
		if !self.contains(node) {
			return out;
		}
		let (element, pseudo) = match (self.nodes[node].pseudo, self.nodes[node].parent) {
			(Some(kind), Some(host)) => (host, Some(kind)),
			(Some(_), None) => return out,
			(None, _) => (node, None),
		};
		if self.nodes[element].tag().is_none() {
			return out;
		}
		let path: Vec<NodeId> = self.ancestors(element).collect();
		let mut matched = Vec::new();
		sheet::match_rules(self, element, &bloom(self, &path), &mut matched);
		let mut blocked = Blocked::new();
		let mut trace = Trace::new(self, element, &matched, pseudo);
		blocked.add(&trace);
		if pseudo.is_some() {
			out.rules = trace.own_rules(self, element);
			let mut host = Trace::new(self, element, &matched, None);
			self.push_inherited(&mut out, element, &mut host, &mut blocked);
		} else {
			let inline = trace.own(INLINE);
			out.inline = trace.take(INLINE, inline);
			let hints = trace.own(HINTS);
			out.hints = trace.take(HINTS, hints);
			out.rules = trace.own_rules(self, element);
			// The pseudo-elements the element has, each in the order its
			// first rule matched.
			let style = &self.nodes[element].style;
			let has = |kind: PseudoElement| match kind {
				PseudoElement::Before => style.pseudo.before.is_some(),
				PseudoElement::After => style.pseudo.after.is_some(),
				PseudoElement::Marker => style.pseudo.marker.is_some(),
				PseudoElement::Placeholder => style.pseudo.placeholder.is_some(),
				PseudoElement::Selection => style.pseudo.selection.is_some(),
				PseudoElement::WebkitScrollbar => style.pseudo.hide_scrollbar,
				PseudoElement::SpellingError => style.pseudo.spelling_error.is_some(),
				PseudoElement::Highlight(name) => {
					style.pseudo.highlights.iter().any(|(h, _)| *h == name)
				},
			};
			let mut kinds: Vec<PseudoElement> = Vec::new();
			for kind in matched.iter().filter_map(|m| m.pseudo) {
				if !kinds.contains(&kind) && has(kind) {
					kinds.push(kind);
				}
			}
			for kind in kinds {
				let mut trace = Trace::new(self, element, &matched, Some(kind));
				out.rules.extend(trace.own_rules(self, element));
			}
		}
		for (i, &ancestor) in path.iter().enumerate() {
			if self.nodes[ancestor].tag().is_none() {
				continue;
			}
			sheet::match_rules(self, ancestor, &bloom(self, &path[i + 1..]), &mut matched);
			let mut trace = Trace::new(self, ancestor, &matched, None);
			self.push_inherited(&mut out, ancestor, &mut trace, &mut blocked);
		}
		out
	}

	/// Pushes ancestor `node`'s inherited section (from its `trace`, under
	/// what nearer elements declare, `blocked`) when it declares something
	/// inherited, then adds its declarations to `blocked`.
	fn push_inherited(
		&self,
		out: &mut Cascade,
		node: NodeId,
		trace: &mut Trace,
		blocked: &mut Blocked,
	) {
		let inheriting = |s: &[DeclStatus]| s.iter().any(|s| *s != DeclStatus::NotInherited);
		let mut statuses: Vec<Vec<DeclStatus>> = (0..trace.runs.len())
			.map(|r| trace.inherited(r, blocked))
			.collect();
		blocked.add(trace);
		let mut rules = Vec::new();
		for r in (RULES..trace.runs.len()).rev() {
			let statuses = std::mem::take(&mut statuses[r]);
			if inheriting(&statuses) {
				rules.push(trace.rule(self, node, r, statuses));
			}
		}
		let statuses = std::mem::take(&mut statuses[INLINE]);
		let inline = if inheriting(&statuses) {
			trace.take(INLINE, statuses)
		} else {
			Vec::new()
		};
		if !inline.is_empty() || !rules.is_empty() {
			out.inherited.push(InheritedTrace { node, inline, rules });
		}
	}
}

/// An ancestor bloom filter holding `ancestors` (nearest first).
fn bloom(doc: &Document, ancestors: &[NodeId]) -> Bloom {
	let mut bloom = Bloom::default();
	bloom.ensure(doc.styles.deps.bloom_values);
	for &a in ancestors.iter().rev() {
		bloom.push(&doc.nodes[a]);
	}
	bloom
}

#[cfg(test)]
mod tests {
	use super::{Cascade, DeclStatus, TracedRule};
	use crate::{
		Document, NodeId, Tag,
		css::{self, DeclValue, Property, PseudoElement, Value},
		style::restyle,
	};

	/// A document with one author sheet (asserting it parses cleanly).
	fn doc_with(css: &str) -> Document {
		let mut doc = Document::new();
		let errors = doc.add_sheet("test.css", css);
		assert!(errors.is_empty(), "{errors:?}");
		doc
	}

	/// Appends a `tag` with `classes` to `parent`.
	fn el(doc: &mut Document, parent: NodeId, tag: Tag, classes: &str) -> NodeId {
		let node = doc.create(tag);
		for class in classes.split_whitespace() {
			doc.add_class(node, class);
		}
		doc.append(parent, node);
		node
	}

	/// The first selector of `rule`.
	fn selector(rule: &TracedRule) -> String {
		css_text(&rule.selectors[0])
	}

	/// A selector's compound classes, enough to tell the test rules apart.
	fn css_text(s: &css::Selector) -> String {
		s.parts
			.iter()
			.map(|(_, c)| {
				let mut out = c.tag.as_deref().unwrap_or_default().to_owned();
				if let Some(id) = &c.id {
					out.push('#');
					out.push_str(id);
				}
				for class in &c.classes {
					out.push('.');
					out.push_str(class);
				}
				out
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// `(selector, property name, status)` of every declaration of the
	/// element's own rules, highest priority first.
	fn statuses(cascade: &Cascade) -> Vec<(String, String, DeclStatus)> {
		cascade
			.rules
			.iter()
			.filter(|r| !r.user_agent && r.pseudo.is_none())
			.flat_map(|r| {
				r.declarations
					.iter()
					.map(move |d| (selector(r), d.name().to_owned(), d.status))
			})
			.collect()
	}

	/// Every applied typed longhand declaration of `cascade` equals the
	/// engine's computed value for `node` (for the properties whose computed
	/// value is the declared one).
	fn applied_values_are_computed(doc: &Document, node: NodeId, cascade: &Cascade) {
		let computed = &doc.node(node).style.base;
		let own = cascade
			.rules
			.iter()
			.filter(|r| r.pseudo.is_none())
			.flat_map(|r| r.declarations.iter())
			.chain(&cascade.inline);
		let mut checked = 0;
		for d in own.filter(|d| d.applied()) {
			if let DeclValue::Value(value @ (Value::Color(_) | Value::Length(css::Length::Px(_)))) =
				&d.declaration.value
			{
				assert_eq!(computed.get(d.declaration.property), value, "{}", d.name());
				checked += 1;
			}
		}
		assert!(checked > 0, "nothing checked");
	}

	#[test]
	fn specificity_and_source_order_pick_the_applied_declaration() {
		let mut doc = doc_with(
			"div.a{color:rgb(1,0,0)} .a{color:rgb(2,0,0); width:5px} div{color:rgb(3,0,0)} \
			 .a{width:6px}",
		);
		let body = doc.body();
		let node = el(&mut doc, body, Tag::Div, "a");
		restyle(&mut doc);
		let cascade = doc.cascade(node);
		use DeclStatus::{Applied, Overridden};
		let want = [
			("div.a", "color", Applied),
			(".a", "width", Applied),
			(".a", "color", Overridden),
			(".a", "width", Overridden),
			("div", "color", Overridden),
		];
		let want: Vec<_> = want
			.iter()
			.map(|(s, p, st)| ((*s).to_owned(), (*p).to_owned(), *st))
			.collect();
		assert_eq!(statuses(&cascade), want);
		let top = &cascade.rules[0];
		assert_eq!(top.specificity, (0, 1, 1));
		assert_eq!((top.sheet.as_str(), top.line, top.user_agent), ("test.css", 1, false));
		applied_values_are_computed(&doc, node, &cascade);
	}

	#[test]
	fn important_beats_specificity_and_inline_beats_normal_rules() {
		let mut doc =
			doc_with(".a{color:rgb(1,0,0) !important; width:3px} #x.a{color:rgb(2,0,0); width:4px}");
		let body = doc.body();
		let node = el(&mut doc, body, Tag::Div, "a");
		doc.set_attr(node, "id", "x");
		doc.set_style(node, "width:7px;color:rgb(9,0,0)");
		restyle(&mut doc);
		let cascade = doc.cascade(node);
		let inline: Vec<_> = cascade
			.inline
			.iter()
			.map(|d| (d.name(), d.status))
			.collect();
		assert!(inline.contains(&("width", DeclStatus::Applied)), "{inline:?}");
		assert!(inline.contains(&("color", DeclStatus::Overridden)), "{inline:?}");
		let rules = statuses(&cascade);
		assert!(rules.contains(&(".a".into(), "color".into(), DeclStatus::Applied)), "{rules:?}");
		assert!(rules.contains(&("#x.a".into(), "color".into(), DeclStatus::Overridden)));
		assert!(rules.contains(&("#x.a".into(), "width".into(), DeclStatus::Overridden)));
		applied_values_are_computed(&doc, node, &cascade);
	}

	#[test]
	fn unresolved_shorthands_stand_until_every_longhand_is_overridden() {
		let mut doc = doc_with(
			".a{--p:4px; padding:var(--p); margin:var(--p)} .a.b{padding-left:9px} .a.c{margin:1px}",
		);
		let body = doc.body();
		let node = el(&mut doc, body, Tag::Div, "a b c");
		restyle(&mut doc);
		let cascade = doc.cascade(node);
		let rules = statuses(&cascade);
		assert!(rules.contains(&(".a".into(), "padding".into(), DeclStatus::Applied)), "{rules:?}");
		assert!(rules.contains(&(".a".into(), "margin".into(), DeclStatus::Overridden)), "{rules:?}");
		assert!(rules.contains(&(".a".into(), "--p".into(), DeclStatus::Applied)));
		let base = &doc.node(node).style.base;
		assert_eq!(base.get(Property::PaddingTop), &Value::Length(css::Length::Px(4.0)));
		assert_eq!(base.get(Property::PaddingLeft), &Value::Length(css::Length::Px(9.0)));
		applied_values_are_computed(&doc, node, &cascade);
	}

	#[test]
	fn all_overrides_what_came_before_it() {
		let mut doc = doc_with(".a{color:rgb(5,0,0)} .a.b{all:unset}");
		let body = doc.body();
		let node = el(&mut doc, body, Tag::Div, "a b");
		restyle(&mut doc);
		let rules = statuses(&doc.cascade(node));
		assert!(rules.contains(&(".a.b".into(), "all".into(), DeclStatus::Applied)), "{rules:?}");
		assert!(rules.contains(&(".a".into(), "color".into(), DeclStatus::Overridden)));
	}

	#[test]
	fn a_style_hook_can_inspect_a_scope_it_just_opened() {
		use crate::{ComputedStyle, ElementExtension, ExtensionDesc, Interest, register_extension};

		struct Probe(Cascade);
		impl ElementExtension for Probe {
			fn style_changed(
				&mut self,
				doc: &mut Document,
				node: NodeId,
				_style: &ComputedStyle,
			) -> Interest {
				doc.add_class(doc.parent(node).unwrap(), "region");
				self.0 = doc.cascade(node);
				Interest::Ignore
			}
		}

		let id = register_extension(ExtensionDesc {
			name:       "test-scope-probe",
			properties: Vec::new(),
			paints:     None,
			transforms: None,
			prepare:    None,
			finish:     None,
			create:     |_| Box::new(Probe(Cascade::default())),
		});
		let mut doc = doc_with("@scope (.region) { .leaf { width: 17px } }");
		let body = doc.body();
		let parent = el(&mut doc, body, Tag::Div, "");
		let leaf = el(&mut doc, parent, Tag::Div, "leaf");
		let next = el(&mut doc, parent, Tag::Span, "leaf");
		doc.track_extension(id, leaf);
		restyle(&mut doc);

		let rules = statuses(&doc.extension::<Probe>(id).unwrap().0);
		assert!(rules.contains(&(".leaf".into(), "width".into(), DeclStatus::Applied)), "{rules:?}");
		// The rest of this walk must see the new scope as well.
		assert_eq!(
			doc.node(next).style.computed.get(Property::Width),
			&Value::Length(css::Length::Px(17.0))
		);
	}

	#[test]
	fn ancestors_contribute_only_what_reaches_the_element() {
		let mut doc = doc_with(
			".outer{color:rgb(1,0,0); font-size:20px; --v:1} .inner{color:rgb(2,0,0); width:10px; \
			 --v:2} .leaf{font-size:inherit}",
		);
		let body = doc.body();
		let outer = el(&mut doc, body, Tag::Div, "outer");
		let inner = el(&mut doc, outer, Tag::Div, "inner");
		let leaf = el(&mut doc, inner, Tag::Span, "leaf");
		restyle(&mut doc);
		let cascade = doc.cascade(leaf);
		let sections: Vec<NodeId> = cascade.inherited.iter().map(|s| s.node).collect();
		assert_eq!(&sections[..2], &[inner, outer]);
		let of = |i: usize| -> Vec<(String, DeclStatus)> {
			cascade.inherited[i]
				.rules
				.iter()
				.filter(|r| !r.user_agent)
				.flat_map(|r| {
					r.declarations
						.iter()
						.map(|d| (d.name().to_owned(), d.status))
				})
				.collect()
		};
		assert_eq!(of(0), [
			("color".to_owned(), DeclStatus::Applied),
			("width".to_owned(), DeclStatus::NotInherited),
			("--v".to_owned(), DeclStatus::Applied),
		]);
		// `font-size: inherit` on the leaf lets the outer value through.
		assert_eq!(of(1), [
			("color".to_owned(), DeclStatus::Overridden),
			("font-size".to_owned(), DeclStatus::Applied),
			("--v".to_owned(), DeclStatus::Overridden),
		]);
		let computed = &doc.node(leaf).style.base;
		assert_eq!(computed.get(Property::Color), &Value::Color(css_color("rgb(2,0,0)")));
		assert_eq!(computed.get(Property::FontSize), &Value::Length(css::Length::Px(20.0)));
	}

	#[test]
	fn selectors_report_which_matched_and_pseudo_rules_trace_apart() {
		let mut doc = doc_with(
			".zz, .a{color:rgb(1,0,0)} .a::before{content:'x'; color:rgb(2,0,0)} \
			 .a::before{color:rgb(3,0,0)}",
		);
		let body = doc.body();
		let node = el(&mut doc, body, Tag::Div, "a");
		restyle(&mut doc);
		let cascade = doc.cascade(node);
		let own = &cascade.rules[0];
		assert_eq!(own.pseudo, None);
		assert_eq!(own.matched, [false, true]);
		let before: Vec<_> = cascade
			.rules
			.iter()
			.filter(|r| r.pseudo == Some(PseudoElement::Before))
			.flat_map(|r| r.declarations.iter().map(|d| (d.name(), d.status)))
			.collect();
		assert_eq!(before, [
			("color", DeclStatus::Applied),
			("content", DeclStatus::Applied),
			("color", DeclStatus::Overridden),
		]);
		// The generated box traces its host's `::before` rules.
		let generated = doc
			.children(node)
			.iter()
			.copied()
			.find(|&c| doc.node(c).pseudo == Some(PseudoElement::Before))
			.expect("a ::before box");
		let boxed = doc.cascade(generated);
		assert!(
			boxed
				.rules
				.iter()
				.all(|r| r.pseudo == Some(PseudoElement::Before))
		);
		assert_eq!(boxed.inherited.first().map(|s| s.node), Some(node));
	}

	/// A parsed color.
	fn css_color(text: &str) -> aiden_color::Rgba {
		match css::parse_value(Property::Color, text) {
			Ok(Value::Color(c)) => c,
			other => panic!("{other:?}"),
		}
	}
}
