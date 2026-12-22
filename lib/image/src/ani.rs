//! ANI (Windows animated cursor): a RIFF `ACON` container holding an `anih`
//! header, optional per-step `rate` (in jiffies, 1/60 s) and `seq ` frame
//! index tables, and a `LIST` (`fram`) of `icon` chunks (each an ICO, CUR or
//! DIB frame).

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
	playable_delay,
};

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start with a RIFF `ACON` header.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"ACON"
}

/// Converts ANI jiffies (1/60 s) to a playable delay in milliseconds.
const fn jiffies_to_ms(jiffies: u32) -> u32 {
	let ms = (jiffies as u64 * 1000) / 60;
	let clamped = if ms > u32::MAX as u64 {
		u32::MAX
	} else {
		ms as u32
	};
	playable_delay(clamped)
}

/// Fields read from the 36-byte `anih` (`ANIHEADER`) chunk.
#[derive(Clone, Copy)]
struct Header {
	frames:    u32,
	steps:     u32,
	width:     u32,
	height:    u32,
	disp_rate: u32,
	flags:     u32,
}

/// Parsed ANI container layout: frame byte ranges and per-step playback order.
struct Plan {
	header_width:  u32,
	header_height: u32,
	frames:        Vec<(usize, usize)>,
	steps:         Vec<(usize, u32)>,
}

/// Parses the RIFF `ACON` chunks of `bytes` without decoding any pixels.
fn parse(bytes: &[u8]) -> Result<Plan, Error> {
	if !sniff(bytes) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")));
	}
	let mut header: Option<Header> = None;
	let mut rate: &[u8] = &[];
	let mut seq: &[u8] = &[];
	let mut frames: Vec<(usize, usize)> = Vec::new();

	let mut at = 12usize;
	while bytes.len().saturating_sub(at) >= 8 {
		let head = &bytes[at..at + 8];
		let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
		let start = at + 8;
		let Some(end) = start.checked_add(len).filter(|&end| end <= bytes.len()) else {
			break;
		};
		let data = &bytes[start..end];
		match &head[..4] {
			b"anih" if data.len() >= 36 => {
				let cb_size = u32_le(data, 0).unwrap_or(0);
				if cb_size >= 36 {
					header = Some(Header {
						frames:    u32_le(data, 4).unwrap_or(0),
						steps:     u32_le(data, 8).unwrap_or(0),
						width:     u32_le(data, 12).unwrap_or(0),
						height:    u32_le(data, 16).unwrap_or(0),
						disp_rate: u32_le(data, 28).unwrap_or(0),
						flags:     u32_le(data, 32).unwrap_or(0),
					});
				}
			},
			b"rate" => rate = data,
			b"seq " => seq = data,
			b"LIST" if data.starts_with(b"fram") => {
				let mut sub_at = start + 4;
				while end.saturating_sub(sub_at) >= 8 {
					let sh = &bytes[sub_at..sub_at + 8];
					let slen = u32::from_le_bytes([sh[4], sh[5], sh[6], sh[7]]) as usize;
					let sstart = sub_at + 8;
					let Some(send) = sstart.checked_add(slen).filter(|&send| send <= end) else {
						break;
					};
					if &sh[..4] == b"icon" && sstart < send {
						frames.push((sstart, send));
					}
					sub_at = send.saturating_add(slen & 1);
				}
			},
			_ => {},
		}
		at = end.saturating_add(len & 1);
	}

	let Some(header) = header else {
		return Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")));
	};
	if frames.is_empty() || (header.frames > 0 && frames.len() < header.frames as usize) {
		return Err(malformed(aiden_i18n::tr!("error.the_icon_has_no_images")));
	}

	let use_seq = header.flags & 2 != 0 || !seq.is_empty();
	let seq_count = seq.len() / 4;
	let step_count = if header.steps > 0 {
		header.steps as usize
	} else if use_seq {
		seq_count
	} else {
		frames.len()
	};
	if step_count == 0 {
		return Err(malformed(aiden_i18n::tr!("error.the_icon_has_no_images")));
	}
	if use_seq {
		if seq_count < step_count {
			return Err(malformed(aiden_i18n::tr!("error.the_icon_has_no_images")));
		}
	} else if frames.len() < step_count {
		return Err(malformed(aiden_i18n::tr!("error.the_icon_has_no_images")));
	}

	let rate_count = rate.len() / 4;
	let mut steps = Vec::with_capacity(step_count);
	for i in 0..step_count {
		let frame_idx = if use_seq {
			u32_le(seq, i * 4).unwrap_or(u32::MAX) as usize
		} else {
			i
		};
		if frame_idx >= frames.len() {
			return Err(malformed(aiden_i18n::tr!("error.the_icon_has_no_images")));
		}
		let jiffies = if i < rate_count {
			u32_le(rate, i * 4).unwrap_or(header.disp_rate)
		} else {
			header.disp_rate
		};
		steps.push((frame_idx, jiffies_to_ms(jiffies)));
	}

	Ok(Plan { header_width: header.width, header_height: header.height, frames, steps })
}

