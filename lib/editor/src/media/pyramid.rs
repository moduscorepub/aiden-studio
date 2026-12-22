//! Stills: the decode task and the GPU residency of the mip pyramid.
//!
//! The worker ([`Decode`]) reads the headers first (so the view knows the
//! size, and can fit and name the image before a pixel is decoded). A JPEG
//! then goes preview-first: its EXIF thumbnail (a placeholder, stretched
//! over the image until the cover lands), then a reduced decode by DCT
//! scaling ([`decode_reduced`]) at the level the fitted view needs (within
//! [`PREVIEW_SLACK`]), from which the cover and every coarser level are
//! built and sent before the full decode starts. The full decode then
//! fills in only the finer levels, for zooming in.
//!
//! Without a preview, the worker decodes the exact straight pixels, then
//! builds the pyramid: level 1 by
//! box-filtering and premultiplying the straight pixels in one pass
//! ([`halve_premul`]), each further level from the one above, down to
//! [`MIN_SIDE`]; every level arrives cut into [`IMAGE_TILE`] tiles. Level 0
//! (full resolution) is never kept premultiplied: its tiles are cropped and
//! premultiplied by a worker ([`Crop`]) only when the zoom needs them and
//! only those the viewport covers.
//!
//! The exact straight pixels (readout, copy, level 0's tiles) stay with the
//! view while it is shown. Up to [`EXACT_KEEP_BYTES`] they stay for good;
//! larger ones leave once the view has been hidden (its stage out of the
//! render tree: `display: none` like a background tab's pane, skipped by
//! `content-visibility`, or detached) for [`EXACT_IDLE_MS`]. A timer checks
//! every [`EXACT_IDLE_MS`], as a hidden view is not ticked; the decode and
//! crop tasks drop theirs as they finish. Shown again, nothing decodes until
//! something needs them: level 0's tiles not cut yet, a readout or a copy
//! decode them again from the file on the worker ([`Redecode`]); meanwhile
//! level 0's missing tiles show the cover, a readout is blank and a copy
//! waits, until they land.
//!
//! [`Pyramid`] decides each frame what is on the GPU: the **cover** (the
//! first level that fits one tile: always resident, drawn under everything
//! so nothing is ever a hole) and the tiles of the level the zoom needs
//! that the viewport covers (the finest level built between them while the
//! needed one is not). Uploads are paced at [`IMAGE_UPLOAD_BYTES`] a
//! frame, nearest the viewport's center first. Once the needed level is
//! complete, other levels leave; beyond the view's share of
//! [`IMAGE_GPU_BUDGET`] the least recently needed tiles leave too.
//!
//! The GPU takes a texture's pixels whole while its level keeps its own
//! for the next time the tile is needed, so every upload starts with a
//! copy of a tile (4 MB at [`IMAGE_TILE`]): a worker makes it
//! ([`Duplicate`]), as one cuts level 0's. Once an update leaves nothing
//! to bring in, later ones with the same view are a compare ([`Rest`]):
//! no list is rebuilt and the document is not touched until the view, the
//! levels or the budget change.

use std::{
	cell::{Cell, RefCell},
	collections::VecDeque,
	rc::{Rc, Weak},
	sync::Arc,
};

use aiden_code::{
	limits::{IMAGE_GPU_BUDGET, IMAGE_PIXELS, IMAGE_TILE, IMAGE_UPLOAD_BYTES},
	work::{Budget, Handle, Task},
};
use aiden_color::{PremulRgba8, Rgba8};
use aiden_hash::{HashMap, HashSet};
use aiden_image::{
	Bitmap, Format, Info, Limits, PremulBitmap, Tile, decode_page, decode_reduced, halve,
	halve_premul, info_page, thumbnail, tile,
};
use aiden_math::{Rect, Size, Vec2};
use aiden_media::Backdrop;
use aiden_thread::Wake;
use aiden_ui::{
	Document, ImageKey, NodeId,
	gfx::{ImageData, ImageFormat},
};
use web_time::Instant;

use super::{
	camera::{self, Camera},
	paint::Draw,
};
use crate::file::{Failure, FailureKind};

/// The pyramid stops at the first level whose longer side is at most this.
const MIN_SIDE: u32 = 64;
/// How far below the screen's resolution a preview may be (a factor): a
/// fitted 6000 px photo 1560 device px wide previews at 1500 px (¼), not
/// 3000 (½), until the full decode brings the exact level.
const PREVIEW_SLACK: f32 = 1.15;
/// Exact pixels of at most this many bytes stay with the view for good
/// (a 1920 × 1080 screenshot's 8.3 MB do); larger ones leave once hidden.
pub const EXACT_KEEP_BYTES: usize = 8 << 20;
/// How long (ms) a hidden view keeps large exact pixels, and how often it
/// is checked.
pub const EXACT_IDLE_MS: f64 = 10_000.0;

/// The reduction (a power of two, 0 to 3) a preview of a `size` image
/// shown fitted in `target` device px decodes at, never past the cover.
pub fn preview_shift(size: [u32; 2], target: Size) -> u32 {
	let cover = cover_level(&level_sizes(size[0], size[1])) as u32;
	let scale = (target.w / size[0] as f32).min(target.h / size[1] as f32);
	if !(scale.is_finite() && scale > 0.0) {
		return cover.min(3);
	}
	let shift = (PREVIEW_SLACK / scale).log2().floor().max(0.0) as u32;
	shift.min(cover).min(3)
}

thread_local! {
	/// Image views alive on this thread (they share the GPU budget).
	static LIVE: Cell<usize> = const { Cell::new(0) };
}

/// Counts a live view for the shared budget while it exists.
#[derive(Debug)]
pub struct Live;

impl Live {
	/// Registers a view.
	pub fn new() -> Self {
		LIVE.update(|live| live + 1);
		Self
	}
}

