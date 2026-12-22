//! Content expressions compiled to a deterministic automaton, [`ContentMatch`]:
//! whether a sequence of child types is valid, what may
//! follow, what to insert to make content valid, and what to wrap a node
//! in so it fits.
//!
//! An expression (`"paragraph block*"`, `"(table_cell | table_header)+"`)
//! parses to a regular expression over node types, compiles to an NFA whose
//! edge order is significant (it decides filler content), then to a DFA by
//! subset construction. Every state of every expression lives in the
//! schema's one table, addressed by [`ContentMatch`].

use smallvec::SmallVec;
use aiden_hash::HashMap;

use super::{
	fragment::Fragment,
	schema::{NodeType, schema},
};

/// A state of a node type's content automaton: where matching its
/// children so far has got to.
pub type ContentMatch = Match<'static>;

/// A state of a content automaton whose states live in `'t` (the schema's
/// for [`ContentMatch`]).
#[derive(Clone, Copy)]
pub struct Match<'t> {
	/// The automaton's states.
	table: &'t [State],
	/// This state's index in it.
	id:    u16,
}

/// One automaton state.
#[derive(Clone, Debug)]
pub struct State {
	/// Outgoing edges in NFA order (the order filler content follows):
	/// a type and the index of the state after it.
	pub(crate) edges:     SmallVec<[(NodeType, u16); 4]>,
	/// Content may end here.
	pub(crate) valid_end: bool,
}

impl PartialEq for Match<'_> {
	fn eq(&self, other: &Self) -> bool {
		self.id == other.id && std::ptr::eq(self.table.as_ptr(), other.table.as_ptr())
	}
}

impl Eq for Match<'_> {}

impl std::fmt::Debug for Match<'_> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "ContentMatch({}", self.id)?;
		for (t, next) in &self.state().edges {
			write!(f, " {}->{next}", t.name())?;
		}
		write!(f, "{})", if self.valid_end() { " *" } else { "" })
	}
}

impl State {
	/// The state of a leaf: no content, a valid end.
	pub(crate) fn empty() -> Self {
		Self { edges: SmallVec::new(), valid_end: true }
	}
}

impl ContentMatch {
	/// State `id` of the schema's automaton.
	pub(crate) fn of(id: u16) -> Self {
		Self { table: &schema().states, id }
	}
}

impl<'t> Match<'t> {
	/// State `id` of `table`.
	#[cfg(test)]
	pub(crate) const fn in_table(table: &'t [State], id: u16) -> Self {
		Self { table, id }
	}

