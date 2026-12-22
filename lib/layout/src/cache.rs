//! [`Cache`]: a box's recent layout results, keyed by the request.

use crate::{
	geometry::{AbsoluteAxis, Size},
	style::AvailableSpace,
	tree::{CollapsibleMarginSet, LayoutInput, LayoutOutput, RequestedAxis, RunMode, SizingMode},
};

/// Size measurements a cache keeps per box.
const CACHE_SIZE: usize = 9;

/// Size measurements carrying margin-collapse metadata a cache keeps per box.
const COLLAPSING_SIZE: usize = 3;

/// `f32::INFINITY`'s bits: an unknown dimension, or a max-content space.
const INFINITY_BITS: u32 = f32::INFINITY.to_bits();
/// `f32::NEG_INFINITY`'s bits: a min-content space.
const NEG_INFINITY_BITS: u32 = f32::NEG_INFINITY.to_bits();

// A key packs two non-negative f32s per u64, so their sign bits are free to
// encode the requested axis.

/// The sign bit of the first f32.
const SIGN_BIT_1: u64 = 1 << 63;
/// The sign bit of the second f32.
const SIGN_BIT_2: u64 = 1 << 31;
/// Both sign bits.
const BOTH_SIGN_BITS_MASK: u64 = SIGN_BIT_1 | SIGN_BIT_2;
/// Everything but the sign bits.
const NON_SIGN_BITS_MASK: u64 = !BOTH_SIGN_BITS_MASK;

/// `Option<f32>` as bits.
fn option_key(value: Option<f32>) -> u32 {
	value.map_or(INFINITY_BITS, f32::to_bits)
}

/// `Size<Option<f32>>` as bits.
fn size_option_key(size: Size<Option<f32>>) -> u64 {
	(u64::from(option_key(size.width)) << 32) | u64::from(option_key(size.height))
}

/// `AvailableSpace` as bits (a definite space negated, apart from known
/// dimensions).
fn available_space_key(space: AvailableSpace) -> u32 {
	match space {
		AvailableSpace::Definite(value) => {
			if value == 0.0 {
				(-0.0_f32).to_bits()
			} else {
				(-value).to_bits()
			}
		},
		AvailableSpace::MinContent => NEG_INFINITY_BITS,
		AvailableSpace::MaxContent => INFINITY_BITS,
	}
}

/// A known dimension, else the available space, as bits.
fn mixed_key(known: Option<f32>, space: AvailableSpace) -> u32 {
	known.map_or_else(|| available_space_key(space), f32::to_bits)
}

/// [`mixed_key`] for both axes.
fn size_mixed_key(known: Size<Option<f32>>, space: Size<AvailableSpace>) -> u64 {
	(u64::from(mixed_key(known.width, space.width)) << 32)
		| u64::from(mixed_key(known.height, space.height))
}

/// A request's constraints, packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheKey {
	/// Known dimensions, else available space, per axis.
	kd_available_space:            u64,
	/// The percentage basis, with the requested axis in its sign bits.
	parent_size:                   u64,
	/// Whether each known dimension is definite; `true` where unknown.
	known_dimensions_are_definite: Size<bool>,
}

impl CacheKey {
	/// Both percentage bases, without the requested-axis bits.
	const fn percentage_size(&self) -> u64 {
		self.parent_size & NON_SIGN_BITS_MASK
	}

	/// The requested axis' bits.
	const fn requested_axis_bits(&self) -> u64 {
		self.parent_size & BOTH_SIGN_BITS_MASK
	}

	/// Whether an entry with this key answers a request for `other`'s axis:
	/// a size measured for one axis holds garbage in the other.
	const fn size_is_valid_for(&self, other: &Self) -> bool {
		let axis = self.requested_axis_bits();
		axis == BOTH_SIGN_BITS_MASK || axis == other.requested_axis_bits()
	}
}

