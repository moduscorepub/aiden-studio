//! Animations: GIF, APNG and animated WebP played at their delays.
//!
//! A worker ([`Ahead`]) owns the `aiden-image` frame decoder and decodes
//! frames ahead into a ring of at most [`IMAGE_RING`] (the shown frame,
//! up to [`BEHIND`] before it for ← steps, the rest ahead): each arrives
//! with its exact straight pixels (readout, copy) and its texture already
//! premultiplied — and box-filtered down to the mip level the zoom needs —
//! so showing a frame on the UI thread is one texture swap. When the ring is
//! full the task ends and hands the decoder back; the next one resumes it.
//! A finished loop restarts the decoder (headers only). Stepping back past
//! the ring decodes again from the first frame up to the wanted one.
//!
//! Frames are numbered by a sequence that keeps counting across loops, so
//! "next" and "previous" are plain neighbors in the ring; the frame's place
//! in its loop (the counter `12 / 48`) is its `index`.

use std::{collections::VecDeque, sync::Arc};

use aiden_code::{
	limits::IMAGE_RING,
	work::{self, Budget, Handle, Task},
};
use aiden_color::{PremulRgba8, Rgba8};
use aiden_image::{
	Bitmap, Format, Frame, Frames, PremulBitmap, Tile, decode_frames, halve, halve_premul, tile,
};
use aiden_math::Rect;
use aiden_media::Backdrop;
use aiden_thread::Wake;
use aiden_ui::{
	Document, NodeId,
	gfx::{ImageData, ImageFormat},
};

use super::{paint::Draw, pyramid::LIMITS};

/// Frames kept before the shown one (for ← steps without re-decoding).
pub const BEHIND: usize = 2;
/// The side textures of a frame are cut to (animations are rarely larger).
const FRAME_TILE: u32 = 4096;
/// A frame shown this late resynchronizes the clock instead of racing to
/// catch up (ms).
const LATE_MS: f64 = 250.0;

/// A frame's texture: premultiplied tiles at mip `level`.
pub struct Prepared {
	/// Its tiles.
	tiles: Vec<Tile<PremulRgba8>>,
	/// The mip level they are at.
	level: usize,
	/// The level's size.
	size:  [u32; 2],
}

/// `bitmap` premultiplied at mip `level`, in tiles.
fn prepare(bitmap: &Bitmap, level: usize) -> Prepared {
	let mut out: PremulBitmap = if level == 0 {
		bitmap.clone().premultiply()
	} else {
		halve_premul(bitmap)
	};
	for _ in 1..level {
		out = halve(&out);
	}
	let size = [out.width, out.height];
	Prepared { tiles: tile(out, FRAME_TILE), level, size }
}

/// One decoded frame in the ring.
pub struct Slot {
	/// Decode order across loops.
	seq:      u64,
	/// Its place in the loop, from 0.
	index:    u32,
	/// How long it shows (ms).
	delay:    u32,
	/// The exact pixels (shared with a re-preparation).
	frame:    Arc<Bitmap>,
	/// Its texture data, until shown.
	prepared: Option<Prepared>,
}

/// What the decode-ahead task reports.
pub enum Ahead {
	/// A frame.
	Frame(Slot),
	/// What the first frame decoded reads on, ahead of that frame.
	Backdrop(Backdrop),
	/// The ring is full: the decoder, ready for the next frame.
	Idle {
		/// The decoder (`None` when the loop just ended).
		frames: Option<Frames<Arc<[u8]>>>,
		/// The next frame's index.
		index:  u32,
	},
	/// Decoding failed.
	Failed(String),
}

/// Decodes `want` frames ahead (see the module docs).
struct AheadTask {
	/// The file.
	bytes:   Arc<[u8]>,
	/// Its format.
	format:  Format,
	/// The decoder mid-loop, if any.
	frames:  Option<Frames<Arc<[u8]>>>,
	/// The next frame's index in its loop.
	index:   u32,
	/// The next frame's sequence number.
	seq:     u64,
	/// Frames still to deliver.
	want:    usize,
	/// Discard frames before this index (a step back past the ring).
	skip:    Option<u32>,
	/// The mip level textures are prepared at.
	level:   usize,
	/// Measures the next frame's backdrop.
	measure: bool,
	/// A pixel buffer to decode into.
	buf:     Frame,
}

impl Task for AheadTask {
	type Out = Ahead;

