//! Image assets: decoded once per [`AssetId`], uploaded through the
//! painter's bitmap cache (re-uploaded from the decoded pixels if the cache
//! dropped them).

use std::sync::Arc;

use aiden_gfx as gfx;
use aiden_hash::HashMap;
use aiden_image::{Format, Limits, PremulBitmap};
use aiden_ui::PaintCx;

use crate::{doc::Doc, model::AssetId};

/// The largest texture side an image is uploaded at; bigger pictures are
/// halved until they fit.
const MAX_SIDE: u32 = 4096;
/// What decoding accepts (larger files fail and draw as a placeholder).
const LIMITS: Limits = Limits { side: 32_768, pixels: 1 << 28 };
/// How many bytes of decoded pixels are kept (four full-size pictures);
/// beyond it the least recently drawn are dropped and decode again when
/// they come back into view.
const BUDGET: usize = 256 << 20;

/// An asset's decode state.
#[derive(Clone, Debug)]
enum Slot {
	/// Decoded, premultiplied, at most [`MAX_SIDE`] per side, last drawn in
	/// frame `used`.
	Ready { bitmap: Arc<PremulBitmap>, used: u64 },
	/// The bytes are missing or do not decode.
	Failed,
}

impl Slot {
	/// The decoded pixels' size in bytes.
	fn bytes(&self) -> usize {
		match self {
			Self::Ready { bitmap, .. } => bitmap.pixels.len() * 4,
			Self::Failed => 0,
		}
	}
}

/// What [`Images::get`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Found {
	/// Uploaded: draw it.
	Ready(gfx::ImageId),
	/// Not decoded yet (this frame's decode budget is spent): ask for a frame.
	Pending,
	/// Cannot be shown.
	Missing,
}

/// Decoded assets, the least recently drawn dropped past a byte budget.
#[derive(Debug)]
pub(super) struct Images {
	slots:   HashMap<AssetId, Slot>,
	/// Bytes of decoded pixels held.
	bytes:   usize,
	/// The most bytes held once this frame's images are spared.
	budget:  usize,
	/// Frames begun.
	frame:   u64,
	/// Whether this frame already decoded an image.
	decoded: bool,
}

impl Default for Images {
	fn default() -> Self {
		Self::with_budget(BUDGET)
	}
}

impl Images {
	fn with_budget(budget: usize) -> Self {
		Self { slots: HashMap::default(), bytes: 0, budget, frame: 0, decoded: false }
	}

	/// Starts a frame: one decode is allowed per frame so a board full of
	/// photos fills in over a few frames instead of stalling one.
	pub const fn begin(&mut self) {
		self.frame += 1;
		self.decoded = false;
	}

	/// The uploaded image of `asset`, decoding it if this frame's budget
	/// allows.
	pub fn get(&mut self, cx: &mut PaintCx<'_>, doc: &Doc, asset: AssetId) -> Found {
		if !self.slots.contains_key(&asset) {
			if self.decoded {
				return Found::Pending;
			}
			self.decoded = true;
			let decoded = doc.asset(asset).and_then(|a| decode(&a.bytes));
			self.store(asset, decoded);
		}
		match self.touch(asset) {
			None | Some(Slot::Failed) => Found::Missing,
			Some(Slot::Ready { bitmap, .. }) => {
				let key = (asset.0 as u64) ^ ((asset.0 >> 64) as u64);
				let pixels = Arc::clone(bitmap);
				cx.raster_image(key, [bitmap.width, bitmap.height], &move |pixmap| {
					for (dst, src) in pixmap
						.data_mut()
						.as_chunks_mut::<4>()
						.0
						.iter_mut()
						.zip(&pixels.pixels)
					{
						*dst = src.0;
					}
				})
				.map_or(Found::Missing, Found::Ready)
			},
		}
	}

