//! The layer data both encodings parse into, as Sdf models it: a tree of
//! prim specs (variants included) holding fields, and property specs with
//! their own fields; values typed loosely enough for `.usda` and `.usdc`
//! alike.

use std::borrow::Cow;

use aiden_hash::HashMap;

/// An interned prim, variant set or variant name.
pub type Name = u32;

/// Names shared by every layer of a stage, so child lookups hash an integer.
#[derive(Default)]
pub struct Names {
	/// Name by text.
	map:  HashMap<Box<str>, Name>,
	/// Text by name.
	list: Vec<Box<str>>,
}

impl Names {
	/// The name of `text`, interned on first use.
	pub fn intern(&mut self, text: &str) -> Name {
		if let Some(&name) = self.map.get(text) {
			return name;
		}
		let name = self.list.len() as Name;
		self.list.push(text.into());
		self.map.insert(text.into(), name);
		name
	}

	/// The name of `text` when some layer uses it.
	pub fn get(&self, text: &str) -> Option<Name> {
		self.map.get(text).copied()
	}

	/// The text of `name`.
	pub fn text(&self, name: Name) -> &str {
		self.list.get(name as usize).map_or("", |s| s)
	}
}

/// A list-editing operation (Sdf list op): explicit items replace what
/// weaker layers say; otherwise the edits apply in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListOp<T> {
	/// Items replacing the weaker list (`references = [...]`).
	pub explicit:  Option<Vec<T>>,
	/// Items added where absent (`add`).
	pub added:     Vec<T>,
	/// Items moved or put in front (`prepend`).
	pub prepended: Vec<T>,
	/// Items moved or put at the end (`append`).
	pub appended:  Vec<T>,
	/// Items removed (`delete`).
	pub deleted:   Vec<T>,
	/// The order to sort present items into (`reorder`).
	pub ordered:   Vec<T>,
}

impl<T> Default for ListOp<T> {
	fn default() -> Self {
		Self {
			explicit:  None,
			added:     Vec::new(),
			prepended: Vec::new(),
			appended:  Vec::new(),
			deleted:   Vec::new(),
			ordered:   Vec::new(),
		}
	}
}

impl<T: Clone> ListOp<T> {
	/// Edits `list` (the weaker layers' result) by this op; `same` says
	/// whether two items name the same thing.
	pub fn apply(&self, list: &mut Vec<T>, same: impl Fn(&T, &T) -> bool) {
		if let Some(explicit) = &self.explicit {
			list.clone_from(explicit);
			return;
		}
		list.retain(|item| !self.deleted.iter().any(|d| same(d, item)));
		for item in &self.added {
			if !list.iter().any(|i| same(i, item)) {
				list.push(item.clone());
			}
		}
		if !self.prepended.is_empty() {
			list.retain(|item| !self.prepended.iter().any(|p| same(p, item)));
			let rest = std::mem::take(list);
			list.extend(self.prepended.iter().cloned());
			list.extend(rest);
		}
		if !self.appended.is_empty() {
			list.retain(|item| !self.appended.iter().any(|p| same(p, item)));
			list.extend(self.appended.iter().cloned());
		}
		if !self.ordered.is_empty() {
			let mut sorted: Vec<T> = Vec::with_capacity(list.len());
			for key in &self.ordered {
				if let Some(at) = list.iter().position(|i| same(i, key)) {
					sorted.push(list.remove(at));
				}
			}
			// Items the order does not name keep their place after the
			// named ones (Sdf keeps them relative to their neighbours).
			sorted.append(list);
			*list = sorted;
		}
	}

	/// The op's items mapped through `f`.
	pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> ListOp<U> {
		let mut each = |items: Vec<T>| items.into_iter().map(&mut f).collect::<Vec<U>>();
		ListOp {
			explicit:  self.explicit.map(&mut each),
			added:     each(self.added),
			prepended: each(self.prepended),
			appended:  each(self.appended),
			deleted:   each(self.deleted),
			ordered:   each(self.ordered),
		}
	}
}

/// A reference or payload arc as authored.
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
	/// The layer's asset path as written; empty: an internal reference.
	pub asset:  Box<str>,
	/// The target prim; empty: the layer's `defaultPrim`.
	pub path:   Box<str>,
	/// Layer offset: added to the referenced times …
	pub offset: f64,
	/// … after scaling them.
	pub scale:  f64,
}

