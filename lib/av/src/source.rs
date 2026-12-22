//! Media input sources shared by audio and video decoders and players.

use std::{path::PathBuf, sync::Arc};

/// Where an audio or video stream is read from.
///
/// Local files stream straight from disk (`Path`) so multi-gigabyte videos
/// never allocate a full in-memory copy; remote files, clipboard drops, and
/// unit tests pass in-memory bytes (`Bytes`).
#[derive(Clone, Debug)]
pub enum MediaSource {
	/// A local file path on disk.
	Path(PathBuf),
	/// An in-memory byte buffer with an optional lowercase file extension hint
	/// (e.g. `"mp3"`, `"wav"`, `"mp4"`, `"webm"`).
	Bytes {
		/// Raw container bytes.
		data:     Arc<[u8]>,
		/// Optional extension hint without a leading dot.
		hint_ext: Option<String>,
	},
}

impl MediaSource {
	/// Constructs a source backed by a local file path.
	pub fn path(path: impl Into<PathBuf>) -> Self {
		Self::Path(path.into())
	}

	/// Constructs a source backed by an in-memory buffer and optional extension
	/// hint.
	pub fn bytes(data: impl Into<Arc<[u8]>>, hint_ext: Option<String>) -> Self {
		Self::Bytes { data: data.into(), hint_ext }
	}

	/// Returns the lowercase extension hint (from the path or explicit hint), if
	/// any.
	pub fn extension(&self) -> Option<String> {
		match self {
			Self::Path(p) => p.extension()?.to_str().map(str::to_ascii_lowercase),
			Self::Bytes { hint_ext, .. } => hint_ext.as_deref().map(str::to_ascii_lowercase),
		}
	}

	/// Returns the local path if this source is disk-backed.
	pub fn as_path(&self) -> Option<&std::path::Path> {
		match self {
			Self::Path(p) => Some(p.as_path()),
			Self::Bytes { .. } => None,
		}
	}
}