	/// Forgets assets the document no longer has.
	pub fn retain(&mut self, doc: &Doc) {
		let bytes = &mut self.bytes;
		self.slots.retain(|id, slot| {
			let keep = doc.asset(*id).is_some();
			if !keep {
				*bytes -= slot.bytes();
			}
			keep
		});
	}

	/// Keeps `asset`'s decode (`None`: it failed) as drawn this frame, then
	/// drops the least recently drawn decodes of earlier frames while over
	/// budget.
	fn store(&mut self, asset: AssetId, decoded: Option<PremulBitmap>) {
		let slot =
			decoded.map_or(Slot::Failed, |b| Slot::Ready { bitmap: Arc::new(b), used: self.frame });
		self.bytes += slot.bytes();
		if let Some(old) = self.slots.insert(asset, slot) {
			self.bytes -= old.bytes();
		}
		while self.bytes > self.budget {
			let oldest = self
				.slots
				.iter()
				.filter_map(|(id, s)| match s {
					Slot::Ready { used, .. } if *used < self.frame => Some((*used, *id)),
					_ => None,
				})
				.min();
			let Some((_, id)) = oldest else {
				break;
			};
			if let Some(gone) = self.slots.remove(&id) {
				self.bytes -= gone.bytes();
			}
		}
	}

	/// `asset`'s slot, marked as drawn this frame.
	fn touch(&mut self, asset: AssetId) -> Option<&Slot> {
		let slot = self.slots.get_mut(&asset)?;
		if let Slot::Ready { used, .. } = slot {
			*used = self.frame;
		}
		Some(slot)
	}
}

/// `bytes` decoded, premultiplied and halved until it fits [`MAX_SIDE`].
fn decode(bytes: &[u8]) -> Option<PremulBitmap> {
	let format = Format::sniff(bytes)?;
	let bitmap = aiden_image::decode(format, bytes, LIMITS)
		.inspect_err(|e| tracing::warn!(error = %e, "canvas image does not decode"))
		.ok()?;
	let mut bitmap = if bitmap.width.max(bitmap.height) > MAX_SIDE {
		aiden_image::halve_premul(&bitmap)
	} else {
		bitmap.premultiply()
	};
	while bitmap.width.max(bitmap.height) > MAX_SIDE {
		bitmap = aiden_image::halve(&bitmap);
	}
	Some(bitmap)
}

#[cfg(test)]
mod tests {
	use aiden_color::PremulRgba8;

	use super::*;

	/// A decoded `side`×`side` bitmap: `side² × 4` bytes.
	fn bitmap(side: u32) -> PremulBitmap {
		PremulBitmap {
			width:  side,
			height: side,
			pixels: vec![PremulRgba8::default(); (side * side) as usize],
		}
	}

	#[test]
	fn decodes_past_the_budget_drop_the_least_recently_drawn() {
		// Room for two 64×64 decodes.
		let mut images = Images::with_budget(2 * 64 * 64 * 4);
		let (a, b, c) = (AssetId(1), AssetId(2), AssetId(3));
		images.begin();
		images.store(a, Some(bitmap(64)));
		images.begin();
		images.store(b, Some(bitmap(64)));
		images.begin();
		assert!(images.touch(a).is_some(), "a is drawn again");
		images.begin();
		images.store(c, Some(bitmap(64)));
		assert!(images.touch(b).is_none(), "b went unseen longest");
		assert!(images.touch(a).is_some() && images.touch(c).is_some());
		assert_eq!(images.bytes, 2 * 64 * 64 * 4);

		// What this frame draws stays, even over budget.
		images.begin();
		images.touch(a);
		images.touch(c);
		images.store(b, Some(bitmap(64)));
		assert_eq!(images.slots.len(), 3);
		images.begin();
		images.store(AssetId(4), None);
		assert_eq!(images.slots.len(), 3, "one old decode dropped, the failure kept");
		assert!(images.bytes <= 2 * 64 * 64 * 4);
	}
}