impl Drop for Live {
	fn drop(&mut self) {
		LIVE.update(|live| live.saturating_sub(1));
	}
}

/// This view's share of the GPU budget.
fn budget() -> usize {
	IMAGE_GPU_BUDGET / LIVE.with(Cell::get).max(1)
}

/// The decode limits: [`IMAGE_PIXELS`], checked before allocating.
pub const LIMITS: Limits = Limits { side: u32::MAX, pixels: IMAGE_PIXELS };

/// The sizes of every level of a `w × h` image, level 0 first.
pub fn level_sizes(w: u32, h: u32) -> Vec<[u32; 2]> {
	let mut sizes = vec![[w, h]];
	let mut s = [w, h];
	while s[0].max(s[1]) > MIN_SIDE && (s[0] > 1 || s[1] > 1) {
		s = [s[0].div_ceil(2), s[1].div_ceil(2)];
		sizes.push(s);
	}
	sizes
}

/// The cover among levels of `sizes`: the first that fits one tile.
fn cover_level(sizes: &[[u32; 2]]) -> usize {
	sizes
		.iter()
		.position(|s| s[0].max(s[1]) <= IMAGE_TILE)
		.unwrap_or(sizes.len() - 1)
}

/// `full` reduced `f` times (a power of two) on each axis, premultiplied:
/// every output pixel the average of the `f × f` block it covers (fewer at
/// the right and bottom edges), so it is `⌈w/f⌉ × ⌈h/f⌉` like the halving
/// chain's level of that size. One pass with integer sums per output row.
pub fn reduce(full: &Bitmap, f: u32) -> PremulBitmap {
	let (w, h) = (full.width as usize, full.height as usize);
	let f = f.max(1) as usize;
	let (ow, oh) = (w.div_ceil(f), h.div_ceil(f));
	let mut pixels = Vec::with_capacity(ow * oh);
	// Per output column: Σ r·a, Σ g·a, Σ b·a, Σ a (at most 64² · 255² per
	// channel for the largest reduction a cover needs: fits u64 easily).
	let mut sums = vec![[0u64; 4]; ow];
	for band in full.pixels.chunks(w * f) {
		sums.fill([0; 4]);
		for row in band.chunks_exact(w) {
			for (sum, block) in sums.iter_mut().zip(row.chunks(f)) {
				for px in block {
					let [r, g, b, a] = px.0.map(u64::from);
					sum[0] += r * a;
					sum[1] += g * a;
					sum[2] += b * a;
					sum[3] += a;
				}
			}
		}
		let rows = (band.len() / w) as u64;
		for (ox, sum) in sums.iter().enumerate() {
			let cols = (w - ox * f).min(f) as u64;
			let n = rows * cols;
			// Premultiplied: Σ c·a / 255 / n, rounded; alpha Σ a / n.
			let div = |s: u64, d: u64| ((s + d / 2) / d) as u8;
			pixels.push(PremulRgba8([
				div(sum[0], 255 * n),
				div(sum[1], 255 * n),
				div(sum[2], 255 * n),
				div(sum[3], n),
			]));
		}
	}
	Bitmap { width: ow as u32, height: oh as u32, pixels }
}

/// What the decode task reports, in order.
pub enum Decoded {
	/// The headers.
	Info(Box<Info>),
	/// The image is animated: the player takes over (nothing else follows).
	Animated,
	/// The embedded thumbnail, upright: shown until the cover arrives.
	Thumb(PremulBitmap),
	/// A reduced decode took `ms` on the worker; its levels follow.
	Preview {
		/// Decode time.
		ms: f64,
	},
	/// The exact pixels, and how long decoding took (ms).
	Full {
		/// Straight RGBA, upright.
		full:     Arc<Bitmap>,
		/// What shows under its transparent pixels.
		backdrop: Backdrop,
		/// Decode time.
		ms:       f64,
	},
	/// Mip level `n`, premultiplied, in tiles.
	Level {
		/// The level.
		n:     usize,
		/// Its tiles.
		tiles: Vec<Tile<PremulRgba8>>,
	},
	/// The pyramid is complete, `ms` after the task started.
	Done {
		/// Time since the task started.
		ms: f64,
	},
	/// It cannot be shown.
	Failed(Failure),
}

/// Where the decode task is.
enum Stage {
	/// Reading the headers.
	Info,
	/// The EXIF thumbnail.
	Thumb,
	/// The reduced decode.
	Preview,
	/// Decoding pixels.
	Decode,
	/// The cover, straight from the decoded pixels (the first thing shown).
	Cover,
	/// Building level 1 from the decoded pixels.
	First,
	/// Level `n` is built and not sent yet.
	Levels { n: usize, level: PremulBitmap },
	/// Nothing left.
	Over,
}

/// Decodes a still and builds its pyramid (see the module docs).
pub struct Decode {
	/// The file.
	bytes:   Arc<[u8]>,
	/// Its format (from sniffing, else the file's extension).
	format:  Format,
	/// Page index (0-based; > 0 for multi-page TIFFs).
	page:    u32,
	/// The upright size.
	size:    [u32; 2],
	/// Device px the fitted image may cover (the view when loading).
	target:  Size,
	/// Where it is.
	stage:   Stage,
	/// The decoded pixels.
	full:    Option<Arc<Bitmap>>,
	/// The cover's level (sent first, not again).
	cover:   usize,
	/// The level the preview filled, it and every coarser one sent: the
	/// full decode builds only finer ones.
	preview: Option<usize>,
	/// When it started.
	started: Instant,
}

impl Decode {
	/// A task decoding page 0 of `bytes` of `format`, shown fitted in `target`
	/// device px.
	pub fn new(bytes: Arc<[u8]>, format: Format, target: Size) -> Self {
		Self::for_page(bytes, format, target, 0)
	}

