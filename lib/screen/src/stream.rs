//! Turning captured pixels into frames of tiles ([`Stream`]): what changed
//! ([`Grid`]), scaled to fit, compared with what the viewer has, encoded.

use aiden_color::{Rgb8, Rgba8};
use aiden_thread::{Qos, pool};

use crate::{
	Rect,
	proto::{Codec, Quality, Tile, TileData},
	scale::Scaler,
};

/// Side of a tile, and of a damage cell, in px.
pub const TILE: u32 = 64;

/// Changed tiles past which a frame encodes on several threads.
const PARALLEL_TILES: usize = 16;

/// Frame pixels past which a rescale runs on several threads.
const PARALLEL_PIXELS: u64 = 1 << 17;

/// Which [`TILE`]-sized cells of a `width × height` image are marked.
#[derive(Clone, Debug, Default)]
pub struct Grid {
	/// Image width.
	width:  u32,
	/// Image height.
	height: u32,
	/// Cells per row.
	cols:   u32,
	/// Cells, row by row.
	cells:  Vec<bool>,
	/// Whether any cell is marked.
	any:    bool,
}

impl Grid {
	/// Sizes it for a `width × height` image, nothing marked.
	pub fn reset(&mut self, width: u32, height: u32) {
		self.width = width;
		self.height = height;
		self.cols = width.div_ceil(TILE);
		self.cells.clear();
		self
			.cells
			.resize(self.cols as usize * height.div_ceil(TILE) as usize, false);
		self.any = false;
	}

	/// Whether it is sized for `width × height`.
	pub const fn fits(&self, width: u32, height: u32) -> bool {
		self.width == width && self.height == height
	}

	/// Whether any cell is marked.
	pub const fn any(&self) -> bool {
		self.any
	}

	/// Unmarks every cell.
	pub fn clear(&mut self) {
		if self.any {
			self.cells.fill(false);
			self.any = false;
		}
	}

	/// Marks every cell `r` touches (clipped to the image).
	pub fn mark(&mut self, r: Rect) {
		let x1 = r.x.saturating_add(r.width).min(self.width);
		let y1 = r.y.saturating_add(r.height).min(self.height);
		if r.x >= x1 || r.y >= y1 {
			return;
		}
		for row in r.y / TILE..y1.div_ceil(TILE) {
			let at = (row * self.cols) as usize;
			self.cells[at + (r.x / TILE) as usize..at + x1.div_ceil(TILE) as usize].fill(true);
		}
		self.any = true;
	}

	/// Marks every cell.
	pub fn mark_all(&mut self) {
		self.cells.fill(true);
		self.any = !self.cells.is_empty();
	}

	/// Marks every cell `other` (sized alike) marks.
	pub fn union(&mut self, other: &Self) {
		debug_assert!(self.fits(other.width, other.height));
		if other.any {
			for (cell, &marked) in self.cells.iter_mut().zip(&other.cells) {
				*cell |= marked;
			}
			self.any = true;
		}
	}

	/// Calls `f` with each horizontal run of marked cells, clipped to the
	/// image, row by row.
	pub fn runs(&self, mut f: impl FnMut(Rect)) {
		if !self.any {
			return;
		}
		for (row, cells) in self.cells.chunks_exact(self.cols as usize).enumerate() {
			let y = row as u32 * TILE;
			let height = TILE.min(self.height - y);
			let mut col = 0;
			while col < cells.len() {
				if !cells[col] {
					col += 1;
					continue;
				}
				let start = col;
				while col < cells.len() && cells[col] {
					col += 1;
				}
				let x = start as u32 * TILE;
				let width = (col as u32 * TILE).min(self.width) - x;
				f(Rect { x, y, width, height });
			}
		}
	}

	/// Calls `f` with each marked cell, clipped to the image.
	fn cells(&self, mut f: impl FnMut(Rect)) {
		if !self.any {
			return;
		}
		for (i, _) in self.cells.iter().enumerate().filter(|(_, marked)| **marked) {
			let (x, y) = ((i as u32 % self.cols) * TILE, (i as u32 / self.cols) * TILE);
			f(Rect { x, y, width: TILE.min(self.width - x), height: TILE.min(self.height - y) });
		}
	}
}

