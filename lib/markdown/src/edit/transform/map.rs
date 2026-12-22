//! Position mapping through steps (`ProseMirror`'s `map.ts`).

use std::sync::Arc;

/// Deletion flag: the token before the position was deleted.
const DEL_BEFORE: u8 = 1;
/// Deletion flag: the token after the position was deleted.
const DEL_AFTER: u8 = 2;
/// Deletion flag: the position was inside a deleted range.
const DEL_ACROSS: u8 = 4;
/// Deletion flag: the token on the `assoc` side was deleted.
const DEL_SIDE: u8 = 8;

/// Where in a step map a position inside a replaced range was: the range's
/// index and the offset into it, so a mirroring map can restore it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Recover {
	/// The range's index.
	index:  usize,
	/// The offset into the range.
	offset: usize,
}

/// A mapped position with what the mapping deleted around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapResult {
	/// The mapped position.
	pub pos:  usize,
	/// Deletion flags.
	del_info: u8,
	/// Recovery information for mirrored maps.
	recover:  Option<Recover>,
}

impl MapResult {
	/// Whether the token on the side the position associates with (by
	/// `assoc`) was deleted.
	pub const fn deleted(&self) -> bool {
		self.del_info & DEL_SIDE > 0
	}

	/// Whether the token before the mapped position was deleted.
	pub const fn deleted_before(&self) -> bool {
		self.del_info & (DEL_BEFORE | DEL_ACROSS) > 0
	}

	/// Whether the token after the mapped position was deleted.
	pub const fn deleted_after(&self) -> bool {
		self.del_info & (DEL_AFTER | DEL_ACROSS) > 0
	}

	/// Whether a deletion spanned the position (tokens on both sides).
	pub const fn deleted_across(&self) -> bool {
		self.del_info & DEL_ACROSS > 0
	}
}

/// Something positions map through.
pub trait Mappable {
	/// Maps `pos`; `assoc` (−1 or 1) tells which side content inserted at
	/// the position goes to (1: the position moves after it).
	fn map(&self, pos: usize, assoc: i8) -> usize;

	/// Maps `pos`, reporting deletions around it.
	fn map_result(&self, pos: usize, assoc: i8) -> MapResult;
}

/// The changes one step made: flat `[start, old_size, new_size]` triples in
/// document order, mapping positions from before the step to after it (or
/// back, when inverted).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepMap {
	/// The changed ranges, three numbers each.
	ranges:   Arc<[usize]>,
	/// Maps from after to before.
	inverted: bool,
}

impl StepMap {
	/// A map of `ranges` (`[start, old_size, new_size]` triples).
	pub fn new(ranges: &[usize]) -> Self {
		debug_assert!(ranges.len().is_multiple_of(3), "step map ranges come in triples");
		Self { ranges: Arc::from(ranges), inverted: false }
	}

	/// The map of no changes.
	pub fn empty() -> Self {
		Self::default()
	}

	/// A map moving every position by `n` (negative: deleting `-n` at the
	/// start).
	pub fn offset(n: isize) -> Self {
		match n {
			0 => Self::empty(),
			n if n < 0 => Self::new(&[0, n.unsigned_abs(), 0]),
			n => Self::new(&[0, 0, n.unsigned_abs()]),
		}
	}

	/// The raw ranges.
	pub fn ranges(&self) -> &[usize] {
		&self.ranges
	}

	/// Whether it maps from after to before.
	pub const fn is_inverted(&self) -> bool {
		self.inverted
	}

	/// The map from the post-step document back to the pre-step one.
	#[must_use]
	pub fn invert(&self) -> Self {
		Self { ranges: self.ranges.clone(), inverted: !self.inverted }
	}

	/// The old and new size slots of a range.
	const fn indices(&self) -> (usize, usize) {
		if self.inverted { (2, 1) } else { (1, 2) }
	}

	/// The position a recovery value from a mirror of this map points to.
	fn recover(&self, r: Recover) -> usize {
		let mut diff: isize = 0;
		if !self.inverted {
			for i in 0..r.index {
				diff += self.ranges[i * 3 + 2] as isize - self.ranges[i * 3 + 1] as isize;
			}
		}
		(self.ranges[r.index * 3] as isize + diff) as usize + r.offset
	}

