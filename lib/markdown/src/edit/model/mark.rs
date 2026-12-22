//! Marks (strong, emphasis, links, …) and sorted mark sets.

use std::{fmt, sync::Arc};

use super::schema::MarkType;

/// A mark on inline content: a type and its attributes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mark {
	/// Its type.
	pub kind:  MarkType,
	/// Its attributes.
	pub attrs: MarkAttrs,
}

/// A mark's attributes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarkAttrs {
	/// None.
	#[default]
	None,
	/// A link's target.
	Link {
		/// Where it points.
		href:  Arc<str>,
		/// Its title.
		title: Option<Arc<str>>,
	},
}

impl Mark {
	/// A mark of `kind` without attributes.
	pub const fn new(kind: MarkType) -> Self {
		Self { kind, attrs: MarkAttrs::None }
	}

	/// A link to `href`.
	pub fn link(href: &str, title: Option<&str>) -> Self {
		Self {
			kind:  MarkType::Link,
			attrs: MarkAttrs::Link { href: Arc::from(href), title: title.map(Arc::from) },
		}
	}

	/// `set` with this mark added in rank order: the set itself when it
	/// already holds this mark or a mark excluding it; marks this one
	/// excludes give way.
	pub fn add_to_set(&self, set: &MarkSet) -> MarkSet {
		let mut copy: Option<Vec<Self>> = None;
		let mut placed = false;
		for (i, other) in set.iter().enumerate() {
			if self == other {
				return set.clone();
			}
			if self.kind.excludes(other.kind) {
				if copy.is_none() {
					copy = Some(set.as_slice()[..i].to_vec());
				}
			} else if other.kind.excludes(self.kind) {
				return set.clone();
			} else {
				if !placed && other.kind.rank() > self.kind.rank() {
					let c = copy.get_or_insert_with(|| set.as_slice()[..i].to_vec());
					c.push(self.clone());
					placed = true;
				}
				if let Some(c) = &mut copy {
					c.push(other.clone());
				}
			}
		}
		let mut copy = copy.unwrap_or_else(|| set.as_slice().to_vec());
		if !placed {
			copy.push(self.clone());
		}
		MarkSet::from_sorted(copy)
	}

	/// `set` without this mark (the set itself when it lacks it).
	pub fn remove_from_set(&self, set: &MarkSet) -> MarkSet {
		match set.iter().position(|m| m == self) {
			Some(i) => {
				let mut v = set.as_slice().to_vec();
				v.remove(i);
				MarkSet::from_sorted(v)
			},
			None => set.clone(),
		}
	}

	/// Whether `set` holds this mark.
	pub fn is_in_set(&self, set: &MarkSet) -> bool {
		set.iter().any(|m| m == self)
	}
}

/// A set of marks sorted by rank, shared (cloning is a reference count).
#[derive(Clone, Default)]
pub struct MarkSet(Option<Arc<[Mark]>>);

impl MarkSet {
	/// The empty set.
	pub const fn none() -> Self {
		Self(None)
	}

	/// A set of marks already sorted by rank and free of exclusions.
	pub(crate) fn from_sorted(marks: Vec<Mark>) -> Self {
		if marks.is_empty() {
			Self(None)
		} else {
			Self(Some(Arc::from(marks)))
		}
	}

	/// A set of one mark.
	pub fn one(mark: Mark) -> Self {
		Self(Some(Arc::from([mark])))
	}

	/// A properly sorted set of `marks` (later ones win over marks they
	/// exclude).
	pub fn from_marks(marks: impl IntoIterator<Item = Mark>) -> Self {
		marks
			.into_iter()
			.fold(Self::none(), |set, m| m.add_to_set(&set))
	}

	/// The marks, in rank order.
	pub fn as_slice(&self) -> &[Mark] {
		self.0.as_deref().unwrap_or(&[])
	}

	/// The marks, in rank order.
	pub fn iter(&self) -> std::slice::Iter<'_, Mark> {
		self.as_slice().iter()
	}

	/// The number of marks.
	pub fn len(&self) -> usize {
		self.as_slice().len()
	}

	/// Whether it holds no mark.
	pub const fn is_empty(&self) -> bool {
		self.0.is_none()
	}

	/// Its mark of type `kind`, if any.
	pub fn get(&self, kind: MarkType) -> Option<&Mark> {
		self.iter().find(|m| m.kind == kind)
	}

	/// Whether it holds a mark of type `kind`.
	pub fn has(&self, kind: MarkType) -> bool {
		self.get(kind).is_some()
	}

	/// The set with `mark` added ([`Mark::add_to_set`]).
	#[must_use]
	pub fn with(&self, mark: &Mark) -> Self {
		mark.add_to_set(self)
	}

	/// The set without `mark` ([`Mark::remove_from_set`]).
	#[must_use]
	pub fn without(&self, mark: &Mark) -> Self {
		mark.remove_from_set(self)
	}

	/// The set without any mark of type `kind`.
	#[must_use]
	pub fn without_type(&self, kind: MarkType) -> Self {
		if self.has(kind) {
			Self::from_sorted(self.iter().filter(|m| m.kind != kind).cloned().collect())
		} else {
			self.clone()
		}
	}

	/// Whether both hold the same marks (cheap when they share storage).
	pub fn same(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(Some(a), Some(b)) => Arc::ptr_eq(a, b) || a[..] == b[..],
			_ => false,
		}
	}
}

impl PartialEq for MarkSet {
	fn eq(&self, other: &Self) -> bool {
		self.same(other)
	}
}

impl Eq for MarkSet {}

impl std::hash::Hash for MarkSet {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.as_slice().hash(state);
	}
}

impl fmt::Debug for MarkSet {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_list()
			.entries(self.iter().map(|m| m.kind.name()))
			.finish()
	}
}

impl<'a> IntoIterator for &'a MarkSet {
	type IntoIter = std::slice::Iter<'a, Mark>;
	type Item = &'a Mark;

	fn into_iter(self) -> Self::IntoIter {
		self.iter()
	}
}