/// One session's frames: the newest captured frame, the frame scaled to fit,
/// a copy of what the viewer has, and the scratch encoding reuses. Steady
/// state allocates only the encoded tiles.
pub struct Stream {
	/// The newest captured frame (display px, BGRX, `width × 4` bytes a row),
	/// exchanged with the capture's buffer ([`crate::server`]); never written
	/// here.
	pub src:    Vec<u8>,
	/// What changed in `src` since the last frame went out (display px).
	pub damage: Grid,
	/// Display width.
	width:      u32,
	/// Display height.
	height:     u32,
	/// Whether `src` holds a frame of this display.
	have:       bool,
	/// Frame size.
	out:        [u32; 2],
	/// The filter while the frame is smaller than the display.
	scaler:     Option<Scaler>,
	/// The frame scaled to `out` (BGRX), while scaling.
	scaled:     Vec<u8>,
	/// What the viewer has (frame px, BGRX).
	sent:       Vec<u8>,
	/// The next frame covers all of it.
	full:       bool,
	/// Frame tiles to compare.
	tiles:      Grid,
	/// Rects to rescale, then tiles that differ from `sent`.
	rects:      Vec<Rect>,
	/// Per-job scratch.
	workers:    Vec<Worker>,
	/// Jobs a big frame splits into, one a core (at most 8).
	threads:    usize,
}

/// One encoding job's scratch.
#[derive(Default)]
struct Worker {
	/// A tile's BGRX pixels, packed.
	raw:  Vec<u8>,
	/// LZ4 output.
	lz4:  Vec<u8>,
	/// A tile's pixels for JPEG.
	rgba: Vec<Rgba8>,
	/// The scaler's column sums.
	acc:  Vec<u32>,
}

impl Stream {
	/// A stream with nothing to share yet.
	pub fn new() -> Self {
		let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
		Self {
			src: Vec::new(),
			damage: Grid::default(),
			width: 0,
			height: 0,
			have: false,
			out: [0; 2],
			scaler: None,
			scaled: Vec::new(),
			sent: Vec::new(),
			full: false,
			tiles: Grid::default(),
			rects: Vec::new(),
			workers: (0..threads).map(|_| Worker::default()).collect(),
			threads,
		}
	}

	/// Starts frames of a `width × height` display fitted within `fit`: the
	/// next frame covers all of it. Returns the frame size.
	pub fn start(&mut self, width: u32, height: u32, fit: Option<[u32; 2]>) -> [u32; 2] {
		if !self.fits(width, height) {
			self.have = false;
		}
		self.width = width;
		self.height = height;
		self.out = fitted(width, height, fit);
		let [w, h] = self.out;
		let area = w as usize * h as usize * 4;
		if self.out == [width, height] {
			self.scaler = None;
			self.scaled = Vec::new();
		} else {
			if !self
				.scaler
				.as_ref()
				.is_some_and(|s| s.fits([width, height], self.out))
			{
				self.scaler = Some(Scaler::new([width, height], self.out));
			}
			self.scaled.resize(area, 0);
		}
		self.sent.resize(area, 0);
		self.tiles.reset(w, h);
		self.full = true;
		self.out
	}

	/// Forgets the captured frame (another source shares now).
	pub const fn forget(&mut self) {
		self.have = false;
	}

	/// The next frame covers all of it again (it encodes another way now).
	pub const fn refresh(&mut self) {
		self.full = true;
	}

	/// Whether frames are of a `width × height` display.
	pub const fn fits(&self, width: u32, height: u32) -> bool {
		self.width == width && self.height == height
	}

	/// `src` now holds a captured frame of the display.
	pub const fn took(&mut self) {
		self.have = true;
	}

	/// Whether a frame is due: something changed, or everything must go
	/// after a start.
	pub const fn ready(&self) -> bool {
		self.have && (self.full || self.damage.any())
	}