impl From<&LayoutInput> for CacheKey {
	fn from(input: &LayoutInput) -> Self {
		let axis_bits = match input.axis {
			RequestedAxis::Horizontal => SIGN_BIT_1,
			RequestedAxis::Vertical => SIGN_BIT_2,
			RequestedAxis::Both => SIGN_BIT_1 | SIGN_BIT_2,
		};
		Self {
			kd_available_space:            size_mixed_key(
				input.known_dimensions,
				input.available_space,
			),
			parent_size:                   (size_option_key(input.parent_size) & NON_SIGN_BITS_MASK)
				| axis_bits,
			known_dimensions_are_definite: input
				.known_dimensions_are_definite
				.zip_map(input.known_dimensions, |definite, known| definite || known.is_none()),
		}
	}
}

/// The request fields outside the key: the sizing mode and which vertical
/// margins collapse. Set by the parent's algorithm and the box's style, so
/// they change only when those do; a cache holds entries of one mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheMode(u8);

impl CacheMode {
	/// The bottom margin collapses.
	const COLLAPSIBLE_END_MARGIN_BIT: u8 = 0b100;
	/// The top margin collapses.
	const COLLAPSIBLE_START_MARGIN_BIT: u8 = 0b010;
	/// `SizingMode::InherentSize`.
	const INHERENT_SIZE_BIT: u8 = 0b001;
	/// The mode of a cache never stored to (it has no entries).
	const INITIAL: Self = Self(0);
	/// The containing block's inline axis is vertical in the request.
	const VERTICAL_BASIS_BIT: u8 = 0b1000;
}

impl From<&LayoutInput> for CacheMode {
	fn from(input: &LayoutInput) -> Self {
		let collapsible = input.vertical_margins_are_collapsible;
		let mut bits = 0;
		if input.percentage_axis == AbsoluteAxis::Vertical {
			bits |= Self::VERTICAL_BASIS_BIT;
		}
		if input.sizing_mode == SizingMode::InherentSize {
			bits |= Self::INHERENT_SIZE_BIT;
		}
		if collapsible.start {
			bits |= Self::COLLAPSIBLE_START_MARGIN_BIT;
		}
		if collapsible.end {
			bits |= Self::COLLAPSIBLE_END_MARGIN_BIT;
		}
		Self(bits)
	}
}

/// One cached result.
#[derive(Clone, Debug, PartialEq)]
struct CacheEntry<T> {
	/// The request it answers.
	key:     CacheKey,
	/// The result.
	content: T,
}

/// A size measurement of a block whose margins collapse into its content's
/// or through it: what a block container reads of a child besides its size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Collapsing {
	/// Border-box size.
	size: Size<f32>,
	/// The margins collapsing through the top edge.
	top_margin: CollapsibleMarginSet,
	/// The margins collapsing through the bottom edge.
	bottom_margin: CollapsibleMarginSet,
	/// Whether the top and bottom margins collapse through the box.
	margins_can_collapse_through: bool,
}

impl Collapsing {
	/// The measurement as a box reports it: its size and collapsing margins.
	const fn output(self) -> LayoutOutput {
		LayoutOutput {
			top_margin: self.top_margin,
			bottom_margin: self.bottom_margin,
			margins_can_collapse_through: self.margins_can_collapse_through,
			..LayoutOutput::from_outer_size(self.size)
		}
	}
}

/// A cache's measurements carrying margin-collapse metadata.
type Collapsings = [Option<CacheEntry<Collapsing>>; COLLAPSING_SIZE];

/// A box's cached layout results: its last full layout, its [`CACHE_SIZE`]
/// most recent size measurements, evicted by second chance, and its
/// [`COLLAPSING_SIZE`] most recent ones carrying margin-collapse metadata.
///
/// Every entry is a result for the box's content and style as they were
/// when it was stored: whoever changes either calls [`Self::clear`].
#[derive(Clone, Debug, PartialEq)]
pub struct Cache {
	/// The last full layout.
	final_layout_entry:    Option<CacheEntry<LayoutOutput>>,
	/// Size measurements, at most [`CACHE_SIZE`]: slots fill in order, so
	/// only the ones taken are stored, in a buffer grown a step at a time
	/// (most boxes take a few).
	measure_entries:       Vec<CacheEntry<Size<f32>>>,
	/// Measurements read or written since the eviction cursor last passed
	/// them.
	recently_used_entries: u16,
	/// The next measurement slot to consider replacing.
	next_measure_entry:    u8,
	/// Size measurements with margin-collapse metadata, the newest replacing
	/// the oldest. Each answers only the request it was measured for: a
	/// block container asks it again at every layout of its own, and these
	/// never take a slot of `measure_entries`. Allocated with the first:
	/// most boxes (flex and grid items, inline content) never store one.
	collapsing_entries:    Option<Box<Collapsings>>,
	/// The next collapsing slot to replace.
	next_collapsing_entry: u8,
	/// Whether every entry is empty.
	is_empty:              bool,
	/// The mode every entry was computed in.
	mode:                  CacheMode,
}

