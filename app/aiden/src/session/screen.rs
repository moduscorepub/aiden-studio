//! Screen blocks: a pane's host's display, live and controllable.
//!
//! Pointer, wheel, keyboard and clipboard go back to the host: screen
//! sharing over Aiden's own links, the session daemon there hosting it,
//! `aiden_screen` the protocol.
//!
//! The session keeps only what every window shows the same and the
//! published structure restores ([`ScreenBlock`]: which display, fit or
//! actual size, control or view only, shortcut mode, sound, and quality);
//! the session with the host, the frames, the zoom and the input are each
//! window's ([`crate::view::screen`]). A new block on a host inherits the
//! shortcut mode, sound, and quality of that host's newest screen block.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use aiden_screen::proto::{Codec, Quality};

use super::{Body, Pane, Session};

/// What a screen block calls itself (its header, tab and palette rows).
pub const TITLE: &str = "Screen";

/// What a screen block shows and how.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenBlock {
	/// The display shared (the host's `Display::id`); `None`: its main
	/// display.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub display: Option<String>,
	/// One frame pixel per device pixel in a scroller; else the frame fits
	/// the block (scaled down, never up).
	#[serde(default)]
	pub actual:  bool,
	/// Pointer, wheel and keys go to the host; else view only.
	#[serde(default = "on")]
	pub control: bool,
	/// Whether shortcuts translate between Mac and PC conventions.
	#[serde(default, skip_serializing_if = "ScreenKeys::is_translate")]
	pub keys:    ScreenKeys,
	/// Whether to play the host's sound, when it can be shared.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub sound:   bool,
	/// How frames encode and how fast they may go.
	#[serde(default, skip_serializing_if = "ScreenQuality::is_auto")]
	pub quality: ScreenQuality,
}

/// How the viewer's keyboard shortcuts go to the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenKeys {
	/// Translate shortcuts when the viewer and host use different conventions.
	#[default]
	Translate,
	/// Send physical keys without translating.
	AsPressed,
}

impl ScreenKeys {
	/// Whether this is the default shortcut mode.
	#[cfg_attr(
		native,
		expect(
			clippy::trivially_copy_pass_by_ref,
			reason = "serde's `skip_serializing_if` passes a reference"
		)
	)]
	const fn is_translate(&self) -> bool {
		matches!(self, Self::Translate)
	}
}

/// How a screen block's photographic tiles travel ([`Codec`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenCodec {
	/// Every tile lossless.
	Lossless,
	/// Photographic tiles as JPEG.
	Jpeg,
}

impl ScreenCodec {
	/// The protocol's codec.
	pub const fn codec(self) -> Codec {
		match self {
			Self::Lossless => Codec::Lossless,
			Self::Jpeg => Codec::Jpeg,
		}
	}
}

/// The quality a screen block asks its host for: a preset, or the codec,
/// JPEG quality and bitrate cap picked one by one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "preset")]
pub enum ScreenQuality {
	/// Lossless from this machine, JPEG at the default quality from another.
	#[default]
	Auto,
	/// Every tile lossless, no cap.
	Lossless,
	/// JPEG at quality 90, no cap.
	High,
	/// JPEG at quality 75, at most 20 Mbit/s.
	Balanced,
	/// JPEG at quality 50, at most 4 Mbit/s.
	Low,
	/// Picked one by one.
	Custom {
		/// How photographic tiles travel.
		codec:   ScreenCodec,
		/// JPEG quality, 1 to 100.
		jpeg:    u8,
		/// At most this many kilobits a second; `None`: no cap.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		bitrate: Option<NonZeroU32>,
	},
}

impl ScreenQuality {
	/// The presets, in the order menus list them.
	pub const PRESETS: [Self; 5] =
		[Self::Auto, Self::Lossless, Self::High, Self::Balanced, Self::Low];