	/// Maps `pos` (`ProseMirror`'s `_map`).
	fn map_inner(&self, pos: usize, assoc: i8) -> MapResult {
		let mut diff: isize = 0;
		let (old_i, new_i) = self.indices();
		let p = pos as isize;
		for (n, r) in self.ranges.as_chunks::<3>().0.iter().enumerate() {
			let start = r[0] as isize - if self.inverted { diff } else { 0 };
			if start > p {
				break;
			}
			let (old_size, new_size) = (r[old_i] as isize, r[new_i] as isize);
			let end = start + old_size;
			if p <= end {
				let side = if old_size == 0 {
					assoc
				} else if p == start {
					-1
				} else if p == end {
					1
				} else {
					assoc
				};
				let result = start + diff + if side < 0 { 0 } else { new_size };
				let recover = (p != if assoc < 0 { start } else { end })
					.then(|| Recover { index: n, offset: (p - start) as usize });
				let mut del = if p == start {
					DEL_AFTER
				} else if p == end {
					DEL_BEFORE
				} else {
					DEL_ACROSS
				};
				if if assoc < 0 { p != start } else { p != end } {
					del |= DEL_SIDE;
				}
				return MapResult { pos: result as usize, del_info: del, recover };
			}
			diff += new_size - old_size;
		}
		MapResult { pos: (p + diff) as usize, del_info: 0, recover: None }
	}

	/// Whether `pos` is in the range a recovery value refers to.
	fn touches(&self, pos: usize, r: Recover) -> bool {
		let mut diff: isize = 0;
		let (old_i, new_i) = self.indices();
		let p = pos as isize;
		for (n, rg) in self.ranges.as_chunks::<3>().0.iter().enumerate() {
			let start = rg[0] as isize - if self.inverted { diff } else { 0 };
			if start > p {
				break;
			}
			let old_size = rg[old_i] as isize;
			if p <= start + old_size && n == r.index {
				return true;
			}
			diff += rg[new_i] as isize - old_size;
		}
		false
	}

	/// Calls `f(old_start, old_end, new_start, new_end)` for every changed
	/// range.
	pub fn for_each(&self, mut f: impl FnMut(usize, usize, usize, usize)) {
		let (old_i, new_i) = self.indices();
		let mut diff: isize = 0;
		for r in self.ranges.as_chunks::<3>().0 {
			let start = r[0] as isize;
			let old_start = start - if self.inverted { diff } else { 0 };
			let new_start = start + if self.inverted { 0 } else { diff };
			let (old_size, new_size) = (r[old_i] as isize, r[new_i] as isize);
			f(
				old_start as usize,
				(old_start + old_size) as usize,
				new_start as usize,
				(new_start + new_size) as usize,
			);
			diff += new_size - old_size;
		}
	}
}

impl Mappable for StepMap {
	fn map(&self, pos: usize, assoc: i8) -> usize {
		self.map_inner(pos, assoc).pos
	}

	fn map_result(&self, pos: usize, assoc: i8) -> MapResult {
		self.map_inner(pos, assoc)
	}
}

/// A pipeline of step maps, some of which may mirror (undo) earlier ones;
/// positions deleted by a map and restored by its mirror map back exactly.
///
/// Maps and mirror pairs are shared copy-on-write, so [`Mapping::slice`]
/// does not copy.
#[derive(Clone, Debug, Default)]
pub struct Mapping {
	/// The maps.
	maps:   Arc<Vec<StepMap>>,
	/// Mirror pairs `(a, b)`: map `b` mirrors map `a`.
	mirror: Arc<Vec<(usize, usize)>>,
	/// The first map used when mapping.
	from:   usize,
	/// The end of the maps used when mapping.
	to:     usize,
}

impl Mapping {
	/// The empty mapping.
	pub fn new() -> Self {
		Self::default()
	}

	/// A mapping through `maps`.
	pub fn from_maps(maps: Vec<StepMap>) -> Self {
		let to = maps.len();
		Self { maps: Arc::new(maps), mirror: Arc::default(), from: 0, to }
	}

	/// All its maps (including those outside a slice's range).
	pub fn maps(&self) -> &[StepMap] {
		&self.maps
	}

