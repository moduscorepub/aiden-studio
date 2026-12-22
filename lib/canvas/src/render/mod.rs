//! The document, camera and overlay as `gfx` commands.
//!
//! # How a frame is drawn
//!
//! One painter ([`Renderer::paint`]) fills the canvas surface:
//!
//! 1. The world, cut into square tiles of [`TILE`] device px at the *raster
//!    zoom*. Each visible tile is a `gfx::Layer` whose transform carries the
//!    camera and whose content is one retained recording
//!    ([`PaintCx::retained`]) of the page color, the paper pattern and the
//!    shapes the spatial index puts on it, emitted relative to the tile's
//!    corner. A tile records again only when its version changes: the theme,
//!    the paper, and per shape its entry's build, placement, opacity and
//!    picture. So a pan re-composites the recordings' canvases without emitting
//!    a command, and an edit re-records only the tiles it touches. Tiles are
//!    opaque so the highlighter's multiply blend has a backdrop to multiply.
//! 2. Previews and the wet stroke, then the chrome, in view space, uncached.
//!
//! The raster zoom follows the camera at rest and holds while it zooms
//! (the layers scale the cached rasters) until the camera drifts past
//! [`tiles::HOLD_OUT`]/[`tiles::HOLD_IN`] or the zoom settles. A new raster
//! zoom's tiles then replace the old ones a few per frame, the old ones
//! showing under them meanwhile ([`tiles::refresh`]).
//!
//! Each shape's outline, text and level-of-detail inputs are cached in its
//! local space keyed by [`Doc::version`] and rebuilt only when it changes.
//! Outlines are retained and hashed once, so re-emitting a cached
//! shape is a few command pushes.
//!
//! Level of detail, in device px at the raster zoom: ink thinner than
//! [`emit::INK_LOD_PX`] draws its center line, text smaller than
//! [`emit::GREEK_PX`] draws greek bars, shapes under a pixel are skipped,
//! and a part whose segments are shorter than `lod::DENSE_PX` (a pen
//! stroke, a sketched outline) draws a copy thinned to within
//! `lod::TOL_PX`, cached per power-of-two scale.

mod emit;
mod entry;
mod images;
mod laser;
mod lod;
mod overlay;
mod paper;
mod shadow;
pub mod tiles;

use std::{
	hash::{Hash, Hasher},
	sync::Arc,
};

use aiden_gfx as gfx;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{DAffine2, DVec2, Mat4, Vec3};
use aiden_path::Path;
use aiden_text::FontSmoothing;
use aiden_ui::PaintCx;

pub use self::{
	emit::{GREEK_ALPHA, GREEK_MIN_PX, GREEK_PX, INK_LOD_PX},
	entry::{ARROW_LABEL_PAD, ARROW_LABEL_RADIUS, ARROW_LABEL_SIZE},
	overlay::{
		ADD_RADIUS, BEND_RADIUS, CLONE_RADIUS, DOT_HIT, END_RADIUS, HANDLE, ROTATE_OFFSET,
		ROTATE_RADIUS, clone_handles, crop_leg, resize_handles, rotate_handle,
	},
	paper::SPACING as PAPER_SPACING,
	tiles::TILE,
};
use self::{
	emit::{Scratch, Target},
	entry::{Entry, affine, to_gfx},
	images::{Found, Images},
	overlay::{Chromes, PillCache},
	tiles::{Backdrop, Grid, RasterZoom, Span},
};
use crate::{
	camera::Camera,
	doc::Doc,
	geom,
	model::{Id, Pen, Shape},
	overlay::Overlay,
	theme::{Overrides, Theme},
};

/// Opacity of shapes the overlay fades (the eraser's victims).
pub const FADED: f32 = 0.3;
/// The visible area is queried this many CSS px larger on each side, so
/// text that reaches past its shape's indexed bounds still shows.
const QUERY_MARGIN: f64 = 32.0;
/// Frames between sweeps of caches for shapes and assets that are gone.
const SWEEP_FRAMES: u64 = 64;

/// What one frame shows.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
	/// The document.
	pub doc:     &'a Doc,
	/// Where the view looks.
	pub camera:  Camera,
	/// The editor's chrome and transient shapes.
	pub overlay: &'a Overlay,
	/// Whether the dark theme is showing.
	pub dark:    bool,
	/// The camera is animating or a zoom gesture is running: tiles keep
	/// their raster zoom (scaled) until it stops.
	pub moving:  bool,
	/// Resize handles draw as round dots of [`overlay::TOUCH_DOT`] (the phone's
	/// touch handles), not squares.
	pub dots:    bool,
}