	/// A task decoding `page` (0-based) of `bytes` of `format`, shown fitted in
	/// `target` device px.
	pub fn for_page(bytes: Arc<[u8]>, format: Format, target: Size, page: u32) -> Self {
		Self {
			bytes,
			format,
			page,
			size: [0, 0],
			target,
			stage: Stage::Info,
			full: None,
			cover: 0,
			preview: None,
			started: Instant::now(),
		}
	}
}

/// Milliseconds since `at`.
fn since(at: Instant) -> f64 {
	at.elapsed().as_secs_f64() * 1000.0
}

/// A failure of kind `kind` saying `detail`.
fn failure(kind: FailureKind, detail: impl Into<String>) -> Failure {
	Failure { kind, detail: detail.into() }
}

/// Decodes the exact straight pixels of `page` (0-based) of `bytes`, upright:
/// the load's full decode and every re-decode.
fn decode_full(format: Format, bytes: &[u8], page: u32) -> Result<Bitmap, Failure> {
	let _span = tracing::debug_span!("image_full_decode", bytes = bytes.len(), page).entered();
	decode_page(format, bytes, page, LIMITS)
		.map_err(|err| failure(FailureKind::Unsupported, err.to_string()))
}

impl Task for Decode {
	type Out = Decoded;

	fn run(&mut self, budget: &Budget, out: &mut Vec<Decoded>) -> bool {
		loop {
			match std::mem::replace(&mut self.stage, Stage::Over) {
				Stage::Info => {
					let info = match info_page(self.format, &self.bytes, self.page) {
						Ok(info) => info,
						Err(err) => {
							out.push(Decoded::Failed(failure(FailureKind::Unsupported, err.to_string())));
							return true;
						},
					};
					let pixels = u64::from(info.width) * u64::from(info.height);
					if pixels > IMAGE_PIXELS {
						let detail = aiden_i18n::tr!(
							"media_image.megapixel_limit",
							width = info.width,
							height = info.height,
							limit = IMAGE_PIXELS / 1_000_000
						);
						out.push(Decoded::Failed(failure(
							FailureKind::TooLarge(self.bytes.len() as u64),
							detail,
						)));
						return true;
					}
					let animated = info.frames > 1;
					(self.format, self.size) = (info.format, [info.width, info.height]);
					self.cover = cover_level(&level_sizes(info.width, info.height));
					out.push(Decoded::Info(Box::new(info)));
					if animated {
						out.push(Decoded::Animated);
						return true;
					}
					self.stage = Stage::Thumb;
				},
				Stage::Thumb => {
					if let Some(thumb) = thumbnail(self.format, &self.bytes) {
						out.push(Decoded::Thumb(thumb.premultiply()));
					}
					self.stage = Stage::Preview;
					// On screen before the preview decodes.
					return false;
				},
				Stage::Preview => {
					let _span = tracing::debug_span!("image_preview_decode").entered();
					self.stage = Stage::Decode;
					let shift = preview_shift(self.size, self.target);
					let at = Instant::now();
					// A failed preview leaves the full decode to report why.
					let Ok(Some(reduced)) = decode_reduced(self.format, &self.bytes, LIMITS, shift)
					else {
						continue;
					};
					let n = reduced.shift as usize;
					let [w, h] = level_sizes(self.size[0], self.size[1])
						.get(n)
						.copied()
						.unwrap_or_default();
					if n > self.cover || [reduced.bitmap.width, reduced.bitmap.height] != [w, h] {
						continue;
					}
					out.push(Decoded::Preview { ms: since(at) });
					// The cover straight from it, then the level itself and
					// the chain below it.
					let cover = if n < self.cover {
						reduce(&reduced.bitmap, 1 << (self.cover - n))
					} else {
						reduced.bitmap.clone().premultiply()
					};
					out.push(Decoded::Level { n: self.cover, tiles: tile(cover, IMAGE_TILE) });
					self.preview = Some(n);
					self.stage = Stage::Levels { n, level: reduced.bitmap.premultiply() };
					return false;
				},
				Stage::Decode => {
					let (format, at) = (self.format, Instant::now());
					let full = match decode_full(format, &self.bytes, self.page) {
						Ok(full) => full,
						Err(err) => {
							out.push(Decoded::Failed(err));
							return true;
						},
					};
					let backdrop = if format == Format::Jpeg {
						Backdrop::None
					} else {
						Backdrop::of(&full, Rgba8::premultiply)
					};
					let full = Arc::new(full);
					let ms = since(at);
					out.push(Decoded::Full { full: Arc::clone(&full), backdrop, ms });
					self.full = Some(full);
					self.stage = match self.preview {
						// Everything from the preview's level down is sent.
						Some(1) => {
							out.push(Decoded::Done { ms: since(self.started) });
							return true;
						},
						Some(_) => Stage::First,
						None => Stage::Cover,
					};
				},
				Stage::Cover => {
					let Some(full) = &self.full else {
						return true;
					};
					let cover = cover_level(&level_sizes(full.width, full.height));
					// One integer pass over the pixels: the fitted picture is
					// on screen long before the halving chain gets there.
					out.push(Decoded::Level {
						n:     cover,
						tiles: tile(reduce(full, 1 << cover), IMAGE_TILE),
					});
					self.cover = cover;
					if full.width.max(full.height) <= MIN_SIDE {
						out.push(Decoded::Done { ms: since(self.started) });
						return true;
					}
					// The cover goes out with this slice; the chain starts in
					// the next.
					self.stage = Stage::First;
					return false;
				},
				Stage::First => {
					let Some(full) = &self.full else {
						return true;
					};
					self.stage = Stage::Levels { n: 1, level: halve_premul(full) };
				},
				Stage::Levels { n, level } => {
					// Past the full decode, the chain stops above the
					// preview's level (sent already).
					let last = self.full.is_some() && self.preview.is_some_and(|p| n + 1 >= p);
					// The next level first, so this one moves into its tiles
					// without a copy.
					let next =
						(!last && level.width.max(level.height) > MIN_SIDE).then(|| halve(&level));
					if n != self.cover {
						out.push(Decoded::Level { n, tiles: tile(level, IMAGE_TILE) });
					}
					let Some(next) = next else {
						if self.full.is_none() {
							// The preview's chain is out: now the pixels.
							self.stage = Stage::Decode;
							return false;
						}
						out.push(Decoded::Done { ms: since(self.started) });
						return true;
					};
					self.stage = Stage::Levels { n: n + 1, level: next };
				},
				Stage::Over => return true,
			}
			if budget.over() {
				return false;
			}
		}
	}
}