/// Whether `data` begins with an ICO or CUR directory header.
fn is_ico_or_cur(data: &[u8]) -> bool {
	data.starts_with(&[0, 0, 1, 0]) || data.starts_with(&[0, 0, 2, 0])
}

/// Reads metadata for one ANI `icon` subchunk.
fn frame_info(data: &[u8]) -> Result<Info, Error> {
	if is_ico_or_cur(data) {
		crate::ico::info_as(Format::Ani, data)
	} else {
		let dib = crate::bmp::dib(data, true)?;
		let (depth, color) = match dib.bpp {
			1 | 2 | 4 | 8 => (dib.bpp as u8, ColorType::Indexed),
			_ => (8, ColorType::Rgba),
		};
		Ok(still(Format::Ani, dib.width, dib.height, depth, color))
	}
}

/// Decodes one ANI `icon` subchunk into straight RGBA8.
fn decode_frame(data: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	if is_ico_or_cur(data) {
		crate::ico::decode(data, limits)
	} else {
		crate::bmp::decode_icon(data, limits)
	}
}

/// An ANI cursor's metadata: first step's canvas, total step count, loop
/// duration in ms, and infinite looping (`plays = 0`) when animated.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let plan = parse(bytes)?;
	let (first_idx, _) = plan.steps[0];
	let (start, end) = plan.frames[first_idx];
	let mut info = frame_info(&bytes[start..end])?;
	info.format = Format::Ani;
	if plan.steps.len() > 1 {
		info.frames = u32::try_from(plan.steps.len()).unwrap_or(u32::MAX);
		info.plays = 0;
		info.duration_ms = plan
			.steps
			.iter()
			.fold(0u32, |sum, &(_, delay)| sum.saturating_add(delay));
	}
	Ok(info)
}

/// Decodes the first frame of an ANI cursor (respecting `seq ` if present).
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let plan = parse(bytes)?;
	if plan.header_width > 0 && plan.header_height > 0 {
		admit(plan.header_width as usize, plan.header_height as usize, limits)?;
	}
	let (first_idx, _) = plan.steps[0];
	let (start, end) = plan.frames[first_idx];
	decode_frame(&bytes[start..end], limits)
}

/// Step-by-step ANI frame decoder backing [`crate::Frames`].
pub struct Decoder<B: AsRef<[u8]>> {
	bytes:  B,
	canvas: (u32, u32),
	limits: Limits,
	frames: Vec<(usize, usize)>,
	steps:  Vec<(usize, u32)>,
}

impl<B: AsRef<[u8]>> Decoder<B> {
	/// Prepares to decode each step of an animated ANI cursor onto `canvas`.
	pub fn new(bytes: B, canvas: (u32, u32), limits: Limits) -> Result<Self, Error> {
		let plan = parse(bytes.as_ref())?;
		if plan.header_width > 0 && plan.header_height > 0 {
			admit(plan.header_width as usize, plan.header_height as usize, limits)?;
		}
		admit(canvas.0 as usize, canvas.1 as usize, limits)?;
		Ok(Self { bytes, canvas, limits, frames: plan.frames, steps: plan.steps })
	}