/// What the last frame drew, for diagnostics and benchmarks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
	/// World tiles emitted (the visible ones).
	pub tiles:      usize,
	/// Shapes on them.
	pub shapes:     usize,
	/// Shape entries rebuilt this frame.
	pub built:      usize,
	/// Tiles of a new raster zoom still wait their turn (the old ones
	/// show under them): more frames follow until they are all drawn.
	pub refreshing: bool,
}

/// One visible shape this frame.
#[derive(Clone, Copy, Debug)]
struct Item {
	/// The shape.
	id:    Id,
	/// Paint order.
	depth: usize,
	/// Local → page.
	page:  DAffine2,
	/// Opacity with its groups' and any fade.
	alpha: f32,
	/// The visible tiles it meets.
	span:  Span,
	/// An overlay shape standing in for a document shape (its entry is in
	/// `Renderer::inplace`).
	stand: bool,
}

/// The shapes on a span of one grid's tiles, per tile in paint order.
#[derive(Debug, Default)]
struct Layout {
	/// Query results.
	ids:     Vec<Id>,
	/// The shapes, in paint order.
	items:   Vec<Item>,
	/// Per tile of the span, indexes into `items`.
	buckets: Vec<Vec<u32>>,
}

/// The tiles of one grid drawn last frame: their rasters are cached.
#[derive(Debug)]
struct Drawn {
	grid:  Grid,
	/// The visible tiles then.
	span:  Span,
	/// The ones drawn.
	tiles: HashSet<(i64, i64)>,
}

/// Draws one canvas, keeping what it can between frames.
#[derive(Debug, Default)]
pub struct Renderer {
	/// Per-shape caches, keyed by id.
	entries:   HashMap<Id, Entry>,
	/// Per-preview caches, keyed by the preview shape's id.
	previews:  HashMap<Id, Entry>,
	/// Caches of the overlay's in-place shapes, keyed by their own id.
	inplace:   HashMap<Id, Entry>,
	/// The wet stroke's baked chunks, keyed by their `Arc`'s address.
	wet:       HashMap<usize, (Arc<geom::Path>, Option<Path>)>,
	/// Decoded image assets.
	images:    Images,
	/// Emission scratch.
	scratch:   Scratch,
	/// The readout pill's laid-out text.
	pills:     PillCache,
	/// CSS overrides of the chrome colors.
	overrides: Overrides,
	/// The theme in use.
	theme:     Option<Theme>,
	/// Glyph smoothing from the canvas node's style.
	smoothing: FontSmoothing,
	/// Bumped whenever the theme changes (entries resolve colors with it).
	rev:       u64,
	/// Entries built ([`Entry::serial`]).
	serial:    u64,
	/// The raster zoom policy.
	raster:    RasterZoom,
	/// Frames painted.
	frames:    u64,
	/// The visible tiles' shapes.
	front:     Layout,
	/// The backdrop's shapes.
	back:      Layout,
	/// What the world drew last frame.
	drawn:     Option<Drawn>,
	/// The tiles of the raster zoom being replaced, while it is.
	backdrop:  Option<Backdrop>,
	/// What the last frame drew.
	stats:     Stats,
}

impl Renderer {
	/// A renderer with nothing cached.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// The theme the last frame used (the light theme before any frame).
	#[must_use]
	pub fn theme(&self) -> Theme {
		self.theme.unwrap_or_else(|| Theme::new(false))
	}

	/// What the last frame drew.
	#[must_use]
	pub const fn stats(&self) -> Stats {
		self.stats
	}