/// Crops and premultiplies full-resolution tiles on demand.
pub struct Crop {
	/// The straight pixels.
	full: Arc<Bitmap>,
	/// Tiles still to cut (column, row), the next last.
	want: Vec<(u32, u32)>,
}

impl Task for Crop {
	type Out = (u32, u32, PremulBitmap);

	fn run(&mut self, budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		while let Some((col, row)) = self.want.pop() {
			let rect = aiden_image::PixelRect::new(
				col * IMAGE_TILE,
				row * IMAGE_TILE,
				IMAGE_TILE,
				IMAGE_TILE,
			);
			out.push((col, row, self.full.crop(rect).premultiply()));
			if budget.over() {
				return self.want.is_empty();
			}
		}
		true
	}
}

/// A tile to copy: its cell, its level's tiles and its place in them.
type Want = (Cell3, Arc<[Tile<PremulRgba8>]>, usize);

/// Copies built levels' tiles for upload, off the UI thread.
struct Duplicate {
	/// Tiles still to copy, each with its level's tiles and its place in
	/// them, the next last.
	want: Vec<Want>,
}

impl Task for Duplicate {
	type Out = (Cell3, PremulBitmap);

	fn run(&mut self, budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		while let Some((cell, tiles, at)) = self.want.pop() {
			if let Some(tile) = tiles.get(at) {
				out.push((cell, tile.bitmap.clone()));
			}
			if budget.over() {
				return self.want.is_empty();
			}
		}
		true
	}
}

/// A re-decode's result: the exact pixels and the decode time (ms).
type Redecoded = Result<(Arc<Bitmap>, f64), Failure>;

/// Decodes a still's exact pixels again, once [`Pyramid`] released them.
struct Redecode {
	/// The file.
	file:   Arc<[u8]>,
	/// Its format.
	format: Format,
	/// Page index (0-based).
	page:   u32,
}

impl Task for Redecode {
	type Out = Redecoded;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		let at = Instant::now();
		out.push(
			decode_full(self.format, &self.file, self.page).map(|full| (Arc::new(full), since(at))),
		);
		true
	}
}

/// A still's exact straight pixels, held while the view is shown (see the
/// module docs): shared between the [`Pyramid`] and its release timer.
struct Exact {
	/// The pixels, while held.
	pixels: RefCell<Option<Arc<Bitmap>>>,
	/// The view's stage: whether it is in the render tree says whether the
	/// view is shown.
	stage:  NodeId,
	/// Since when (document ms) the timer has found the view hidden.
	hidden: Cell<Option<f64>>,
	/// A release check is scheduled.
	armed:  Cell<bool>,
}

impl Exact {
	/// The pixels, when held.
	fn get(&self) -> Option<Arc<Bitmap>> {
		self.pixels.borrow().clone()
	}
}

/// Whether `stage` is shown: attached and laid out with a box, not skipped
/// by `content-visibility` (a background tab's pane is `display: none`).
/// Reads the last layout, idle frames or not.
fn shown(doc: &Document, stage: NodeId) -> bool {
	doc.contains(stage) && doc.is_attached(stage) && doc.layout_ready(stage)
}

/// Holds `full` in `exact`, and schedules release checks unless it is small
/// enough to keep ([`EXACT_KEEP_BYTES`]).
fn hold(doc: &mut Document, exact: &Rc<Exact>, full: Arc<Bitmap>) {
	let large = size_of_val(full.pixels.as_slice()) > EXACT_KEEP_BYTES;
	let due = doc.now + EXACT_IDLE_MS;
	*exact.pixels.borrow_mut() = Some(full);
	exact.hidden.set(None);
	if large && !exact.armed.replace(true) {
		check_at(doc, Rc::downgrade(exact), exact.stage, due);
	}
}

/// At `due` (document ms), releases `exact`'s pixels when the view has been
/// hidden since a check [`EXACT_IDLE_MS`] ago, else checks again then. A
/// timer: it runs whether or not the view is ticked.
fn check_at(doc: &mut Document, exact: Weak<Exact>, stage: NodeId, due: f64) {
	doc.after_for(stage, due - doc.now, move |doc| {
		let Some(exact) = exact.upgrade() else {
			return;
		};
		let now = doc.now;
		let since = if shown(doc, exact.stage) {
			None
		} else {
			Some(exact.hidden.get().unwrap_or(now))
		};
		exact.hidden.set(since);
		match since {
			Some(since) if now - since >= EXACT_IDLE_MS => {
				exact.armed.set(false);
				exact.hidden.set(None);
				let full = exact.pixels.borrow_mut().take();
				if let Some(full) = full {
					tracing::debug!(
						bytes = size_of_val(full.pixels.as_slice()),
						"image exact pixels released"
					);
				}
			},
			Some(since) => check_at(doc, Rc::downgrade(&exact), stage, since + EXACT_IDLE_MS),
			None => check_at(doc, Rc::downgrade(&exact), stage, now + EXACT_IDLE_MS),
		}
	});
}

/// A tile on the GPU.
#[derive(Debug)]
struct Resident {
	/// Its texture.
	key:  ImageKey,
	/// Its size in bytes.
	size: usize,
	/// The last frame it was needed.
	used: u64,
}

