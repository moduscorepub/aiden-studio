//! Face bytes shared by every [`FontSystem`](crate::FontSystem) of the
//! process: a face several of them load (each window's system UI font) is
//! built or read once and freed with the last face holding it.
//!
//! Bytes are built or read outside the lock, so a slow load never blocks
//! other lookups; two threads missing the same face at once both load it and
//! [`SharedFaces::share`] keeps the first, the other copy freed right away.

use std::{
	borrow::Borrow,
	hash::Hash,
	ptr,
	sync::{Arc, LazyLock, Weak},
};

use parking_lot::Mutex;
use aiden_hash::HashMap;

use crate::fonts::FaceData;

/// Face bytes as [`FaceData`] shares them.
type Bytes = dyn AsRef<[u8]> + Send + Sync;

/// Face bytes by `K`, held weakly: entries outlive no face.
pub struct SharedFaces<K>(LazyLock<Mutex<HashMap<K, Weak<Bytes>>>>);

impl<K: Hash + Eq> SharedFaces<K> {
	/// No bytes yet.
	pub const fn new() -> Self {
		Self(LazyLock::new(Mutex::default))
	}

	/// The bytes under `key` while some face holds them.
	pub fn get<Q>(&self, key: &Q) -> Option<FaceData>
	where
		K: Borrow<Q>,
		Q: Hash + Eq + ?Sized,
	{
		self.0.lock().get(key)?.upgrade().map(FaceData::from)
	}

	/// Shares `data` under `key`: the bytes held there already when they are
	/// the same, else `data`, kept for later callers. Prunes the entries of
	/// freed bytes.
	pub fn share(&self, key: K, data: FaceData) -> FaceData {
		let mut faces = self.0.lock();
		if let Some(held) = faces.get(&key).and_then(Weak::upgrade).map(FaceData::from)
			&& same(&held, &data)
		{
			return held;
		}
		faces.retain(|_, bytes| bytes.strong_count() > 0);
		faces.insert(key, Arc::downgrade(&data.shared()));
		data
	}
}

/// Whether `a` and `b` hold the same bytes, without comparing them when they
/// are one buffer.
fn same(a: &[u8], b: &[u8]) -> bool {
	ptr::eq(a, b) || a == b
}