	fn run(&mut self, budget: &Budget, out: &mut Vec<Ahead>) -> bool {
		let _span = tracing::trace_span!("anim_decode_ahead", want = self.want).entered();
		while self.want > 0 {
			let frames = match &mut self.frames {
				Some(frames) => frames,
				None => match decode_frames(self.format, Arc::clone(&self.bytes), LIMITS) {
					Ok(frames) => {
						self.index = 0;
						self.frames.insert(frames)
					},
					Err(err) => {
						out.push(Ahead::Failed(err.to_string()));
						return true;
					},
				},
			};
			match frames.next_into(&mut self.buf) {
				Some(Ok(())) => {
					let index = self.index;
					self.index += 1;
					if self.skip.is_some_and(|skip| index < skip) {
						continue;
					}
					self.skip = None;
					let frame = std::mem::take(&mut self.buf);
					if std::mem::take(&mut self.measure) {
						out.push(Ahead::Backdrop(Backdrop::of(&frame.bitmap, Rgba8::premultiply)));
					}
					let prepared = prepare(&frame.bitmap, self.level);
					out.push(Ahead::Frame(Slot {
						seq: self.seq,
						index,
						delay: frame.delay_ms,
						frame: Arc::new(frame.bitmap),
						prepared: Some(prepared),
					}));
					self.seq += 1;
					self.want -= 1;
				},
				Some(Err(err)) => {
					out.push(Ahead::Failed(err.to_string()));
					return true;
				},
				None if self.index == 0 => {
					out.push(Ahead::Failed(aiden_i18n::tr!("media_image.no_frames").into_owned()));
					return true;
				},
				None => self.frames = None,
			}
			if budget.over() {
				return false;
			}
		}
		out.push(Ahead::Idle { frames: self.frames.take(), index: self.index });
		true
	}
}

/// Prepares one decoded frame's texture again: it was shown and released
/// (a step back), or the zoom needs another mip level.
struct PrepTask {
	/// The frame's sequence number.
	seq:    u64,
	/// Its pixels.
	bitmap: Option<Arc<Bitmap>>,
	/// The level.
	level:  usize,
}

impl Task for PrepTask {
	type Out = (u64, Prepared);

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		if let Some(bitmap) = self.bitmap.take() {
			out.push((self.seq, prepare(&bitmap, self.level)));
		}
		true
	}
}

/// The frame decoder, parked between tasks.
type Decoder = Frames<Arc<[u8]>>;

/// What the shown frame is on the GPU.
#[derive(Default)]
struct Shown {
	/// Its sequence number.
	seq:   u64,
	/// Its index in the loop.
	index: u32,
	/// The mip level of its textures.
	level: usize,
	/// Its textures and their image-px rectangles.
	keys:  Vec<Draw>,
}

/// An animation's playback (see the module docs).
pub struct Player {
	/// Node whose lifetime owns uploaded frame textures.
	owner:       NodeId,
	/// The file.
	bytes:       Arc<[u8]>,
	/// Its format.
	format:      Format,
	/// Frames in a loop (from the headers).
	pub count:   u32,
	/// How many times it plays (0: forever).
	plays:       u32,
	/// The image size.
	size:        [u32; 2],
	/// Decoded frames by sequence number.
	ring:        VecDeque<Slot>,
	/// The frame to show (its sequence number).
	cur:         u64,
	/// What is shown.
	shown:       Option<Shown>,
	/// The decode-ahead task.
	task:        Option<Handle<Ahead>>,
	/// The decoder between tasks: `Some(None)` means restart the loop.
	idle:        Option<(Option<Decoder>, u32)>,
	/// The next sequence number the decoder produces.
	next:        u64,
	/// A re-preparation in flight: the frame's sequence number and the task.
	prep:        Option<(u64, Handle<(u64, Prepared)>)>,
	/// Playing (else paused).
	pub playing: bool,
	/// Loops forever regardless of the file's play count.
	pub repeat:  bool,
	/// When the shown frame's delay ends (ms), while playing.
	due:         Option<f64>,
	/// Loops completed.
	loops:       u32,
	/// Why it stopped (a decode error).
	pub error:   Option<String>,
	/// The next decode starts over and skips to this index (a step back).
	skip:        Option<u32>,
	/// What the first frame reads on, once measured.
	backdrop:    Option<Backdrop>,
}

impl Player {
	/// A player of `bytes` (`count` frames, playing `plays` times), owning its
	/// uploaded textures on `owner`.
	pub fn new(
		owner: NodeId,
		bytes: Arc<[u8]>,
		format: Format,
		size: [u32; 2],
		count: u32,
		plays: u32,
	) -> Self {
		Self {
			owner,
			bytes,
			format,
			count: count.max(1),
			plays,
			size,
			ring: VecDeque::with_capacity(IMAGE_RING),
			cur: 0,
			shown: None,
			task: None,
			idle: Some((None, 0)),
			next: 0,
			prep: None,
			playing: true,
			repeat: plays == 0,
			due: None,
			loops: 0,
			error: None,
			skip: None,
			backdrop: None,
		}
	}

