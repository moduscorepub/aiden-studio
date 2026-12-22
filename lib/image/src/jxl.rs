//! JPEG XL: stills and animations through `jxl-oxide` (bare codestreams and
//! `ISO-BMFF` containers).
//!
//! [`info`] parses the headers and container boxes (`Exif`, ICC) without
//! rendering pixels. [`decode`] checks the header dimensions against [`Limits`]
//! before reading frame data or rendering, converts to straight-alpha sRGB
//! [`Rgba8`], and lets `jxl-oxide` apply the codestream's orientation.
//! [`Animation`] renders keyframes lazily for [`crate::Frames`].

use jxl_oxide::{
	AuxBoxData, EnumColourEncoding, InitializeResult, JxlImage, PixelFormat, Render,
	RenderingIntent,
	color::{ColourEncoding, ColourSpace, TransferFunction, WhitePoint},
	frame::BlendMode,
};
use aiden_color::Rgba8;

use crate::{
	Bitmap, Blend, ColorType, Error, Format, Info, Limits, Orientation, PixelRect, decode::admit,
	exif, icc, info::still, malformed, playable_delay,
};

/// Bare JPEG XL codestream magic (`ff 0a`).
const CODESTREAM_SIG: [u8; 2] = [0xff, 0x0a];

/// `ISO-BMFF` JPEG XL container signature box (`JXL `).
const CONTAINER_SIG: [u8; 12] =
	[0x00, 0x00, 0x00, 0x0c, b'J', b'X', b'L', b' ', 0x0d, 0x0a, 0x87, 0x0a];

/// Whether `bytes` start with a JPEG XL codestream or container signature.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(&CODESTREAM_SIG) || bytes.starts_with(&CONTAINER_SIG)
}

/// Parses the JPEG XL header, checks `limits` against its stored dimensions
/// before feeding frame payloads, and loads all remaining codestream frames
/// and container boxes.
fn open(bytes: &[u8], limits: Option<Limits>) -> Result<JxlImage, Error> {
	let mut uninit = JxlImage::builder().build_uninit();
	let mut rest = bytes;
	let mut chunk_size = 32usize;
	let mut image = loop {
		if rest.is_empty() {
			return Err(malformed("truncated JPEG XL header"));
		}
		let take = rest.len().min(chunk_size);
		let consumed = uninit.feed_bytes(&rest[..take]).map_err(malformed)?;
		if consumed == 0 {
			if take == rest.len() {
				return Err(malformed("truncated JPEG XL header"));
			}
			chunk_size = chunk_size.saturating_mul(2).max(take.saturating_add(1));
			continue;
		}
		rest = &rest[consumed..];
		match uninit.try_init().map_err(malformed)? {
			InitializeResult::NeedMoreData(next) => {
				uninit = next;
				chunk_size = chunk_size.saturating_mul(2).min(4096);
			},
			InitializeResult::Initialized(image) => break image,
		}
	};
	if let Some(limits) = limits {
		let size = &image.image_header().size;
		admit(size.width as usize, size.height as usize, limits)?;
	}
	while !rest.is_empty() {
		let consumed = image.feed_bytes(rest).map_err(malformed)?;
		if consumed == 0 {
			break;
		}
		rest = &rest[consumed..];
	}
	image.finalize().map_err(malformed)?;
	Ok(image)
}

/// Requests sRGB output when `jxl-oxide`'s built-in color pipeline can convert
/// without an external CMS, leaving arbitrary embedded ICC profiles (such as
/// CMYK) untouched so [`convert_row`] can handle them directly.
fn request_srgb(image: &mut JxlImage) {
	let meta = &image.image_header().metadata;
	if meta.xyb_encoded {
		let target = if meta.grayscale() {
			EnumColourEncoding::gray_srgb(RenderingIntent::Relative)
		} else {
			EnumColourEncoding::srgb(RenderingIntent::Relative)
		};
		image.request_color_encoding(target);
	} else if let ColourEncoding::Enum(enc) = &meta.colour_encoding
		&& enc.tf != TransferFunction::Unknown
	{
		match enc.colour_space {
			ColourSpace::Rgb if !enc.is_srgb() => {
				image.request_color_encoding(EnumColourEncoding::srgb(enc.rendering_intent));
			},
			ColourSpace::Grey
				if !(enc.white_point == WhitePoint::D65 && enc.tf == TransferFunction::Srgb) =>
			{
				image.request_color_encoding(EnumColourEncoding::gray_srgb(enc.rendering_intent));
			},
			_ => {},
		}
	}
}

