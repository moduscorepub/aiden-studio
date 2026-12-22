//! Animation frames: [`decode_frames`] decodes a GIF, APNG or animated WebP
//! one frame at a time and composites each onto the full canvas, so every
//! [`Frame`] is the picture to show, not a patch to apply.
//!
//! Compositing follows the formats and browsers: the canvas starts fully
//! transparent (background colors are ignored, as Chromium and Firefox do),
//! a frame's disposal runs just before the next frame draws, `Previous`
//! restores the saved region and `Background` clears it to transparent. A
//! GIF frame overwrites wherever its pixel is opaque; APNG and WebP frames
//! either replace their region or blend over it in straight alpha. WebP's
//! compositing is the `image-webp` decoder's own, configured with a
//! transparent background.
//!
//! [`Frames`] is lazy: constructing it reads the headers (and checks the
//! canvas against the [`Limits`]) and each step decodes one frame, reusing
//! its canvas and scratch buffers. [`Frames::next_into`] also reuses the
//! caller's pixel buffer, so a viewer cycling a ring of decoded frames
//! allocates nothing per frame. Looping is a fresh [`decode_frames`] call:
//! only the headers are read again. [`Frames`] owns its bytes (any
//! `AsRef<[u8]>`: a slice, a `Vec`, an `Arc<[u8]>`), so a worker can keep
//! one between tasks; it is `Send` when they are.

use std::{io::Cursor, num::NonZeroU64};

use aiden_color::Rgba8;

use crate::{
	Bitmap, Error, Format, Limits, Orientation, PixelRect, decode, info, malformed, orient,
	playable_delay,
};

/// One displayable frame of an animation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
	/// The full canvas after this frame drew, upright, in straight alpha.
	pub bitmap:   Bitmap,
	/// How long to show it, in ms, as browsers play it (0 for stills).
	pub delay_ms: u32,
	/// What the file says happens to this frame's region before the next
	/// frame (already applied when the next frame is produced).
	pub dispose:  Dispose,
	/// How this frame's pixels met the canvas (already applied).
	pub blend:    Blend,
	/// Left edge of the region this frame drew, in displayed px.
	pub x:        u32,
	/// Top edge of the region this frame drew.
	pub y:        u32,
	/// Width of the region this frame drew.
	pub width:    u32,
	/// Height of the region this frame drew.
	pub height:   u32,
}

/// What happens to a frame's region before the next frame draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dispose {
	/// Left as drawn.
	#[default]
	Keep,
	/// Cleared to transparent.
	Background,
	/// Restored to what it was before this frame drew.
	Previous,
}

/// How a frame's pixels meet the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
	/// They replace the region, alpha included.
	#[default]
	Source,
	/// They are composited over it (GIF: opaque pixels replace, transparent
	/// ones keep the canvas).
	Over,
}

/// The frames of an image, decoded on demand by [`decode_frames`].
pub struct Frames<B: AsRef<[u8]>> {
	source:      Source<B>,
	/// Stored canvas size, before orientation.
	canvas:      (u32, u32),
	orientation: Orientation,
	count:       u32,
	plays:       u32,
	produced:    u32,
	done:        bool,
}

/// Where frames come from.
enum Source<B: AsRef<[u8]>> {
	/// A still image: one frame, decoded on the first step.
	Still {
		format: Format,
		bytes:  B,
		limits: Limits,
	},
	Gif(Box<Gif<B>>),
	Apng(Box<Apng<B>>),
	Webp(Box<Webp<B>>),
	Ani(Box<crate::ani::Decoder<B>>),
	Jxl(Box<crate::jxl::Animation>),
}