/// A value of a field: metadata, an attribute default or time sample.
///
/// Arrays of tuples are flattened (`point3f[]` → x y z x y z …);
/// quaternions are stored x y z w (imaginary first, as crate files do);
/// matrices row by row as written (row vectors, translation in the last
/// row).
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
	/// `None`: a value block (also `AnimationBlock`).
	Blocked,
	/// A boolean.
	Bool(bool),
	/// Any integer scalar.
	Int(i64),
	/// Any real scalar (half, float, double, timecode).
	Real(f64),
	/// A vector, quaternion or matrix scalar.
	Tuple(Vec<f64>),
	/// A token or string (also specifiers and other enum fields).
	Token(Box<str>),
	/// An asset path.
	Asset(Box<str>),
	/// A path.
	Path(Box<str>),
	/// `bool[]`, `uchar[]`, `int[]`, `uint[]` and their tuples.
	Ints(Vec<i32>),
	/// `int64[]`, `uint64[]`.
	Int64s(Vec<i64>),
	/// `half[]`, `float[]` and their tuples and quaternions.
	Floats(Vec<f32>),
	/// `double[]`, `timecode[]`, their tuples, quaternions and matrices.
	Doubles(Vec<f64>),
	/// `token[]`, `string[]`.
	Tokens(Vec<Box<str>>),
	/// `asset[]`.
	Assets(Vec<Box<str>>),
	/// A path vector.
	Paths(Vec<Box<str>>),
	/// A dictionary (`customData`, `variants`), keys in order.
	Dict(Vec<(Box<str>, Self)>),
	/// A token or string list op (`apiSchemas`, `variantSets`).
	TokenOp(ListOp<Box<str>>),
	/// A path list op (`inherits`, connections, relationship targets).
	PathOp(ListOp<Box<str>>),
	/// A reference or payload list op.
	RefOp(ListOp<Reference>),
	/// An integer list op (`inactiveIds`).
	IntOp(ListOp<i64>),
	/// Layer offsets (`subLayerOffsets`): offset and scale pairs.
	Offsets(Vec<(f64, f64)>),
	/// Time samples, by time.
	Samples(Vec<(f64, Self)>),
}

impl Value {
	/// Text of a token, string or asset.
	pub fn text(&self) -> Option<&str> {
		match self {
			Self::Token(s) | Self::Asset(s) | Self::Path(s) => Some(s),
			_ => None,
		}
	}

	/// A real scalar (integers and booleans convert; one-element arrays
	/// too).
	pub fn real(&self) -> Option<f64> {
		match self {
			Self::Real(v) => Some(*v),
			Self::Int(v) => Some(*v as f64),
			Self::Bool(v) => Some(f64::from(u8::from(*v))),
			Self::Tuple(v) | Self::Doubles(v) if v.len() == 1 => Some(v[0]),
			Self::Floats(v) if v.len() == 1 => Some(f64::from(v[0])),
			Self::Ints(v) if v.len() == 1 => Some(f64::from(v[0])),
			_ => None,
		}
	}

	/// A boolean (numbers: nonzero).
	pub fn bool(&self) -> Option<bool> {
		match self {
			Self::Bool(b) => Some(*b),
			Self::Int(v) => Some(*v != 0),
			Self::Real(v) => Some(*v != 0.0),
			_ => None,
		}
	}