	/// What shows under the frames' transparent pixels: the first frame's
	/// backdrop, or the checkerboard while it is unmeasured or opaque (a
	/// later frame may not be).
	pub const fn backdrop(&self) -> Backdrop {
		match self.backdrop {
			None | Some(Backdrop::None) => Backdrop::Checker,
			Some(backdrop) => backdrop,
		}
	}

	/// The shown frame's index in its loop (from 0).
	pub fn index(&self) -> u32 {
		self.shown.as_ref().map_or_default(|s| s.index)
	}

	/// Decoded frames held (the ring).
	pub const fn resident(&self) -> usize {
		self.ring.len()
	}

	/// The frame with sequence number `seq`, when decoded.
	fn slot(&self, seq: u64) -> Option<&Slot> {
		self.ring.iter().find(|s| s.seq == seq)
	}

	/// The shown frame's exact pixels.
	pub fn bitmap(&self) -> Option<&Arc<Bitmap>> {
		self
			.shown
			.as_ref()
			.and_then(|s| self.slot(s.seq))
			.map(|s| &s.frame)
	}

	/// Whether a frame is on screen.
	pub const fn visible(&self) -> bool {
		self.shown.is_some()
	}

	/// Whether no frame is being decoded or prepared: the frames the ring
	/// holds ahead are all there, so playback for their delays follows the
	/// clock alone, never a decode landing late.
	pub const fn decoded(&self) -> bool {
		self.task.is_none() && self.prep.is_none()
	}

	/// Plays or pauses at `now`.
	pub fn toggle(&mut self, now: f64) {
		self.playing = !self.playing;
		if self.playing {
			// A finished animation starts over.
			if !self.repeat && self.plays > 0 && self.loops >= self.plays {
				self.loops = 0;
			}
			self.due = Some(now + f64::from(self.slot(self.cur).map_or(100, |s| s.delay)));
		} else {
			self.due = None;
		}
	}

	/// Steps one frame forward or back (pauses).
	pub fn step(&mut self, forward: bool) {
		self.playing = false;
		self.due = None;
		if forward {
			self.cur += 1;
			return;
		}
		if self.cur > 0 && self.slot(self.cur - 1).is_some() {
			self.cur -= 1;
			return;
		}
		// Past the ring: decode again from the first frame up to the one
		// before (the last one, before the first).
		let index = self.index();
		let target = if index == 0 {
			self.count - 1
		} else {
			index - 1
		};
		// The shown textures stay until the wanted frame arrives; the ring
		// restarts numbering there.
		self.ring.clear();
		if let Some(shown) = &mut self.shown {
			shown.seq = u64::MAX;
		}
		self.task = None;
		self.prep = None;
		let base = self.cur.saturating_sub(1);
		self.cur = base;
		self.next = base;
		self.idle = Some((None, 0));
		self.skip = Some(target);
	}

	/// Brings playback and textures up to `now`: advances frames that are
	/// due, keeps the ring filled, uploads the shown frame at `level`.
	/// Writes the textures into `draws` when they changed (returns true).
	pub fn update(
		&mut self,
		doc: &mut Document,
		now: f64,
		level: usize,
		wake: &Wake,
		draws: &mut Vec<Draw>,
	) -> bool {
		self.drain();
		if self.playing
			&& let Some(due) = self.due
			&& now >= due
		{
			let next = self.slot(self.cur + 1).map(|s| s.index);
			match next {
				Some(0) if !self.repeat && self.plays > 0 && self.loops + 1 >= self.plays => {
					// The last loop ended: stays on its last frame.
					self.loops += 1;
					self.playing = false;
					self.due = None;
				},
				Some(index) => {
					if index == 0 {
						self.loops += 1;
					}
					self.cur += 1;
					let delay = f64::from(self.slot(self.cur).map_or(100, |s| s.delay));
					self.due = Some(if now - due > LATE_MS {
						now + delay
					} else {
						due + delay
					});
				},
				// Not decoded yet: holds the frame (the next tick shows it).
				None => {},
			}
		}
		// Old frames leave the ring.
		while self
			.ring
			.pop_front_if(|s| s.seq + (BEHIND as u64) < self.cur)
			.is_some()
		{}
		let changed = self.show(doc, level, wake, draws);
		// The clock starts once the first frame is on screen.
		if self.playing && self.due.is_none() && self.shown.is_some() {
			self.due = Some(now + f64::from(self.slot(self.cur).map_or(100, |s| s.delay)));
		}
		self.fill(level, wake);
		changed
	}

	/// When the next frame is due (ms), while playing.
	pub const fn due(&self) -> Option<f64> {
		if self.playing { self.due } else { None }
	}

