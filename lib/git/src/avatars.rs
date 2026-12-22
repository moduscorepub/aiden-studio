//! Author avatars for the commit graph, fetched in the background.
//!
//! Each email resolves through, in order: the disk cache
//! (`<cache>/avatars-v1/<sha256>.rgba`, decoded pixels), a fresh disk
//! negative entry (`<sha256>.none`, at most a week old), GitHub's
//! `users.noreply.github.com` addresses (straight to the account avatar,
//! falling through when the account has none), Gravatar (`d=404`, so
//! unknown addresses fall through) and, when the
//! repository has a github.com remote, the GitHub commits API
//! (`author.avatar_url` of the author's newest commit). Images (PNG, JPEG,
//! GIF, WebP, at most [`MAX_PIXELS`]) are center-cropped to a square and
//! resampled to [`SIZE`]×[`SIZE`] premultiplied RGBA.
//!
//! Rate limits: definite misses are cached on disk; a GitHub rate-limit
//! answer turns the API off for the session; repositories the API cannot
//! see are skipped for the session; transport failures pause the network
//! for a minute. Every email is requested at most once per `Avatars`, by
//! four fetch threads (`fetch`, native only). [`crate::forge::github_token`]
//! (when there is one) authenticates API calls.

#[cfg(desktop)]
pub use fetch::Avatars;
use aiden_color::{PremulRgba, PremulRgba8};
use aiden_image::{Bitmap, Format, Limits};

#[cfg(desktop)]
mod fetch;

/// Avatar edge length in pixels.
pub const SIZE: u32 = 64;

/// Images with more pixels than this are refused.
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// A decoded avatar: `width × height` premultiplied pixels (cast to bytes
/// only for the texture upload); a host's daemon sends it as JSON, the
/// pixels in base64.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Avatar {
	/// Width in pixels.
	pub width:  u32,
	/// Height in pixels.
	pub height: u32,
	/// Row-major, `width * height` of them.
	#[serde(with = "crate::wire::pixels")]
	pub pixels: Vec<PremulRgba8>,
}

/// The GitHub account avatar of a `users.noreply.github.com` address
/// (`12345+login@…` by account id, legacy `login@…` by login), else none.
pub fn noreply_urls(email: &str) -> Vec<String> {
	let Some(user) = email.strip_suffix("@users.noreply.github.com") else {
		return Vec::new();
	};
	if let Some((id, login)) = user.split_once('+')
		&& !id.is_empty()
		&& !login.is_empty()
		&& id.bytes().all(|b| b.is_ascii_digit())
	{
		return vec![format!("https://avatars.githubusercontent.com/u/{id}?s={SIZE}")];
	}
	if !user.is_empty() && !user.contains('+') {
		return vec![format!("https://avatars.githubusercontent.com/{user}?s={SIZE}")];
	}
	Vec::new()
}

/// Decodes an image of any [`Format`] into a [`SIZE`]×[`SIZE`]
/// premultiplied avatar (center-cropped to a square).
pub fn decode(bytes: &[u8]) -> Option<Avatar> {
	let limits = Limits { pixels: MAX_PIXELS, ..Limits::NONE };
	let Bitmap { width, height, pixels } =
		aiden_image::decode(Format::sniff(bytes)?, bytes, limits).ok()?;
	let (width, height) = (width as usize, height as usize);
	let side = width.min(height);
	let (x0, y0) = ((width - side) / 2, (height - side) / 2);
	let square: Vec<PremulRgba8> = pixels
		.chunks_exact(width)
		.skip(y0)
		.take(side)
		.flat_map(|row| row[x0..x0 + side].iter().map(|px| px.premultiply()))
		.collect();
	let size = SIZE as usize;
	Some(Avatar { width: SIZE, height: SIZE, pixels: resize(&square, side, size) })
}

/// Resamples a `src`×`src` premultiplied square to `dst`×`dst`: area
/// averaging when shrinking, bilinear when enlarging (separable passes).
fn resize(pixels: &[PremulRgba8], src: usize, dst: usize) -> Vec<PremulRgba8> {
	if src == dst {
		return pixels.to_vec();
	}
	let taps = weights(src, dst);
	// Horizontal pass: src rows × dst columns.
	let mut rows = Vec::with_capacity(src * dst);
	for y in 0..src {
		for row_taps in &taps {
			rows.push(blend(
				row_taps
					.iter()
					.map(|&(sx, w)| (pixels[y * src + sx].into(), w)),
			));
		}
	}
	// Vertical pass: dst rows × dst columns.
	let mut result = Vec::with_capacity(dst * dst);
	for column_taps in &taps {
		for x in 0..dst {
			let sum = blend(column_taps.iter().map(|&(sy, w)| (rows[sy * dst + x], w)));
			// Rounding must not leave a channel above its alpha.
			let PremulRgba8([r, g, b, a]) = sum.to_premul_rgba8();
			result.push(PremulRgba8([r.min(a), g.min(a), b.min(a), a]));
		}
	}
	result
}

/// The sum of premultiplied colors scaled by their weights.
fn blend(taps: impl Iterator<Item = (PremulRgba, f32)>) -> PremulRgba {
	PremulRgba(
		taps.fold([0.0; 4], |sum, (color, w)| std::array::from_fn(|c| color.0[c].mul_add(w, sum[c]))),
	)
}

/// For each of `dst` output samples, the `(source index, weight)` taps
/// (weights sum to 1): box coverage when shrinking, bilinear when enlarging.
#[expect(
	clippy::cast_precision_loss,
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss,
	reason = "image dimensions are small; floor/ceil of non-negative in-range values"
)]
fn weights(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
	let scale = src as f32 / dst as f32;
	(0..dst)
		.map(|i| {
			if scale >= 1.0 {
				let (start, end) = (i as f32 * scale, (i + 1) as f32 * scale);
				let first = start.floor() as usize;
				let last = (end.ceil() as usize).min(src);
				(first..last)
					.map(|s| {
						let cover = (end.min((s + 1) as f32) - start.max(s as f32)).max(0.0);
						(s, cover / scale)
					})
					.filter(|&(_, w)| w > 0.0)
					.collect()
			} else {
				let center = ((i as f32 + 0.5) * scale - 0.5).clamp(0.0, (src - 1) as f32);
				let left = center.floor() as usize;
				let right = (left + 1).min(src - 1);
				let t = center - left as f32;
				if right == left {
					vec![(left, 1.0)]
				} else {
					vec![(left, 1.0 - t), (right, t)]
				}
			}
		})
		.collect()
}
