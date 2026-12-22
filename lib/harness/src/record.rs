//! Videos of a headless session's document: the `record` scenario command
//! ([`Record`](crate::scenario::Record)).
//!
//! The session captures a frame whenever its virtual clock reaches
//! [`Recording::due`] (it steps time to land on each), so every frame shows
//! its own moment however fast the session runs. A writer thread passes them
//! to an `ffmpeg` child, which encodes an H.264 `.mp4` while the session runs
//! on; [`Recording::finish`] closes its input and waits for the file. Alpha is
//! dropped: a translucent window films as if opaque.
//!
//! Most frames of an app at rest equal the one before. The writer sends only
//! frames that differ, as raw RGBA in Matroska ([`mkv`]) whose timestamps
//! hold each one until the next, so a still screen costs nothing to encode
//! and the `.mp4` has a variable frame rate.

use std::{
	io::{self, BufWriter, Write},
	path::{Path, PathBuf},
	process::{Child, Command, Stdio},
	thread::JoinHandle,
};

use flume::{Receiver, Sender, bounded};
use serde_json::{Value, json};
use aiden_thread::{Builder, Qos};
use aiden_ui::gfx;

/// Frames captured ahead of the encoder before capturing waits for it.
const QUEUE: usize = 4;

/// A video being recorded.
pub struct Recording {
	/// The file stem (with the run's theme suffix).
	pub name: String,
	/// The document filmed: its `target` name.
	pub doc:  &'static str,
	/// The `.mp4`.
	path:     PathBuf,
	/// Frames per second of video.
	fps:      u32,
	/// App time per video time.
	speed:    f64,
	/// Frame size in device px.
	size:     [u32; 2],
	/// App time (ms) of the last frame.
	last:     f64,
	/// Frames captured.
	frames:   u64,
	/// `None` once finished.
	encoder:  Option<Encoder>,
	/// Why recording stopped taking frames.
	failed:   Option<String>,
}

impl Recording {
	/// Starts recording `doc` into `path` at `fps` and `speed`, with `first`
	/// as the frame at app time `now`.
	///
	/// # Errors
	/// The directory cannot be created, or `ffmpeg` cannot be started (it is
	/// not installed).
	pub fn start(
		name: String,
		doc: &'static str,
		path: PathBuf,
		fps: u32,
		speed: f64,
		first: gfx::Image,
		now: f64,
	) -> Result<Self, String> {
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir).map_err(|e| {
				aiden_i18n::tr!(
					"record.create_dir",
					path = dir.to_string_lossy(),
					error = e.to_string(),
				)
			})?;
		}
		let size = [first.width, first.height];
		let encoder = Encoder::spawn(&path, size, fps)
			.map_err(|e| aiden_i18n::tr!("record.failed", error = e,))?;
		let mut recording = Self {
			name,
			doc,
			path,
			fps,
			speed,
			size,
			last: now,
			frames: 0,
			encoder: Some(encoder),
			failed: None,
		};
		recording.push(first, now);
		Ok(recording)
	}

	/// The `.mp4` it writes.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// App time (ms) of the next frame; `None` once it failed.
	pub fn due(&self) -> Option<f64> {
		self
			.failed
			.is_none()
			.then(|| self.last + self.speed * 1000.0 / f64::from(self.fps))
	}

	/// Films at `speed` from the next frame on.
	pub const fn set_speed(&mut self, speed: f64) {
		self.speed = speed;
	}

	/// Adds `image`, the next frame, taken at app time `now`. A frame of another
	/// size (the document was resized) or an encoder that quit fails the
	/// recording ([`Recording::failed`]).
	pub fn push(&mut self, image: gfx::Image, now: f64) {
		if self.failed.is_some() {
			return;
		}
		let [w, h] = self.size;
		if [image.width, image.height] != self.size {
			self.fail(aiden_i18n::tr!(
				"record.resized",
				w = w,
				h = h,
				new_width = image.width,
				new_height = image.height,
			));
			return;
		}
		let index = self.frames;
		if self
			.encoder
			.as_ref()
			.is_some_and(|e| e.frames.send((image, index)).is_ok())
		{
			self.frames += 1;
			self.last = now;
		} else {
			self.fail(aiden_i18n::tr!("record.quit").into_owned());
		}
	}

	/// Stops taking frames, for `why`.
	pub fn fail(&mut self, why: String) {
		self.failed.get_or_insert(why);
	}

	/// Whether it stopped taking frames ([`Recording::finish`] says why).
	pub const fn failed(&self) -> bool {
		self.failed.is_some()
	}

	/// Ends the recording and waits for the file: its path, frame count,
	/// how many of those differed from the one before (were encoded), length
	/// (s) and size (device px).
	///
	/// # Errors
	/// The recording failed, or `ffmpeg` did (with what it printed).
	pub fn finish(mut self) -> Result<Value, String> {
		let encoded = self.encoder.take().map_or(Ok(0), Encoder::finish);
		let name = &self.name;
		match (self.failed.take(), encoded) {
			(Some(why), Err(ffmpeg)) => Err(aiden_i18n::tr!(
				"record.encoder_and_recording_failed",
				name = name,
				why = why,
				ffmpeg = ffmpeg,
			)),
			(Some(why), Ok(_)) => {
				Err(aiden_i18n::tr!("record.named_failure", name = name, error = why,))
			},
			(None, Err(ffmpeg)) => {
				Err(aiden_i18n::tr!("record.named_failure", name = name, error = ffmpeg,))
			},
			(None, Ok(encoded)) => Ok(json!({
				"video": self.path,
				"frames": self.frames,
				"encoded": encoded,
				"seconds": self.frames as f64 / f64::from(self.fps),
				"size": self.size,
			})),
		}
	}
}