impl Default for Cache {
	fn default() -> Self {
		Self::new()
	}
}

impl Cache {
	/// An empty cache.
	#[must_use]
	pub const fn new() -> Self {
		Self {
			final_layout_entry:    None,
			measure_entries:       Vec::new(),
			recently_used_entries: 0,
			next_measure_entry:    0,
			collapsing_entries:    None,
			next_collapsing_entry: 0,
			is_empty:              true,
			mode:                  CacheMode::INITIAL,
		}
	}

	/// The cached result for `input`, if any. A measurement answers a size
	/// request with the same constraints, percentage basis and axis
	/// (or one measured for both axes); one carrying margin-collapse
	/// metadata only the very request it was measured for.
	#[inline]
	pub fn get(&mut self, input: &LayoutInput) -> Option<LayoutOutput> {
		if self.mode != CacheMode::from(input) {
			return None;
		}
		let key = CacheKey::from(input);
		match input.run_mode {
			RunMode::PerformLayout => self
				.final_layout_entry
				.as_ref()
				.filter(|entry| entry.key == key)
				.map(|entry| entry.content),
			RunMode::ComputeSize => {
				for (index, entry) in self.measure_entries.iter().enumerate() {
					if entry.key.kd_available_space == key.kd_available_space
						&& entry.key.known_dimensions_are_definite == key.known_dimensions_are_definite
						&& entry.key.percentage_size() == key.percentage_size()
						&& entry.key.size_is_valid_for(&key)
					{
						self.recently_used_entries |= 1 << index;
						return Some(LayoutOutput::from_outer_size(entry.content));
					}
				}
				for entry in self
					.collapsing_entries
					.iter()
					.flat_map(|e| e.iter())
					.flatten()
				{
					if entry.key == key {
						return Some(entry.content.output());
					}
				}
				None
			},
			RunMode::PerformHiddenLayout => None,
		}
	}

	/// Stores `output` as the result for `input`. A request of another mode
	/// first drops every entry. A measurement carrying margin-collapse
	/// metadata is kept with it, apart from the plain ones (a hit on those
	/// returns the size alone).
	pub fn store(&mut self, input: &LayoutInput, output: LayoutOutput) {
		if input.run_mode == RunMode::PerformHiddenLayout {
			return;
		}
		let mode = CacheMode::from(input);
		if self.mode != mode {
			self.clear();
			self.mode = mode;
		}
		let key = CacheKey::from(input);
		match input.run_mode {
			RunMode::PerformLayout => {
				self.is_empty = false;
				self.final_layout_entry = Some(CacheEntry { key, content: output });
			},
			RunMode::ComputeSize => {
				if output.margins_can_collapse_through
					|| output.top_margin != CollapsibleMarginSet::ZERO
					|| output.bottom_margin != CollapsibleMarginSet::ZERO
				{
					self.is_empty = false;
					let index = self.collapsing_slot(&key);
					self.collapsing_entries.get_or_insert_default()[index] = Some(CacheEntry {
						key,
						content: Collapsing {
							size: output.size,
							top_margin: output.top_margin,
							bottom_margin: output.bottom_margin,
							margins_can_collapse_through: output.margins_can_collapse_through,
						},
					});
					return;
				}
				self.is_empty = false;
				if let Some(index) = self.measure_entries.iter().position(|entry| {
					entry.key == key
						|| (entry.key.kd_available_space == key.kd_available_space
							&& entry.key.known_dimensions_are_definite
								== key.known_dimensions_are_definite
							&& entry.key.percentage_size() == key.percentage_size()
							&& key.size_is_valid_for(&entry.key))
				}) {
					let entry = &mut self.measure_entries[index];
					entry.key = key;
					entry.content = output.size;
					self.recently_used_entries |= 1 << index;
					return;
				}
				// Until every slot is taken the cursor rests on the first
				// free one, which no recently-used bit marks.
				while self.recently_used_entries & (1 << self.next_measure_entry) != 0 {
					self.recently_used_entries &= !(1 << self.next_measure_entry);
					self.advance();
				}
				let index = usize::from(self.next_measure_entry);
				let entry = CacheEntry { key, content: output.size };
				if let Some(slot) = self.measure_entries.get_mut(index) {
					*slot = entry;
				} else {
					let len = self.measure_entries.len();
					if len == self.measure_entries.capacity() {
						let target = match len {
							0..=1 => len + 1,
							2..=3 => 4,
							_ => CACHE_SIZE,
						};
						self.measure_entries.reserve_exact(target - len);
					}
					self.measure_entries.push(entry);
				}
				self.recently_used_entries |= 1 << index;
				self.advance();
			},
			RunMode::PerformHiddenLayout => {},
		}
	}

