//! AV1 frames decoded by rav1d, the Rust port of dav1d, through its Rust
//! API: a fresh single-threaded decoder per frame (frame delay 1, film grain
//! applied, only the highest spatial layer of the chosen operating point
//! shown).
//!
//! rav1d is a dependency decoding untrusted data: a panic inside it fails
//! that image rather than the viewer. The panicked decoder is leaked, never
//! dropped halfway through unwinding, since its state is unknown.

use std::{
	mem::ManuallyDrop,
	panic::{AssertUnwindSafe, catch_unwind},
};

use rav1d::{PixelLayout, PlanarImageComponent, Settings, pixel::ChromaLocation};

use super::yuv::{Cicp, Planes, VERTICAL};
use crate::{Error, Limits, decode::admit, malformed};

/// rav1d's message for "try again" (its error type is not nameable).
const AGAIN: &str = "Try again";
/// Rounds of "try again" from both sides tolerated before giving up: rav1d
/// always makes progress, but a broken promise must not hang the decode.
const STALLS: u32 = 64;

/// What every frame of one image is decoded with.
#[derive(Clone, Copy, Debug)]
pub struct Decoder {
	/// The operating point to show (`a1op`), 0–31.
	operating_point:  u8,
	/// The largest frame accepted, in px (rav1d's `frame_size_limit`).
	frame_size_limit: u32,
}

impl Decoder {
	/// A decoder of frames within `limits`, showing `operating_point`.
	pub fn new(limits: Limits, operating_point: u8) -> Self {
		Self {
			operating_point:  if operating_point <= 31 {
				operating_point
			} else {
				0
			},
			// 0 means unlimited: never ask for that.
			frame_size_limit: u32::try_from(limits.pixels).unwrap_or(u32::MAX).max(1),
		}
	}

	/// Decodes the first frame the AV1 temporal unit `data` shows.
	pub fn frame(self, data: &[u8], limits: Limits) -> Result<Planes, Error> {
		if data.is_empty() {
			return Err(malformed(aiden_i18n::tr!("error.an_avif_image_has_no_av1_data")));
		}
		catch_unwind(AssertUnwindSafe(|| self.decode(data, limits))).unwrap_or_else(|_| {
			tracing::debug!("the AV1 decoder panicked");
			Err(malformed(aiden_i18n::tr!("error.the_av1_data_does_not_decode")))
		})
	}

	/// [`Self::frame`] without the panic guard.
	fn decode(self, data: &[u8], limits: Limits) -> Result<Planes, Error> {
		let mut settings = Settings::new();
		settings.set_n_threads(1);
		settings.set_max_frame_delay(1);
		settings.set_apply_grain(true);
		settings.set_all_layers(false);
		settings.set_operating_point(self.operating_point);
		settings.set_frame_size_limit(self.frame_size_limit);
		let decoder = rav1d::Decoder::with_settings(&settings).map_err(|e| failure(e.as_str()))?;
		// Dropped only when no panic is unwinding through it.
		let mut decoder = ManuallyDrop::new(decoder);
		let planes = frame(&mut decoder, data, limits);
		ManuallyDrop::into_inner(decoder);
		planes
	}
}

/// Sends `data` to `decoder` and copies out the first picture it shows.
fn frame(decoder: &mut rav1d::Decoder, data: &[u8], limits: Limits) -> Result<Planes, Error> {
	if let Err(e) = decoder.send_data(Box::from(data), None, None, None)
		&& e.as_str() != AGAIN
	{
		return Err(failure(e.as_str()));
	}
	let mut sent = false;
	for _ in 0..STALLS {
		match decoder.get_picture() {
			Ok(picture) => return planes(&picture, limits),
			Err(e) if e.as_str() != AGAIN => return Err(failure(e.as_str())),
			Err(_) => {},
		}
		match decoder.send_pending_data() {
			Ok(()) if sent => {
				return Err(malformed(aiden_i18n::tr!("error.the_av1_data_holds_no_frame_to_show")));
			},
			Ok(()) => sent = true,
			Err(e) if e.as_str() != AGAIN => return Err(failure(e.as_str())),
			Err(_) => {},
		}
	}
	Err(malformed(aiden_i18n::tr!("error.the_av1_decoder_made_no_progress")))
}

