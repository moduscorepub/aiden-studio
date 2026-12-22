//! Every size limit of the file views in one table, so tuning after a bench
//! on real machines is a change here only.
//!
//! | Size of the file | [`Tier`] | What it gets |
//! |---|---|---|
//! | ≤ [`FULL`] (64 MiB) | `Full` | everything: highlighting, wrap, bracket matching, git markers, folding |
//! | ≤ [`EDITABLE`] (512 MiB) | `Large` | editing; highlighting, wrap, git markers, bracket matching and folding off |
//! | ≤ [`TEXT`] (2 GiB) | `Paged` | read-only; the text streams in (the first screen at once, the rest in the background) |
//! | larger | `HexPaged` | hex paging |
//!
//! Binaries on this machine (any size) and text past [`TEXT`] page from
//! disk in the hex view: [`HEX_PAGE`]-sized pages read on a worker, at most
//! [`HEX_PAGES`] held; find scans [`HEX_SCAN`] at a time; a copy takes at
//! most [`HEX_COPY`] bytes.
//!
//! Images decode up to [`IMAGE_PIXELS`]; the GPU holds [`IMAGE_TILE`]-sided
//! tiles within [`IMAGE_GPU_BUDGET`], uploading at most
//! [`IMAGE_UPLOAD_BYTES`] a frame; animations keep [`IMAGE_RING`] decoded
//! frames. SVG viewers retain vector drawings rather than raster textures.
//!
//! Per-line limits apply at every tier: highlighting stops at
//! [`HIGHLIGHT_CHARS`] characters of a line, lines longer than
//! [`COLUMN_INDEX_BYTES`] get a column index with a checkpoint every
//! [`COLUMN_STEP`] columns, and the accessibility text window holds at most
//! [`A11Y_CHARS`] characters. A selection becomes the primary selection only
//! up to [`PRIMARY_BYTES`]; its other occurrences are marked only up to
//! [`OCCUR_BYTES`], counted (scrollbar ticks) up to [`FIND_CAP`] and only
//! at the `Full` tier.
//!
//! The inline git diff (git markers' tints, word highlights and deleted
//! lines shown in place) degrades to the gutter lane alone past
//! [`GIT_INLINE_LINES`] lines or [`GIT_INLINE_HUNKS`] hunks; word
//! highlights skip lines longer than [`GIT_WORD_BYTES`] and hunks longer
//! than [`GIT_WORD_LINES`] lines.

/// Largest file with every feature (bytes).
pub const FULL: u64 = 64 << 20;
/// Largest editable file (bytes).
pub const EDITABLE: u64 = 512 << 20;
/// Largest file shown as text (bytes); larger files page as hex.
pub const TEXT: u64 = 2 << 30;
/// Bytes per page of a paged hex view.
pub const HEX_PAGE: usize = 64 << 10;
/// Pages a paged hex view holds (least recently shown go first): 16 MiB.
pub const HEX_PAGES: usize = 256;
/// Bytes a paged find reads per step.
pub const HEX_SCAN: usize = 1 << 20;
/// Most bytes a paged hex view copies.
pub const HEX_COPY: usize = 16 << 20;