	/// The tiles that changed since the last frame (all after a start),
	/// encoded as `quality` says. Empty when nothing visible changed.
	pub fn frame(&mut self, quality: Quality) -> Vec<Tile> {
		let [w, h] = self.out;
		if !self.ready() || w == 0 || h == 0 {
			return Vec::new();
		}
		let full = std::mem::take(&mut self.full);
		if full || !self.damage.fits(self.width, self.height) {
			self.damage.reset(self.width, self.height);
			self.damage.mark_all();
		}
		self.tiles.clear();
		self.rescale();
		let stride = w as usize * 4;
		let frame = if self.scaler.is_some() {
			&self.scaled
		} else {
			&self.src
		};

		// Tiles that differ from what the viewer has (all of them after a
		// start: `sent` is stale then).
		self.rects.clear();
		let (sent, rects) = (&mut self.sent, &mut self.rects);
		self.tiles.cells(|r| {
			let mut differs = full;
			for row in r.y..r.y + r.height {
				let at = row as usize * stride + r.x as usize * 4;
				let span = at..at + r.width as usize * 4;
				if differs || frame[span.clone()] != sent[span.clone()] {
					differs = true;
					sent[span.clone()].copy_from_slice(&frame[span]);
				}
			}
			if differs {
				rects.push(r);
			}
		});
		self.damage.clear();
		let jpeg = (quality.codec == Codec::Jpeg).then_some(quality.jpeg);
		encode(frame, stride, &self.rects, jpeg, &mut self.workers[..self.threads])
	}

	/// Marks the frame tiles that the damage touches and, while scaling,
	/// recomputes the frame pixels it touches.
	fn rescale(&mut self) {
		let Some(scaler) = &self.scaler else {
			// Unscaled, damage cells are frame tiles.
			let tiles = &mut self.tiles;
			self.damage.runs(|r| tiles.mark(r));
			return;
		};
		self.rects.clear();
		let rects = &mut self.rects;
		self.damage.runs(|r| rects.push(scaler.expand(r)));
		let dst_stride = self.out[0] as usize * 4;
		let src = &self.src;
		for &r in &self.rects {
			self.tiles.mark(r);
			let pixels = u64::from(r.width) * u64::from(r.height);
			let bands = if pixels >= PARALLEL_PIXELS {
				self.threads
			} else {
				1
			};
			let band_rows = r.height.div_ceil(bands as u32).max(1);
			let rows =
				&mut self.scaled[r.y as usize * dst_stride..(r.y + r.height) as usize * dst_stride];
			parallel(
				rows
					.chunks_mut(band_rows as usize * dst_stride)
					.zip(&mut self.workers)
					.enumerate()
					.map(|(band, (out, worker))| {
						let y = r.y + band as u32 * band_rows;
						let height = band_rows.min(r.y + r.height - y);
						let band = Rect { y, height, ..r };
						move || scaler.scale(src, out, band, &mut worker.acc)
					}),
			);
		}
	}
}

/// The frame size of a `width × height` display fitted within `fit`: aspect
/// kept, scaled down and never up, at least 1 px a side.
pub fn fitted(width: u32, height: u32, fit: Option<[u32; 2]>) -> [u32; 2] {
	let Some([fw, fh]) = fit else {
		return [width, height];
	};
	let (fw, fh) = (fw.max(1), fh.max(1));
	if width <= fw && height <= fh {
		return [width, height];
	}
	let (w, h) = (u64::from(width), u64::from(height));
	let (fw, fh) = (u64::from(fw), u64::from(fh));
	// Whichever side runs out of room first sets the scale.
	if fw * h <= fh * w {
		[fw as u32, ((h * fw + w / 2) / w).clamp(1, fh) as u32]
	} else {
		[((w * fh + h / 2) / h).clamp(1, fw) as u32, fh as u32]
	}
}

/// Runs `jobs` and returns when all are done: a lone job on this thread,
/// several on the user pool.
fn parallel<F: FnOnce() + Send>(jobs: impl Iterator<Item = F>) {
	let mut jobs: Vec<F> = jobs.collect();
	if jobs.len() <= 1 {
		if let Some(job) = jobs.pop() {
			job();
		}
		return;
	}
	pool(Qos::User).scope(|scope| {
		for job in jobs {
			scope.spawn(move |_| job());
		}
	});
}

/// Encodes the tiles at `rects` of `frame` (BGRX rows `stride` apart), JPEG
/// at quality `jpeg` allowed when set, on several threads when there are
/// many, in order.
fn encode(
	frame: &[u8],
	stride: usize,
	rects: &[Rect],
	jpeg: Option<u8>,
	workers: &mut [Worker],
) -> Vec<Tile> {
	if rects.is_empty() {
		return Vec::new();
	}
	let threads = if rects.len() >= PARALLEL_TILES {
		workers.len()
	} else {
		1
	};
	let chunk = rects.len().div_ceil(threads);
	let mut parts: Vec<Vec<Tile>> = rects.chunks(chunk).map(|_| Vec::new()).collect();
	parallel(
		rects
			.chunks(chunk)
			.zip(&mut parts)
			.zip(workers.iter_mut())
			.map(|((rects, part), worker)| {
				move || {
					part.reserve_exact(rects.len());
					part.extend(rects.iter().map(|&rect| Tile {
						rect,
						data: encode_tile(frame, stride, rect, jpeg, worker),
					}));
				}
			}),
	);
	let mut parts = parts.into_iter();
	let mut tiles = parts.next().unwrap_or_default();
	for part in parts {
		tiles.extend(part);
	}
	tiles
}