impl Drop for Recording {
	/// Finishes a recording nobody stopped (a failed scenario, `quit`), so its
	/// file is still playable.
	fn drop(&mut self) {
		if let Some(encoder) = self.encoder.take()
			&& let Err(error) = encoder.finish()
		{
			tracing::warn!(name = %self.name, %error, "unfinished recording");
		}
	}
}

/// An `ffmpeg` child encoding raw RGBA frames, fed by a writer thread.
struct Encoder {
	/// The encoder.
	ffmpeg: Child,
	/// Frames for the writer, each with its index in the video.
	frames: Sender<(gfx::Image, u64)>,
	/// Writes the frames that differ from the one before to `ffmpeg`'s
	/// input until `frames` closes; how many it wrote.
	writer: JoinHandle<io::Result<u64>>,
}

impl Encoder {
	/// Starts `ffmpeg` writing `path` from `size` frames at `fps`.
	fn spawn(path: &Path, size: [u32; 2], fps: u32) -> Result<Self, String> {
		let mut ffmpeg = Command::new("ffmpeg")
			.args(["-y", "-loglevel", "error", "-f", "matroska", "-i", "pipe:0"])
			// Each frame lasts until the next: no copies for the held ones. The
			// time base is the frame's, not one guessed from the gaps, which
			// would move frames.
			.args(["-fps_mode", "passthrough", "-enc_time_base", &format!("1/{fps}")])
			// H.264 in 4:2:0 wants even sides; the pad is black.
			.args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p"])
			.args(["-c:v", "libx264", "-preset", "fast", "-crf", "18", "-movflags", "+faststart"])
			// Reordered frames would end the `.mp4` at the last decode time,
			// before a held last frame shows.
			.args(["-bf", "0"])
			.arg(path)
			.stdin(Stdio::piped())
			.stdout(Stdio::null())
			.stderr(Stdio::piped())
			.spawn()
			.map_err(|e| {
				if e.kind() == io::ErrorKind::NotFound {
					aiden_i18n::tr!("record.ffmpeg_missing").into_owned()
				} else {
					aiden_i18n::tr!("record.ffmpeg_start", error = e.to_string())
				}
			})?;
		let input = ffmpeg
			.stdin
			.take()
			.ok_or_else(|| aiden_i18n::tr!("record.ffmpeg_no_input",).into_owned())?;
		let (frames, queue) = bounded(QUEUE);
		let writer = Builder::new("record", Qos::User)
			.spawn(move || write_changes(input, size, fps, queue))
			.map_err(|e| aiden_i18n::tr!("record.writer_start", error = e.to_string()))?;
		Ok(Self { ffmpeg, frames, writer })
	}