	/// Decodes step `index` into `out` (reusing its buffer) and returns its
	/// playable delay in milliseconds.
	pub fn step(&self, out: &mut Vec<Rgba8>, index: usize) -> Result<u32, Error> {
		let &(frame_idx, delay_ms) = self
			.steps
			.get(index)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_icon_has_no_images")))?;
		let &(start, end) = self
			.frames
			.get(frame_idx)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_icon_has_no_images")))?;
		let bitmap = decode_frame(&self.bytes.as_ref()[start..end], self.limits)?;
		let (cw, ch) = self.canvas;
		if (bitmap.width, bitmap.height) == (cw, ch) {
			out.clear();
			out.extend_from_slice(&bitmap.pixels);
		} else {
			let (cw, ch) = (cw as usize, ch as usize);
			let (bw, bh) = (bitmap.width as usize, bitmap.height as usize);
			let total = cw.checked_mul(ch).ok_or(Error::TooLarge)?;
			out.clear();
			out.resize(total, Rgba8::TRANSPARENT);
			let copy_w = bw.min(cw);
			let copy_h = bh.min(ch);
			for y in 0..copy_h {
				let src = &bitmap.pixels[y * bw..y * bw + copy_w];
				let dst = &mut out[y * cw..y * cw + copy_w];
				dst.copy_from_slice(src);
			}
		}
		Ok(delay_ms)
	}
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use crate::{Error, Format, Limits, decode, decode_frames, encode_png, info};

	fn riff_chunk(fourcc: [u8; 4], data: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(8 + data.len() + (data.len() & 1));
		out.extend_from_slice(&fourcc);
		out.extend_from_slice(&(data.len() as u32).to_le_bytes());
		out.extend_from_slice(data);
		if data.len() % 2 == 1 {
			out.push(0);
		}
		out
	}

	/// Builds a CUR wrapping a single PNG image of `color`.
	fn cur_png(w: u32, h: u32, color: Rgba8) -> Vec<u8> {
		let mut png = Vec::new();
		encode_png(w, h, &vec![color; (w * h) as usize], &mut png).unwrap();
		let wb = if w == 256 { 0 } else { w as u8 };
		let hb = if h == 256 { 0 } else { h as u8 };
		let mut out = vec![0, 0, 2, 0, 1, 0, wb, hb, 0, 0];
		out.extend_from_slice(&1u16.to_le_bytes()); // hotspot x
		out.extend_from_slice(&1u16.to_le_bytes()); // hotspot y
		out.extend_from_slice(&(png.len() as u32).to_le_bytes());
		out.extend_from_slice(&22u32.to_le_bytes());
		out.extend_from_slice(&png);
		out
	}

	/// Builds an ANI file from `anih` fields, optional `rate`, optional `seq `,
	/// and `icons`.
	fn ani(
		anih_size: (u32, u32),
		n_steps: u32,
		disp_rate: u32,
		rates: Option<&[u32]>,
		seq: Option<&[u32]>,
		icons: &[Vec<u8>],
	) -> Vec<u8> {
		let flags: u32 = 1 | if seq.is_some() { 2 } else { 0 };
		let fields =
			[36u32, icons.len() as u32, n_steps, anih_size.0, anih_size.1, 32, 1, disp_rate, flags];
		let mut anih = Vec::with_capacity(36);
		for v in fields {
			anih.extend_from_slice(&v.to_le_bytes());
		}

		let mut body = b"ACON".to_vec();
		body.extend(riff_chunk(*b"anih", &anih));
		if let Some(rates) = rates {
			let bytes: Vec<u8> = rates.iter().flat_map(|r| r.to_le_bytes()).collect();
			body.extend(riff_chunk(*b"rate", &bytes));
		}
		if let Some(seq) = seq {
			let bytes: Vec<u8> = seq.iter().flat_map(|s| s.to_le_bytes()).collect();
			body.extend(riff_chunk(*b"seq ", &bytes));
		}
		let mut fram = b"fram".to_vec();
		for icon in icons {
			fram.extend(riff_chunk(*b"icon", icon));
		}
		body.extend(riff_chunk(*b"LIST", &fram));

		let mut out = b"RIFF".to_vec();
		out.extend_from_slice(&(body.len() as u32).to_le_bytes());
		out.extend_from_slice(&body);
		out
	}