/// A tile: level, column, row.
type Cell3 = (usize, u32, u32);

/// A texture waiting for its upload slot.
struct Upload {
	/// Which tile.
	cell:   Cell3,
	/// Its pixels.
	bitmap: PremulBitmap,
}

/// The view an update left nothing to bring in for: what decides which
/// tiles are needed, wanted on the GPU and drawn.
///
/// While it stands ([`Pyramid::rest`]) an update with the same view finds
/// the same textures and the same list to draw, so it does nothing. It
/// falls with everything else an update reads: a level, the exact pixels or
/// a placeholder arriving, a re-decode starting, the textures released
/// ([`Pyramid::park`], [`Pyramid::release`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rest {
	/// Device px per image px (picks the level).
	scale:  f32,
	/// The image-px rectangle in view (picks the tiles).
	vis:    Rect,
	/// The view's share of the GPU budget (other views come and go).
	budget: usize,
}

/// What a [`Pyramid::update`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Update {
	/// Work is still pending (uploads queued, tiles being cut or copied):
	/// frames are needed.
	pub pending: bool,
	/// The list to draw was written anew. Else nothing changed since the
	/// last update, and the list was left as it was passed in.
	pub drawn:   bool,
}

/// The view's side of a still: the exact pixels, the pyramid and what of it
/// is on the GPU (see the module docs).
pub struct Pyramid {
	/// The exact straight pixels while held, shared with their release
	/// timer.
	straight:     Rc<Exact>,
	/// The load decoded the exact pixels: level 0 can be cut (after a
	/// re-decode once they were released).
	decoded:      bool,
	/// The exact pixels arrived since [`Self::take_landed`] last looked.
	landed:       bool,
	/// The released exact pixels being decoded again.
	decoding:     Option<Handle<Redecoded>>,
	/// The file, for a re-decode.
	file:         Arc<[u8]>,
	/// Its format.
	format:       Format,
	/// Page index (0-based).
	page:         u32,
	/// What shows under its transparent pixels: the checkerboard until the
	/// exact pixels are measured (nothing for a JPEG).
	pub backdrop: Backdrop,
	/// The placeholder until the cover is up: waiting to upload, then on
	/// the GPU.
	thumb:        Option<PremulBitmap>,
	/// The placeholder's texture.
	thumb_key:    Option<ImageKey>,
	/// The needed level's tiles were all on the GPU last frame.
	sharp:        bool,
	/// Every level's size.
	sizes:        Vec<[u32; 2]>,
	/// Levels' premultiplied tiles as they arrive (level 0 only when
	/// small), shared with the worker copying them for upload.
	levels:       Vec<Option<Arc<[Tile<PremulRgba8>]>>>,
	/// Tiles on the GPU.
	resident:     HashMap<Cell3, Resident>,
	/// Bytes on the GPU.
	bytes:        usize,
	/// Frame counter for the LRU.
	clock:        u64,
	/// Pending uploads.
	queue:        VecDeque<Upload>,
	/// Full-resolution tiles being cut.
	crop:         Option<Handle<(u32, u32, PremulBitmap)>>,
	/// Tiles the running crop was asked for.
	asked:        HashSet<(u32, u32)>,
	/// Built levels' tiles being copied for upload.
	copy:         Option<Handle<(Cell3, PremulBitmap)>>,
	/// Tiles the running copy was asked for.
	copying:      HashSet<Cell3>,
	/// Scratch: the cells needed this frame.
	needed:       Vec<Cell3>,
	/// The view the last update settled for, while nothing it read
	/// changed since ([`Rest`]).
	rest:         Option<Rest>,
}

impl Pyramid {
	/// The pyramid of `page` (0-based) of the image `info` describes, filled as
	/// levels arrive; `file` is decoded again when its released exact pixels
	/// are needed, which leave once `stage` (the view's) has been hidden a
	/// while.
	pub fn new_page(info: &Info, file: Arc<[u8]>, stage: NodeId, page: u32) -> Self {
		let sizes = level_sizes(info.width, info.height);
		let levels = sizes.iter().map(|_| None).collect();
		Self {
			straight: Rc::new(Exact {
				pixels: RefCell::new(None),
				stage,
				hidden: Cell::new(None),
				armed: Cell::new(false),
			}),
			decoded: false,
			landed: false,
			decoding: None,
			file,
			format: info.format,
			page,
			backdrop: if info.format == Format::Jpeg {
				Backdrop::None
			} else {
				Backdrop::Checker
			},
			thumb: None,
			thumb_key: None,
			sharp: false,
			sizes,
			levels,
			resident: HashMap::default(),
			bytes: 0,
			clock: 0,
			queue: VecDeque::new(),
			crop: None,
			asked: HashSet::default(),
			copy: None,
			copying: HashSet::default(),
			needed: Vec::new(),
			rest: None,
		}
	}

	/// The exact pixels arrived (the load's decode).
	pub fn set_full(&mut self, doc: &mut Document, full: Arc<Bitmap>, backdrop: Backdrop) {
		hold(doc, &self.straight, full);
		self.decoded = true;
		self.landed = true;
		self.backdrop = backdrop;
		// Level 0 can be had now.
		self.rest = None;
	}

	/// The exact straight pixels (readout, copy): `None` before the load
	/// decodes them, or while a re-decode (started here once they were
	/// released; `wake` wakes the window as it lands) brings them back.
	pub fn exact(&mut self, wake: &Wake) -> Option<Arc<Bitmap>> {
		let full = self.straight.get();
		if full.is_none() {
			self.redecode(wake);
		}
		full
	}

	/// Whether the exact pixels are held.
	pub fn held(&self) -> bool {
		self.straight.pixels.borrow().is_some()
	}

	/// Whether the exact pixels arrived since the last call (a readout
	/// waiting on them can be answered).
	pub const fn take_landed(&mut self) -> bool {
		std::mem::replace(&mut self.landed, false)
	}