	/// The state.
	fn state(self) -> &'t State {
		&self.table[usize::from(self.id)]
	}

	/// The state after an edge to `id`.
	const fn to(self, id: u16) -> Self {
		Self { table: self.table, id }
	}

	/// Whether this is the empty match (no content allowed: a leaf's).
	pub const fn is_empty(self) -> bool {
		self.id == 0
	}

	/// Whether content may end here.
	pub fn valid_end(self) -> bool {
		self.state().valid_end
	}

	/// The state after a child of type `t`, if one may come next.
	pub fn match_type(self, t: NodeType) -> Option<Self> {
		self
			.state()
			.edges
			.iter()
			.find(|e| e.0 == t)
			.map(|e| self.to(e.1))
	}

	/// The state after children `start..end` of `frag`, if they match.
	pub fn match_fragment(self, frag: &Fragment, start: usize, end: usize) -> Option<Self> {
		let mut cur = self;
		for i in start..end {
			cur = cur.match_type(frag.child(i).kind())?;
		}
		Some(cur)
	}

	/// Whether the content here is inline.
	pub fn inline_content(self) -> bool {
		self.state().edges.first().is_some_and(|e| e.0.is_inline())
	}

	/// The first type that may come next and can be created to fill a slot.
	pub fn default_type(self) -> Option<NodeType> {
		self
			.state()
			.edges
			.iter()
			.map(|e| e.0)
			.find(|t| !(t.is_text() || t.has_required_attrs()))
	}

	/// Whether some type may come next in both.
	pub fn compatible(self, other: Self) -> bool {
		let a = &self.state().edges;
		let b = &other.state().edges;
		a.iter().any(|x| b.iter().any(|y| x.0 == y.0))
	}

	/// The number of outgoing edges.
	pub fn edge_count(self) -> usize {
		self.state().edges.len()
	}

	/// Outgoing edge `n`: a type and the state after it.
	pub fn edge(self, n: usize) -> (NodeType, Self) {
		let (t, id) = self.state().edges[n];
		(t, self.to(id))
	}

	/// Nodes to insert before `after` (from its child `start_index`) so it
	/// matches from here: empty when it already does, `None` when nothing
	/// can make it. With `to_end`, the content must also end validly.
	pub fn fill_before(
		self,
		after: &Fragment,
		to_end: bool,
		start_index: usize,
	) -> Option<Fragment> {
		/// Depth-first over generatable edges, in edge order.
		fn search<'t>(
			m: Match<'t>,
			types: &mut Vec<NodeType>,
			seen: &mut Vec<Match<'t>>,
			after: &Fragment,
			to_end: bool,
			start: usize,
		) -> Option<Fragment> {
			if let Some(done) = m.match_fragment(after, start, after.child_count())
				&& (!to_end || done.valid_end())
			{
				let nodes = types
					.iter()
					.map(|t| t.create_and_fill(None, Fragment::empty(), super::MarkSet::none()))
					.collect::<Option<Vec<_>>>()?;
				return Some(Fragment::from_vec(nodes));
			}
			for &(t, next) in &m.state().edges {
				let next = m.to(next);
				if !t.is_text() && !t.has_required_attrs() && !seen.contains(&next) {
					seen.push(next);
					types.push(t);
					if let Some(found) = search(next, types, seen, after, to_end, start) {
						return Some(found);
					}
					types.pop();
				}
			}
			None
		}
		search(self, &mut Vec::new(), &mut vec![self], after, to_end, start_index)
	}

	/// The wrappers (outermost first) a node of type `target` needs to fit
	/// here: empty when it fits directly, `None` when no wrapping works.
	pub fn find_wrapping(self, target: NodeType) -> Option<SmallVec<[NodeType; 4]>> {
		/// A breadth-first search node: a state, the type that led into it
		/// and the search node it came from.
		struct Active<'t> {
			/// The state.
			m:   Match<'t>,
			/// The wrapper type entered.
			t:   Option<NodeType>,
			/// The previous search node.
			via: Option<usize>,
		}
		let mut active = vec![Active { m: self, t: None, via: None }];
		let mut seen: SmallVec<[NodeType; 8]> = SmallVec::new();
		let mut head = 0;
		while head < active.len() {
			let current = head;
			head += 1;
			let m = active[current].m;
			if m.match_type(target).is_some() {
				let mut out = SmallVec::new();
				let mut at = Some(current);
				while let Some(i) = at {
					if let Some(t) = active[i].t {
						out.push(t);
					}
					at = active[i].via;
				}
				out.reverse();
				return Some(out);
			}
			for &(t, next) in &m.state().edges {
				if !t.is_leaf()
					&& !t.has_required_attrs()
					&& !seen.contains(&t)
					&& (active[current].t.is_none() || m.to(next).valid_end())
				{
					active.push(Active { m: t.content_match(), t: Some(t), via: Some(current) });
					seen.push(t);
				}
			}
		}
		None
	}
}