/// Decodes `bytes` as `format` frame by frame.
///
/// Reads the headers now and fails with [`Error::TooLarge`] when the canvas
/// exceeds `limits` (before allocating it) or [`Error::Malformed`] when they
/// are broken; each frame is decoded as the iterator advances. Stills yield
/// exactly one frame.
pub fn decode_frames<B: AsRef<[u8]>>(
	format: Format,
	bytes: B,
	limits: Limits,
) -> Result<Frames<B>, Error> {
	let span = tracing::debug_span!(
		"decode_frames",
		format = ?format,
		bytes = bytes.as_ref().len(),
		frames = tracing::field::Empty
	)
	.entered();
	let header = info::read(format, bytes.as_ref())?;
	span.record("frames", header.frames);
	// The stored canvas: undoing the orientation's axis swap.
	let canvas = header.orientation.display_size(header.width, header.height);
	if !limits.allow(canvas.0, canvas.1) {
		return Err(Error::TooLarge);
	}
	let source = match format {
		Format::Gif => Source::Gif(Box::new(Gif::new(bytes, canvas, limits)?)),
		Format::Png if has_actl(bytes.as_ref()) => Source::Apng(Box::new(Apng::new(bytes, canvas)?)),
		Format::Webp if header.frames > 1 => {
			Source::Webp(Box::new(Webp::new(bytes, canvas, limits)?))
		},
		Format::Ani if header.frames > 1 => {
			Source::Ani(Box::new(crate::ani::Decoder::new(bytes, canvas, limits)?))
		},
		Format::Jxl if header.frames > 1 => {
			Source::Jxl(Box::new(crate::jxl::Animation::new(bytes.as_ref(), limits)?))
		},
		Format::Png
		| Format::Webp
		| Format::Ani
		| Format::Jpeg
		| Format::Bmp
		| Format::Ico
		| Format::Cur
		| Format::Icns
		| Format::Tiff
		| Format::Tga
		| Format::Dds
		| Format::Ktx
		| Format::Ktx2
		| Format::Basis
		| Format::Avif
		| Format::Psd
		| Format::Hdr
		| Format::Heif
		| Format::Jp2
		| Format::Pcx
		| Format::Sgi
		| Format::SunRas
		| Format::Xbm
		| Format::Xpm
		| Format::Wbmp
		| Format::Raw
		| Format::Netpbm
		| Format::Pfm
		| Format::Qoi
		| Format::Farbfeld
		| Format::Jxl
		| Format::Exr => Source::Still { format, bytes, limits },
	};
	Ok(Frames {
		source,
		canvas,
		orientation: header.orientation,
		count: header.frames,
		plays: header.plays,
		produced: 0,
		done: false,
	})
}

/// Whether a PNG declares an animation: an `acTL` chunk before its image
/// data.
fn has_actl(bytes: &[u8]) -> bool {
	let mut at = 8;
	while let Some(head) = bytes.get(at..at + 8) {
		match &head[4..8] {
			b"acTL" => return true,
			b"IDAT" | b"IEND" => return false,
			_ => {},
		}
		let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
		at = at.saturating_add(12).saturating_add(len);
	}
	false
}

impl<B: AsRef<[u8]>> Frames<B> {
	/// Displayed width of every frame, in px.
	pub const fn width(&self) -> u32 {
		self
			.orientation
			.display_size(self.canvas.0, self.canvas.1)
			.0
	}

	/// Displayed height of every frame, in px.
	pub const fn height(&self) -> u32 {
		self
			.orientation
			.display_size(self.canvas.0, self.canvas.1)
			.1
	}

	/// Frames in one loop, as the headers declare (1 for stills).
	pub const fn frame_count(&self) -> u32 {
		self.count
	}

	/// How many times the animation plays: 0 forever, 1 for stills.
	pub const fn plays(&self) -> u32 {
		self.plays
	}

	/// Decodes the next frame into `frame`, reusing its pixel buffer; `None`
	/// after the last frame or an error.
	pub fn next_into(&mut self, frame: &mut Frame) -> Option<Result<(), Error>> {
		if self.done || self.produced >= self.count {
			self.done = true;
			return None;
		}
		let _span = tracing::trace_span!("decode_frame", index = self.produced).entered();
		let (w, h) = self.canvas;
		let still = self.count <= 1;
		let step = match &mut self.source {
			Source::Still { format, bytes, limits } => {
				decode(*format, bytes.as_ref(), *limits).map(|bitmap| {
					frame.bitmap = bitmap;
					Meta::whole(w, h)
				})
			},
			Source::Gif(gif) => gif.step(&mut frame.bitmap.pixels),
			Source::Apng(apng) => apng.step(&mut frame.bitmap.pixels, self.produced == 0),
			Source::Webp(webp) => webp.step(&mut frame.bitmap.pixels, self.produced as usize),
			Source::Ani(ani) => ani
				.step(&mut frame.bitmap.pixels, self.produced as usize)
				.map(|delay_ms| Meta {
					delay_ms,
					dispose: Dispose::Background,
					blend: Blend::Source,
					rect: PixelRect::new(0, 0, w, h),
				}),
			Source::Jxl(jxl) => jxl
				.step(self.produced as usize, &mut frame.bitmap)
				.map(|(delay_ms, blend, rect)| Meta { delay_ms, dispose: Dispose::Keep, blend, rect }),
		};
		let meta = match step {
			Ok(meta) => meta,
			Err(error) => {
				tracing::debug!(index = self.produced, error = %error, "cannot decode a frame");
				self.done = true;
				return Some(Err(error));
			},
		};
		self.produced += 1;
		let mut rect = meta.rect;
		if !matches!(self.source, Source::Still { .. } | Source::Jxl(_)) {
			(frame.bitmap.width, frame.bitmap.height) = (w, h);
			if self.orientation != Orientation::Normal {
				frame.bitmap = orient(std::mem::take(&mut frame.bitmap), self.orientation);
				rect = self.orientation.map_rect(rect, w, h);
			}
		}
		frame.delay_ms = if still { 0 } else { meta.delay_ms };
		frame.dispose = meta.dispose;
		frame.blend = meta.blend;
		(frame.x, frame.y, frame.width, frame.height) = (rect.x, rect.y, rect.width, rect.height);
		Some(Ok(()))
	}
}