	/// Draws `frame` into the canvas surface `cx.content`.
	pub fn paint(&mut self, cx: &mut PaintCx<'_>, frame: &Frame<'_>) {
		let content = cx.content.raw();
		if content.is_empty() {
			return;
		}
		let _span = tracing::trace_span!("canvas_paint").entered();
		self.frames += 1;
		self.stats = Stats::default();
		self.sync_theme(cx, frame.dark);
		let theme = self.theme();
		let camera = frame.camera;
		let (rz, settle) = self.raster.update(camera.zoom, frame.moving, cx.now);
		if let Some(at) = settle {
			cx.request_frame_at(at);
		}
		let offset = content.origin().as_dvec2();
		let view = DAffine2::from_translation(offset) * camera.transform();
		cx.scene.push_clip(content, gfx::Radii::ZERO);
		cx.scene
			.fill(content, gfx::Radii::ZERO, &gfx::Paint::Solid(theme.chrome.page));
		self.images.begin();
		let mut pending = self.world(cx, frame, rz, offset);
		// The ghost of a held stroke's figure shows over the fading ink.
		self.draw_wet(cx, frame, view, &theme);
		pending |= self.draw_previews(cx, frame, offset);
		let mut chromes = Chromes {
			scene: cx.scene,
			fonts: cx.fonts,
			theme: &theme,
			view,
			offset,
			scale: cx.scale,
			smoothing: self.smoothing,
			dots: frame.dots,
		};
		overlay::draw(&mut chromes, frame.doc, frame.overlay, camera.zoom, &mut self.pills);
		cx.scene.pop_clip();
		if pending {
			cx.request_frame();
		}
		if self.frames.is_multiple_of(SWEEP_FRAMES) {
			let doc = frame.doc;
			self.entries.retain(|id, _| doc.shape(*id).is_some());
			self.images.retain(doc);
		}
	}

	/// Brings the theme up to date with the frame's and the node's style.
	fn sync_theme(&mut self, cx: &PaintCx<'_>, dark: bool) {
		let mut changed = self.overrides.sync(cx.style);
		let smoothing = aiden_ui::style::font_smoothing(cx.style);
		changed |= smoothing != self.smoothing;
		changed |= self.theme.is_none_or(|t| t.dark != dark);
		if changed {
			self.smoothing = smoothing;
			self.theme = Some(self.overrides.apply(Theme::new(dark)));
			self.rev += 1;
		}
	}

	/// The world tiles; true while an image waits for its decode or tiles
	/// of a new raster zoom wait for their turn.
	fn world(&mut self, cx: &mut PaintCx<'_>, frame: &Frame<'_>, rz: f64, offset: DVec2) -> bool {
		let grid = Grid { zoom: rz, scale: f64::from(cx.scale) };
		let size = DVec2::from(cx.content.raw().size().as_dsize());
		let visible = frame.camera.visible(size);
		let span = grid.span(visible);
		// A new raster zoom: the old one's tiles, when they covered the
		// view, show under the new ones until those are all drawn.
		let ready = match self.drawn.take() {
			Some(d) if d.grid == grid => d.tiles,
			Some(d) => {
				if d.tiles.len() == d.span.len() {
					self.backdrop = Some(Backdrop { grid: d.grid, span: d.span });
				}
				HashSet::default()
			},
			None => HashSet::default(),
		};
		let backdrop = self.backdrop.and_then(|b| {
			let span = b.grid.span(visible).intersect(&b.span)?;
			Some(Backdrop { span, ..b })
		});
		let mut front = std::mem::take(&mut self.front);
		self.lay_out(&mut front, cx, frame, grid, span);
		let ready = |x, y| ready.contains(&(x, y));
		let draws = |x, y| front.buckets[span.index(x, y)].len();
		let tiles = tiles::refresh(grid, span, visible, ready, backdrop, draws);
		let mut pending = false;
		match backdrop {
			Some(b) if tiles.len() < span.len() => {
				let mut back = std::mem::take(&mut self.back);
				self.lay_out(&mut back, cx, frame, b.grid, b.span);
				self.draw_tiles(cx, frame, &back, b.grid, b.span, b.span.tiles(), offset);
				self.back = back;
				// The rest of the new tiles come next frame.
				self.stats.refreshing = true;
				pending = true;
			},
			_ => self.backdrop = None,
		}
		pending |= self.draw_tiles(cx, frame, &front, grid, span, tiles.iter().copied(), offset);
		self.front = front;
		self.drawn = Some(Drawn { grid, span, tiles: tiles.into_iter().collect() });
		pending
	}

