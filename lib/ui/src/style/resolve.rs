//! `var()` resolution of declarations, with the parse step memoized: the same
//! substituted text recurs across elements and restyles (a token read by
//! every card, a theme switch recomputing the document), and parsing it is
//! the costly part.

use std::{cell::RefCell, rc::Rc};

use aiden_hash::HashMap;

use super::Vars;
use crate::css::{self, Length, Property, Rgba, Scheme, Value, Variables};

/// Live inputs of a Rust-authored expression. Custom property substitution
/// has already happened, so only the referenced token needs parsing.
pub(super) struct Inputs<'a> {
	vars:                    &'a Vars,
	scheme:                  Scheme,
	pub(super) reads_scheme: bool,
}

impl<'a> Inputs<'a> {
	pub(super) const fn new(vars: &'a Vars, scheme: Scheme) -> Self {
		Self { vars, scheme, reads_scheme: false }
	}

	fn value(&mut self, name: &str, property: Property) -> Option<Expanded> {
		let raw = self.vars.get(name)?;
		let text = css::pick_light_dark(raw, self.scheme);
		self.reads_scheme |= text.len() != raw.len();
		parse_memoized(property, text.trim())
	}
}

impl Variables for Inputs<'_> {
	fn color(&mut self, name: &str) -> Option<Rgba> {
		match &self.value(name, Property::Color)?.first()?.1 {
			Value::Color(color) => Some(*color),
			_ => None,
		}
	}

	fn length(&mut self, name: &str) -> Option<Length> {
		match &self.value(name, Property::Left)?.first()?.1 {
			Value::Length(length) => Some(length.clone()),
			_ => None,
		}
	}

	fn scheme(&mut self) -> Scheme {
		self.reads_scheme = true;
		self.scheme
	}
}

/// Longhands and values a `var()` declaration expands to.
pub(super) type Expanded = Rc<[(Property, Value)]>;

/// Memo entries kept at most; the memo starts over past it (values that keep
/// changing, like an animated width token, would otherwise grow it forever).
const CAPACITY: usize = 4096;

/// Parse results by property and substituted text (`None`: invalid).
#[derive(Default)]
struct Memo {
	/// Entries per property.
	parsed:        HashMap<Property, HashMap<Box<str>, Option<Expanded>>>,
	/// Entries across properties.
	len:           usize,
	/// [`css::registrations`] when the entries were parsed.
	registrations: usize,
}

thread_local! {
	/// Parsing is a pure function of the property, the text and the
	/// registered longhands and functions, so the memo goes stale only when
	/// those grow: sheet, scheme and environment changes reach it as
	/// different text.
	static MEMO: RefCell<Memo> = RefCell::default();
}

/// Substitutes `var()` in declared value `raw` of `property` from `vars`,
/// picks its `light-dark()` branches for `scheme` and parses it (expanding
/// shorthands), as [`css::resolve_unresolved`] does. `None` when a variable
/// is missing without fallback or the result is invalid (invalid at
/// computed-value time).
pub(super) fn resolve(
	property: Property,
	raw: &str,
	vars: &Vars,
	scheme: Scheme,
) -> Option<Expanded> {
	resolve_picking(property, raw, vars, scheme).0
}

/// [`resolve`], and whether the substituted text held a `light-dark()` it
/// picked a branch of: the result then depends on `scheme`
/// ([`super::ComputedStyle::reads_scheme`]).
pub(super) fn resolve_picking(
	property: Property,
	raw: &str,
	vars: &Vars,
	scheme: Scheme,
) -> (Option<Expanded>, bool) {
	let (expanded, picked, _) = resolve_picking_tracking(property, raw, vars, scheme);
	(expanded, picked)
}

/// [`resolve_picking`], also returning the [`super::vars::bit`] mask of every
/// custom property name looked up during substitution (including missing
/// names and transitive references).
pub(super) fn resolve_picking_tracking(
	property: Property,
	raw: &str,
	vars: &Vars,
	scheme: Scheme,
) -> (Option<Expanded>, bool, u64) {
	let reads = std::cell::Cell::new(0u64);
	let lookup = |name: &str| {
		reads.set(reads.get() | super::vars::bit(name));
		vars.get(name).map(|v| &**v)
	};
	let Some(substituted) = css::substitute_vars(raw, &lookup) else {
		return (None, false, reads.get());
	};
	let text = css::pick_light_dark(&substituted, scheme);
	// Picking drops at least the `light-dark(` of each call it picks.
	let picked = text.len() != substituted.len();
	(parse_memoized(property, &text), picked, reads.get())
}

/// Parses substituted, picked text `text` of `property`, memoized.
fn parse_memoized(property: Property, text: &str) -> Option<Expanded> {
	let registrations = css::registrations();
	MEMO.with_borrow_mut(|memo| {
		if memo.registrations != registrations {
			memo.parsed.clear();
			memo.len = 0;
			memo.registrations = registrations;
		}
		if let Some(hit) = memo.parsed.get(&property).and_then(|texts| texts.get(text)) {
			return hit.clone();
		}
		let parsed = css::parse_expanded(property, text).ok().map(Expanded::from);
		if memo.len >= CAPACITY {
			memo.parsed.clear();
			memo.len = 0;
		}
		memo.len += 1;
		memo
			.parsed
			.entry(property)
			.or_default()
			.insert(text.into(), parsed.clone());
		parsed
	})
}