/// Converts a JPEG XL frame duration in ticks to ms as browsers play it.
const fn frame_delay_ms(ticks: u32, tps_num: u32, tps_den: u32) -> u32 {
	if tps_num == 0 {
		return playable_delay(0);
	}
	let num = (ticks as u128) * 1000 * (tps_den as u128);
	let den = tps_num as u128;
	let ms = (num + den / 2) / den;
	let ms = if ms > u32::MAX as u128 {
		u32::MAX
	} else {
		ms as u32
	};
	playable_delay(ms)
}

/// Reads a JPEG XL image's metadata from its headers without rendering pixels.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let image = open(bytes, None)?;
	let header = image.image_header();
	let meta = &header.metadata;
	let depth = u8::try_from(meta.bit_depth.bits_per_sample())
		.unwrap_or(32)
		.clamp(1, 32);
	let has_black = image.pixel_format().has_black() || meta.ec_info.iter().any(|ec| ec.is_black());
	let color = if has_black {
		ColorType::Cmyk
	} else {
		match image.pixel_format() {
			PixelFormat::Gray => ColorType::Gray,
			PixelFormat::Graya => ColorType::GrayAlpha,
			PixelFormat::Rgb => ColorType::Rgb,
			PixelFormat::Rgba => ColorType::Rgba,
			PixelFormat::Cmyk | PixelFormat::Cmyka => ColorType::Cmyk,
		}
	};
	let mut info = still(Format::Jxl, header.size.width, header.size.height, depth, color);
	info.orientation = Orientation::from_exif(meta.orientation as u16).unwrap_or_default();
	info.icc = match image.original_icc() {
		Some(profile) => Some(icc::name(profile).unwrap_or_default()),
		None => icc::name(&image.rendered_icc()),
	};
	if let Ok(AuxBoxData::Data(raw_exif)) = image.aux_boxes().first_exif() {
		let offset = raw_exif.tiff_header_offset() as usize;
		if let Some(block) = raw_exif.payload().get(offset..) {
			let parsed = exif::parse(block);
			info.density = parsed.density;
			info.exif = parsed.fields;
		}
	}
	if let Some(animation) = &meta.animation {
		let keyframes = image.num_loaded_keyframes();
		if keyframes > 1 {
			info.frames = u32::try_from(keyframes).unwrap_or(u32::MAX);
			info.plays = animation.num_loops;
			for idx in 0..keyframes {
				if let Some(frame_header) = image.frame_header(idx) {
					let delay = frame_delay_ms(
						frame_header.duration,
						animation.tps_numerator,
						animation.tps_denominator,
					);
					info.duration_ms = info.duration_ms.saturating_add(delay);
				}
			}
		}
	}
	Ok(info)
}

/// Decodes the first frame of a JPEG XL image into straight-alpha sRGB
/// [`Rgba8`] pixels, upright (orientation already applied by `jxl-oxide`).
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let mut image = open(bytes, Some(limits))?;
	request_srgb(&mut image);
	let render = image.render_frame(0).map_err(malformed)?;
	let mut scratch = Vec::new();
	let mut bitmap = Bitmap::default();
	render_into(&image, &render, limits, &mut scratch, &mut bitmap)?;
	Ok(bitmap)
}

/// Animated JPEG XL frame decoder for [`crate::Frames`].
pub struct Animation {
	image:   JxlImage,
	tps_num: u32,
	tps_den: u32,
	limits:  Limits,
	scratch: Vec<f32>,
}

impl Animation {
	/// Opens an animated JPEG XL image after checking `limits` against its
	/// header.
	pub fn new(bytes: &[u8], limits: Limits) -> Result<Self, Error> {
		let mut image = open(bytes, Some(limits))?;
		request_srgb(&mut image);
		let (tps_num, tps_den) = image
			.image_header()
			.metadata
			.animation
			.as_ref()
			.map_or((1000, 1), |anim| (anim.tps_numerator, anim.tps_denominator));
		Ok(Self { image, tps_num, tps_den, limits, scratch: Vec::new() })
	}