/// One tile: [`TileData::Solid`] when every pixel is one color, else LZ4, or
/// JPEG at quality `jpeg` when that is set and LZ4 saves less than half.
fn encode_tile(
	frame: &[u8],
	stride: usize,
	r: Rect,
	jpeg: Option<u8>,
	worker: &mut Worker,
) -> TileData {
	let (w, h) = (r.width as usize, r.height as usize);
	let raw = &mut worker.raw;
	raw.clear();
	for row in 0..h {
		let at = (r.y as usize + row) * stride + r.x as usize * 4;
		raw.extend_from_slice(&frame[at..at + w * 4]);
	}
	// The X byte is whatever the capture left there: one value compresses
	// best.
	let pixels = raw.as_chunks_mut::<4>().0;
	let [b, g, red, _] = pixels[0];
	let mut solid = true;
	for px in pixels.iter_mut() {
		px[3] = 0xff;
		solid &= px[..3] == [b, g, red];
	}
	if solid {
		return TileData::Solid(Rgb8([red, g, b]));
	}
	let lz4 = &mut worker.lz4;
	lz4.resize(lz4_flex::block::get_maximum_output_size(raw.len()), 0);
	let packed = if let Ok(n) = lz4_flex::block::compress_into(raw, lz4) {
		&lz4[..n]
	} else {
		// Unreachable with the buffer at its maximum size; keep the tile
		// anyway.
		*lz4 = lz4_flex::block::compress(raw);
		&lz4[..]
	};
	if let Some(quality) = jpeg
		&& packed.len() > raw.len() / 2
	{
		worker.rgba.clear();
		worker.rgba.extend(
			raw.as_chunks::<4>()
				.0
				.iter()
				.map(|&[b, g, red, _]| Rgba8([red, g, b, 0xff])),
		);
		let mut out = Vec::with_capacity(packed.len() / 2);
		if aiden_image::encode_jpeg(r.width, r.height, &worker.rgba, quality, &mut out).is_ok()
			&& out.len() < packed.len()
		{
			return TileData::Jpeg(out);
		}
	}
	TileData::Lz4(packed.to_vec())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fitting_keeps_the_aspect_and_never_grows() {
		assert_eq!(fitted(1280, 800, None), [1280, 800]);
		assert_eq!(fitted(1280, 800, Some([4000, 4000])), [1280, 800]);
		assert_eq!(fitted(1280, 800, Some([640, 640])), [640, 400]);
		assert_eq!(fitted(1280, 800, Some([1000, 400])), [640, 400]);
		assert_eq!(fitted(3840, 2160, Some([1000, 1000])), [1000, 563]);
		assert_eq!(fitted(100, 1, Some([10, 10])), [10, 1]);
		assert_eq!(fitted(1, 100, Some([10, 10])), [1, 10]);
		assert_eq!(fitted(1280, 800, Some([0, 0])), [1, 1]);
		assert_eq!(fitted(1280, 800, Some([1280, 799])), [1278, 799]);
	}

	#[test]
	fn grid_runs_cover_marked_cells() {
		let mut grid = Grid::default();
		grid.reset(200, 100);
		assert!(!grid.any());
		grid.mark(Rect { x: 10, y: 70, width: 60, height: 1 });
		grid.mark(Rect { x: 190, y: 0, width: 50, height: 50 });
		grid.mark(Rect { x: 300, y: 0, width: 5, height: 5 });
		let mut runs = vec![];
		grid.runs(|r| runs.push(r));
		assert_eq!(runs, [Rect { x: 128, y: 0, width: 72, height: 64 }, Rect {
			x:      0,
			y:      64,
			width:  128,
			height: 36,
		}]);
		grid.clear();
		grid.runs(|_| panic!("cleared"));
	}
}