	/// Fills `layout` with the shapes on `span`'s tiles of `grid`, building
	/// the entries that are stale.
	fn lay_out(
		&mut self,
		layout: &mut Layout,
		cx: &mut PaintCx<'_>,
		frame: &Frame<'_>,
		grid: Grid,
		span: Span,
	) {
		let doc = frame.doc;
		let look = doc.meta().look;
		let theme = self.theme();
		let (rz, scale) = (grid.zoom, grid.scale);
		// Every shape on the tiles, not only on their visible parts: what a
		// tile draws must not depend on where the view cuts it, or its
		// raster would miss the cache at every pan step.
		let tiles = grid
			.rect(span.x0, span.y0)
			.union(&grid.rect(span.x1, span.y1));
		layout.ids.clear();
		doc.query(tiles.outset(QUERY_MARGIN / rz), &mut layout.ids);
		let hidden: HashSet<Id> = frame.overlay.hidden.iter().copied().collect();
		let faded: HashSet<Id> = frame.overlay.faded.iter().copied().collect();
		layout.items.clear();
		for &id in &layout.ids {
			if hidden.contains(&id) {
				continue;
			}
			let Some(shape) = doc.shape(id) else {
				continue;
			};
			let version = doc.version(id);
			let fresh = self
				.entries
				.get(&id)
				.is_some_and(|e| e.version == version && e.rev == self.rev);
			if !fresh {
				let mut e = Entry::build(shape, look, &theme, self.smoothing, cx.fonts);
				e.version = version;
				e.rev = self.rev;
				self.serial += 1;
				e.serial = self.serial;
				self.entries.insert(id, e);
				self.stats.built += 1;
			}
			let entry = &self.entries[&id];
			let page = doc.transform(id);
			let bounds = entry.bounds.transform(&page);
			if bounds.w.max(bounds.h) * rz * scale < 1.0 {
				continue;
			}
			let mut alpha = opacity(doc, shape);
			if faded.contains(&id) {
				alpha *= FADED;
			}
			if alpha <= 0.0 {
				continue;
			}
			let Some(tiles) = grid.span(bounds).intersect(&span) else {
				continue;
			};
			let depth = doc.depth(id).unwrap_or(usize::MAX);
			layout
				.items
				.push(Item { id, depth, page, alpha, span: tiles, stand: false });
		}
		self.stand_in(&mut layout.items, cx, frame, grid, span, rz * scale);
		layout.items.sort_by_key(|i| i.depth);
		if layout.buckets.len() < span.len() {
			layout.buckets.resize_with(span.len(), Vec::new);
		}
		for bucket in &mut layout.buckets[..span.len()] {
			bucket.clear();
		}
		for (k, item) in layout.items.iter().enumerate() {
			for (x, y) in item.span.tiles() {
				layout.buckets[span.index(x, y)].push(k as u32);
			}
		}
	}

	/// Draws `tiles` of `span` (of `grid`) from `layout`, each a layer
	/// around its retained recording; true while an image waits for its
	/// decode.
	#[expect(clippy::too_many_arguments, reason = "one grid's tiles and where they go")]
	fn draw_tiles(
		&mut self,
		cx: &mut PaintCx<'_>,
		frame: &Frame<'_>,
		layout: &Layout,
		grid: Grid,
		span: Span,
		tiles: impl Iterator<Item = (i64, i64)>,
		offset: DVec2,
	) -> bool {
		let doc = frame.doc;
		let camera = frame.camera;
		let theme = self.theme();
		let rz = grid.zoom;
		let local = grid.local();
		let bounds = gfx::Rect::new(0.0, 0.0, local as f32, local as f32);
		let k = (camera.zoom / rz) as f32;
		let page = gfx::Paint::Solid(theme.chrome.page);
		let paper = doc.meta().paper;
		let grid_color = theme.chrome.grid;
		let mut pending = false;
		let Self { entries, inplace, images, scratch, stats, rev, .. } = self;
		let Layout { items, buckets, .. } = layout;
		for (x, y) in tiles {
			let bucket = &buckets[span.index(x, y)];
			stats.tiles += 1;
			stats.shapes += bucket.len();
			let corner = grid.origin(x, y);
			let at = (grid.rect(x, y).origin() - camera.origin) * camera.zoom + offset;
			let transform = Mat4::from_translation(at.as_vec2().extend(0.0))
				* Mat4::from_scale(Vec3::new(k, k, 1.0));
			cx.scene.push_layer(gfx::Layer {
				transform,
				raster_scale: Some(cx.scale),
				// While the raster zoom is held (k ≠ 1) the cached rasters
				// scale with the camera instead of re-rasterizing every frame.
				raster_hold: k != 1.0,
				..gfx::Layer::new(bounds)
			});
			// Everything the tile draws besides its grid (the key) and the
			// raster scale (the recording's own): the theme, the paper, and
			// per shape in paint order its entry's build, placement, opacity
			// and picture. Pictures are fetched here (decoding as emission
			// would) so the version holds what emission will find.
			let mut version = aiden_hash::hasher();
			version.write_u64(*rev);
			paper.hash(&mut version);
			for &i in bucket {
				let item = &items[i as usize];
				let cache = if item.stand { &*inplace } else { &*entries };
				let Some(entry) = cache.get(&item.id) else {
					continue;
				};
				version.write_u64(entry.serial);
				for v in item.page.to_cols_array() {
					version.write_u64(v.to_bits());
				}
				version.write_u32(item.alpha.to_bits());
				if let Some(picture) = entry.picture {
					match images.get(cx, doc, picture.asset) {
						Found::Ready(image) => {
							version.write_u8(0);
							image.hash(&mut version);
						},
						Found::Pending => {
							version.write_u8(1);
							pending = true;
						},
						Found::Missing => version.write_u8(2),
					}
				}
			}
			cx.retained(
				tile_key(grid, x, y),
				version.finish(),
				aiden_ui::PxRect::new(bounds),
				|cx| {
					cx.scene.fill(bounds, gfx::Radii::ZERO, &page);
					paper::draw(cx.scene, bounds, rz, corner, paper, grid_color);
					for &i in bucket {
						let item = &items[i as usize];
						let cache = if item.stand {
							&mut *inplace
						} else {
							&mut *entries
						};
						let Some(entry) = cache.get_mut(&item.id) else {
							continue;
						};
						let target = Target {
							m:       DAffine2::from_scale(DVec2::splat(rz)) * item.page,
							shift:   corner,
							units:   rz,
							density: cx.scale,
							clip:    bounds,
						};
						pending |= emit::emit(cx, images, doc, scratch, entry, &target, item.alpha);
					}
				},
			);
			cx.scene.pop_layer();
		}
		pending
	}