/// A content expression that does not compile.
#[derive(Debug, thiserror::Error)]
pub enum ExprError {
	/// Bad syntax.
	#[error("{0}")]
	Syntax(&'static str),
	/// A name that is neither a node type nor a group.
	#[error("no node type or group {0:?}")]
	Unknown(String),
	/// Inline and block types in one expression.
	#[error("mixing inline and block content")]
	Mixed,
}

/// A parsed expression.
enum Expr {
	/// Any of these.
	Choice(Vec<Self>),
	/// These in order.
	Seq(Vec<Self>),
	/// One or more.
	Plus(Box<Self>),
	/// Zero or more.
	Star(Box<Self>),
	/// Zero or one.
	Opt(Box<Self>),
	/// `min` to `max` (`None`: unbounded) repetitions.
	Range(usize, Option<usize>, Box<Self>),
	/// A node type.
	Name(NodeType),
}

/// Tokens of an expression.
struct Tokens<'a> {
	/// The tokens.
	toks:   Vec<&'a str>,
	/// The next one.
	pos:    usize,
	/// Whether the names so far are inline (`None`: none yet).
	inline: Option<bool>,
}

impl<'a> Tokens<'a> {
	/// Splits `s` into names, numbers and single punctuation characters.
	fn new(s: &'a str) -> Self {
		let mut toks = Vec::new();
		let b = s.as_bytes();
		let mut i = 0;
		while i < b.len() {
			if b[i].is_ascii_whitespace() {
				i += 1;
			} else if b[i].is_ascii_alphanumeric() || b[i] == b'_' {
				let start = i;
				while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
					i += 1;
				}
				toks.push(&s[start..i]);
			} else {
				toks.push(&s[i..=i]);
				i += 1;
			}
		}
		Self { toks, pos: 0, inline: None }
	}

	/// The next token.
	fn next(&self) -> Option<&'a str> {
		self.toks.get(self.pos).copied()
	}

	/// Consumes `tok` if it is next.
	fn eat(&mut self, tok: &str) -> bool {
		let hit = self.next() == Some(tok);
		if hit {
			self.pos += 1;
		}
		hit
	}
}

/// `a | b`.
fn parse_expr(s: &mut Tokens) -> Result<Expr, ExprError> {
	let mut exprs = vec![parse_seq(s)?];
	while s.eat("|") {
		exprs.push(parse_seq(s)?);
	}
	Ok(if exprs.len() == 1 {
		exprs.remove(0)
	} else {
		Expr::Choice(exprs)
	})
}

/// `a b`.
fn parse_seq(s: &mut Tokens) -> Result<Expr, ExprError> {
	let mut exprs = vec![parse_subscript(s)?];
	while s.next().is_some_and(|t| t != ")" && t != "|") {
		exprs.push(parse_subscript(s)?);
	}
	Ok(if exprs.len() == 1 {
		exprs.remove(0)
	} else {
		Expr::Seq(exprs)
	})
}

/// `a+`, `a*`, `a?`, `a{n,m}`.
fn parse_subscript(s: &mut Tokens) -> Result<Expr, ExprError> {
	let mut expr = parse_atom(s)?;
	loop {
		expr = if s.eat("+") {
			Expr::Plus(Box::new(expr))
		} else if s.eat("*") {
			Expr::Star(Box::new(expr))
		} else if s.eat("?") {
			Expr::Opt(Box::new(expr))
		} else if s.eat("{") {
			let min = parse_num(s)?;
			let max = if s.eat(",") {
				if s.next() == Some("}") {
					None
				} else {
					Some(parse_num(s)?)
				}
			} else {
				Some(min)
			};
			if !s.eat("}") {
				return Err(ExprError::Syntax("unclosed braced range"));
			}
			Expr::Range(min, max, Box::new(expr))
		} else {
			return Ok(expr);
		};
	}
}

/// A number in a range.
fn parse_num(s: &mut Tokens) -> Result<usize, ExprError> {
	let n = s
		.next()
		.and_then(|t| t.parse().ok())
		.ok_or(ExprError::Syntax("expected a number"))?;
	s.pos += 1;
	Ok(n)
}

