//! Registered filter passes ([`Filter::Custom`](crate::Filter::Custom)) and
//! paint kinds ([`Paint::Custom`](crate::Paint::Custom)): effects an app adds
//! to the renderer without a variant, shader mode or planner branch of their
//! own in gfx.
//!
//! Kinds are process-wide, so every window's renderer draws the same
//! [`Filter`](crate::Filter) and [`Paint`](crate::Paint) values: a label
//! registered again (another window's renderer) gets the kind registered
//! first. Each renderer builds a kind's pipelines when it is registered on
//! it, or at its next frame ([`crate::Renderer::register_filter`],
//! [`crate::Renderer::register_paint`], [`register_filter`],
//! [`register_paint`]).
//!
//! A filter kind may be spatial ([`FilterDesc::spatial`]): its passes read
//! the layer's plane mapping, so it can sample in the layer's local px
//! however the layer or backdrop is transformed, and the planner honors its
//! output target and confined area. A paint kind may encode its
//! own record at plan time ([`PaintDesc::encode`]), seeing where the
//! primitive lies, the paint's tiling and translation and the device
//! scale.

use std::{borrow::Cow, num::NonZeroU16};

use parking_lot::RwLock;
use aiden_color::Rgba;

use crate::{
	Rect, Vec2,
	bins::{self, BinDisc},
	scene::Tile,
};

/// Parameter vectors a [`Filter::Custom`](crate::Filter::Custom) pass reads:
/// `fp.v[0..14]` (more are dropped); `fp.v[14]` holds the pass geometry.
pub const MAX_FILTER_PARAMS: usize = 14;

/// Parameter vectors a spatial filter's pass reads ([`FilterDesc::spatial`]):
/// `fp.v[4]` and `fp.v[7]`; later params only reach the [`Spatial`] hooks
/// and the margin.
pub const MAX_SPATIAL_PARAMS: usize = 2;

/// A filter pass an app registers ([`crate::Renderer::register_filter`]).
#[derive(Clone, Debug)]
pub struct FilterDesc {
	/// Names the kind: registering a label again returns the first kind.
	pub label:   &'static str,
	/// WGSL defining `fn filter_main(q: vec2i, pos: vec4f) -> vec4f`, the
	/// premultiplied color of target texel `q` (`pos` its fragment
	/// position). It reads the filter bind group: `fp: FParams` (`mode`,
	/// `n` = this pass's index, `flags`: bit 1 set when `aux` is an A8
	/// image (coverage in `.r`), `row`: data row of the filter's shape
	/// (`u32::MAX` without one), `v: array<vec4f, 15>`: the filter's params
	/// in `v[0..14]`, `v[14]` = used extent in device px `xy`, device px per
	/// logical px `z`, pass count `w`), `src` (the previous pass's result;
	/// the filter's input for pass 0), `aux` (the filter's image, else its
	/// input), `lin` (a linear clamping sampler) and `data`. Texels of `src`
	/// and of `aux` (unless A8) are premultiplied, like the built-in passes'
	/// input and output. A spatial kind's params land elsewhere
	/// ([`Self::spatial`]).
	pub wgsl:    Cow<'static, str>,
	/// How far (logical px) the filter's output reaches past its input,
	/// given its params: grows layer bounds and damage.
	pub margin:  fn(&[[f32; 4]]) -> f32,
	/// Passes per use, each reading the one before (at least one).
	pub passes:  u8,
	/// Plans the kind as a spatial filter; `None`: a plain pass over the
	/// texels.
	pub spatial: Option<Spatial>,
}

type SpatialRect = fn(&[[f32; 4]]) -> Option<Rect>;

/// How the planner runs a spatial filter kind ([`FilterDesc::spatial`]).
///
/// Its module gets `shape_math.wgsl`, `shape_data.wgsl` (`shape_sample(row,
/// p)` over the filter's shape at `fp.row`) and `filter_spatial.wgsl` (the
/// `spatial_*` helpers) ahead of its WGSL. Its passes read the plane
/// mapping in `fp.v`: `v0` parent logical px to local linear part
/// (columns), `v1.xy` its translation, `v1.zw` the texel of `src` holding
/// the target's texel 0 (nonzero only on the pass reading a crop of a
/// larger texture in place), `v2` local to parent linear part, `v3` the
/// map rect (the layer's bounds, or the backdrop shape; local px), `v5` =
/// (texture origin in parent device px, device px per logical px, 0), `v6`
/// = (parent logical origin, used extent in device px), `v8..v10` the
/// parent-to-local plane homography and `v11..v13` its inverse (columns,
/// `.xyz`); the params are `v4` and `v7` ([`MAX_SPATIAL_PARAMS`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Spatial {
	/// Whether passes see the chain's edge mode: `fp.flags` bit 0 set where
	/// it clamps to the used extent (backdrops). Otherwise it is clear and
	/// `spatial_sample` fades samples out past the extent.
	pub clamp:  bool,
	/// A local rect the output reaches besides its input, given the params:
	/// the layer's raster grows over it and keeps content outside what its
	/// parent shows.
	pub target: Option<SpatialRect>,
	/// Where the filter can change its input (local px), given the params;
	/// `None`: anywhere. A layer whose only content is a fragment reference
	/// and whose filters all have an area filters just that band of the
	/// fragment's canvas, reading it in place (`v1.zw`).
	pub area:   Option<SpatialRect>,
}