	/// Serde's skip for the default.
	#[cfg_attr(
		native,
		expect(
			clippy::trivially_copy_pass_by_ref,
			reason = "serde's `skip_serializing_if` passes a reference"
		)
	)]
	const fn is_auto(&self) -> bool {
		matches!(self, Self::Auto)
	}

	/// What it asks a host for; `here`: the host is this machine.
	pub fn resolve(self, here: bool) -> Quality {
		let jpeg =
			|jpeg, kbps: u32| Quality { codec: Codec::Jpeg, jpeg, bitrate: NonZeroU32::new(kbps) };
		match self {
			Self::Auto if here => Quality::LOSSLESS,
			Self::Auto => Quality::LOSSY,
			Self::Lossless => Quality::LOSSLESS,
			Self::High => jpeg(90, 0),
			Self::Balanced => jpeg(75, 20_000),
			Self::Low => jpeg(50, 4_000),
			Self::Custom { codec, jpeg: q, bitrate } => {
				Quality { codec: codec.codec(), jpeg: q, bitrate }
			},
		}
	}

	/// What it asks a host that encodes `codecs` for: [`Self::resolve`], or
	/// that with a codec the host has when it lacks the one asked for;
	/// `None` for a host that lists none (an older one, which takes no
	/// change of quality).
	pub fn negotiate(self, here: bool, codecs: &[Codec]) -> Option<Quality> {
		let wanted = self.resolve(here);
		if codecs.contains(&wanted.codec) {
			return Some(wanted);
		}
		let codec = if codecs.contains(&Codec::Lossless) {
			Codec::Lossless
		} else {
			*codecs.first()?
		};
		Some(Quality { codec, ..wanted })
	}

	/// The sound bitrate in kbit/s, scaled down for lower video quality or
	/// tighter custom caps.
	pub const fn audio_kbps(self) -> NonZeroU32 {
		let kbps = match self {
			Self::Low => 48,
			Self::Balanced => 96,
			Self::Custom { bitrate: Some(cap), .. } if cap.get() < 2_000 => 48,
			Self::Custom { bitrate: Some(cap), .. } if cap.get() < 8_000 => 96,
			Self::Auto | Self::Lossless | Self::High | Self::Custom { .. } => 128,
		};
		NonZeroU32::new(kbps).expect("audio bitrates are nonzero")
	}

	/// The custom quality it starts from: its own values.
	pub fn custom(self, here: bool) -> Self {
		let q = self.resolve(here);
		let codec = match q.codec {
			Codec::Lossless => ScreenCodec::Lossless,
			Codec::Jpeg => ScreenCodec::Jpeg,
		};
		Self::Custom { codec, jpeg: q.jpeg, bitrate: q.bitrate }
	}
}

/// Serde's default for [`ScreenBlock::control`].
const fn on() -> bool {
	true
}

impl Default for ScreenBlock {
	fn default() -> Self {
		Self::new()
	}
}

impl ScreenBlock {
	/// A new block: the host's main display, fitted, with control, at the
	/// automatic quality, with shortcut translation and without sound.
	pub const fn new() -> Self {
		Self {
			display: None,
			actual:  false,
			control: true,
			keys:    ScreenKeys::Translate,
			sound:   false,
			quality: ScreenQuality::Auto,
		}
	}
}

impl Pane {
	/// A screen block in `cwd` (the directory of the pane it opened
	/// beside).
	pub(super) fn screen_block(id: u64, cwd: std::path::PathBuf, block: ScreenBlock) -> Self {
		Self { body: Body::Screen(block), ..Self::new(id, cwd, None) }
	}

	/// A screen block's display and modes.
	pub const fn screen(&self) -> Option<&ScreenBlock> {
		match &self.body {
			Body::Screen(block) => Some(block),
			_ => None,
		}
	}