	#[test]
	fn decodes_animated_ani_with_seq_and_rate() {
		let red = Rgba8::new(255, 0, 0, 255);
		let green = Rgba8::new(0, 255, 0, 255);
		let blue = Rgba8::new(0, 0, 255, 255);
		let icons = vec![cur_png(2, 2, red), cur_png(2, 2, green), cur_png(2, 2, blue)];
		// Sequence plays frame 2 (blue), frame 0 (red), frame 1 (green), frame 0
		// (red). Rates: 6 jiffies = 100 ms, 3 jiffies = 50 ms, 0 jiffies -> 100
		// ms (playable_delay), 12 jiffies = 200 ms.
		let file = ani((0, 0), 4, 6, Some(&[6, 3, 0, 12]), Some(&[2, 0, 1, 0]), &icons);

		assert_eq!(Format::sniff(&file), Some(Format::Ani));
		let meta = info(&file).unwrap();
		assert_eq!(
			(meta.format, meta.width, meta.height, meta.frames, meta.duration_ms, meta.plays),
			(Format::Ani, 2, 2, 4, 450, 0)
		);

		// Still decode respects `seq ` (first step is frame 2 = blue).
		let first = decode(Format::Ani, &file, Limits::NONE).unwrap();
		assert_eq!((first.width, first.height), (2, 2));
		assert_eq!(first.pixels, [blue; 4]);

		// Animated decode yields all 4 steps with exact delays and pixels.
		let decoder = decode_frames(Format::Ani, &file, Limits::NONE).unwrap();
		assert_eq!(
			(decoder.frame_count(), decoder.plays(), decoder.width(), decoder.height()),
			(4, 0, 2, 2)
		);
		let frames: Vec<_> = decoder.collect::<Result<_, _>>().unwrap();
		assert_eq!(frames.len(), 4);
		assert_eq!(frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 50, 100, 200]);
		assert_eq!(frames[0].bitmap.pixels, [blue; 4]);
		assert_eq!(frames[1].bitmap.pixels, [red; 4]);
		assert_eq!(frames[2].bitmap.pixels, [green; 4]);
		assert_eq!(frames[3].bitmap.pixels, [red; 4]);
	}

	#[test]
	fn rejects_limits_truncation_zero_dimensions_and_wrong_magic() {
		let icons = vec![cur_png(4, 4, Rgba8::new(10, 20, 30, 255))];
		let file = ani((4, 4), 1, 6, None, None, &icons);

		// Header limits rejected before decoding.
		assert_eq!(
			decode(Format::Ani, &file, Limits { side: 2, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode_frames(Format::Ani, &file, Limits { pixels: 8, ..Limits::NONE }).err(),
			Some(Error::TooLarge)
		);

		// Large `anih` header dimensions also rejected before decoding frames.
		let huge_header = ani((1000, 1000), 1, 6, None, None, &icons);
		assert_eq!(
			decode(Format::Ani, &huge_header, Limits { side: 64, ..Limits::NONE }),
			Err(Error::TooLarge)
		);

		// Truncated at every prefix fails cleanly without panicking.
		for cut in 0..file.len() {
			assert!(decode(Format::Ani, &file[..cut], Limits::NONE).is_err(), "cut {cut}");
		}

		// Wrong magic.
		assert_eq!(Format::sniff(b"RIFF\0\0\0\0WAVE"), None);
		assert!(decode(Format::Ani, b"RIFF\0\0\0\0WAVE", Limits::NONE).is_err());

		// Out-of-bounds `seq ` index fails.
		let bad_seq = ani((0, 0), 2, 6, None, Some(&[0, 99]), &icons);
		assert!(decode(Format::Ani, &bad_seq, Limits::NONE).is_err());

		// Zero-dimension DIB inside an ANI icon fails.
		let mut zero_dib = vec![0u8; 40];
		zero_dib[0..4].copy_from_slice(&40u32.to_le_bytes());
		let zero_file = ani((0, 0), 1, 6, None, None, &[zero_dib]);
		assert!(decode(Format::Ani, &zero_file, Limits::NONE).is_err());
	}
}