	/// The mapping through maps `from..to` only.
	pub fn slice(&self, from: usize, to: usize) -> Self {
		Self { maps: self.maps.clone(), mirror: self.mirror.clone(), from, to }
	}

	/// The mapping through maps `from..` only.
	pub fn slice_from(&self, from: usize) -> Self {
		self.slice(from, self.maps.len())
	}

	/// Appends `map`; `mirror` is the index of the map it mirrors.
	pub fn append_map(&mut self, map: StepMap, mirror: Option<usize>) {
		let maps = Arc::make_mut(&mut self.maps);
		maps.push(map);
		self.to = maps.len();
		if let Some(m) = mirror {
			self.set_mirror(self.to - 1, m);
		}
	}

	/// Appends `mapping`'s maps, keeping their mirror pairs.
	pub fn append_mapping(&mut self, mapping: &Self) {
		let start = self.maps.len();
		for (i, map) in mapping.maps.iter().enumerate() {
			let mirr = mapping.get_mirror(i).filter(|&m| m < i).map(|m| start + m);
			self.append_map(map.clone(), mirr);
		}
	}

	/// The index of the map mirroring map `n`.
	pub fn get_mirror(&self, n: usize) -> Option<usize> {
		self.mirror.iter().find_map(|&(a, b)| {
			if a == n {
				Some(b)
			} else if b == n {
				Some(a)
			} else {
				None
			}
		})
	}

	/// Records that maps `n` and `m` mirror each other.
	pub fn set_mirror(&mut self, n: usize, m: usize) {
		Arc::make_mut(&mut self.mirror).push((n, m));
	}

	/// Appends the inverse of `mapping`.
	pub fn append_mapping_inverted(&mut self, mapping: &Self) {
		let total = self.maps.len() + mapping.maps.len();
		for i in (0..mapping.maps.len()).rev() {
			let mirr = mapping
				.get_mirror(i)
				.filter(|&m| m > i)
				.map(|m| total - m - 1);
			self.append_map(mapping.maps[i].invert(), mirr);
		}
	}

	/// The inverse mapping.
	#[must_use]
	pub fn invert(&self) -> Self {
		let mut inverse = Self::new();
		inverse.append_mapping_inverted(self);
		inverse
	}

	/// Drops every map from index `n` on (and mirror pairs involving them).
	pub fn truncate(&mut self, n: usize) {
		if n >= self.maps.len() {
			return;
		}
		Arc::make_mut(&mut self.maps).truncate(n);
		if self.mirror.iter().any(|&(a, b)| a >= n || b >= n) {
			Arc::make_mut(&mut self.mirror).retain(|&(a, b)| a < n && b < n);
		}
		self.from = self.from.min(n);
		self.to = n;
	}

	/// Maps with mirror recovery (`ProseMirror`'s `_map`).
	fn map_inner(&self, mut pos: usize, assoc: i8) -> MapResult {
		let mut del_info = 0;
		let mut i = self.from;
		while i < self.to {
			let map = &self.maps[i];
			let result = map.map_result(pos, assoc);
			if let Some(r) = result.recover
				&& let Some(corr) = self.get_mirror(i)
				&& corr > i
				&& corr < self.to
			{
				i = corr + 1;
				pos = self.maps[corr].recover(r);
				continue;
			}
			del_info |= result.del_info;
			pos = result.pos;
			i += 1;
		}
		MapResult { pos, del_info, recover: None }
	}
}

impl Mappable for Mapping {
	fn map(&self, pos: usize, assoc: i8) -> usize {
		if !self.mirror.is_empty() {
			return self.map_inner(pos, assoc).pos;
		}
		self.maps[self.from..self.to]
			.iter()
			.fold(pos, |p, m| m.map(p, assoc))
	}

	fn map_result(&self, pos: usize, assoc: i8) -> MapResult {
		self.map_inner(pos, assoc)
	}
}

impl StepMap {
	/// Whether `pos` falls in the range a mapping result's recovery value
	/// refers to (decorations use this to tell whether a map touched them).
	pub fn touches_result(&self, pos: usize, result: &MapResult) -> bool {
		result.recover.is_some_and(|r| self.touches(pos, r))
	}
}