	/// Any numeric array (or tuple) as `f32`s.
	pub fn floats(&self) -> Option<Cow<'_, [f32]>> {
		match self {
			Self::Floats(v) => Some(Cow::Borrowed(v)),
			Self::Doubles(v) | Self::Tuple(v) => {
				Some(Cow::Owned(v.iter().map(|&d| d as f32).collect()))
			},
			Self::Ints(v) => Some(Cow::Owned(v.iter().map(|&i| i as f32).collect())),
			Self::Int64s(v) => Some(Cow::Owned(v.iter().map(|&i| i as f32).collect())),
			Self::Real(_) | Self::Int(_) => self.real().map(|v| Cow::Owned(vec![v as f32])),
			_ => None,
		}
	}

	/// Any numeric array (or tuple) as `f64`s.
	pub fn doubles(&self) -> Option<Cow<'_, [f64]>> {
		match self {
			Self::Doubles(v) | Self::Tuple(v) => Some(Cow::Borrowed(v)),
			Self::Floats(v) => Some(Cow::Owned(v.iter().map(|&f| f64::from(f)).collect())),
			Self::Ints(v) => Some(Cow::Owned(v.iter().map(|&i| f64::from(i)).collect())),
			Self::Int64s(v) => Some(Cow::Owned(v.iter().map(|&i| i as f64).collect())),
			Self::Real(_) | Self::Int(_) => self.real().map(|v| Cow::Owned(vec![v])),
			_ => None,
		}
	}

	/// An integer array (int64s saturate; integral reals convert).
	pub fn ints(&self) -> Option<Cow<'_, [i32]>> {
		match self {
			Self::Ints(v) => Some(Cow::Borrowed(v)),
			Self::Int64s(v) => Some(Cow::Owned(
				v.iter()
					.map(|&i| i.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
					.collect(),
			)),
			Self::Floats(v) => Some(Cow::Owned(v.iter().map(|&f| f as i32).collect())),
			Self::Doubles(v) => Some(Cow::Owned(v.iter().map(|&f| f as i32).collect())),
			Self::Int(i) => Some(Cow::Owned(vec![*i as i32])),
			_ => None,
		}
	}

	/// A token or string array (a single token counts).
	pub fn tokens(&self) -> Option<Cow<'_, [Box<str>]>> {
		match self {
			Self::Tokens(v) | Self::Assets(v) | Self::Paths(v) => Some(Cow::Borrowed(v)),
			Self::Token(s) => Some(Cow::Owned(vec![s.clone()])),
			_ => None,
		}
	}

	/// The entry `key` of a dictionary.
	pub fn entry(&self, key: &str) -> Option<&Self> {
		match self {
			Self::Dict(entries) => entries.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
			_ => None,
		}
	}

	/// Linear interpolation towards `next` by `t` (numbers and numeric
	/// arrays of equal length); None when they do not interpolate.
	pub fn lerp(&self, next: &Self, t: f64) -> Option<Self> {
		let mix = |a: f64, b: f64| a + (b - a) * t;
		Some(match (self, next) {
			(Self::Real(a), Self::Real(b)) => Self::Real(mix(*a, *b)),
			(Self::Tuple(a), Self::Tuple(b)) if a.len() == b.len() => {
				Self::Tuple(a.iter().zip(b).map(|(&a, &b)| mix(a, b)).collect())
			},
			(Self::Floats(a), Self::Floats(b)) if a.len() == b.len() => Self::Floats(
				a.iter()
					.zip(b)
					.map(|(&a, &b)| mix(f64::from(a), f64::from(b)) as f32)
					.collect(),
			),
			(Self::Doubles(a), Self::Doubles(b)) if a.len() == b.len() => {
				Self::Doubles(a.iter().zip(b).map(|(&a, &b)| mix(a, b)).collect())
			},
			_ => return None,
		})
	}
}

/// Fields of a spec, in authored order (few per spec: a scan is cheapest).
pub type Fields = Vec<(Box<str>, Value)>;

/// The value of field `name`.
pub fn field<'a>(fields: &'a Fields, name: &str) -> Option<&'a Value> {
	fields.iter().find(|(k, _)| &**k == name).map(|(_, v)| v)
}

/// Sets field `name`, replacing an earlier value.
pub fn set_field(fields: &mut Fields, name: &str, value: Value) {
	if let Some(slot) = fields.iter_mut().find(|(k, _)| &**k == name) {
		slot.1 = value;
	} else {
		fields.push((name.into(), value));
	}
}

/// An attribute or relationship spec.
#[derive(Clone, Debug)]
pub struct Property {
	/// Its namespaced name (`primvars:st`, `xformOp:translate`).
	pub name:   Box<str>,
	/// `typeName`, `default`, `timeSamples`, `connectionPaths`,
	/// `targetPaths`, `interpolation` …
	pub fields: Fields,
}

/// A prim spec, a variant spec (holding what the variant adds to its prim),
/// or the pseudo-root (holding the layer metadata).
#[derive(Clone, Debug, Default)]
pub struct PrimSpec {
	/// Its name; a variant spec's variant name.
	pub name:         Name,
	/// `specifier`, `typeName`, `references`, `variantSelection` …
	pub fields:       Fields,
	/// Child prim specs in order.
	pub children:     Vec<u32>,
	/// Its properties.
	pub properties:   Vec<Property>,
	/// Variant sets: name and the variant specs in them.
	pub variant_sets: Vec<(Name, Vec<(Name, u32)>)>,
	/// Parsing reached its end (a streamed text layer may stop inside).
	pub complete:     bool,
}

impl PrimSpec {
	/// The property `name`.
	pub fn property(&self, name: &str) -> Option<&Property> {
		self.properties.iter().find(|p| &*p.name == name)
	}

	/// The property `name`, created on first use.
	pub fn property_mut(&mut self, name: &str) -> &mut Property {
		let at = self
			.properties
			.iter()
			.position(|p| &*p.name == name)
			.unwrap_or_else(|| {
				self
					.properties
					.push(Property { name: name.into(), fields: Fields::new() });
				self.properties.len() - 1
			});
		&mut self.properties[at]
	}
}

/// One parsed layer: specs in an arena, 0 the pseudo-root.
#[derive(Debug)]
pub struct Layer {
	/// Every prim and variant spec.
	pub specs:    Vec<PrimSpec>,
	/// Child prim spec by parent spec and name.
	pub children: HashMap<(u32, Name), u32>,
}

