//! FXC's output kept on disk between launches ([`key`], [`load`]): FXC
//! takes seconds for the renderer's large shaders, which every launch paid
//! before its first frame. The entries are the shared cache's
//! ([`crate::gpu::cache`]).

use std::path::Path;

use crate::gpu::cache::Key;

/// The key of `source`'s `entry` compiled for `profile` with `flags` by
/// `compiler` (what tells one FXC from another: its path, size and date).
pub fn key(source: &str, entry: &str, profile: &str, flags: u32, compiler: &str) -> Key {
	Key::new("dxbc", &(source, entry, profile, flags, compiler))
}

/// The bytecode cached in `dir` for `key`: a whole DXBC container (its tag
/// and the size it records match); `None` otherwise.
pub fn load(key: Key, dir: &Path) -> Option<Vec<u8>> {
	let dxbc = key.load(dir)?;
	let size = dxbc
		.get(24..28)
		.and_then(|size| size.try_into().ok())
		.map(u32::from_le_bytes);
	if !dxbc.starts_with(b"DXBC") || size != Some(dxbc.len() as u32) {
		tracing::warn!(path = %key.path(dir).display(), "FXC cache entry is damaged");
		return None;
	}
	Some(dxbc)
}

#[cfg(test)]
mod tests {
	use super::{key, load};

	/// A DXBC container of `len` bytes: its tag, and its size at 24.
	fn dxbc(len: u32) -> Vec<u8> {
		let mut bytes = vec![0; len as usize];
		bytes[..4].copy_from_slice(b"DXBC");
		bytes[24..28].copy_from_slice(&len.to_le_bytes());
		bytes
	}

	#[test]
	fn every_input_of_fxc_changes_the_key() {
		let source = "float4 main() : SV_Target { return 0; }";
		let one = key(source, "main", "ps_5_0", 0, "fxc");
		assert_eq!(one, key(source, "main", "ps_5_0", 0, "fxc"));
		for other in [
			key("float4 main() : SV_Target { return 1; }", "main", "ps_5_0", 0, "fxc"),
			key(source, "other", "ps_5_0", 0, "fxc"),
			key(source, "main", "vs_5_0", 0, "fxc"),
			key(source, "main", "ps_5_0", 1, "fxc"),
			key(source, "main", "ps_5_0", 0, "fxc 2"),
		] {
			assert_ne!(one, other);
		}
	}

	#[test]
	fn whole_containers_round_trip_and_damage_is_a_miss() {
		let dir = std::env::temp_dir().join(format!("aiden-fxc-cache-{}", std::process::id()));
		let one = key("source", "main", "vs_5_0", 0, "fxc");
		let code = dxbc(64);
		one.store(&dir, &code);
		assert_eq!(load(one, &dir), Some(code));
		// A truncated container misses.
		one.store(&dir, &dxbc(64)[..40]);
		assert_eq!(load(one, &dir), None);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