impl<B: AsRef<[u8]>> Iterator for Frames<B> {
	type Item = Result<Frame, Error>;

	fn next(&mut self) -> Option<Self::Item> {
		let mut frame = Frame::default();
		self
			.next_into(&mut frame)
			.map(|result| result.map(|()| frame))
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		let left = if self.done {
			0
		} else {
			(self.count - self.produced) as usize
		};
		(0, Some(left))
	}
}

/// What one step produced besides pixels, in stored coordinates.
struct Meta {
	delay_ms: u32,
	dispose:  Dispose,
	blend:    Blend,
	rect:     PixelRect,
}

impl Meta {
	/// A still covering the whole `w × h` canvas.
	const fn whole(w: u32, h: u32) -> Self {
		Self {
			delay_ms: 0,
			dispose:  Dispose::Keep,
			blend:    Blend::Source,
			rect:     PixelRect::new(0, 0, w, h),
		}
	}
}

/// A canvas composited frame by frame, with the region saved for a pending
/// `Previous` disposal.
struct Canvas {
	width:   usize,
	pixels:  Vec<Rgba8>,
	/// Pixels under the last frame's region, when it disposes to `Previous`.
	saved:   Vec<Rgba8>,
	/// The last frame's region and disposal, applied before the next frame.
	pending: Option<(PixelRect, Dispose)>,
}

impl Canvas {
	/// A transparent `w × h` canvas (the caller checked the limits).
	fn new((w, h): (u32, u32)) -> Self {
		Self {
			width:   w as usize,
			pixels:  vec![Rgba8::TRANSPARENT; w as usize * h as usize],
			saved:   Vec::new(),
			pending: None,
		}
	}

	/// The whole canvas as a rectangle.
	const fn bounds(&self) -> PixelRect {
		PixelRect::new(0, 0, self.width as u32, (self.pixels.len() / self.width) as u32)
	}

	/// The rows of `rect` (inside the canvas) as mutable slices.
	fn rows(&mut self, rect: PixelRect) -> impl Iterator<Item = &mut [Rgba8]> {
		let (x, w) = (rect.x as usize, rect.width as usize);
		self
			.pixels
			.chunks_exact_mut(self.width)
			.skip(rect.y as usize)
			.take(rect.height as usize)
			.map(move |row| &mut row[x..x + w])
	}

	/// Runs the previous frame's disposal, then records this frame's: the
	/// region is saved first when it disposes to `Previous`.
	fn begin(&mut self, rect: PixelRect, dispose: Dispose) {
		match self.pending.take() {
			Some((old, Dispose::Background)) => {
				self.rows(old).for_each(|row| row.fill(Rgba8::TRANSPARENT));
			},
			Some((old, Dispose::Previous)) => {
				let saved = std::mem::take(&mut self.saved);
				for (row, from) in self.rows(old).zip(saved.chunks(old.width.max(1) as usize)) {
					row.copy_from_slice(from);
				}
				self.saved = saved;
			},
			_ => {},
		}
		if dispose == Dispose::Previous {
			let mut saved = std::mem::take(&mut self.saved);
			saved.clear();
			self.rows(rect).for_each(|row| saved.extend_from_slice(row));
			self.saved = saved;
		}
		self.pending = Some((rect, dispose));
	}

	/// Copies the canvas into `out`, reusing its allocation.
	fn emit(&self, out: &mut Vec<Rgba8>) {
		out.clear();
		out.extend_from_slice(&self.pixels);
	}
}

/// `src` composited over `dst`, both straight alpha, rounded.
#[expect(clippy::cast_possible_truncation, reason = "each channel's weighted mean is at most 255")]
fn over(dst: Rgba8, src: Rgba8) -> Rgba8 {
	let sa = src.0[3] as u32;
	if sa == 255 {
		return src;
	}
	if sa == 0 {
		return dst;
	}
	// Weights in 255² units: the source's alpha, and what shows through it.
	let ws = sa * 255;
	let wd = dst.0[3] as u32 * (255 - sa);
	let total = ws + wd;
	let mix = |s: u8, d: u8| ((s as u32 * ws + d as u32 * wd + total / 2) / total) as u8;
	Rgba8([
		mix(src.0[0], dst.0[0]),
		mix(src.0[1], dst.0[1]),
		mix(src.0[2], dst.0[2]),
		((total + 127) / 255) as u8,
	])
}

/// GIF frames through the `gif` crate, decoded into one reused RGBA buffer.
struct Gif<B: AsRef<[u8]>> {
	decoder: gif::Decoder<Cursor<B>>,
	canvas:  Canvas,
	scratch: Vec<u8>,
	limits:  Limits,
}