	/// Takes the tasks' results.
	fn drain(&mut self) {
		if let Some(task) = &self.task {
			let mut got = Vec::new();
			let done = task.drain(|out| got.push(out));
			for out in got {
				match out {
					Ahead::Frame(slot) => {
						self.next = slot.seq + 1;
						self.ring.push_back(slot);
					},
					Ahead::Backdrop(backdrop) => self.backdrop = Some(backdrop),
					Ahead::Idle { frames, index } => self.idle = Some((frames, index)),
					Ahead::Failed(err) => {
						self.error = Some(err);
						self.playing = false;
					},
				}
			}
			if done {
				self.task = None;
			}
		}
		if let Some((_, prep)) = &self.prep {
			let mut got = None;
			let done = prep.drain(|out| got = Some(out));
			if let Some((seq, prepared)) = got
				&& let Some(slot) = self.ring.iter_mut().find(|s| s.seq == seq)
			{
				slot.prepared = Some(prepared);
				// Shown again at the new level.
				if let Some(shown) = &mut self.shown
					&& shown.seq == seq
				{
					shown.level = usize::MAX;
				}
			}
			if done {
				self.prep = None;
			}
		}
	}

	/// Shows frame `cur` if it is decoded and not shown yet (or shown at
	/// another level).
	fn show(
		&mut self,
		doc: &mut Document,
		level: usize,
		wake: &Wake,
		draws: &mut Vec<Draw>,
	) -> bool {
		let cur = self.cur;
		let Some(slot) = self.ring.iter_mut().find(|s| s.seq == cur) else {
			return false;
		};
		let same = self.shown.as_ref().is_some_and(|s| s.seq == cur);
		if same && self.shown.as_ref().is_some_and(|s| s.level == level) {
			return false;
		}
		let prepared = match slot.prepared.take() {
			Some(p) if !same || p.level == level => p,
			// Released after it was shown (a step back to it), or prepared
			// at a level the zoom no longer needs: again, off the thread.
			_ => {
				if self.prep.as_ref().is_none_or(|(seq, _)| *seq != cur) {
					let task = PrepTask { seq: cur, bitmap: Some(Arc::clone(&slot.frame)), level };
					self.prep = Some((cur, work::spawn(task, wake.clone())));
				}
				return false;
			},
		};
		let fx = self.size[0] as f32 / prepared.size[0] as f32;
		let fy = self.size[1] as f32 / prepared.size[1] as f32;
		let mut keys = Vec::with_capacity(prepared.tiles.len());
		for t in prepared.tiles {
			let rect = Rect::new(
				t.x as f32 * fx,
				t.y as f32 * fy,
				t.bitmap.width as f32 * fx,
				t.bitmap.height as f32 * fy,
			);
			let key = doc.add_image_for(self.owner, ImageData {
				width:  t.bitmap.width,
				height: t.bitmap.height,
				format: ImageFormat::Rgba8Premul,
				bytes:  bytemuck::allocation::cast_vec(t.bitmap.pixels),
			});
			keys.push(Draw { rect, key });
		}
		if let Some(old) = self.shown.take() {
			for d in old.keys {
				doc.release_image_for(self.owner, d.key);
			}
		}
		draws.clear();
		draws.extend_from_slice(&keys);
		self.shown = Some(Shown { seq: cur, index: slot.index, level: prepared.level, keys });
		true
	}

	/// Starts decoding ahead when the ring has room and no task runs.
	fn fill(&mut self, level: usize, wake: &Wake) {
		if self.task.is_some() || self.error.is_some() {
			return;
		}
		let held = self.ring.len();
		let room = IMAGE_RING.saturating_sub(held);
		let ahead = self.ring.iter().filter(|s| s.seq > self.cur).count();
		// Keep decoding while fewer than the ring's forward share are
		// ready (and always enough for the frame asked for).
		if room == 0 || (ahead >= IMAGE_RING - 1 - BEHIND && self.slot(self.cur).is_some()) {
			return;
		}
		let Some((frames, index)) = self.idle.take() else {
			return;
		};
		self.task = Some(work::spawn(
			AheadTask {
				bytes: Arc::clone(&self.bytes),
				format: self.format,
				frames,
				index,
				seq: self.next,
				want: room,
				skip: self.skip.take(),
				level,
				measure: self.backdrop.is_none(),
				buf: Frame::default(),
			},
			wake.clone(),
		));
	}

	/// Releases every texture.
	pub fn release(&mut self, doc: &mut Document) {
		if let Some(shown) = self.shown.take() {
			for d in shown.keys {
				doc.release_image_for(self.owner, d.key);
			}
		}
		self.task = None;
		self.prep = None;
	}
}