/// `(a)` or a name (a type, or every type of a group).
fn parse_atom(s: &mut Tokens) -> Result<Expr, ExprError> {
	if s.eat("(") {
		let expr = parse_expr(s)?;
		if !s.eat(")") {
			return Err(ExprError::Syntax("missing closing paren"));
		}
		return Ok(expr);
	}
	let name = s
		.next()
		.filter(|t| t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
		.ok_or(ExprError::Syntax("unexpected token"))?;
	let types: Vec<NodeType> = match NodeType::named(name) {
		Some(t) => vec![t],
		None => NodeType::ALL
			.into_iter()
			.filter(|t| t.in_group(name))
			.collect(),
	};
	if types.is_empty() {
		return Err(ExprError::Unknown(name.to_owned()));
	}
	let mut exprs = Vec::with_capacity(types.len());
	for t in types {
		match s.inline {
			None => s.inline = Some(t.is_inline()),
			Some(i) if i != t.is_inline() => return Err(ExprError::Mixed),
			Some(_) => {},
		}
		exprs.push(Expr::Name(t));
	}
	s.pos += 1;
	Ok(if exprs.len() == 1 {
		exprs.remove(0)
	} else {
		Expr::Choice(exprs)
	})
}

/// An NFA edge: a type (`None`: an epsilon edge) to a state (`None` until
/// connected).
struct Edge {
	/// The type it consumes.
	term: Option<NodeType>,
	/// The state it leads to.
	to:   Option<usize>,
}

/// The NFA of an expression: states holding edge indices; state 0 starts,
/// the last state accepts.
struct Nfa {
	/// Each state's outgoing edges (indices into `edges`), in order.
	states: Vec<Vec<usize>>,
	/// Every edge.
	edges:  Vec<Edge>,
}

impl Nfa {
	/// Builds the NFA of `expr`.
	fn build(expr: &Expr) -> Self {
		let mut nfa = Self { states: vec![Vec::new()], edges: Vec::new() };
		let out = nfa.compile(expr, 0);
		let end = nfa.node();
		nfa.connect(&out, end);
		nfa
	}

	/// A new state.
	fn node(&mut self) -> usize {
		self.states.push(Vec::new());
		self.states.len() - 1
	}

	/// A new edge out of `from`.
	fn edge(&mut self, from: usize, to: Option<usize>, term: Option<NodeType>) -> usize {
		self.edges.push(Edge { term, to });
		let e = self.edges.len() - 1;
		self.states[from].push(e);
		e
	}

	/// Points the dangling `edges` at `to`.
	fn connect(&mut self, edges: &[usize], to: usize) {
		for &e in edges {
			self.edges[e].to = Some(to);
		}
	}

	/// Adds `expr` starting at `from`; returns its dangling exit edges.
	fn compile(&mut self, expr: &Expr, from: usize) -> Vec<usize> {
		match expr {
			Expr::Choice(exprs) => exprs.iter().flat_map(|e| self.compile(e, from)).collect(),
			Expr::Seq(exprs) => {
				let mut from = from;
				for (i, e) in exprs.iter().enumerate() {
					let next = self.compile(e, from);
					if i == exprs.len() - 1 {
						return next;
					}
					from = self.node();
					self.connect(&next, from);
				}
				Vec::new()
			},
			Expr::Star(e) => {
				let lp = self.node();
				self.edge(from, Some(lp), None);
				let inner = self.compile(e, lp);
				self.connect(&inner, lp);
				vec![self.edge(lp, None, None)]
			},
			Expr::Plus(e) => {
				let lp = self.node();
				let first = self.compile(e, from);
				self.connect(&first, lp);
				let again = self.compile(e, lp);
				self.connect(&again, lp);
				vec![self.edge(lp, None, None)]
			},
			Expr::Opt(e) => {
				let mut out = vec![self.edge(from, None, None)];
				out.extend(self.compile(e, from));
				out
			},
			Expr::Range(min, max, e) => {
				let mut cur = from;
				for _ in 0..*min {
					let next = self.node();
					let inner = self.compile(e, cur);
					self.connect(&inner, next);
					cur = next;
				}
				match max {
					None => {
						let inner = self.compile(e, cur);
						self.connect(&inner, cur);
					},
					Some(max) => {
						for _ in *min..*max {
							let next = self.node();
							self.edge(cur, Some(next), None);
							let inner = self.compile(e, cur);
							self.connect(&inner, next);
							cur = next;
						}
					},
				}
				vec![self.edge(cur, None, None)]
			},
			Expr::Name(t) => vec![self.edge(from, None, Some(*t))],
		}
	}

	/// The states reachable from `node` by epsilon edges, descending;
	/// states with a single epsilon edge out are skipped (they would only
	/// duplicate DFA states).
	fn null_from(&self, node: usize) -> Vec<usize> {
		/// Collects into `out`.
		fn scan(nfa: &Nfa, node: usize, out: &mut Vec<usize>) {
			let edges = &nfa.states[node];
			if let [e] = edges[..]
				&& nfa.edges[e].term.is_none()
			{
				return scan(nfa, nfa.edges[e].to.expect("connected"), out);
			}
			out.push(node);
			for &e in edges {
				let edge = &nfa.edges[e];
				let to = edge.to.expect("connected");
				if edge.term.is_none() && !out.contains(&to) {
					scan(nfa, to, out);
				}
			}
		}
		let mut out = Vec::new();
		scan(self, node, &mut out);
		out.sort_unstable_by(|a, b| b.cmp(a));
		out
	}
}

/// Compiles `expr` into `states` (whose state 0 is the empty match);
/// returns the index of its start state.
pub fn compile(expr: &str, states: &mut Vec<State>) -> Result<u16, ExprError> {
	let mut toks = Tokens::new(expr);
	if toks.next().is_none() {
		return Ok(0);
	}
	let parsed = parse_expr(&mut toks)?;
	if toks.next().is_some() {
		return Err(ExprError::Syntax("unexpected trailing text"));
	}
	let nfa = Nfa::build(&parsed);
	let mut labeled = HashMap::default();
	let start = nfa.null_from(0);
	Ok(explore(&nfa, start, &mut labeled, states))
}

/// The DFA state for the NFA state set `set` (subset construction).
fn explore(
	nfa: &Nfa,
	set: Vec<usize>,
	labeled: &mut HashMap<Vec<usize>, u16>,
	states: &mut Vec<State>,
) -> u16 {
	let mut out: Vec<(NodeType, Vec<usize>)> = Vec::new();
	for &node in &set {
		for &e in &nfa.states[node] {
			let edge = &nfa.edges[e];
			let Some(term) = edge.term else {
				continue;
			};
			let at = if let Some(i) = out.iter().position(|o| o.0 == term) {
				i
			} else {
				out.push((term, Vec::new()));
				out.len() - 1
			};
			for n in nfa.null_from(edge.to.expect("connected")) {
				if !out[at].1.contains(&n) {
					out[at].1.push(n);
				}
			}
		}
	}
	let id = u16::try_from(states.len()).expect("fewer than 65536 content states");
	states
		.push(State { edges: SmallVec::new(), valid_end: set.contains(&(nfa.states.len() - 1)) });
	labeled.insert(set, id);
	for (term, mut next) in out {
		next.sort_unstable_by(|a, b| b.cmp(a));
		let to = match labeled.get(&next) {
			Some(&m) => m,
			None => explore(nfa, next, labeled, states),
		};
		states[usize::from(id)].edges.push((term, to));
	}
	id
}

/// `expr` compiled into a table of its own (tests of expressions no node
/// type uses): the table and the start state's index
/// ([`Match::in_table`]).
#[cfg(test)]
pub fn parse(expr: &str) -> (Vec<State>, u16) {
	let mut states = vec![State::empty()];
	let id = compile(expr, &mut states).expect("valid expression");
	(states, id)
}