	/// Moves the eviction cursor to the next slot.
	const fn advance(&mut self) {
		self.next_measure_entry += 1;
		if self.next_measure_entry as usize == CACHE_SIZE {
			self.next_measure_entry = 0;
		}
	}

	/// The slot of the collapsing measurement for `key`: the one holding it
	/// already, else the oldest.
	fn collapsing_slot(&mut self, key: &CacheKey) -> usize {
		if let Some(index) = self
			.collapsing_entries
			.iter()
			.flat_map(|e| e.iter())
			.position(|entry| entry.as_ref().is_some_and(|entry| entry.key == *key))
		{
			return index;
		}
		let index = usize::from(self.next_collapsing_entry);
		self.next_collapsing_entry += 1;
		if usize::from(self.next_collapsing_entry) == COLLAPSING_SIZE {
			self.next_collapsing_entry = 0;
		}
		index
	}

	/// Drops every entry, keeping the measurement buffer for the next ones.
	pub fn clear(&mut self) {
		if self.is_empty {
			return;
		}
		self.is_empty = true;
		self.final_layout_entry = None;
		self.measure_entries.clear();
		self.recently_used_entries = 0;
		self.next_measure_entry = 0;
		if let Some(entries) = &mut self.collapsing_entries {
			**entries = [const { None }; COLLAPSING_SIZE];
		}
		self.next_collapsing_entry = 0;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::geometry::Line;

	/// A width-for-height measurement request at `width`.
	fn input(width: f32) -> LayoutInput {
		LayoutInput {
			run_mode: RunMode::ComputeSize,
			sizing_mode: SizingMode::InherentSize,
			axis: RequestedAxis::Both,
			known_dimensions: Size { width: Some(width), height: None },
			known_dimensions_are_definite: Size { width: true, height: true },
			parent_size: Size::NONE,
			available_space: Size::MAX_CONTENT,
			percentage_axis: AbsoluteAxis::Horizontal,
			vertical_margins_are_collapsible: Line::FALSE,
		}
	}

	/// A square output of side `side`.
	fn output(side: f32) -> LayoutOutput {
		LayoutOutput::from_outer_size(Size { width: side, height: side })
	}

	#[test]
	fn recently_used_measurements_get_a_second_chance() {
		let mut cache = Cache::new();
		for width in 0..CACHE_SIZE {
			cache.store(&input(width as f32), output(width as f32));
		}
		// Filling the cache cleared every used bit as the cursor wrapped, then
		// the next store evicts slot 0 and reading slot 1 saves it.
		cache.store(&input(CACHE_SIZE as f32), output(CACHE_SIZE as f32));
		assert_eq!(cache.get(&input(0.0)), None);
		assert_eq!(cache.get(&input(1.0)), Some(output(1.0)));
		cache.store(&input((CACHE_SIZE + 1) as f32), output((CACHE_SIZE + 1) as f32));
		assert_eq!(cache.get(&input(1.0)), Some(output(1.0)));
		assert_eq!(cache.get(&input(2.0)), None);
	}

	#[test]
	fn storing_an_existing_measurement_replaces_it() {
		let mut cache = Cache::new();
		cache.store(&input(1.0), output(1.0));
		cache.store(&input(2.0), output(2.0));
		cache.store(&input(1.0), output(3.0));
		assert_eq!(cache.measure_entries.len(), 2);
		assert_eq!(cache.get(&input(1.0)), Some(output(3.0)));
	}

	/// `input(width)` against a percentage basis `height` px tall.
	fn input_in(width: f32, height: f32) -> LayoutInput {
		LayoutInput { parent_size: Size { width: None, height: Some(height) }, ..input(width) }
	}

	#[test]
	fn measurements_with_margin_collapse_metadata_answer_only_their_request() {
		let mut cache = Cache::new();
		let through = LayoutOutput { margins_can_collapse_through: true, ..output(1.0) };
		cache.store(&input(1.0), through);
		assert_eq!(cache.get(&input(1.0)), Some(through));
		let margin =
			LayoutOutput { top_margin: CollapsibleMarginSet::from_margin(4.0), ..output(2.0) };
		cache.store(&input(2.0), margin);
		assert_eq!(cache.get(&input(2.0)), Some(margin));
		cache.store(&input(3.0), output(3.0));
		assert_eq!(cache.get(&input_in(3.0, 9.0)), None);
		assert_eq!(cache.get(&input_in(2.0, 9.0)), None);
		assert_eq!(cache.measure_entries.len(), 1, "they take no plain slot");
		cache.clear();
		assert_eq!(cache.get(&input(1.0)), None);
		assert_eq!(cache.get(&input(2.0)), None);
	}

	#[test]
	fn the_newest_measurement_with_margins_replaces_the_oldest() {
		let mut cache = Cache::new();
		let margin = |side: f32| LayoutOutput {
			bottom_margin: CollapsibleMarginSet::from_margin(side + 1.0),
			..output(side)
		};
		for width in 0..=COLLAPSING_SIZE {
			cache.store(&input(width as f32), margin(width as f32));
		}
		assert_eq!(cache.get(&input(0.0)), None);
		assert_eq!(cache.get(&input(1.0)), Some(margin(1.0)));
		// Measured again, a request keeps its slot.
		cache.store(&input(1.0), margin(7.0));
		assert_eq!(cache.get(&input(1.0)), Some(margin(7.0)));
		assert_eq!(cache.get(&input(COLLAPSING_SIZE as f32)), Some(margin(COLLAPSING_SIZE as f32)));
	}

	#[test]
	fn a_measurement_answers_only_its_axis_or_both() {
		let mut cache = Cache::new();
		let width = LayoutInput { axis: RequestedAxis::Horizontal, ..input(1.0) };
		cache.store(&width, output(5.0));
		assert_eq!(cache.get(&LayoutInput { axis: RequestedAxis::Vertical, ..input(1.0) }), None);
		assert_eq!(cache.get(&width), Some(output(5.0)));
		cache.store(&input(2.0), output(6.0));
		assert_eq!(
			cache.get(&LayoutInput { axis: RequestedAxis::Vertical, ..input(2.0) }),
			Some(output(6.0))
		);
	}

	#[test]
	fn another_mode_misses_and_storing_it_drops_the_entries() {
		let mut cache = Cache::new();
		cache.store(&input(1.0), output(1.0));
		let content = LayoutInput { sizing_mode: SizingMode::ContentSize, ..input(1.0) };
		let collapsing = LayoutInput { vertical_margins_are_collapsible: Line::TRUE, ..input(1.0) };
		assert_eq!(cache.get(&content), None);
		assert_eq!(cache.get(&collapsing), None);
		assert_eq!(cache.get(&input(1.0)), Some(output(1.0)));
		cache.store(&content, output(2.0));
		assert_eq!(cache.get(&input(1.0)), None);
		assert_eq!(cache.get(&content), Some(output(2.0)));
	}

	#[test]
	fn hidden_layouts_do_not_touch_the_cache() {
		let mut cache = Cache::new();
		cache.store(&input(1.0), output(1.0));
		cache.store(&LayoutInput::HIDDEN, output(2.0));
		assert_eq!(cache.get(&LayoutInput::HIDDEN), None);
		assert_eq!(cache.get(&input(1.0)), Some(output(1.0)));
	}
}