	/// Adds the overlay's in-place shapes to `items` at the depth of the
	/// shapes they stand in for; `px` is device px per page unit.
	fn stand_in(
		&mut self,
		items: &mut Vec<Item>,
		cx: &mut PaintCx<'_>,
		frame: &Frame<'_>,
		grid: Grid,
		span: Span,
		px: f64,
	) {
		let doc = frame.doc;
		let pieces = &frame.overlay.inplace;
		self
			.inplace
			.retain(|id, _| pieces.iter().any(|p| p.shape.id == *id));
		let look = doc.meta().look;
		let theme = self.theme();
		for piece in pieces {
			let shape = &piece.shape;
			let Some(depth) = doc.depth(piece.of) else {
				continue;
			};
			let fresh = self.inplace.get(&shape.id).is_some_and(|e| {
				e.rev == self.rev && e.version == look_key(look) && e.kind.as_ref() == Some(&shape.kind)
			});
			if !fresh {
				let mut e = Entry::build(shape, look, &theme, self.smoothing, cx.fonts);
				e.rev = self.rev;
				e.version = look_key(look);
				e.kind = Some(shape.kind.clone());
				self.serial += 1;
				e.serial = self.serial;
				self.inplace.insert(shape.id, e);
				self.stats.built += 1;
			}
			let parent = shape
				.parent
				.filter(|p| doc.shape(*p).is_some())
				.map_or(DAffine2::IDENTITY, |p| doc.transform(p));
			let page = parent * placement(shape);
			let bounds = self.inplace[&shape.id].bounds.transform(&page);
			if bounds.w.max(bounds.h) * px < 1.0 {
				continue;
			}
			let Some(tiles) = grid.span(bounds).intersect(&span) else {
				continue;
			};
			let alpha = opacity(doc, shape);
			let id = shape.id;
			items.push(Item { id, depth, page, alpha, span: tiles, stand: true });
		}
	}