/// A registered filter pass, named by
/// [`Filter::Custom`](crate::Filter::Custom).
#[derive(Copy, Clone)]
pub struct FilterKind {
	index:   NonZeroU16,
	passes:  u8,
	margin:  fn(&[[f32; 4]]) -> f32,
	spatial: Option<Spatial>,
}

impl FilterKind {
	/// Passes per use ([`FilterDesc::passes`]).
	pub const fn passes(self) -> u8 {
		self.passes
	}

	/// [`FilterDesc::margin`] of `params`, logical px.
	pub fn margin(self, params: &[[f32; 4]]) -> f32 {
		(self.margin)(params)
	}

	/// [`FilterDesc::spatial`].
	pub const fn spatial(self) -> Option<Spatial> {
		self.spatial
	}

	/// [`Spatial::target`] of `params`.
	pub(crate) fn target(self, params: &[[f32; 4]]) -> Option<Rect> {
		self.spatial.and_then(|s| s.target).and_then(|f| f(params))
	}

	/// [`Spatial::area`] of `params`.
	pub(crate) fn area(self, params: &[[f32; 4]]) -> Option<Rect> {
		self.spatial.and_then(|s| s.area).and_then(|f| f(params))
	}

	/// Registry index, from 0.
	pub(crate) const fn slot(self) -> usize {
		self.index.get() as usize - 1
	}

	/// Registry index as the damage hash names it.
	pub(crate) const fn id(self) -> u16 {
		self.index.get()
	}
}

impl PartialEq for FilterKind {
	fn eq(&self, other: &Self) -> bool {
		self.index == other.index
	}
}

impl Eq for FilterKind {}

impl std::hash::Hash for FilterKind {
	fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
		self.index.hash(h);
	}
}

impl std::fmt::Debug for FilterKind {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("FilterKind")
			.field("index", &self.index)
			.field("passes", &self.passes)
			.field("spatial", &self.spatial.is_some())
			.finish()
	}
}

/// Writes a paint's record at plan time ([`PaintDesc::encode`]).
pub type PaintEncode = fn(&mut PaintRecord<'_>) -> PaintFill;

/// A paint kind an app registers ([`register_paint`],
/// [`crate::Renderer::register_paint`]).
#[derive(Clone, Debug)]
pub struct PaintDesc {
	/// Names the kind: registering a label again returns the first kind.
	pub label:  &'static str,
	/// WGSL defining `fn paint_main(pr: Prim, p: vec2f, fp: vec2f) -> vec4f`,
	/// the premultiplied paint at `p` (surface logical px; a path's own
	/// space for path fills) of fragment `fp` (device px), compiled into the
	/// primitive shader (`common.wgsl`'s bindings and helpers). Its record
	/// is at `data[pr.paint]`: `.zw` the paint origin (the primitive rect's
	/// top-left moved by the paint's offset, which untiled geometry is
	/// relative to), then the rows of [`Self::encode`], else the paint's
	/// data, four floats per row, from `data[pr.paint + 1u]`.
	///
	/// `paint_stops(base, count, t)` samples ordered stops from `data` at
	/// `t`. Each stop takes two rows: offset in `.x`, then premultiplied sRGB.
	/// It returns transparent for no stops or the earlier color at a hard stop.
	pub wgsl:   Cow<'static, str>,
	/// Writes the record's rows after its header; `None`: the paint's data
	/// verbatim, and the paint ignores its tile.
	pub encode: Option<PaintEncode>,
}

/// What a paint kind's encoder ([`PaintDesc::encode`]) writes the record of
/// one paint from, and the data rows it appends to.
pub struct PaintRecord<'a> {
	rows:       &'a mut Vec<[f32; 4]>,
	/// The paint's data ([`Paint::Custom`](crate::Paint::Custom)).
	pub data:   &'a [f32],
	/// Top-left of the primitive the paint fills, which untiled geometry is
	/// relative to (the space the primitive is evaluated in).
	pub origin: Vec2,
	/// The paint's tiling: geometry is then relative to each tile.
	pub tile:   Option<Tile>,
	/// The paint's translation ([`Paint::translate`](crate::Paint::translate)).
	pub offset: Vec2,
	/// Device px per logical px the primitive is drawn at.
	pub scale:  f32,
}