	/// Closes `ffmpeg`'s input and waits for it to write the file; how many
	/// frames it encoded.
	fn finish(self) -> Result<u64, String> {
		let Self { ffmpeg, frames, writer } = self;
		drop(frames);
		let written = writer
			.join()
			.map_err(|_| aiden_i18n::tr!("record.writer_panicked",).into_owned())?;
		let output = ffmpeg
			.wait_with_output()
			.map_err(|e| aiden_i18n::tr!("record.ffmpeg", error = e.to_string()))?;
		if !output.status.success() {
			let said = String::from_utf8_lossy(&output.stderr);
			return Err(aiden_i18n::tr!(
				"record.ffmpeg_failure",
				status = output.status.to_string(),
				error = said.trim(),
			));
		}
		written.map_err(|e| aiden_i18n::tr!("record.ffmpeg_feed", error = e.to_string()))
	}
}

/// Writes the Matroska stream of `size` frames at `fps` from `queue` to
/// `out`: each frame that differs from the one before, timestamped by its
/// index, and at the end the last frame again when it was held, so the
/// video lasts until then. Returns how many frames it wrote.
fn write_changes(
	out: impl Write,
	size: [u32; 2],
	fps: u32,
	queue: Receiver<(gfx::Image, u64)>,
) -> io::Result<u64> {
	let mut out = BufWriter::new(out);
	out.write_all(&mkv::header(size, fps))?;
	let micros = |index: u64| index * 1_000_000 / u64::from(fps);
	let mut written = 0;
	let mut write = |out: &mut BufWriter<_>, pixels: &[u8], index| {
		written += 1;
		out.write_all(&mkv::frame(micros(index), pixels.len()))?;
		out.write_all(pixels)
	};
	// The last frame written, and the index of a later one equal to it.
	let mut shown: Option<gfx::Image> = None;
	let mut held = None;
	for (image, index) in queue {
		let pixels: &[u8] = bytemuck::cast_slice(&image.pixels);
		if shown
			.as_ref()
			.is_some_and(|last| bytemuck::cast_slice::<_, u8>(&last.pixels) == pixels)
		{
			held = Some(index);
			continue;
		}
		write(&mut out, pixels, index)?;
		shown = Some(image);
		held = None;
	}
	if let (Some(image), Some(index)) = (&shown, held) {
		write(&mut out, bytemuck::cast_slice(&image.pixels), index)?;
	}
	out.flush()?;
	Ok(written)
}

/// Just enough Matroska for `ffmpeg` to read raw RGBA frames with their
/// timestamps from a pipe (raw video alone has none): the header, then a
/// cluster per frame.
mod mkv {
	// Element IDs, marker bits included.
	const EBML: u32 = 0x1a45_dfa3;
	const EBML_VERSION: u32 = 0x4286;
	const EBML_READ_VERSION: u32 = 0x42f7;
	const EBML_MAX_ID_LENGTH: u32 = 0x42f2;
	const EBML_MAX_SIZE_LENGTH: u32 = 0x42f3;
	const DOC_TYPE: u32 = 0x4282;
	const DOC_TYPE_VERSION: u32 = 0x4287;
	const DOC_TYPE_READ_VERSION: u32 = 0x4285;
	const SEGMENT: u32 = 0x1853_8067;
	const INFO: u32 = 0x1549_a966;
	const TIMESTAMP_SCALE: u32 = 0x2a_d7b1;
	const MUXING_APP: u32 = 0x4d80;
	const WRITING_APP: u32 = 0x5741;
	const TRACKS: u32 = 0x1654_ae6b;
	const TRACK_ENTRY: u32 = 0xae;
	const TRACK_NUMBER: u32 = 0xd7;
	const TRACK_UID: u32 = 0x73c5;
	const TRACK_TYPE: u32 = 0x83;
	const CODEC_ID: u32 = 0x86;
	const DEFAULT_DURATION: u32 = 0x23_e383;
	const VIDEO: u32 = 0xe0;
	const PIXEL_WIDTH: u32 = 0xb0;
	const PIXEL_HEIGHT: u32 = 0xba;
	const COLOUR_SPACE: u32 = 0x2e_b524;
	const CLUSTER: u32 = 0x1f43_b675;
	const TIMESTAMP: u32 = 0xe7;
	const SIMPLE_BLOCK: u32 = 0xa3;