	/// Shapes drawn from the overlay over the world; true while an image
	/// waits for its decode.
	fn draw_previews(&mut self, cx: &mut PaintCx<'_>, frame: &Frame<'_>, offset: DVec2) -> bool {
		let doc = frame.doc;
		let previews = &frame.overlay.previews;
		self
			.previews
			.retain(|id, _| previews.iter().any(|p| p.shape.id == *id));
		if previews.is_empty() {
			return false;
		}
		let look = doc.meta().look;
		let theme = self.theme();
		let camera = frame.camera;
		let mut pending = false;
		for preview in previews {
			let shape = &preview.shape;
			let fresh = self.previews.get(&shape.id).is_some_and(|e| {
				e.rev == self.rev && e.version == look_key(look) && e.kind.as_ref() == Some(&shape.kind)
			});
			if !fresh {
				let mut e = Entry::build(shape, look, &theme, self.smoothing, cx.fonts);
				e.rev = self.rev;
				e.version = look_key(look);
				e.kind = Some(shape.kind.clone());
				self.previews.insert(shape.id, e);
			}
			let Some(entry) = self.previews.get_mut(&shape.id) else {
				continue;
			};
			let parent = shape
				.parent
				.filter(|p| doc.shape(*p).is_some())
				.map_or(DAffine2::IDENTITY, |p| doc.transform(p));
			let target = Target {
				m:       camera.transform() * parent * placement(shape),
				shift:   -offset,
				units:   camera.zoom,
				density: cx.scale,
				clip:    cx.content.raw(),
			};
			let alpha = opacity(doc, shape) * preview.alpha;
			pending |= emit::emit(cx, &mut self.images, doc, &mut self.scratch, entry, &target, alpha);
		}
		pending
	}

	/// The stroke being drawn: cached chunks plus the changing tail, the
	/// highlighter composited as one translucent group, faded by
	/// [`Overlay::wet_fade`](crate::overlay::Overlay::wet_fade).
	fn draw_wet(&mut self, cx: &mut PaintCx<'_>, frame: &Frame<'_>, view: DAffine2, theme: &Theme) {
		let Some(wet) = &frame.overlay.wet else {
			self.wet.clear();
			return;
		};
		self
			.wet
			.retain(|key, _| wet.chunks.iter().any(|c| Arc::as_ptr(c).addr() == *key));
		let m = affine(&(view * wet.transform));
		let paint = gfx::Paint::Solid(theme.ink(wet.color));
		let highlighter = wet.pen == Pen::Highlighter;
		let shown = 1.0 - frame.overlay.wet_fade.clamp(0.0, 1.0);
		let faded = shown < 1.0 && !highlighter;
		if faded {
			cx.scene
				.push_layer(gfx::Layer { opacity: shown, ..gfx::Layer::new(cx.content.raw()) });
		}
		if highlighter {
			cx.scene.push_layer(gfx::Layer {
				opacity: geom::HIGHLIGHTER_ALPHA * shown,
				blend: if theme.dark {
					gfx::BlendMode::Screen
				} else {
					gfx::BlendMode::Multiply
				},
				..gfx::Layer::new(cx.content.raw())
			});
		}
		for chunk in &wet.chunks {
			let key = Arc::as_ptr(chunk).addr();
			let (_, path) = self
				.wet
				.entry(key)
				.or_insert_with(|| (Arc::clone(chunk), to_gfx(chunk)));
			if let Some(path) = path {
				cx.scene.fill_path(path, gfx::FillRule::NonZero, m, &paint);
			}
		}
		if let Some(tail) = to_gfx(&wet.tail) {
			cx.scene.fill_path(&tail, gfx::FillRule::NonZero, m, &paint);
		}
		if highlighter || faded {
			cx.scene.pop_layer();
		}
	}
}

/// The [`PaintCx::retained`] key of tile `(x, y)` of `grid`.
fn tile_key(grid: Grid, x: i64, y: i64) -> u64 {
	let mut h = aiden_hash::hasher();
	h.write_u64(grid.zoom.to_bits());
	h.write_u64(grid.scale.to_bits());
	h.write_i64(x);
	h.write_i64(y);
	h.finish()
}

/// A preview entry's stand-in version: previews rebuild when the look
/// changes.
const fn look_key(look: crate::model::Look) -> u64 {
	look as u64
}

/// A shape's local → parent transform from its placement.
fn placement(shape: &Shape) -> DAffine2 {
	DAffine2::from_translation(DVec2::new(shape.x, shape.y)) * DAffine2::from_angle(shape.rotation)
}

/// A shape's opacity times its groups' (the document's resolved parents,
/// so cycles of concurrent re-parents end; a preview of a shape not in the
/// document starts from its own parent).
fn opacity(doc: &Doc, shape: &Shape) -> f32 {
	let mut alpha = shape.opacity;
	let mut parent = if doc.shape(shape.id).is_some() {
		doc.parent(shape.id)
	} else {
		shape.parent
	};
	while let Some(group) = parent.and_then(|p| doc.shape(p)) {
		alpha *= group.opacity;
		if alpha <= 0.0 {
			break;
		}
		parent = doc.parent(group.id);
	}
	alpha.clamp(0.0, 1.0)
}