impl<'a> PaintRecord<'a> {
	/// A record appending to `rows`.
	pub(crate) const fn new(
		rows: &'a mut Vec<[f32; 4]>,
		data: &'a [f32],
		origin: Vec2,
		tile: Option<Tile>,
		offset: Vec2,
		scale: f32,
	) -> Self {
		Self { rows, data, origin, tile, offset, scale }
	}

	/// The `data` index of the row the next [`Self::push`] writes: shaders
	/// name rows by these absolute indices.
	pub const fn next_row(&self) -> u32 {
		self.rows.len() as u32
	}

	/// Appends `rows` and returns the first one's index.
	pub fn push(&mut self, rows: &[[f32; 4]]) -> u32 {
		let at = self.next_row();
		self.rows.extend_from_slice(rows);
		at
	}

	/// Row `at`, appended earlier.
	///
	/// # Panics
	/// When no row `at` was appended yet.
	pub fn row_mut(&mut self, at: u32) -> &mut [f32; 4] {
		&mut self.rows[at as usize]
	}

	/// The tile rows `paint_tile_local` reads (`common.wgsl`): `[origin
	/// (primitive origin plus tile origin), size]` and `[repeat, spacing]`,
	/// or `[origin, 0, 0]` and `[1, 1, 0, 0]` untiled.
	pub fn tile_rows(&self) -> [[f32; 4]; 2] {
		let origin = self.origin;
		let tile = self.tile;
		[
			tile.map_or([origin[0], origin[1], 0.0, 0.0], |t| {
				[origin[0] + t.origin.x, origin[1] + t.origin.y, t.size.w.max(1e-3), t.size.h.max(1e-3)]
			}),
			tile.map_or([1.0, 1.0, 0.0, 0.0], |t| {
				[
					if t.repeat[0] { 1.0 } else { 0.0 },
					if t.repeat[1] { 1.0 } else { 0.0 },
					t.spacing[0].max(0.0),
					t.spacing[1].max(0.0),
				]
			}),
		]
	}

	/// Whether the paint covers the whole plane: untiled, or repeating on
	/// both axes without gaps.
	pub fn covers_plane(&self) -> bool {
		self
			.tile
			.is_none_or(|t| t.repeat == [true; 2] && t.spacing.cmple(Vec2::ZERO).all())
	}

	/// Appends quadtree bins of `discs` over the paint's local plane (one
	/// tile's when tiled), so a fragment reads only the discs containing it
	/// (`bin_list(row, p, cap)` in `common.wgsl`), and returns their row;
	/// `None`, with nothing appended, when no disc has a finite center and a
	/// positive finite radius. Cells halve down to half a device px; one
	/// still listing more than `cap` discs keeps those nearest it relative
	/// to their radius.
	pub fn push_disc_bins(&mut self, discs: &[BinDisc], cap: u32) -> Option<u32> {
		bins::push_discs(self.rows, discs, self.tile, cap, self.scale)
	}
}

/// What a paint kind's encoder made of a paint.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum PaintFill {
	/// The rows it appended: the record draws.
	Record,
	/// One color (straight alpha) everywhere it fills: its rows are dropped.
	Solid(Rgba),
	/// Nothing draws: its rows are dropped.
	Nothing,
}

/// A registered paint kind, named by [`Paint::Custom`](crate::Paint::Custom).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PaintKind(NonZeroU16);

impl PaintKind {
	/// Registry index, from 0.
	pub(crate) const fn slot(self) -> usize {
		self.0.get() as usize - 1
	}

	/// Registry index as paint records and damage hashes name it.
	pub(crate) const fn id(self) -> u16 {
		self.0.get()
	}

	/// The kind of registry index `id`; `None` for 0.
	pub(crate) const fn from_id(id: u16) -> Option<Self> {
		match NonZeroU16::new(id) {
			Some(id) => Some(Self(id)),
			None => None,
		}
	}

	/// [`PaintDesc::encode`] of the kind.
	pub(crate) fn encode(self) -> Option<PaintEncode> {
		PAINTS
			.read()
			.get(self.slot())
			.and_then(|(_, encode)| *encode)
	}
}