	/// Renders keyframe `index` into `bitmap` (upright, reusing its pixel
	/// buffer) and returns `(delay_ms, blend, rect)`.
	pub fn step(
		&mut self,
		index: usize,
		bitmap: &mut Bitmap,
	) -> Result<(u32, Blend, PixelRect), Error> {
		let render = self.image.render_frame(index).map_err(malformed)?;
		render_into(&self.image, &render, self.limits, &mut self.scratch, bitmap)?;
		let delay_ms = frame_delay_ms(render.duration(), self.tps_num, self.tps_den);
		let blend = match self.image.frame_header(index).map(|h| h.blending_info.mode) {
			Some(BlendMode::Replace) | None => Blend::Source,
			Some(_) => Blend::Over,
		};
		let rect = PixelRect::new(0, 0, bitmap.width, bitmap.height);
		Ok((delay_ms, blend, rect))
	}
}

/// Streams a rendered frame row-by-row into `bitmap` as straight-alpha
/// [`Rgba8`], reusing `scratch` and `bitmap.pixels`.
fn render_into(
	image: &JxlImage,
	render: &Render,
	limits: Limits,
	scratch: &mut Vec<f32>,
	bitmap: &mut Bitmap,
) -> Result<(), Error> {
	let mut stream = render.stream();
	let (width, height) = admit(stream.width() as usize, stream.height() as usize, limits)?;
	let channels = stream.channels() as usize;
	let row_len = (width as usize)
		.checked_mul(channels)
		.ok_or(Error::TooLarge)?;
	let total = (width as usize)
		.checked_mul(height as usize)
		.ok_or(Error::TooLarge)?;
	if row_len == 0 {
		return Err(malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")));
	}
	let format = image.pixel_format();
	let meta = &image.image_header().metadata;
	let associated = meta
		.alpha()
		.and_then(|idx| meta.ec_info.get(idx))
		.and_then(|ec| ec.alpha_associated())
		.unwrap_or(false);
	scratch.resize(row_len, 0.0);
	bitmap.pixels.clear();
	bitmap.pixels.reserve(total);
	bitmap.width = width;
	bitmap.height = height;
	for _ in 0..height {
		let written = stream.write_to_buffer(scratch);
		if written != row_len {
			return Err(malformed(aiden_i18n::tr!(
				"error.decoded_pixels_do_not_match_the_image_size"
			)));
		}
		convert_row(format, channels, associated, scratch, &mut bitmap.pixels)?;
	}
	Ok(())
}

/// Converts one interleaved float scanline to straight-alpha [`Rgba8`].
fn convert_row(
	format: PixelFormat,
	channels: usize,
	associated: bool,
	row: &[f32],
	out: &mut Vec<Rgba8>,
) -> Result<(), Error> {
	match (format, channels) {
		(_, 1) => {
			for &l in row {
				let v = sample_u8(l);
				out.push(Rgba8::new(v, v, v, 255));
			}
		},
		(_, 2) => {
			for &[l, a] in row.as_chunks::<2>().0 {
				let a = a.clamp(0.0, 1.0);
				let v = sample_u8(straight(l, a, associated));
				out.push(Rgba8::new(v, v, v, sample_u8(a)));
			}
		},
		(_, 3) => {
			for &[r, g, b] in row.as_chunks::<3>().0 {
				out.push(Rgba8::new(sample_u8(r), sample_u8(g), sample_u8(b), 255));
			}
		},
		// Without an external CMS, `jxl-oxide` leaves CMYK channels in their
		// inverted-ink representation (`0.0` = full ink, `1.0` = no ink).
		(PixelFormat::Cmyk, 4) => {
			for &[c, m, y, k] in row.as_chunks::<4>().0 {
				let (c, m, y, k) =
					(c.clamp(0.0, 1.0), m.clamp(0.0, 1.0), y.clamp(0.0, 1.0), k.clamp(0.0, 1.0));
				out.push(Rgba8::new(sample_u8(c * k), sample_u8(m * k), sample_u8(y * k), 255));
			}
		},
		(_, 4) => {
			for &[r, g, b, a] in row.as_chunks::<4>().0 {
				let a = a.clamp(0.0, 1.0);
				out.push(Rgba8::new(
					sample_u8(straight(r, a, associated)),
					sample_u8(straight(g, a, associated)),
					sample_u8(straight(b, a, associated)),
					sample_u8(a),
				));
			}
		},
		(PixelFormat::Cmyka, 5) => {
			for &[c, m, y, k, a] in row.as_chunks::<5>().0 {
				let a = a.clamp(0.0, 1.0);
				let (c, m, y, k) =
					(c.clamp(0.0, 1.0), m.clamp(0.0, 1.0), y.clamp(0.0, 1.0), k.clamp(0.0, 1.0));
				out.push(Rgba8::new(
					sample_u8(straight(c * k, a, associated)),
					sample_u8(straight(m * k, a, associated)),
					sample_u8(straight(y * k, a, associated)),
					sample_u8(a),
				));
			}
		},
		_ => {
			return Err(malformed(format!(
				"unsupported JPEG XL channel layout ({format:?}, {channels})"
			)));
		},
	}
	Ok(())
}

/// Unpremultiplies `color` by `alpha` when the image stores associated alpha.
const fn straight(color: f32, alpha: f32, associated: bool) -> f32 {
	if !associated {
		color
	} else if alpha > 0.0 {
		color / alpha
	} else {
		0.0
	}
}

/// Quantizes a normalized float sample (`0.0..=1.0`) to `0..=255`.
const fn sample_u8(value: f32) -> u8 {
	(value * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Frame, decode as decode_image, decode_frames, info as read_info};

	const RED: Rgba8 = Rgba8([255, 0, 0, 255]);
	const GREEN: Rgba8 = Rgba8([0, 255, 0, 255]);
	const BLUE: Rgba8 = Rgba8([0, 0, 255, 255]);

	/// LSB-first bitstream writer matching JPEG XL's bitstream order.
	struct BitWriter {
		bytes: Vec<u8>,
		cur:   u8,
		bits:  u8,
	}

	impl BitWriter {
		const fn new() -> Self {
			Self { bytes: Vec::new(), cur: 0, bits: 0 }
		}

		fn write(&mut self, count: usize, value: u32) {
			for i in 0..count {
				let bit = ((value >> i) & 1) as u8;
				self.cur |= bit << self.bits;
				self.bits += 1;
				if self.bits == 8 {
					self.bytes.push(self.cur);
					self.cur = 0;
					self.bits = 0;
				}
			}
		}

		fn write_bool(&mut self, value: bool) {
			self.write(1, u32::from(value));
		}

		fn zero_pad_to_byte(&mut self) {
			if self.bits != 0 {
				self.bytes.push(self.cur);
				self.cur = 0;
				self.bits = 0;
			}
		}

		fn finish(mut self) -> Vec<u8> {
			self.zero_pad_to_byte();
			self.bytes
		}
	}

	fn write_size_dim(bits: &mut BitWriter, v: u32) {
		let n = v - 1;
		if n < (1 << 9) {
			bits.write(2, 0);
			bits.write(9, n);
		} else if n < (1 << 13) {
			bits.write(2, 1);
			bits.write(13, n);
		} else if n < (1 << 18) {
			bits.write(2, 2);
			bits.write(18, n);
		} else {
			bits.write(2, 3);
			bits.write(30, n);
		}
	}

	fn write_alphabet_size(bits: &mut BitWriter, count: u32) {
		if count == 1 {
			bits.write_bool(false);
		} else {
			bits.write_bool(true);
			let n = (count - 1).ilog2();
			bits.write(4, n);
			bits.write(n as usize, count - 1 - (1 << n));
		}
	}

	/// Encodes one lossless 8-bit Modular frame whose planar channel samples
	/// use at most 4 distinct byte values (`width, height <= 256`).
	fn encode_modular_frame(
		channels: &[&[u8]],
		num_extra: usize,
		duration: Option<u32>,
		is_last: bool,
	) -> Vec<u8> {
		// Group payload: LfChannelDequantization + GlobalModular.
		let mut group = BitWriter::new();
		// LfChannelDequantization: all_default = true.
		group.write_bool(true);
		// GlobalModular: has_global_ma_config = false.
		group.write_bool(false);
		// ModularHeader: use_global_tree = false, default_wp = true,
		// nb_transforms = 0.
		group.write_bool(false);
		group.write_bool(true);
		group.write(2, 0);
		// Local MaConfig -> tree_decoder (num_dist = 6, single symbol 0):
		// lz77 = false, simple clusters (nbits = 0), prefix code, split_exponent
		// = 15, count = 1.
		group.write_bool(false);
		group.write_bool(true);
		group.write(2, 0);
		group.write_bool(true);
		group.write(4, 15);
		group.write_bool(false);
		// Local MaConfig -> pixel decoder (num_dist = 1):
		// lz77 = false, clusters omitted for num_dist == 1, prefix code,
		// split_exponent = 15.
		group.write_bool(false);
		group.write_bool(true);
		group.write(4, 15);

		// Pack signed 8-bit samples (`v -> 2 * v`) and collect distinct symbols.
		let mut syms: Vec<u32> = channels
			.iter()
			.flat_map(|ch| ch.iter().map(|&v| u32::from(v) * 2))
			.collect();
		syms.sort_unstable();
		syms.dedup();
		assert!(syms.len() <= 4, "synthetic encoder supports at most 4 distinct sample values");

		match syms.len() {
			0 => write_alphabet_size(&mut group, 1),
			1 if syms[0] == 0 => write_alphabet_size(&mut group, 1),
			1 => {
				let s0 = syms[0];
				let alpha = s0 + 1;
				let abits = alpha.next_power_of_two().trailing_zeros() as usize;
				write_alphabet_size(&mut group, alpha);
				group.write(2, 1); // hskip = 1 (simple)
				group.write(2, 0); // nsym = 1
				group.write(abits, s0);
			},
			2 => {
				let (s0, s1) = (syms[0], syms[1]);
				let alpha = s1 + 1;
				let abits = alpha.next_power_of_two().trailing_zeros() as usize;
				write_alphabet_size(&mut group, alpha);
				group.write(2, 1); // hskip = 1 (simple)
				group.write(2, 1); // nsym = 2
				group.write(abits, s0);
				group.write(abits, s1);
				for ch in channels {
					for &v in *ch {
						let sym = u32::from(v) * 2;
						group.write(1, u32::from(sym == s1));
					}
				}
			},
			3 | 4 => {
				if syms.len() == 3 {
					let pad = (0u32..4).find(|v| !syms.contains(v)).unwrap();
					syms.push(pad);
					syms.sort_unstable();
				}
				let alpha = syms[3] + 1;
				let abits = alpha.next_power_of_two().trailing_zeros() as usize;
				write_alphabet_size(&mut group, alpha);
				group.write(2, 1); // hskip = 1 (simple)
				group.write(2, 3); // nsym = 4
				for &s in &syms {
					group.write(abits, s);
				}
				group.write_bool(false); // tree_selector = 0 ([2, 2, 2, 2])
				const CODES: [u32; 4] = [0b00, 0b10, 0b01, 0b11];
				for ch in channels {
					for &v in *ch {
						let sym = u32::from(v) * 2;
						let idx = syms.iter().position(|&s| s == sym).unwrap();
						group.write(2, CODES[idx]);
					}
				}
			},
			_ => unreachable!(),
		}
		let group_bytes = group.finish();

		// FrameHeader + TOC + group_bytes.
		let mut frame = BitWriter::new();
		frame.write_bool(false); // all_default = false
		frame.write(2, 0); // frame_type = RegularFrame
		frame.write(1, 1); // encoding = Modular
		frame.write(2, 0); // flags = U64(0)
		frame.write_bool(false); // do_ycbcr = false
		frame.write(2, 0); // upsampling = 1
		for _ in 0..num_extra {
			frame.write(2, 0); // ec_upsampling = 1
		}
		frame.write(2, 1); // group_size_shift = 1 (group_dim = 256)
		frame.write(2, 0); // passes.num_passes = 1
		frame.write_bool(false); // have_crop = false
		frame.write(2, 0); // blending_info.mode = Replace
		for _ in 0..num_extra {
			frame.write(2, 0); // ec_blending_info.mode = Replace
		}
		if let Some(ticks) = duration {
			match ticks {
				0 => frame.write(2, 0),
				1 => frame.write(2, 1),
				2..=255 => {
					frame.write(2, 2);
					frame.write(8, ticks);
				},
				_ => {
					frame.write(2, 3);
					frame.write(32, ticks);
				},
			}
		}
		frame.write_bool(is_last);
		if !is_last {
			frame.write(2, 0); // save_as_reference = 0
			if duration.unwrap_or(0) == 0 {
				frame.write_bool(false); // save_before_ct = false
			}
		}
		frame.write(2, 0); // name = ""
		// restoration_filter: all_default = false, gab = disabled, epf = 0,
		// extensions = 0.
		frame.write_bool(false);
		frame.write_bool(false);
		frame.write(2, 0);
		frame.write(2, 0);
		frame.write(2, 0); // frame extensions = U64(0)

		// TOC (single entry: permuted = false, zero-pad, size, zero-pad).
		frame.write_bool(false);
		frame.zero_pad_to_byte();
		assert!(group_bytes.len() < 1024);
		frame.write(2, 0);
		frame.write(10, group_bytes.len() as u32);
		frame.zero_pad_to_byte();

		let mut out = frame.finish();
		out.extend_from_slice(&group_bytes);
		out
	}

	/// Encodes a complete bare JPEG XL codestream (lossless 8-bit Modular).
	fn encode_jxl(
		width: u32,
		height: u32,
		grayscale: bool,
		has_alpha: bool,
		orientation: u32,
		animation: Option<(u32, u32)>, // (tps_selector: 0 => 100, 1 => 1000; num_loops)
		frames: &[(&[&[u8]], Option<u32>)],
	) -> Vec<u8> {
		let mut bits = BitWriter::new();
		bits.write(16, 0x0aff); // signature
		// SizeHeader: div8 = false, height, ratio = 0, width.
		bits.write_bool(false);
		write_size_dim(&mut bits, height);
		bits.write(3, 0);
		write_size_dim(&mut bits, width);

		// ImageMetadata: all_default = false.
		bits.write_bool(false);
		let extra_fields = orientation != 1 || animation.is_some();
		bits.write_bool(extra_fields);
		if extra_fields {
			bits.write(3, orientation - 1);
			bits.write_bool(false); // have_intr_size
			bits.write_bool(false); // have_preview
			bits.write_bool(animation.is_some()); // have_animation
			if let Some((tps_sel, num_loops)) = animation {
				bits.write(2, tps_sel); // tps_numerator: 0 => 100, 1 => 1000
				bits.write(2, 0); // tps_denominator: 0 => 1
				if num_loops == 0 {
					bits.write(2, 0);
				} else if num_loops < 8 {
					bits.write(2, 1);
					bits.write(3, num_loops);
				} else {
					bits.write(2, 2);
					bits.write(16, num_loops);
				}
				bits.write_bool(false); // have_timecodes
			}
		}
		// BitDepth: float_sample = false, 8-bit integer (selector 0).
		bits.write_bool(false);
		bits.write(2, 0);
		bits.write_bool(true); // modular_16bit_buffers
		// num_extra + ec_info.
		if has_alpha {
			bits.write(2, 1); // 1 extra channel
			bits.write_bool(true); // default_alpha_channel (straight 8-bit alpha)
		} else {
			bits.write(2, 0);
		}
		bits.write_bool(false); // xyb_encoded = false
		if grayscale {
			bits.write_bool(false); // all_default = false
			bits.write_bool(false); // want_icc = false
			bits.write(2, 1); // ColourSpace::Grey
			bits.write(2, 1); // WhitePoint::D65
			bits.write_bool(false); // TransferFunction has_gamma = false
			bits.write(2, 2); // TransferFunction::Srgb (13 = 2 + 11)
			bits.write(4, 11);
			bits.write(2, 1); // RenderingIntent::Relative
		} else {
			bits.write_bool(true); // ColourEncoding::all_default = sRGB
		}
		if extra_fields {
			bits.write_bool(true); // ToneMapping::all_default
		}
		bits.write(2, 0); // Extensions = U64(0)
		bits.write_bool(true); // default_m = true

		let mut out = bits.finish();
		let num_extra = usize::from(has_alpha);
		for (idx, &(channels, duration)) in frames.iter().enumerate() {
			let is_last = idx + 1 == frames.len();
			out.extend_from_slice(&encode_modular_frame(channels, num_extra, duration, is_last));
		}
		out
	}

	/// Wraps `codestream` in an `ISO-BMFF` JPEG XL container with an optional
	/// `Exif` box (TIFF payload prefixed by its 4-byte offset `0`).
	fn container_of(codestream: &[u8], exif_tiff: Option<&[u8]>) -> Vec<u8> {
		let mut out = CONTAINER_SIG.to_vec();
		// ftyp box
		out.extend_from_slice(&20u32.to_be_bytes());
		out.extend_from_slice(b"ftypjxl \0\0\0\0jxl ");
		// jxlc box
		out.extend_from_slice(&((8 + codestream.len()) as u32).to_be_bytes());
		out.extend_from_slice(b"jxlc");
		out.extend_from_slice(codestream);
		// Optional trailing Exif box
		if let Some(tiff) = exif_tiff {
			let payload_len = 4 + tiff.len();
			out.extend_from_slice(&((8 + payload_len) as u32).to_be_bytes());
			out.extend_from_slice(b"Exif");
			out.extend_from_slice(&0u32.to_be_bytes());
			out.extend_from_slice(tiff);
		}
		out
	}

	#[test]
	fn sniffs_codestream_and_container_and_rejects_wrong_magic() {
		let bare = encode_jxl(1, 1, false, false, 1, None, &[(&[&[255], &[0], &[0]], None)]);
		let boxed = container_of(&bare, None);
		assert_eq!(Format::sniff(&bare), Some(Format::Jxl));
		assert_eq!(Format::sniff(&boxed), Some(Format::Jxl));
		assert!(!sniff(b"not a jxl"));
		assert!(!sniff(b"\xff\xd8\xff"));
		assert!(!sniff(b"\x00\x00\x00\x0cJXL "));
		assert!(matches!(
			decode_image(Format::Jxl, b"not a jxl", Limits::NONE),
			Err(Error::Malformed(_))
		));
		assert!(matches!(crate::info::read(Format::Jxl, b"not a jxl"), Err(Error::Malformed(_))));
	}

	#[test]
	fn decodes_still_rgb_rgba_and_grayscale_pixels() {
		// 2×1 RGB: [red, blue].
		let rgb =
			encode_jxl(2, 1, false, false, 1, None, &[(&[&[255, 0], &[0, 0], &[0, 255]], None)]);
		let meta = read_info(&rgb).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Jxl, 2, 1));
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgb));
		assert_eq!((meta.frames, meta.duration_ms, meta.plays), (1, 0, 1));
		assert!(meta.icc.is_some());
		let bitmap = decode_image(Format::Jxl, &rgb, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (2, 1));
		assert_eq!(bitmap.pixels, [RED, BLUE]);

		// 2×1 RGBA with straight semi-transparent alpha.
		let rgba = encode_jxl(2, 1, false, true, 1, None, &[(
			&[&[255, 0], &[0, 0], &[0, 255], &[128, 0]],
			None,
		)]);
		let meta = read_info(&rgba).unwrap();
		assert_eq!((meta.color, meta.depth), (ColorType::Rgba, 8));
		let bitmap = decode_image(Format::Jxl, &rgba, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, [Rgba8([255, 0, 0, 128]), Rgba8([0, 0, 255, 0])]);

		// 2×1 Grayscale.
		let gray = encode_jxl(2, 1, true, false, 1, None, &[(&[&[40, 200]], None)]);
		let meta = read_info(&gray).unwrap();
		assert_eq!((meta.color, meta.depth), (ColorType::Gray, 8));
		let bitmap = decode_image(Format::Jxl, &gray, Limits::NONE).unwrap();
		assert_eq!(bitmap.pixels, [Rgba8([40, 40, 40, 255]), Rgba8([200, 200, 200, 255])]);
	}

	#[test]
	fn container_exif_and_orientation_are_applied() {
		// Stored 2×1 [red, blue] with orientation 6 (rotate 90° clockwise): 1×2,
		// red above blue.
		let codestream =
			encode_jxl(2, 1, false, false, 6, None, &[(&[&[255, 0], &[0, 0], &[0, 255]], None)]);
		let tiff = crate::exif::tests::tiff(
			true,
			&[
				(0x010f, 2, 6, crate::exif::tests::ascii("Leica")),
				(0x0110, 2, 4, crate::exif::tests::ascii("M11")),
				(0x011a, 5, 1, crate::exif::tests::rational(true, 144, 1)),
			],
			&[],
		);
		let bytes = container_of(&codestream, Some(&tiff));
		let meta = read_info(&bytes).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.orientation),
			(Format::Jxl, 1, 2, Orientation::Rotate90)
		);
		assert_eq!(meta.density, Some(144.0));
		assert_eq!(meta.exif, [("Camera", "Leica M11".to_owned())]);

		let bitmap = decode_image(Format::Jxl, &bytes, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (1, 2));
		assert_eq!(bitmap.pixels, [RED, BLUE]);
	}

	#[test]
	fn animated_jxl_decodes_all_frames_with_delays_and_loops() {
		// 2×2 RGB animation: 3 frames (red, green, blue), TPS = 100/1,
		// delays [5, 1, 20] ticks => [50, 10, 200] ms => [50, 100, 200] ms
		// after `playable_delay`, 2 loops.
		let bytes = encode_jxl(2, 2, false, false, 1, Some((0, 2)), &[
			(&[&[255; 4], &[0; 4], &[0; 4]], Some(5)),
			(&[&[0; 4], &[255; 4], &[0; 4]], Some(1)),
			(&[&[0; 4], &[0; 4], &[255; 4]], Some(20)),
		]);
		let meta = read_info(&bytes).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Jxl, 2, 2));
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgb));
		assert_eq!((meta.frames, meta.duration_ms, meta.plays), (3, 350, 2));

		let decoder = decode_frames(Format::Jxl, &bytes, Limits::NONE).unwrap();
		assert_eq!(
			(decoder.frame_count(), decoder.plays(), decoder.width(), decoder.height()),
			(3, 2, 2, 2)
		);
		let frames: Vec<Frame> = decoder.collect::<Result<_, _>>().unwrap();
		assert_eq!(frames.len(), 3);
		assert_eq!(frames[0].bitmap.pixels, [RED; 4]);
		assert_eq!(frames[1].bitmap.pixels, [GREEN; 4]);
		assert_eq!(frames[2].bitmap.pixels, [BLUE; 4]);
		let delays: Vec<u32> = frames.iter().map(|f| f.delay_ms).collect();
		assert_eq!(delays, [50, 100, 200]);

		// Verify `next_into` buffer reuse and `Send` over shared bytes.
		fn assert_send<T: Send>(_: &T) {}
		let shared: std::sync::Arc<[u8]> = bytes.into();
		let mut iter = decode_frames(Format::Jxl, shared, Limits::NONE).unwrap();
		assert_send(&iter);
		let mut slot = Frame::default();
		iter.next_into(&mut slot).unwrap().unwrap();
		let ptr = slot.bitmap.pixels.as_ptr();
		while let Some(res) = iter.next_into(&mut slot) {
			res.unwrap();
			assert_eq!(slot.bitmap.pixels.as_ptr(), ptr);
		}
	}

	#[test]
	fn limits_reject_oversized_headers_before_rendering() {
		let bytes =
			encode_jxl(4, 2, false, false, 1, None, &[(&[&[255; 8], &[0; 8], &[0; 8]], None)]);
		assert!(decode_image(Format::Jxl, &bytes, Limits { side: 4, pixels: 8 }).is_ok());
		assert_eq!(
			decode_image(Format::Jxl, &bytes, Limits { side: 3, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode_image(Format::Jxl, &bytes, Limits { pixels: 7, ..Limits::NONE }),
			Err(Error::TooLarge)
		);

		// Header-only codestream claiming 10000×10000: rejected at header check
		// without frame data or pixel allocation.
		let mut huge = BitWriter::new();
		huge.write(16, 0x0aff);
		huge.write_bool(false);
		write_size_dim(&mut huge, 10_000);
		huge.write(3, 0);
		write_size_dim(&mut huge, 10_000);
		huge.write_bool(true); // ImageMetadata::all_default = true
		huge.write_bool(true); // default_m = true
		let huge = huge.finish();
		assert_eq!(decode_image(Format::Jxl, &huge, Limits::EMBEDDED), Err(Error::TooLarge));
		assert_eq!(decode_frames(Format::Jxl, &huge, Limits::EMBEDDED).err(), Some(Error::TooLarge));
	}

	#[test]
	fn truncated_inputs_fail_without_panicking() {
		let still_bytes =
			encode_jxl(2, 1, false, false, 1, None, &[(&[&[255, 0], &[0, 0], &[0, 255]], None)]);
		let anim_bytes = container_of(
			&encode_jxl(2, 2, false, false, 1, Some((0, 0)), &[
				(&[&[255; 4], &[0; 4], &[0; 4]], Some(5)),
				(&[&[0; 4], &[0; 4], &[255; 4]], Some(5)),
			]),
			None,
		);
		for len in 0..still_bytes.len() {
			assert!(
				matches!(
					decode_image(Format::Jxl, &still_bytes[..len], Limits::NONE),
					Err(Error::Malformed(_))
				),
				"truncated prefix {len} should fail decode"
			);
			let _ = crate::info::read(Format::Jxl, &still_bytes[..len]);
		}
		for len in 0..anim_bytes.len() {
			let _ = crate::info::read(Format::Jxl, &anim_bytes[..len]);
			let _ = decode_image(Format::Jxl, &anim_bytes[..len], Limits::NONE);
			if let Ok(frames) = decode_frames(Format::Jxl, &anim_bytes[..len], Limits::NONE) {
				for frame in frames {
					if frame.is_err() {
						break;
					}
				}
			}
		}
	}
}