	/// Starts decoding the released exact pixels again: not before the load
	/// decoded them, nor while a re-decode runs.
	fn redecode(&mut self, wake: &Wake) {
		if !self.decoded || self.decoding.is_some() || self.held() {
			return;
		}
		tracing::debug!(
			bytes = self.file.len(),
			page = self.page,
			"image exact pixels decoding again"
		);
		let task =
			Redecode { file: Arc::clone(&self.file), format: self.format, page: self.page };
		self.decoding = Some(aiden_code::work::spawn(task, wake.clone()));
	}

	/// The placeholder arrived (ignored once the cover is up).
	pub fn set_thumb(&mut self, thumb: PremulBitmap) {
		if !self.visible() {
			self.thumb = Some(thumb);
		}
	}

	/// Whether the placeholder is on the GPU.
	pub const fn placeholder(&self) -> bool {
		self.thumb_key.is_some()
	}

	/// Whether the level the zoom needs is on the GPU wherever the view
	/// looks (as of the last update).
	pub const fn sharp(&self) -> bool {
		self.sharp
	}

	/// Level `n`'s tiles arrived.
	pub fn level(&mut self, n: usize, tiles: Vec<Tile<PremulRgba8>>) {
		if let Some(slot) = self.levels.get_mut(n) {
			*slot = Some(Arc::from(tiles));
			self.rest = None;
		}
	}

	/// Where level `n` keeps tile `(col, row)`, when it is built and holds
	/// it.
	fn kept(&self, (n, col, row): Cell3) -> Option<(&Arc<[Tile<PremulRgba8>]>, usize)> {
		let tiles = self.levels[n].as_ref()?;
		let at = (row * self.sizes[n][0].div_ceil(IMAGE_TILE) + col) as usize;
		(at < tiles.len()).then_some((tiles, at))
	}

	/// The cover level: the first that fits one tile.
	fn cover(&self) -> usize {
		cover_level(&self.sizes)
	}

	/// Bytes on the GPU.
	pub const fn gpu_bytes(&self) -> usize {
		self.bytes
	}

	/// Whether the cover is on the GPU (something shows).
	pub fn visible(&self) -> bool {
		let c = self.cover();
		self.resident.keys().any(|&(n, ..)| n >= c)
	}

	/// Image px per level-`n` px on each axis.
	fn factor(&self, n: usize) -> Vec2 {
		let (s, full) = (self.sizes[n], self.sizes[0]);
		Vec2::new(full[0] as f32 / s[0] as f32, full[1] as f32 / s[1] as f32)
	}

	/// Whether level `n`'s tiles can be had: built, or cut on demand from
	/// the exact pixels (level 0, decoded again if released).
	fn built(&self, n: usize) -> bool {
		if n == 0 {
			self.decoded
		} else {
			self.levels[n].is_some()
		}
	}

	/// The image-px rectangle of tile `(n, col, row)`.
	fn rect(&self, (n, col, row): Cell3) -> Rect {
		let s = self.sizes[n];
		let f = self.factor(n);
		let x = col * IMAGE_TILE;
		let y = row * IMAGE_TILE;
		let w = IMAGE_TILE.min(s[0] - x);
		let h = IMAGE_TILE.min(s[1] - y);
		Rect::from_origin_size(
			Vec2::new(x as f32, y as f32) * f,
			Size::new(w as f32, h as f32) * Size::from(f),
		)
	}