	/// The size of an element whose end is the stream's.
	const UNKNOWN: u64 = (1 << 56) - 1;

	/// The stream's start: EBML header, segment, info (timestamps in µs) and
	/// the one track, `size` RGBA frames lasting `1 / fps` s unless the next
	/// comes later.
	pub fn header([w, h]: [u32; 2], fps: u32) -> Vec<u8> {
		let ebml = [
			uint(EBML_VERSION, 1),
			uint(EBML_READ_VERSION, 1),
			uint(EBML_MAX_ID_LENGTH, 4),
			uint(EBML_MAX_SIZE_LENGTH, 8),
			element(DOC_TYPE, b"matroska"),
			uint(DOC_TYPE_VERSION, 4),
			uint(DOC_TYPE_READ_VERSION, 2),
		]
		.concat();
		let info = [
			uint(TIMESTAMP_SCALE, 1000),
			element(MUXING_APP, b"aiden"),
			element(WRITING_APP, b"aiden"),
		]
		.concat();
		let video = [
			uint(PIXEL_WIDTH, w.into()),
			uint(PIXEL_HEIGHT, h.into()),
			element(COLOUR_SPACE, b"RGBA"),
		]
		.concat();
		let track = [
			uint(TRACK_NUMBER, 1),
			uint(TRACK_UID, 1),
			uint(TRACK_TYPE, 1),
			element(CODEC_ID, b"V_UNCOMPRESSED"),
			uint(DEFAULT_DURATION, 1_000_000_000 / u64::from(fps)),
			element(VIDEO, &video),
		]
		.concat();
		[
			element(EBML, &ebml),
			head(SEGMENT, UNKNOWN),
			element(INFO, &info),
			element(TRACKS, &element(TRACK_ENTRY, &track)),
		]
		.concat()
	}

	/// A cluster at `micros` holding one keyframe of `len` pixel bytes: its
	/// bytes up to the pixels.
	pub fn frame(micros: u64, len: usize) -> Vec<u8> {
		let timestamp = uint(TIMESTAMP, micros);
		// Track 1 (as a size-coded number), 0 ms after the cluster, keyframe.
		let block = [head(SIMPLE_BLOCK, len as u64 + 4), vec![0x81, 0, 0, 0x80]].concat();
		let size = timestamp.len() + block.len() + len;
		[head(CLUSTER, size as u64), timestamp, block].concat()
	}

	/// An element's ID and an 8-byte size.
	fn head(id: u32, size: u64) -> Vec<u8> {
		let mut out: Vec<u8> = id
			.to_be_bytes()
			.into_iter()
			.skip_while(|&b| b == 0)
			.collect();
		out.extend((1 << 56 | size).to_be_bytes());
		out
	}

	/// An element holding `body`.
	fn element(id: u32, body: &[u8]) -> Vec<u8> {
		[head(id, body.len() as u64), body.to_vec()].concat()
	}

	/// An unsigned integer element, in as few bytes as hold it.
	fn uint(id: u32, value: u64) -> Vec<u8> {
		let skip = (value.leading_zeros() / 8).min(7) as usize;
		element(id, &value.to_be_bytes()[skip..])
	}
}