/// A registered shader.
#[derive(Debug)]
struct Entry {
	label: &'static str,
	wgsl:  Cow<'static, str>,
}

/// Every registered filter pass, in registration order.
static FILTERS: RwLock<Vec<(Entry, FilterKind)>> = parking_lot::const_rwlock(Vec::new());
/// Every registered paint kind and its encoder, in registration order.
static PAINTS: RwLock<Vec<(Entry, Option<PaintEncode>)>> = parking_lot::const_rwlock(Vec::new());

/// The registry index after `len` entries.
fn next_index(len: usize) -> NonZeroU16 {
	u16::try_from(len + 1)
		.ok()
		.and_then(NonZeroU16::new)
		.expect("at most 65535 registered kinds")
}

/// Registers a filter pass without a renderer: the kind of `desc` (the one
/// registered under its label, else a new one).
///
/// The next renderer frame starts building its pipeline in the background,
/// shared by every renderer; a frame that draws it waits for it.
pub fn register_filter(desc: FilterDesc) -> FilterKind {
	let mut filters = FILTERS.write();
	if let Some((entry, kind)) = filters.iter().find(|(e, _)| e.label == desc.label) {
		if entry.wgsl != desc.wgsl
			|| kind.passes != desc.passes.max(1)
			|| kind.spatial.map(|s| s.clamp) != desc.spatial.map(|s| s.clamp)
		{
			tracing::warn!(
				label = desc.label,
				"filter registered again unlike before: the first stays"
			);
		}
		return *kind;
	}
	let kind = FilterKind {
		index:   next_index(filters.len()),
		passes:  desc.passes.max(1),
		margin:  desc.margin,
		spatial: desc.spatial,
	};
	filters.push((Entry { label: desc.label, wgsl: desc.wgsl }, kind));
	kind
}

/// Registers a paint kind without a renderer: the kind of `desc` (the one
/// registered under its label, else a new one), whose pipelines every
/// renderer builds at its next frame.
pub fn register_paint(desc: PaintDesc) -> PaintKind {
	let mut paints = PAINTS.write();
	if let Some(at) = paints.iter().position(|(e, _)| e.label == desc.label) {
		if paints[at].0.wgsl != desc.wgsl || paints[at].1.is_some() != desc.encode.is_some() {
			tracing::warn!(
				label = desc.label,
				"paint registered again unlike before: the first stays"
			);
		}
		return PaintKind(next_index(at));
	}
	let kind = PaintKind(next_index(paints.len()));
	paints.push((Entry { label: desc.label, wgsl: desc.wgsl }, desc.encode));
	kind
}

/// Label, WGSL and spatiality of every filter registered from index `from`
/// on.
pub fn filters_from(from: usize) -> Vec<(&'static str, Cow<'static, str>, bool)> {
	let filters = FILTERS.read();
	filters
		.get(from..)
		.unwrap_or_default()
		.iter()
		.map(|(e, kind)| (e.label, e.wgsl.clone(), kind.spatial.is_some()))
		.collect()
}

/// Label and WGSL of every paint kind registered from index `from` on.
pub fn paints_from(from: usize) -> Vec<(&'static str, Cow<'static, str>)> {
	let paints = PAINTS.read();
	paints
		.get(from..)
		.unwrap_or_default()
		.iter()
		.map(|(e, _)| (e.label, e.wgsl.clone()))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn no_margin(_: &[[f32; 4]]) -> f32 {
		0.0
	}

	// Registries are process-wide: renderers of other tests build what
	// these register, so every shader here is valid.
	const FILTER: &str = "fn filter_main(q: vec2i, p: vec4f) -> vec4f { return p; }";
	const PAINT: &str = "fn paint_main(pr: Prim, p: vec2f, fp: vec2f) -> vec4f { return pr.color; }";

	#[test]
	fn a_label_registered_again_keeps_its_kind() {
		let desc = |label| FilterDesc {
			label,
			wgsl: FILTER.into(),
			margin: no_margin,
			passes: 0,
			spatial: None,
		};
		let first = register_filter(desc("custom test filter"));
		assert_eq!(first.passes(), 1, "at least one pass");
		assert_eq!(register_filter(desc("custom test filter")), first);
		assert_ne!(register_filter(desc("custom test filter 2")), first);
		let paint = || PaintDesc { label: "custom test paint", wgsl: PAINT.into(), encode: None };
		let kind = register_paint(paint());
		assert_eq!(register_paint(paint()), kind);
		assert_eq!(PaintKind::from_id(kind.id()), Some(kind));
	}
}