/// A rav1d error (by its message) as an error: out of memory or over the
/// frame size limit is too large, anything else malformed.
fn failure(message: &str) -> Error {
	match message {
		"Not enough memory available" | "Out of range" => Error::TooLarge,
		_ => malformed(aiden_i18n::tr!("error.av1_decoding_failed", message = message.to_string())),
	}
}

/// Copies a decoded picture's planes out of rav1d.
fn planes(picture: &rav1d::Picture, limits: Limits) -> Result<Planes, Error> {
	let (width, height) = admit(picture.width() as usize, picture.height() as usize, limits)?;
	let Some(depth @ (8 | 10 | 12)) = picture.bits_per_component().map(|bits| bits.0) else {
		return Err(malformed(aiden_i18n::tr!("error.unsupported_av1_bit_depth")));
	};
	let (monochrome, subsampling) = match picture.pixel_layout() {
		PixelLayout::I400 => (true, (1, 1)),
		PixelLayout::I420 => (false, (1, 1)),
		PixelLayout::I422 => (false, (1, 0)),
		PixelLayout::I444 => (false, (0, 0)),
	};
	let cicp = Cicp {
		primaries:  picture.color_primaries() as u16,
		transfer:   picture.transfer_characteristic() as u16,
		matrix:     picture.matrix_coefficients() as u16,
		full_range: picture.color_range() == rav1d::pixel::YUVRange::Full,
	};
	// rav1d reports unknown and colocated positions alike (as centered), so
	// only the vertical position survives.
	let chroma_position = match picture.chroma_location() {
		Some(ChromaLocation::Left) => VERTICAL,
		_ => 0,
	};
	let mut planes = Planes {
		width,
		height,
		depth,
		monochrome,
		subsampling,
		chroma_position,
		cicp,
		luma: Vec::new(),
		cb: Vec::new(),
		cr: Vec::new(),
	};
	let wide = picture.bit_depth() > 8;
	let copy = |component, (w, h)| {
		let stride = picture.stride(component) as usize;
		plane(picture.plane(component), stride, w, h, wide)
	};
	planes.luma = copy(PlanarImageComponent::Y, (width as usize, height as usize))?;
	if !monochrome {
		let size = planes.chroma_size();
		planes.cb = copy(PlanarImageComponent::U, size)?;
		planes.cr = copy(PlanarImageComponent::V, size)?;
	}
	Ok(planes)
}

/// Copies one plane of `height` rows of `width` samples (bytes, or
/// native-endian 16-bit words when `wide`), `stride` bytes apart.
fn plane(
	bytes: &[u8],
	stride: usize,
	width: usize,
	height: usize,
	wide: bool,
) -> Result<Vec<u16>, Error> {
	let row = if wide {
		width.checked_mul(2)
	} else {
		Some(width)
	};
	let row = row.ok_or(Error::TooLarge)?;
	let short = || malformed(aiden_i18n::tr!("error.the_av1_picture_s_plane_is_too_small"));
	let mut samples = Vec::with_capacity(width.checked_mul(height).ok_or(Error::TooLarge)?);
	for y in 0..height {
		let start = y.checked_mul(stride).ok_or_else(short)?;
		let line = bytes.get(start..start + row).ok_or_else(short)?;
		if wide {
			samples.extend(
				line
					.as_chunks::<2>()
					.0
					.iter()
					.map(|&pair| u16::from_ne_bytes(pair)),
			);
		} else {
			samples.extend(line.iter().map(|&s| u16::from(s)));
		}
	}
	Ok(samples)
}