/// Characters of a line the highlighter lexes; the rest stays plain.
pub const HIGHLIGHT_CHARS: usize = 10_000;
/// Lines longer than this (bytes) keep a column index.
pub const COLUMN_INDEX_BYTES: usize = 16 << 10;
/// Columns between two column-index checkpoints.
pub const COLUMN_STEP: u32 = 4_096;
/// Characters of text around the caret exposed to assistive technology.
pub const A11Y_CHARS: usize = 10_000;
/// Most selected bytes a code view makes the primary selection.
///
/// The primary selection is what a middle click pastes on Linux, copied once
/// the selection settles; past this it stays as it was (⌘C still copies
/// everything).
pub const PRIMARY_BYTES: usize = 1 << 20;
/// Most find marks counted; the count reads `100,000+` past it.
pub const FIND_CAP: usize = 100_000;
/// Longest selection (bytes) whose other occurrences a code view marks.
pub const OCCUR_BYTES: usize = 1_000;
/// Lines measured synchronously when the wrap width changes (the rest go
/// to a worker, viewport outward).
pub const WRAP_SYNC_LINES: usize = 200;
/// Rows shaped beyond each edge of the viewport.
pub const OVERSCAN: usize = 50;
/// Most pixels an image may have to be decoded (400 MB of RGBA); larger
/// images get the metadata card.
pub const IMAGE_PIXELS: u64 = 100_000_000;
/// Side of the GPU tiles images are cut into (px): small enough to upload
/// within a frame's slice and to keep only what the viewport covers.
pub const IMAGE_TILE: u32 = 1024;
/// GPU memory image tiles may keep resident per window (bytes), shared by
/// its image views.
pub const IMAGE_GPU_BUDGET: usize = 256 << 20;
/// Texture bytes an image view uploads per frame (about 4 ms).
pub const IMAGE_UPLOAD_BYTES: usize = 8 << 20;
/// Decoded frames of an animation kept at once (the shown one included).
pub const IMAGE_RING: usize = 8;
/// Most lines of a text (or of its git base) shown with an inline diff;
/// longer files keep only the gutter's git lane.
pub const GIT_INLINE_LINES: usize = 200_000;
/// Most hunks shown inline; past it the gutter's git lane alone shows them.
pub const GIT_INLINE_HUNKS: usize = 2_000;
/// Longest line (bytes, either side) given word highlights.
pub const GIT_WORD_BYTES: usize = 1_000;
/// Most lines of a modified hunk (either side) given word highlights.
pub const GIT_WORD_LINES: usize = 64;
/// Longest deleted line shown whole in a phantom row (bytes); the rest is
/// cut at a character boundary.
pub const GIT_PHANTOM_BYTES: usize = 4_096;
/// Bytes a wrapped line's visual rows are computed for synchronously
/// before the worker takes over (a minified megabyte on one line).
pub const WRAP_SYNC_BYTES: usize = 256 << 10;

/// What a file's size allows (see the module table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
	/// Every feature.
	Full,
	/// Editing without highlighting, wrap, git markers or bracket matching.
	Large,
	/// A read-only paged text view.
	Paged,
	/// Hex paging.
	HexPaged,
}

impl Tier {
	/// The tier of a file of `size` bytes.
	pub const fn of(size: u64) -> Self {
		if size <= FULL {
			Self::Full
		} else if size <= EDITABLE {
			Self::Large
		} else if size <= TEXT {
			Self::Paged
		} else {
			Self::HexPaged
		}
	}

	/// Whether the text is highlighted.
	pub const fn highlight(self) -> bool {
		matches!(self, Self::Full)
	}

	/// Whether soft wrap is available.
	pub const fn wrap(self) -> bool {
		matches!(self, Self::Full)
	}

	/// Whether the bracket pair around the caret is boxed.
	pub const fn brackets(self) -> bool {
		matches!(self, Self::Full)
	}

	/// Whether code folds.
	pub const fn folds(self) -> bool {
		matches!(self, Self::Full)
	}

	/// Whether every occurrence of the selection is counted (scrollbar
	/// ticks); smaller tiers mark the visible ones only.
	pub const fn occurrences(self) -> bool {
		matches!(self, Self::Full)
	}

	/// Whether the text can be edited.
	pub const fn editable(self) -> bool {
		matches!(self, Self::Full | Self::Large)
	}

	/// Why some features are off (the chip's title); `None` at full tier.
	pub fn reason(self) -> Option<std::borrow::Cow<'static, str>> {
		match self {
			Self::Full => None,
			Self::Large => Some(aiden_i18n::tr!("limits.large")),
			Self::Paged => Some(aiden_i18n::tr!("limits.paged")),
			Self::HexPaged => Some(aiden_i18n::tr!("limits.hex")),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tiers_switch_exactly_at_the_limits() {
		assert_eq!(Tier::of(0), Tier::Full);
		assert_eq!(Tier::of(FULL), Tier::Full);
		assert_eq!(Tier::of(FULL + 1), Tier::Large);
		assert_eq!(Tier::of(EDITABLE), Tier::Large);
		assert_eq!(Tier::of(EDITABLE + 1), Tier::Paged);
		assert_eq!(Tier::of(TEXT + 1), Tier::HexPaged);
		assert!(Tier::Large.editable() && !Tier::Large.highlight());
		assert!(!Tier::Paged.editable());
	}
}