impl<B: AsRef<[u8]>> Gif<B> {
	fn new(bytes: B, size: (u32, u32), limits: Limits) -> Result<Self, Error> {
		let mut options = gif::DecodeOptions::new();
		options.set_color_output(gif::ColorOutput::RGBA);
		// The frame buffer may exceed the screen; the limits bound it too.
		let bytes_limit = NonZeroU64::new(limits.pixels.saturating_mul(4))
			.filter(|_| limits.pixels < u64::MAX / 4)
			.map_or(gif::MemoryLimit::Unlimited, gif::MemoryLimit::Bytes);
		options.set_memory_limit(bytes_limit);
		let decoder = options.read_info(Cursor::new(bytes)).map_err(malformed)?;
		Ok(Self { decoder, canvas: Canvas::new(size), scratch: Vec::new(), limits })
	}

	fn step(&mut self, out: &mut Vec<Rgba8>) -> Result<Meta, Error> {
		let frame = self
			.decoder
			.next_frame_info()
			.map_err(malformed)?
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.gif_ended_before_its_last_frame")))?;
		let (left, top) = (u32::from(frame.left), u32::from(frame.top));
		let (fw, fh) = (u32::from(frame.width), u32::from(frame.height));
		let delay_ms = playable_delay(u32::from(frame.delay) * 10);
		let dispose = match frame.dispose {
			gif::DisposalMethod::Background => Dispose::Background,
			gif::DisposalMethod::Previous => Dispose::Previous,
			gif::DisposalMethod::Any | gif::DisposalMethod::Keep => Dispose::Keep,
		};
		if !self.limits.allow(fw, fh) {
			return Err(Error::TooLarge);
		}
		self.scratch.resize(self.decoder.buffer_size(), 0);
		self
			.decoder
			.read_into_buffer(&mut self.scratch)
			.map_err(malformed)?;
		let rect = PixelRect::new(left, top, fw, fh).intersect(self.canvas.bounds());
		self.canvas.begin(rect, dispose);
		// Frames sit at non-negative offsets, so clipping only trims the
		// right and bottom: the region's rows start at the frame's origin.
		let src = bytemuck::cast_slice::<u8, Rgba8>(&self.scratch);
		for (row, from) in self.canvas.rows(rect).zip(src.chunks(fw.max(1) as usize)) {
			for (dst, &px) in row.iter_mut().zip(from) {
				if px.a() != 0 {
					*dst = px;
				}
			}
		}
		self.canvas.emit(out);
		Ok(Meta { delay_ms, dispose, blend: Blend::Over, rect })
	}
}

/// APNG frames through the `png` crate's `fcTL`/`fdAT` reader.
struct Apng<B: AsRef<[u8]>> {
	reader:  png::Reader<Cursor<B>>,
	canvas:  Canvas,
	scratch: Vec<u8>,
}

impl<B: AsRef<[u8]>> Apng<B> {
	/// The animation of a PNG with an `acTL` chunk.
	fn new(bytes: B, size: (u32, u32)) -> Result<Self, Error> {
		let mut decoder = png::Decoder::new(Cursor::new(bytes));
		decoder.set_transformations(png::Transformations::normalize_to_color8());
		let mut reader = decoder.read_info().map_err(malformed)?;
		if reader.info().animation_control.is_none() {
			return Err(malformed(aiden_i18n::tr!("error.apng_without_actl")));
		}
		// A default image without its own `fcTL` is not part of the animation.
		if reader.info().frame_control.is_none() {
			reader.next_frame_info().map_err(malformed)?;
		}
		let scratch = vec![0; reader.output_buffer_size().ok_or(Error::TooLarge)?];
		Ok(Self { reader, canvas: Canvas::new(size), scratch })
	}

	fn step(&mut self, out: &mut Vec<Rgba8>, first: bool) -> Result<Meta, Error> {
		let output = self
			.reader
			.next_frame(&mut self.scratch)
			.map_err(malformed)?;
		let control = *self
			.reader
			.info()
			.frame_control()
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.apng_frame_without_fctl")))?;
		let placed = PixelRect::new(control.x_offset, control.y_offset, output.width, output.height);
		let rect = placed.intersect(self.canvas.bounds());
		let dispose = match control.dispose_op {
			png::DisposeOp::None => Dispose::Keep,
			png::DisposeOp::Background => Dispose::Background,
			// A first frame has nothing to go back to: it clears instead.
			png::DisposeOp::Previous if first => Dispose::Background,
			png::DisposeOp::Previous => Dispose::Previous,
		};
		let blend = match control.blend_op {
			png::BlendOp::Source => Blend::Source,
			png::BlendOp::Over => Blend::Over,
		};
		self.canvas.begin(rect, dispose);
		// As for GIF, clipping only trims the right and bottom.
		let channels = output.color_type.samples();
		for (row, line) in self
			.canvas
			.rows(rect)
			.zip(self.scratch.chunks(output.line_size.max(1)))
		{
			let samples = line.chunks_exact(channels);
			for (dst, px) in row.iter_mut().zip(samples) {
				let px = Rgba8(match channels {
					1 => [px[0], px[0], px[0], 255],
					2 => [px[0], px[0], px[0], px[1]],
					3 => [px[0], px[1], px[2], 255],
					_ => [px[0], px[1], px[2], px[3]],
				});
				*dst = if blend == Blend::Over {
					over(*dst, px)
				} else {
					px
				};
			}
		}
		self.canvas.emit(out);
		let delay_ms = info::apng_delay(control.delay_num, control.delay_den);
		Ok(Meta { delay_ms, dispose, blend, rect })
	}
}