impl Default for Layer {
	fn default() -> Self {
		Self {
			specs:    vec![PrimSpec { complete: true, ..PrimSpec::default() }],
			children: HashMap::default(),
		}
	}
}

impl Layer {
	/// The layer metadata.
	pub fn meta(&self) -> &Fields {
		&self.specs[0].fields
	}

	/// The child of spec `parent` named `name`, created on first use.
	pub fn child(&mut self, parent: u32, name: Name) -> u32 {
		if let Some(&id) = self.children.get(&(parent, name)) {
			return id;
		}
		let id = self.specs.len() as u32;
		self.specs.push(PrimSpec { name, ..PrimSpec::default() });
		self.children.insert((parent, name), id);
		if let Some(p) = self.specs.get_mut(parent as usize) {
			p.children.push(id);
		}
		id
	}

	/// The variant `variant` of set `set` on spec `parent`, created on first
	/// use.
	pub fn variant(&mut self, parent: u32, set: Name, variant: Name) -> u32 {
		let existing = self.specs.get(parent as usize).and_then(|p| {
			p.variant_sets
				.iter()
				.find(|(s, _)| *s == set)
				.and_then(|(_, vs)| vs.iter().find(|(v, _)| *v == variant))
				.map(|&(_, id)| id)
		});
		if let Some(id) = existing {
			return id;
		}
		let id = self.specs.len() as u32;
		self
			.specs
			.push(PrimSpec { name: variant, ..PrimSpec::default() });
		if let Some(p) = self.specs.get_mut(parent as usize) {
			match p.variant_sets.iter_mut().find(|(s, _)| *s == set) {
				Some((_, vs)) => vs.push((variant, id)),
				None => p.variant_sets.push((set, vec![(variant, id)])),
			}
		}
		id
	}

	/// The variant `variant` of set `set` on spec `parent`.
	pub fn find_variant(&self, parent: u32, set: Name, variant: Name) -> Option<u32> {
		self.specs.get(parent as usize).and_then(|p| {
			p.variant_sets
				.iter()
				.find(|(s, _)| *s == set)
				.and_then(|(_, vs)| vs.iter().find(|(v, _)| *v == variant))
				.map(|&(_, id)| id)
		})
	}
}

/// A path's prim part: names and variant selections in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Elem {
	/// A child prim.
	Prim(Name),
	/// A variant selection `{set=variant}`.
	Variant(Name, Name),
}

/// A parsed path: prim elements, then an optional property name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdfPath<'a> {
	/// From the root (absolute) or relative with `up` parents first.
	pub elems:    Vec<Elem>,
	/// Parent steps (`../`) of a relative path.
	pub up:       usize,
	/// Absolute (`/` first).
	pub absolute: bool,
	/// The property (`.points`), without a target suffix.
	pub property: Option<&'a str>,
}

/// Parses `text` (`/A/B{v=x}C.prop`, `../B`, `.prop`); names interned.
/// None when malformed.
pub fn parse_path<'a>(text: &'a str, names: &mut Names) -> Option<SdfPath<'a>> {
	let text = text.trim();
	let (absolute, mut rest) = match text.strip_prefix('/') {
		Some(rest) => (true, rest),
		None => (false, text),
	};
	let mut path = SdfPath { elems: Vec::new(), up: 0, absolute, property: None };
	if !absolute {
		while let Some(r) = rest.strip_prefix("..") {
			path.up += 1;
			rest = r.strip_prefix('/').unwrap_or(r);
		}
	}
	loop {
		if rest.is_empty() {
			return Some(path);
		}
		if let Some(prop) = rest.strip_prefix('.') {
			// A property; a relational attribute target `[...]` after it is
			// not a prim path the stage needs.
			let end = prop.find('[').unwrap_or(prop.len());
			let name = &prop[..end];
			if name.is_empty() {
				return None;
			}
			path.property = Some(name);
			return Some(path);
		}
		if let Some(sel) = rest.strip_prefix('{') {
			let close = sel.find('}')?;
			let (set, variant) = sel[..close].split_once('=')?;
			let set = names.intern(set.trim());
			let variant = names.intern(variant.trim());
			path.elems.push(Elem::Variant(set, variant));
			rest = &sel[close + 1..];
			continue;
		}
		let end = rest.find(['/', '.', '{']).unwrap_or(rest.len());
		let name = &rest[..end];
		if name.is_empty() {
			return None;
		}
		path.elems.push(Elem::Prim(names.intern(name)));
		rest = rest[end..]
			.strip_prefix('/')
			.unwrap_or_else(|| &rest[end..]);
	}
}