	/// A screen block's display and modes, mutably.
	pub const fn screen_mut(&mut self) -> Option<&mut ScreenBlock> {
		match &mut self.body {
			Body::Screen(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Opens a screen block of the current host's display beside the
	/// focused pane, in its directory (no tab open: a tab of its own); it
	/// takes focus. Returns its id.
	pub fn new_screen(&mut self) -> u64 {
		tracing::debug!(kind = "screen", "screen block requested");
		let cwd = self.start_dir();
		let focus = self.focus_id();
		let id = self.id();
		let host = super::hosts::host_of(id);
		// The keyboard mode, sound, and quality last picked for this host's
		// screen.
		let (keys, sound, quality) = self
			.panes
			.iter()
			.rev()
			.filter(|p| super::hosts::host_of(p.id) == host)
			.find_map(|p| p.screen().map(|b| (b.keys, b.sound, b.quality)))
			.unwrap_or_default();
		self.push_pane(Pane::screen_block(id, cwd, ScreenBlock {
			keys,
			sound,
			quality,
			..ScreenBlock::new()
		}));
		self.open_beside(focus, id);
		id
	}

	/// Updates screen block `id`'s shared settings; every window follows.
	fn change_screen(&mut self, id: u64, change: impl FnOnce(&mut ScreenBlock)) {
		let Some(block) = self.pane_mut(id).and_then(Pane::screen_mut) else {
			return;
		};
		let before = block.clone();
		change(block);
		if *block != before {
			self.touch();
		}
	}

	/// Shows display `display` (`None`: the host's main one) in screen
	/// block `id`.
	pub fn set_screen_display(&mut self, id: u64, display: Option<String>) {
		self.change_screen(id, |b| b.display = display);
	}

	/// Shows screen block `id` at actual size (one frame pixel per device
	/// pixel, scrolling) or fitted.
	pub fn set_screen_actual(&mut self, id: u64, actual: bool) {
		self.change_screen(id, |b| b.actual = actual);
	}

	/// Sends screen block `id`'s pointer and keys to its host (`control`) or
	/// only shows it.
	pub fn set_screen_control(&mut self, id: u64, control: bool) {
		self.change_screen(id, |b| b.control = control);
	}

	/// Sets how keyboard shortcuts go from screen block `id` to its host.
	pub fn set_screen_keys(&mut self, id: u64, keys: ScreenKeys) {
		self.change_screen(id, |b| b.keys = keys);
	}

	/// Plays sound from screen block `id`'s host when `on` and sharing is
	/// available.
	pub fn set_screen_sound(&mut self, id: u64, on: bool) {
		self.change_screen(id, |b| b.sound = on);
	}

	/// Asks screen block `id`'s host for frames at `quality`.
	pub fn set_screen_quality(&mut self, id: u64, quality: ScreenQuality) {
		self.change_screen(id, |b| b.quality = quality);
	}
}

#[cfg(test)]
mod tests {
	use std::num::NonZeroU32;

	use aiden_screen::proto::{Codec, Quality};

	use super::{ScreenBlock, ScreenCodec, ScreenKeys, ScreenQuality};

	#[test]
	fn a_saved_block_without_modes_has_control_and_fits() {
		let block: ScreenBlock = serde_json::from_str("{}").expect("parses");
		assert_eq!(block, ScreenBlock::new());
		assert!(block.control && !block.actual && block.display.is_none());
		assert_eq!(block.quality, ScreenQuality::Auto, "an older block's quality");
		assert_eq!(block.keys, ScreenKeys::Translate, "an older block translates shortcuts");
		assert!(!block.sound, "an older block starts without sound");
		let default_json = serde_json::to_value(&block).expect("serializes");
		assert!(default_json.get("keys").is_none(), "the default shortcut mode is omitted");
		assert!(default_json.get("sound").is_none(), "sound off is omitted");
		let custom = ScreenQuality::Custom {
			codec:   ScreenCodec::Jpeg,
			jpeg:    35,
			bitrate: NonZeroU32::new(1_500),
		};
		for quality in [ScreenQuality::Auto, ScreenQuality::Low, custom] {
			let shown = ScreenBlock {
				display: Some(String::from("2")),
				actual: true,
				control: false,
				keys: ScreenKeys::AsPressed,
				sound: true,
				quality,
			};
			let json = serde_json::to_string(&shown).expect("serializes");
			assert_eq!(serde_json::from_str::<ScreenBlock>(&json).expect("parses back"), shown);
		}
	}

	#[test]
	fn sound_bitrate_follows_the_video_preset() {
		for (quality, kbps) in [
			(ScreenQuality::Auto, 128),
			(ScreenQuality::Lossless, 128),
			(ScreenQuality::High, 128),
			(ScreenQuality::Balanced, 96),
			(ScreenQuality::Low, 48),
		] {
			assert_eq!(quality.audio_kbps().get(), kbps, "{quality:?}");
		}
	}

	#[test]
	fn custom_sound_bitrate_changes_at_the_cap_boundaries() {
		for (cap, kbps) in [(0, 128), (1_999, 48), (2_000, 96), (7_999, 96), (8_000, 128)] {
			let quality = ScreenQuality::Custom {
				codec:   ScreenCodec::Jpeg,
				jpeg:    75,
				bitrate: NonZeroU32::new(cap),
			};
			assert_eq!(quality.audio_kbps().get(), kbps, "cap: {cap}");
		}
	}

	#[test]
	fn auto_quality_is_lossless_only_from_this_machine() {
		assert_eq!(ScreenQuality::Auto.resolve(true), Quality::LOSSLESS);
		assert_eq!(ScreenQuality::Auto.resolve(false), Quality::LOSSY);
		let low = ScreenQuality::Low.resolve(true);
		assert_eq!((low.codec, low.jpeg, low.bitrate), (Codec::Jpeg, 50, NonZeroU32::new(4_000)));
		// Customizing starts from what the preset asks.
		let custom = ScreenQuality::Low.custom(true);
		assert_eq!(custom.resolve(true), low);
	}

	#[test]
	fn a_host_gets_only_codecs_it_lists() {
		let high = ScreenQuality::High;
		assert_eq!(high.negotiate(false, &Codec::ALL), Some(high.resolve(false)));
		// Without JPEG: lossless, the cap kept.
		let balanced = ScreenQuality::Balanced.negotiate(false, &[Codec::Lossless]);
		assert_eq!(
			balanced.map(|q| (q.codec, q.bitrate)),
			Some((Codec::Lossless, NonZeroU32::new(20_000)))
		);
		// An older host lists none: no change goes to it.
		assert_eq!(high.negotiate(false, &[]), None);
	}
}