/// Animated WebP frames: `image-webp` composites them; the `ANMF` headers
/// read by [`info`] describe each.
struct Webp<B: AsRef<[u8]>> {
	decoder: image_webp::WebPDecoder<Cursor<B>>,
	frames:  Vec<info::WebpFrame>,
	scratch: Vec<u8>,
}

impl<B: AsRef<[u8]>> Webp<B> {
	fn new(bytes: B, (w, h): (u32, u32), limits: Limits) -> Result<Self, Error> {
		let (_, frames) = info::webp(bytes.as_ref())?;
		let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(malformed)?;
		if decoder.dimensions() != (w, h) || !decoder.is_animated() {
			return Err(malformed(aiden_i18n::tr!("error.inconsistent_webp_headers")));
		}
		// Browsers clear disposed frames to transparent, whatever the file's
		// background color hint; `image-webp` only clears with a color set.
		decoder.set_background_color([0; 4]).map_err(malformed)?;
		decoder
			.set_memory_limit(usize::try_from(limits.pixels.saturating_mul(4)).unwrap_or(usize::MAX));
		Ok(Self { decoder, frames, scratch: Vec::new() })
	}

	fn step(&mut self, out: &mut Vec<Rgba8>, index: usize) -> Result<Meta, Error> {
		let header = *self
			.frames
			.get(index)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.webp_frame_without_anmf")))?;
		let size = self.decoder.output_buffer_size().ok_or(Error::TooLarge)?;
		let delay = if self.decoder.has_alpha() {
			out.resize(size / 4, Rgba8::TRANSPARENT);
			self
				.decoder
				.read_frame(bytemuck::cast_slice_mut(out))
				.map_err(malformed)?
		} else {
			self.scratch.resize(size, 0);
			let delay = self
				.decoder
				.read_frame(&mut self.scratch)
				.map_err(malformed)?;
			out.clear();
			out.extend(
				self
					.scratch
					.as_chunks::<3>()
					.0
					.iter()
					.map(|&[r, g, b]| Rgba8([r, g, b, 255])),
			);
			delay
		};
		Ok(Meta {
			delay_ms: playable_delay(delay),
			dispose:  if header.dispose {
				Dispose::Background
			} else {
				Dispose::Keep
			},
			blend:    if header.blend {
				Blend::Over
			} else {
				Blend::Source
			},
			rect:     PixelRect::new(header.x, header.y, header.width, header.height),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const RED: Rgba8 = Rgba8([255, 0, 0, 255]);
	const BLUE: Rgba8 = Rgba8([0, 0, 255, 255]);
	const CLEAR: Rgba8 = Rgba8::TRANSPARENT;

	fn all(format: Format, bytes: &[u8]) -> Vec<Frame> {
		decode_frames(format, bytes, Limits::NONE)
			.unwrap()
			.collect::<Result<_, _>>()
			.unwrap()
	}

	/// A 3×1 GIF: red over the whole screen (kept), blue at x=1 disposed to
	/// background, green at x=2 disposed to previous, then a transparent
	/// 1×1 frame at x=0.
	fn gif_fixture() -> Vec<u8> {
		let palette = [255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0, 0];
		let mut out = Vec::new();
		{
			let mut encoder = gif::Encoder::new(&mut out, 3, 1, &palette).unwrap();
			encoder.set_repeat(gif::Repeat::Infinite).unwrap();
			let frame = |left, width, pixels: Vec<u8>, delay, dispose| {
				let mut f = gif::Frame::from_indexed_pixels(width, 1, pixels, Some(3));
				(f.left, f.delay, f.dispose) = (left, delay, dispose);
				f
			};
			encoder
				.write_frame(&frame(0, 3, vec![0, 0, 0], 10, gif::DisposalMethod::Keep))
				.unwrap();
			encoder
				.write_frame(&frame(1, 1, vec![1], 0, gif::DisposalMethod::Background))
				.unwrap();
			encoder
				.write_frame(&frame(2, 1, vec![2], 25, gif::DisposalMethod::Previous))
				.unwrap();
			encoder
				.write_frame(&frame(0, 1, vec![3], 7, gif::DisposalMethod::Keep))
				.unwrap();
		}
		out
	}

	#[test]
	fn gif_frames_composite_with_each_disposal() {
		let frames = all(Format::Gif, &gif_fixture());
		let pixels: Vec<_> = frames.iter().map(|f| f.bitmap.pixels.clone()).collect();
		assert_eq!(pixels, [
			vec![RED, RED, RED],
			vec![RED, BLUE, RED],
			// Blue's area cleared, then green drawn.
			vec![RED, CLEAR, Rgba8([0, 255, 0, 255])],
			// Green's area restored to the red under it; the transparent
			// pixel keeps the red underneath.
			vec![RED, CLEAR, RED],
		]);
		let delays: Vec<_> = frames.iter().map(|f| f.delay_ms).collect();
		assert_eq!(delays, [100, 100, 250, 70], "0 plays as 100 ms");
		assert_eq!(frames[2].dispose, Dispose::Previous);
		assert_eq!((frames[1].x, frames[1].width), (1, 1));
		let decoder = decode_frames(Format::Gif, gif_fixture(), Limits::NONE).unwrap();
		assert_eq!(
			(decoder.frame_count(), decoder.plays(), decoder.width(), decoder.height()),
			(4, 0, 3, 1)
		);
	}

	#[test]
	fn next_into_reuses_the_frame_buffer() {
		let bytes = gif_fixture();
		let mut frames = decode_frames(Format::Gif, &bytes, Limits::NONE).unwrap();
		let mut frame = Frame::default();
		frames.next_into(&mut frame).unwrap().unwrap();
		let buffer = frame.bitmap.pixels.as_ptr();
		let mut count = 1;
		while let Some(result) = frames.next_into(&mut frame) {
			result.unwrap();
			assert_eq!(frame.bitmap.pixels.as_ptr(), buffer);
			count += 1;
		}
		assert_eq!(count, 4);
		assert!(frames.next_into(&mut frame).is_none(), "fused");
	}

	#[test]
	fn a_frame_hanging_off_the_screen_is_clipped() {
		let mut out = Vec::new();
		{
			let mut encoder = gif::Encoder::new(&mut out, 2, 2, &[9, 9, 9]).unwrap();
			let mut f = gif::Frame::from_indexed_pixels(3, 3, vec![0; 9], None);
			(f.left, f.top) = (1, 1);
			encoder.write_frame(&f).unwrap();
		}
		let frame = all(Format::Gif, &out).remove(0);
		let gray = Rgba8([9, 9, 9, 255]);
		assert_eq!(frame.bitmap.pixels, [CLEAR, CLEAR, CLEAR, gray]);
		assert_eq!((frame.x, frame.y, frame.width, frame.height), (1, 1, 1, 1));
		assert_eq!(frame.delay_ms, 0, "a one-frame GIF is a still");
	}

	/// A 2×2 APNG: frame 0 fills red; frame 1 blends 50% blue over the
	/// top-right pixel and disposes to previous; frame 2 replaces the
	/// bottom-left pixel with transparent. `hidden`: an extra default image
	/// (green) that is not part of the animation.
	fn apng_fixture(hidden: bool) -> Vec<u8> {
		let mut out = Vec::new();
		let mut encoder = png::Encoder::new(&mut out, 2, 2);
		encoder.set_color(png::ColorType::Rgba);
		encoder.set_animated(3, 2).unwrap();
		encoder.set_sep_def_img(hidden).unwrap();
		let mut writer = encoder.write_header().unwrap();
		if hidden {
			writer
				.write_image_data(&[0, 255, 0, 255].repeat(4))
				.unwrap();
		}
		writer.set_frame_delay(1, 10).unwrap();
		writer
			.write_image_data(&[255, 0, 0, 255].repeat(4))
			.unwrap();
		writer.set_frame_dimension(1, 1).unwrap();
		writer.set_frame_position(1, 0).unwrap();
		writer.set_blend_op(png::BlendOp::Over).unwrap();
		writer.set_dispose_op(png::DisposeOp::Previous).unwrap();
		writer.set_frame_delay(0, 0).unwrap();
		writer.write_image_data(&[0, 0, 255, 128]).unwrap();
		writer.set_frame_position(0, 1).unwrap();
		writer.set_blend_op(png::BlendOp::Source).unwrap();
		writer.set_dispose_op(png::DisposeOp::None).unwrap();
		writer.set_frame_delay(3, 0).unwrap();
		writer.write_image_data(&[0, 0, 0, 0]).unwrap();
		writer.finish().unwrap();
		out
	}

	#[test]
	fn apng_frames_blend_dispose_and_skip_a_hidden_default_image() {
		for hidden in [false, true] {
			let bytes = apng_fixture(hidden);
			let frames = all(Format::Png, &bytes);
			assert_eq!(frames.len(), 3, "hidden default image: {hidden}");
			assert_eq!(frames[0].bitmap.pixels, [RED; 4]);
			// 50% blue over opaque red.
			assert_eq!(frames[1].bitmap.pixels, [RED, Rgba8([127, 0, 128, 255]), RED, RED]);
			assert_eq!((frames[1].blend, frames[1].dispose), (Blend::Over, Dispose::Previous));
			// Frame 1's pixel restored, frame 2's replaced alpha and all.
			assert_eq!(frames[2].bitmap.pixels, [RED, RED, CLEAR, RED]);
			let delays: Vec<_> = frames.iter().map(|f| f.delay_ms).collect();
			assert_eq!(delays, [100, 100, 30]);
			let decoder = decode_frames(Format::Png, &bytes, Limits::NONE).unwrap();
			assert_eq!((decoder.frame_count(), decoder.plays()), (3, 2));
		}
	}

	#[test]
	fn still_images_are_one_frame() {
		let mut png = Vec::new();
		crate::encode_png(2, 1, &[RED, BLUE], &mut png).unwrap();
		let frames = all(Format::Png, &png);
		assert_eq!(frames.len(), 1);
		assert_eq!(frames[0].bitmap.pixels, [RED, BLUE]);
		assert_eq!((frames[0].delay_ms, frames[0].width, frames[0].height), (0, 2, 1));
	}

	#[test]
	fn the_canvas_is_checked_before_allocating() {
		assert_eq!(
			decode_frames(Format::Gif, gif_fixture(), Limits { pixels: 2, ..Limits::NONE }).err(),
			Some(Error::TooLarge)
		);
		assert_eq!(
			decode_frames(Format::Png, apng_fixture(false), Limits { side: 1, ..Limits::NONE }).err(),
			Some(Error::TooLarge)
		);
	}

	/// The `VP8L` chunk (header and data) of a lossless WebP of `pixels`.
	fn vp8l(w: u32, h: u32, pixels: &[Rgba8]) -> Vec<u8> {
		let mut file = Vec::new();
		image_webp::WebPEncoder::new(&mut file)
			.encode(bytemuck::cast_slice(pixels), w, h, image_webp::ColorType::Rgba8)
			.unwrap();
		file[12..].to_vec()
	}

	fn chunk(fourcc: [u8; 4], data: &[u8]) -> Vec<u8> {
		let mut out = fourcc.to_vec();
		out.extend_from_slice(&(data.len() as u32).to_le_bytes());
		out.extend_from_slice(data);
		if data.len() % 2 == 1 {
			out.push(0);
		}
		out
	}

	fn le24(v: u32) -> [u8; 3] {
		[v as u8, (v >> 8) as u8, (v >> 16) as u8]
	}

	/// An animated 4×2 WebP: `(x, y, w, h, color, delay, flags)` frames.
	fn webp_fixture(frames: &[(u32, u32, u32, u32, Rgba8, u32, u8)]) -> Vec<u8> {
		let mut vp8x = vec![0x10 | 0x02, 0, 0, 0];
		vp8x.extend_from_slice(&le24(3));
		vp8x.extend_from_slice(&le24(1));
		let mut body = b"WEBP".to_vec();
		body.extend(chunk(*b"VP8X", &vp8x));
		body.extend(chunk(*b"ANIM", &[0, 0, 0, 0, 5, 0]));
		for &(x, y, w, h, color, delay, flags) in frames {
			let mut anmf = Vec::new();
			for v in [x / 2, y / 2, w - 1, h - 1, delay] {
				anmf.extend_from_slice(&le24(v));
			}
			anmf.push(flags);
			anmf.extend(vp8l(w, h, &vec![color; (w * h) as usize]));
			body.extend(chunk(*b"ANMF", &anmf));
		}
		let mut out = b"RIFF".to_vec();
		out.extend_from_slice(&(body.len() as u32).to_le_bytes());
		out.extend(body);
		out
	}

	#[test]
	fn webp_frames_composite_and_carry_their_headers() {
		let half_blue = Rgba8([0, 0, 255, 128]);
		let bytes = webp_fixture(&[
			(0, 0, 4, 2, RED, 40, 0b10),      // replace, keep
			(2, 0, 2, 1, half_blue, 0, 0b01), // blend, dispose to background
			(0, 0, 2, 2, BLUE, 30, 0b10),     // replace, keep
		]);
		let decoder = decode_frames(Format::Webp, &bytes, Limits::NONE).unwrap();
		assert_eq!(
			(decoder.frame_count(), decoder.plays(), decoder.width(), decoder.height()),
			(3, 5, 4, 2)
		);
		let frames: Vec<Frame> = decoder.collect::<Result<_, _>>().unwrap();
		assert_eq!(frames[0].bitmap.pixels, [RED; 8]);
		let mixed = frames[1].bitmap.pixels[2];
		assert!(
			mixed.0[0].abs_diff(127) <= 1 && mixed.0[2].abs_diff(128) <= 1 && mixed.0[3] == 255,
			"{mixed:?}"
		);
		assert_eq!(frames[1].bitmap.pixels[..2], [RED, RED]);
		assert_eq!((frames[1].x, frames[1].y, frames[1].width, frames[1].height), (2, 0, 2, 1));
		assert_eq!((frames[1].blend, frames[1].dispose), (Blend::Over, Dispose::Background));
		// Frame 1's region cleared to transparent, then blue on the left.
		assert_eq!(frames[2].bitmap.pixels, [BLUE, BLUE, CLEAR, CLEAR, BLUE, BLUE, RED, RED]);
		let delays: Vec<_> = frames.iter().map(|f| f.delay_ms).collect();
		assert_eq!(delays, [40, 100, 30]);
	}

	#[test]
	fn webp_info_reads_the_animation_headers() {
		let bytes = webp_fixture(&[(0, 0, 4, 2, RED, 40, 0), (0, 0, 2, 2, BLUE, 5, 0)]);
		let info = crate::info(&bytes).unwrap();
		assert_eq!((info.format, info.width, info.height), (Format::Webp, 4, 2));
		assert_eq!(info.color, crate::ColorType::Rgba);
		assert_eq!((info.frames, info.duration_ms, info.plays), (2, 140, 5));
	}

	#[test]
	fn oriented_animations_rotate_frames_and_regions() {
		// The APNG fixture stored rotated: EXIF orientation 6 (90° clockwise).
		let block =
			crate::exif::tests::tiff(true, &[(0x0112, 3, 1, crate::exif::tests::short(true, 6))], &[]);
		let mut out = Vec::new();
		let mut encoder = png::Encoder::new(&mut out, 2, 1);
		encoder.set_color(png::ColorType::Rgba);
		encoder.set_animated(2, 0).unwrap();
		let mut writer = encoder.write_header().unwrap();
		writer.write_chunk(png::chunk::eXIf, &block).unwrap();
		writer
			.write_image_data(&[[255, 0, 0, 255], [0, 0, 255, 255]].concat())
			.unwrap();
		writer.set_frame_dimension(1, 1).unwrap();
		writer.set_frame_position(1, 0).unwrap();
		writer.write_image_data(&[0, 0, 0, 0]).unwrap();
		writer.finish().unwrap();
		let frames = decode_frames(Format::Png, &out, Limits::NONE).unwrap();
		assert_eq!((frames.width(), frames.height()), (1, 2));
		let frames: Vec<Frame> = frames.collect::<Result<_, _>>().unwrap();
		// Stored [R B] shown with R above B; the stored (1, 0) region is the
		// displayed bottom pixel.
		assert_eq!(frames[0].bitmap.pixels, [RED, BLUE]);
		assert_eq!((frames[0].bitmap.width, frames[0].bitmap.height), (1, 2));
		assert_eq!(frames[1].bitmap.pixels, [RED, CLEAR]);
		assert_eq!((frames[1].x, frames[1].y, frames[1].width, frames[1].height), (0, 1, 1, 1));
	}

	#[test]
	fn frames_over_shared_bytes_can_cross_threads() {
		fn send<T: Send>(_: &T) {}
		let bytes: std::sync::Arc<[u8]> = gif_fixture().into();
		let frames = decode_frames(Format::Gif, bytes, Limits::NONE).unwrap();
		send(&frames);
		let count = aiden_thread::Builder::new("frames-count", aiden_thread::Qos::User)
			.spawn(move || frames.count())
			.unwrap()
			.join()
			.unwrap();
		assert_eq!(count, 4);
	}

	#[test]
	fn over_matches_the_straight_alpha_formula() {
		assert_eq!(over(RED, CLEAR), RED);
		assert_eq!(over(CLEAR, Rgba8([10, 20, 30, 40])), Rgba8([10, 20, 30, 40]));
		// Half over half: alpha 0.75, color weighted 2:1 toward the source.
		let out = over(Rgba8([0, 0, 0, 128]), Rgba8([255, 255, 255, 128]));
		assert_eq!(out.0[3], 192);
		assert!(out.0[0].abs_diff(170) <= 1, "{out:?}");
	}

	#[test]
	fn truncated_animations_error_instead_of_panicking() {
		for bytes in [gif_fixture(), apng_fixture(true)] {
			let format = Format::sniff(&bytes).unwrap();
			for len in 0..bytes.len() {
				if let Ok(frames) = decode_frames(format, &bytes[..len], Limits::NONE) {
					for frame in frames {
						if frame.is_err() {
							break;
						}
					}
				}
			}
		}
	}
}