	/// The tiles of level `n` over image-px rectangle `vis`, with half a
	/// tile of margin.
	fn over(&self, n: usize, vis: Rect) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
		let f = self.factor(n);
		let m = IMAGE_TILE as f32 / 2.0;
		if vis.w <= 0.0 || vis.h <= 0.0 {
			return (0..0, 0..0);
		}
		let rect = Rect::from_corners(vis.origin() / f - m, vis.max() / f + m);
		camera::tiles_over(self.sizes[n], IMAGE_TILE, rect)
	}

	/// Brings the GPU up to date for `camera` at device scale `dpr`, and
	/// writes the textures to draw into `draws`.
	///
	/// An update that left nothing to bring in is not done again while the
	/// view and everything else it read stay as they were ([`Rest`]): the
	/// next ones compare the view and return, leaving `draws` alone
	/// ([`Update::drawn`]).
	pub fn update(
		&mut self,
		doc: &mut Document,
		camera: &Camera,
		dpr: f32,
		wake: &Wake,
		draws: &mut Vec<Draw>,
	) -> Update {
		// Ticked while shown: hidden for the release timer only from its
		// next check on. Only a check that found the view hidden left
		// anything to take back.
		if self.straight.hidden.get().is_some() && shown(doc, self.straight.stage) {
			self.straight.hidden.set(None);
		}
		let view = Rest { scale: camera.pose().k * dpr, vis: camera.visible(), budget: budget() };
		if self.rest == Some(view) && self.decoding.is_none() && self.thumb.is_none() {
			return Update { pending: false, drawn: false };
		}
		self.rest = None;
		// Counts the updates that looked at the tiles: the order they were
		// last needed in is all the eviction reads from it.
		self.clock += 1;
		// The exact pixels decoded again.
		let mut again = None;
		if self
			.decoding
			.as_ref()
			.is_some_and(|d| d.drain(|out| again = Some(out)))
		{
			self.decoding = None;
		}
		match again {
			Some(Ok((full, ms))) => {
				tracing::debug!(ms, "image exact pixels decoded again");
				hold(doc, &self.straight, full);
				self.landed = true;
			},
			Some(Err(err)) => {
				tracing::warn!(detail = %err.detail, "cannot decode an image's exact pixels again");
			},
			None => {},
		}
		// Tiles cut since the last frame.
		let mut cut = Vec::new();
		let done = self
			.crop
			.as_ref()
			.is_some_and(|crop| crop.drain(|t| cut.push(t)));
		for (col, row, bitmap) in cut {
			self.asked.remove(&(col, row));
			self.queue.push_back(Upload { cell: (0, col, row), bitmap });
		}
		if done {
			self.crop = None;
			self.asked.clear();
		}
		// Tiles copied since the last frame.
		let mut copied = Vec::new();
		let done = self
			.copy
			.as_ref()
			.is_some_and(|copy| copy.drain(|t| copied.push(t)));
		for (cell, bitmap) in copied {
			self.copying.remove(&cell);
			self.queue.push_back(Upload { cell, bitmap });
		}
		if done {
			self.copy = None;
			self.copying.clear();
		}
		let want = camera::level(view.scale, self.sizes.len());
		// Below the cover's scale (a glance-sized view) a smaller level is
		// the whole picture on its own.
		let cover = self.cover().max(want);
		// The needed level, or the finest built one above it meanwhile.
		let level = (want..cover).find(|&n| self.built(n)).unwrap_or(cover);
		let vis = view.vis;
		// What this frame needs, nearest the center first.
		self.needed.clear();
		self.needed.push((cover, 0, 0));
		let center = {
			let c = camera.to_image(camera.center());
			let f = self.factor(level);
			[c[0] / f[0] / IMAGE_TILE as f32, c[1] / f[1] / IMAGE_TILE as f32]
		};
		if level != cover {
			let (cols, rows) = self.over(level, vis);
			let start = self.needed.len();
			for row in rows {
				for col in cols.clone() {
					self.needed.push((level, col, row));
				}
			}
			let dist = |&(_, c, r): &Cell3| {
				Vec2::new(c as f32 + 0.5, r as f32 + 0.5).distance(Vec2::from(center))
			};
			self.needed[start..].sort_by(|a, b| dist(a).total_cmp(&dist(b)));
		}
		// Request what is missing.
		let mut missing_full = Vec::new();
		let mut missing_copy = false;
		for i in 0..self.needed.len() {
			let cell = self.needed[i];
			if let Some(res) = self.resident.get_mut(&cell) {
				res.used = self.clock;
				continue;
			}
			if self.queue.iter().any(|u| u.cell == cell) {
				continue;
			}
			let (n, col, row) = cell;
			if self.levels[n].is_some() {
				if !self.copying.contains(&cell) && self.kept(cell).is_some() {
					self.copying.insert(cell);
					missing_copy = true;
				}
			} else if n == 0 && !self.asked.contains(&(col, row)) {
				missing_full.push((col, row));
			}
		}
		if missing_copy {
			// One copier at a time, asked for every copy still needed: the
			// cover first, then nearest the center (it pops from the end).
			self.copying.retain(|cell| self.needed.contains(cell));
			let want = self
				.needed
				.iter()
				.rev()
				.filter(|&cell| self.copying.contains(cell))
				.filter_map(|&cell| {
					let (tiles, at) = self.kept(cell)?;
					Some((cell, Arc::clone(tiles), at))
				})
				.collect();
			self.copy = Some(aiden_code::work::spawn(Duplicate { want }, wake.clone()));
		}
		if !missing_full.is_empty() {
			if let Some(full) = self.straight.get() {
				// One cutter at a time, asked for everything missing
				// (nearest last: it pops from the end).
				self.asked.extend(missing_full.iter().copied());
				let mut want: Vec<(u32, u32)> = self.asked.iter().copied().collect();
				let dist = |&(c, r): &(u32, u32)| {
					Vec2::new(c as f32 + 0.5, r as f32 + 0.5).distance(Vec2::from(center))
				};
				want.sort_by(|a, b| dist(b).total_cmp(&dist(a)));
				self.crop = Some(aiden_code::work::spawn(Crop { full, want }, wake.clone()));
			} else {
				// Released: cut once they are decoded again.
				self.redecode(wake);
			}
		}
		// The placeholder until the cover is up, then gone.
		let covered = self.resident.contains_key(&(cover, 0, 0));
		if covered {
			self.thumb = None;
			if let Some(key) = self.thumb_key.take() {
				doc.release_image_for(self.straight.stage, key);
			}
		} else if let Some(thumb) = self.thumb.take() {
			self.thumb_key = Some(doc.add_image_for(self.straight.stage, ImageData {
				width:  thumb.width,
				height: thumb.height,
				format: ImageFormat::Rgba8Premul,
				bytes:  bytemuck::allocation::cast_vec(thumb.pixels),
			}));
		}
		// Uploads, cover first, then in need order.
		self.queue.retain(|u| self.needed.contains(&u.cell));
		let rank = |needed: &[Cell3], cell: Cell3| {
			needed.iter().position(|&c| c == cell).unwrap_or(usize::MAX)
		};
		let mut sent = 0;
		while sent < IMAGE_UPLOAD_BYTES {
			let Some(next) =
				(0..self.queue.len()).min_by_key(|&i| rank(&self.needed, self.queue[i].cell))
			else {
				break;
			};
			let Some(up) = self.queue.remove(next) else {
				break;
			};
			let size = up.bitmap.pixels.len() * 4;
			let key = doc.add_image_for(self.straight.stage, ImageData {
				width:  up.bitmap.width,
				height: up.bitmap.height,
				format: ImageFormat::Rgba8Premul,
				bytes:  bytemuck::allocation::cast_vec(up.bitmap.pixels),
			});
			if let Some(old) = self
				.resident
				.insert(up.cell, Resident { key, size, used: self.clock })
			{
				doc.release_image_for(self.straight.stage, old.key);
				self.bytes -= old.size;
			}
			self.bytes += size;
			sent += size;
		}
		self.evict(doc, level, cover);
		self.sharp = level == want && self.needed.iter().all(|c| self.resident.contains_key(c));
		// Coarse to fine: the placeholder or the cover, then whatever of
		// the levels down to the needed one is resident.
		draws.clear();
		if let Some(key) = self.thumb_key {
			let [w, h] = self.sizes[0];
			draws.push(Draw { rect: Rect::new(0.0, 0.0, w as f32, h as f32), key });
		}
		for n in (level..=cover).rev() {
			let (cols, rows) = if n == cover {
				(0..1, 0..1)
			} else {
				self.over(n, vis)
			};
			for row in rows {
				for col in cols.clone() {
					if let Some(res) = self.resident.get(&(n, col, row)) {
						draws.push(Draw { rect: self.rect((n, col, row)), key: res.key });
					}
				}
			}
		}
		let pending = !self.queue.is_empty() || self.crop.is_some() || self.copy.is_some();
		// Nothing left to bring in: the same view finds all this again.
		if !pending && self.decoding.is_none() {
			self.rest = Some(view);
		}
		Update { pending, drawn: true }
	}

	/// Releases tiles: other levels once the needed one is complete, then
	/// the least recently needed beyond the budget.
	fn evict(&mut self, doc: &mut Document, level: usize, cover: usize) {
		let complete = self.needed.iter().all(|c| self.resident.contains_key(c));
		let budget = budget();
		if !complete && self.bytes <= budget {
			return;
		}
		let clock = self.clock;
		let needed = &self.needed;
		let mut gone = Vec::new();
		if complete {
			gone.extend(
				self
					.resident
					.keys()
					.filter(|&&(n, ..)| n != level && n != cover)
					.copied(),
			);
		}
		if self.bytes > budget {
			let mut old: Vec<(u64, Cell3, usize)> = self
				.resident
				.iter()
				.filter(|(cell, res)| {
					res.used != clock && !needed.contains(cell) && !gone.contains(cell)
				})
				.map(|(&cell, res)| (res.used, cell, res.size))
				.collect();
			old.sort_unstable_by_key(|&(used, ..)| used);
			let mut bytes = self.bytes - gone.iter().map(|c| self.resident[c].size).sum::<usize>();
			for (_, cell, size) in old {
				if bytes <= budget {
					break;
				}
				bytes -= size;
				gone.push(cell);
			}
		}
		for cell in gone {
			if let Some(res) = self.resident.remove(&cell) {
				doc.release_image_for(self.straight.stage, res.key);
				self.bytes -= res.size;
			}
		}
	}

	/// Releases everything but the cover (the view is hidden).
	pub fn park(&mut self, doc: &mut Document) {
		let cover = self.cover();
		self.rest = None;
		self.crop = None;
		self.asked.clear();
		self.copy = None;
		self.copying.clear();
		self.queue.clear();
		for (_, res) in self.resident.extract_if(|&(n, ..), _| n != cover) {
			doc.release_image_for(self.straight.stage, res.key);
			self.bytes -= res.size;
		}
	}

	/// Releases every texture.
	pub fn release(&mut self, doc: &mut Document) {
		for (_, res) in self.resident.drain() {
			doc.release_image_for(self.straight.stage, res.key);
		}
		if let Some(key) = self.thumb_key.take() {
			doc.release_image_for(self.straight.stage, key);
		}
		self.bytes = 0;
		self.rest = None;
		self.queue.clear();
		self.crop = None;
		self.asked.clear();
		self.copy = None;
		self.copying.clear();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_cover_equals_the_halving_chain_it_skips() {
		use aiden_color::Rgba8;
		// Odd sides too: the edge blocks average what they cover.
		for (w, h) in [(24u32, 16u32), (13, 9)] {
			let full = Bitmap {
				width:  w,
				height: h,
				pixels: (0..w * h)
					.map(|i| {
						Rgba8::new(
							(i * 37 % 256) as u8,
							(i * 11 % 256) as u8,
							(i * 5 % 256) as u8,
							(i * 23 % 256) as u8,
						)
					})
					.collect(),
			};
			let fast = reduce(&full, 4);
			assert_eq!((fast.width, fast.height), (w.div_ceil(4), h.div_ceil(4)));
			if w % 4 == 0 && h % 4 == 0 {
				let chain = halve(&halve_premul(&full));
				for (a, b) in fast.pixels.iter().zip(&chain.pixels) {
					for c in 0..4 {
						assert!(a.0[c].abs_diff(b.0[c]) <= 2, "{a:?} vs {b:?}");
					}
				}
			}
			// Never a color above its alpha.
			assert!(
				fast
					.pixels
					.iter()
					.all(|p| p.0[..3].iter().all(|&c| c <= p.0[3]))
			);
		}
	}

	#[test]
	fn previews_decode_at_the_fitted_level_within_the_slack() {
		// 6000 px fitted in 1560 device px: ¼ (1500 px) is within 15%.
		assert_eq!(preview_shift([6000, 4000], Size::new(1560.0, 1100.0)), 2);
		assert_eq!(preview_shift([6000, 4000], Size::new(1800.0, 1300.0)), 1);
		assert_eq!(preview_shift([6000, 4000], Size::new(3200.0, 2200.0)), 1);
		// Never past ⅛ nor the cover; never above the image.
		assert_eq!(preview_shift([6000, 4000], Size::new(100.0, 100.0)), 3);
		assert_eq!(preview_shift([1500, 1000], Size::new(100.0, 100.0)), 1);
		assert_eq!(preview_shift([6000, 4000], Size::new(8000.0, 8000.0)), 0);
		assert_eq!(preview_shift([6000, 4000], Size::ZERO), 3);
	}

	#[test]
	fn levels_halve_down_to_the_minimum_side() {
		assert_eq!(level_sizes(6000, 4000).last(), Some(&[47, 32]));
		assert_eq!(level_sizes(6000, 4000)[1], [3000, 2000]);
		assert_eq!(level_sizes(5, 3), [[5, 3]]);
		assert_eq!(level_sizes(129, 1), [[129, 1], [65, 1], [33, 1]]);
	}
}
