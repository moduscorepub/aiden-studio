//! One folder's entries in a compact, sorted form.
//!
//! A names buffer plus a small record per entry, in [`crate::sort::order`]. The
//! engine reads it with [`read`] (no `stat` per entry: the kind comes from the
//! directory entry itself), sends it to the front end whole or as a delta, and
//! the model merges it ([`crate::model::Tree::merge`]).

use std::cmp::Ordering;

use crate::sort;

/// What an entry is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
	/// A regular file.
	#[default]
	File        = 0,
	/// A folder.
	Dir         = 1,
	/// A symlink to a folder (it expands like one).
	SymlinkDir  = 2,
	/// A symlink to a file, or a dangling one.
	SymlinkFile = 3,
	/// A socket, FIFO or device.
	Other       = 4,
}

impl Kind {
	/// Whether it lists children (a folder or a symlink to one).
	pub const fn is_dir(self) -> bool {
		matches!(self, Self::Dir | Self::SymlinkDir)
	}

	/// Whether it is a symlink.
	pub const fn is_link(self) -> bool {
		matches!(self, Self::SymlinkDir | Self::SymlinkFile)
	}
}

/// Per-entry facts found while listing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flags(pub u8);

impl Flags {
	/// A file with an executable bit.
	pub const EXEC: u8 = 4;
	/// A dotfile.
	pub const HIDDEN: u8 = 2;
	/// Ignored by git (`.gitignore`s, `info/exclude`, `core.excludesFile`),
	/// or inside an ignored folder.
	pub const IGNORED: u8 = 1;
	/// Entry carries `size`, `mtime`, `btime` and `mode` metadata.
	pub const META: u8 = 8;

	/// Whether `bit` is set.
	pub const fn has(self, bit: u8) -> bool {
		self.0 & bit != 0
	}
}

/// One entry's record; its name lives in the listing's buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rec {
	/// Name offset in `names`.
	off:   u32,
	/// Name length.
	len:   u32,
	/// Size in bytes (valid when `flags.has(Flags::META)`).
	size:  u64,
	/// Modification time in Unix seconds (valid when `flags.has(Flags::META)`).
	mtime: i64,
	/// Creation time in Unix seconds (valid when `flags.has(Flags::META)`;
	/// 0 where the file system keeps none).
	btime: i64,
	/// POSIX permission mode bits (valid when `flags.has(Flags::META)`).
	mode:  u32,
	/// What it is.
	kind:  Kind,
	/// Facts.
	flags: Flags,
}

/// An entry of a [`Listing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryRef<'a> {
	/// Its name (raw bytes; not always UTF-8).
	pub name:  &'a [u8],
	/// What it is.
	pub kind:  Kind,
	/// Facts.
	pub flags: Flags,
	/// Size in bytes (when `flags.has(Flags::META)`).
	pub size:  u64,
	/// Modification time in Unix seconds (when `flags.has(Flags::META)`).
	pub mtime: i64,
	/// Creation time in Unix seconds (when `flags.has(Flags::META)`; 0
	/// where the file system keeps none).
	pub btime: i64,
	/// POSIX permission mode bits (when `flags.has(Flags::META)`).
	pub mode:  u32,
}

/// A folder's entries, sorted by [`sort::order`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
	/// Every name, back to back.
	names:   Vec<u8>,
	/// One record per entry.
	entries: Vec<Rec>,
}

impl Listing {
	/// An empty listing with room for `entries` entries of about 16 bytes.
	pub fn with_capacity(entries: usize) -> Self {
		Self { names: Vec::with_capacity(entries * 16), entries: Vec::with_capacity(entries) }
	}

	/// Appends an entry (call [`sort`](Self::sort) after pushing out of
	/// order).
	pub fn push(&mut self, name: &[u8], kind: Kind, flags: Flags) {
		self.push_meta(name, kind, flags, 0, 0, 0, 0);
	}

	/// Appends an entry with metadata (call [`sort`](Self::sort) after pushing
	/// out of order).
	pub fn push_meta(
		&mut self,
		name: &[u8],
		kind: Kind,
		flags: Flags,
		size: u64,
		mtime: i64,
		btime: i64,
		mode: u32,
	) {
		self.entries.push(Rec {
			off: self.names.len() as u32,
			len: name.len() as u32,
			size,
			mtime,
			btime,
			mode,
			kind,
			flags,
		});
		self.names.extend_from_slice(name);
	}

	/// Appends a copy of another listing's entry.
	fn push_entry(&mut self, e: EntryRef<'_>) {
		self.push_meta(e.name, e.kind, e.flags, e.size, e.mtime, e.btime, e.mode);
	}

	/// Sorts the entries into [`sort::order`] (names are rewritten in entry
	/// order, so equal listings are equal values and
	/// [`parts`](Self::parts) streams names in order).
	pub fn sort(&mut self) {
		let names = &self.names;
		if self
			.entries
			.is_sorted_by(|a, b| cmp_recs(names, a, b) != Ordering::Greater)
		{
			return;
		}
		self.entries.sort_unstable_by(|a, b| cmp_recs(names, a, b));
		let mut sorted = Vec::with_capacity(self.names.len());
		for rec in &mut self.entries {
			let off = sorted.len() as u32;
			sorted.extend_from_slice(&self.names[rec.off as usize..(rec.off + rec.len) as usize]);
			rec.off = off;
		}
		self.names = sorted;
	}

	/// How many entries it has.
	pub const fn len(&self) -> usize {
		self.entries.len()
	}

	/// Whether it has none.
	pub const fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// The `i`th entry.
	pub fn get(&self, i: usize) -> EntryRef<'_> {
		let rec = self.entries[i];
		EntryRef {
			name:  &self.names[rec.off as usize..(rec.off + rec.len) as usize],
			kind:  rec.kind,
			flags: rec.flags,
			size:  rec.size,
			mtime: rec.mtime,
			btime: rec.btime,
			mode:  rec.mode,
		}
	}

	/// The entries in order.
	pub fn iter(&self) -> impl ExactSizeIterator<Item = EntryRef<'_>> + '_ {
		(0..self.entries.len()).map(|i| self.get(i))
	}

	/// The position of the entry named `name` of kind `dir`, by binary
	/// search.
	pub fn find(&self, name: &[u8], dir: bool) -> Option<usize> {
		self
			.entries
			.binary_search_by(|rec| {
				let other = &self.names[rec.off as usize..(rec.off + rec.len) as usize];
				sort::order(rec.kind.is_dir(), other, dir, name)
			})
			.ok()
	}

	/// Heap bytes held.
	pub const fn bytes(&self) -> usize {
		self.names.capacity() + self.entries.capacity() * size_of::<Rec>()
	}

	/// What changed from `self` to `new` (both sorted): entries only in
	/// `new` (or whose kind or flags changed), and names only in `self`
	/// (with whether each was a folder).
	pub fn diff(&self, new: &Self) -> (Self, Vec<(Vec<u8>, bool)>) {
		let (mut added, mut removed) = (Self::default(), Vec::new());
		let (mut i, mut j) = (0, 0);
		while i < self.len() || j < new.len() {
			let order = match (i < self.len(), j < new.len()) {
				(true, true) => {
					let (a, b) = (self.get(i), new.get(j));
					sort::order(a.kind.is_dir(), a.name, b.kind.is_dir(), b.name)
				},
				(true, false) => Ordering::Less,
				_ => Ordering::Greater,
			};
			match order {
				Ordering::Less => {
					let a = self.get(i);
					removed.push((a.name.to_vec(), a.kind.is_dir()));
					i += 1;
				},
				Ordering::Greater => {
					let b = new.get(j);
					added.push_entry(b);
					j += 1;
				},
				Ordering::Equal => {
					let (a, b) = (self.get(i), new.get(j));
					if a.kind != b.kind
						|| a.flags != b.flags
						|| a.size != b.size
						|| a.mtime != b.mtime
						|| a.btime != b.btime
						|| a.mode != b.mode
					{
						added.push_entry(b);
					}
					(i, j) = (i + 1, j + 1);
				},
			}
		}
		(added, removed)
	}

	/// `self` with `added` merged in (replacing same-named entries) and
	/// `removed` (in listing order, as [`diff`](Self::diff) gives it) taken
	/// out: the inverse of [`diff`](Self::diff).
	pub fn patched(&self, added: &Self, removed: &[(Vec<u8>, bool)]) -> Self {
		let mut out = Self::with_capacity(self.len() + added.len());
		let (mut i, mut j) = (0, 0);
		// Both in listing order: one pass over `removed` alongside `self`.
		let mut k = 0;
		let mut gone = |e: EntryRef<'_>| {
			let dir = e.kind.is_dir();
			while let Some((n, d)) = removed.get(k) {
				match sort::order(*d, n, dir, e.name) {
					Ordering::Less => k += 1,
					Ordering::Equal => return true,
					Ordering::Greater => return false,
				}
			}
			false
		};
		while i < self.len() || j < added.len() {
			let order = match (i < self.len(), j < added.len()) {
				(true, true) => {
					let (a, b) = (self.get(i), added.get(j));
					sort::order(a.kind.is_dir(), a.name, b.kind.is_dir(), b.name)
				},
				(true, false) => Ordering::Less,
				_ => Ordering::Greater,
			};
			match order {
				Ordering::Less => {
					let a = self.get(i);
					if !gone(a) {
						out.push_entry(a);
					}
					i += 1;
				},
				Ordering::Greater => {
					out.push_entry(added.get(j));
					j += 1;
				},
				Ordering::Equal => {
					out.push_entry(added.get(j));
					(i, j) = (i + 1, j + 1);
				},
			}
		}
		out
	}
}

/// Two records by [`sort::order`].
fn cmp_recs(names: &[u8], a: &Rec, b: &Rec) -> Ordering {
	let name = |r: &Rec| &names[r.off as usize..(r.off + r.len) as usize];
	sort::order(a.kind.is_dir(), name(a), b.kind.is_dir(), name(b))
}

/// Names never listed: git's own folder, Finder's litter and the headless
/// trash sandbox ([`crate::ops::Trash::Sandbox`]).
pub const fn never_shown(name: &[u8]) -> bool {
	matches!(name, b".git" | b".DS_Store" | b".aiden-trash")
}

/// Reads folder `dir` into a sorted listing.
///
/// `rel` is below the root, `/`-separated, empty for the
/// root. Kinds come from the directory entries, a `stat`
/// only for symlinks (to tell folders) and for extension-less files (their
/// executable bit picks the icon). `ignored` answers git's excludes for a
/// root-relative path; a folder that is itself ignored (`parent_ignored`)
/// marks everything in it ignored without asking.
///
/// # Errors
/// The folder can't be read (missing, permission, not a folder).
#[cfg(native)]
pub fn read(
	dir: &std::path::Path,
	rel: &[u8],
	parent_ignored: bool,
	ignored: &mut dyn FnMut(&[u8], bool) -> bool,
) -> std::io::Result<Listing> {
	read_inner(dir, rel, parent_ignored, false, ignored)
}

/// Like [`read`], additionally reading per-entry metadata (`size`, `mtime`,
/// `btime`, `mode`) and setting [`Flags::META`].
///
/// # Errors
/// The folder can't be read (missing, permission, not a folder).
#[cfg(native)]
pub fn read_meta(
	dir: &std::path::Path,
	rel: &[u8],
	parent_ignored: bool,
	ignored: &mut dyn FnMut(&[u8], bool) -> bool,
) -> std::io::Result<Listing> {
	read_inner(dir, rel, parent_ignored, true, ignored)
}

#[cfg(native)]
fn read_inner(
	dir: &std::path::Path,
	rel: &[u8],
	parent_ignored: bool,
	with_meta: bool,
	ignored: &mut dyn FnMut(&[u8], bool) -> bool,
) -> std::io::Result<Listing> {
	let _list = tracing::trace_span!("list_dir").entered();
	let mut out = Listing::with_capacity(64);
	let mut path = Vec::with_capacity(rel.len() + 64);
	path.extend_from_slice(rel);
	if !path.is_empty() {
		path.push(b'/');
	}
	let base = path.len();
	for entry in std::fs::read_dir(dir)? {
		let Ok(entry) = entry else { continue };
		let os_name = entry.file_name();
		let name = aiden_os::path::to_bytes(&os_name);
		if never_shown(&name) {
			continue;
		}
		let Ok(file_type) = entry.file_type() else {
			continue;
		};
		let mut link_meta = None;
		let kind = if file_type.is_dir() {
			Kind::Dir
		} else if file_type.is_file() {
			Kind::File
		} else if file_type.is_symlink() {
			match std::fs::metadata(entry.path()) {
				Ok(m) if m.is_dir() => {
					link_meta = Some(m);
					Kind::SymlinkDir
				},
				Ok(m) => {
					link_meta = Some(m);
					Kind::SymlinkFile
				},
				Err(_) => Kind::SymlinkFile,
			}
		} else {
			Kind::Other
		};
		let mut flags = 0;
		if name.first() == Some(&b'.') {
			flags |= Flags::HIDDEN;
		}
		path.truncate(base);
		path.extend_from_slice(&name);
		if parent_ignored || ignored(&path, kind.is_dir()) {
			flags |= Flags::IGNORED;
		}
		if with_meta {
			let meta = link_meta.or_else(|| entry.metadata().ok());
			if let Some(m) = meta {
				let mode = unix_mode(&m);
				if kind == Kind::File && mode & 0o111 != 0 && needs_exec_bit(&name) {
					flags |= Flags::EXEC;
				}
				flags |= Flags::META;
				let size = if kind.is_dir() { 0 } else { m.len() };
				let mtime = unix_secs(m.modified());
				let btime = unix_secs(m.created());
				out.push_meta(&name, kind, Flags(flags), size, mtime, btime, mode);
			} else {
				out.push(&name, kind, Flags(flags));
			}
		} else {
			if kind == Kind::File && needs_exec_bit(&name) && is_exec(&entry) {
				flags |= Flags::EXEC;
			}
			out.push(&name, kind, Flags(flags));
		}
	}
	out.sort();
	Ok(out)
}

/// A file time in Unix seconds (0 when the platform or file system keeps
/// none).
#[cfg(native)]
fn unix_secs(time: std::io::Result<std::time::SystemTime>) -> i64 {
	time
		.ok()
		.and_then(|t| match t.duration_since(std::time::UNIX_EPOCH) {
			Ok(d) => i64::try_from(d.as_secs()).ok(),
			Err(e) => i64::try_from(e.duration().as_secs()).ok().map(|s| -s),
		})
		.unwrap_or(0)
}

/// POSIX mode bits of `meta` (0 on non-Unix).
#[cfg(native)]
#[cfg_attr(
	not(unix),
	expect(clippy::missing_const_for_fn, reason = "only Unix reads the entry's mode")
)]
fn unix_mode(meta: &std::fs::Metadata) -> u32 {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		meta.permissions().mode()
	}
	#[cfg(not(unix))]
	{
		let _ = meta;
		0
	}
}

/// Whether a file's icon depends on its executable bit (its name alone
/// doesn't classify it).
#[cfg(native)]
fn needs_exec_bit(name: &[u8]) -> bool {
	crate::kind::FileKind::of(name, false, false) == crate::kind::FileKind::Other
}

/// Whether a directory entry has an executable bit.
#[cfg(native)]
#[cfg_attr(
	not(unix),
	expect(clippy::missing_const_for_fn, reason = "only Unix reads the entry's mode")
)]
fn is_exec(entry: &std::fs::DirEntry) -> bool {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		entry
			.metadata()
			.is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
	}
	#[cfg(not(unix))]
	{
		let _ = entry;
		false
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn listing(names: &[(&str, Kind)]) -> Listing {
		let mut l = Listing::default();
		for (n, k) in names {
			l.push(n.as_bytes(), *k, Flags(0));
		}
		l.sort();
		l
	}

	#[test]
	fn diff_then_patch_reaches_the_new_listing() {
		let old =
			listing(&[("a", Kind::File), ("b", Kind::Dir), ("c", Kind::File), ("d", Kind::File)]);
		let new =
			listing(&[("b", Kind::File), ("c", Kind::File), ("e", Kind::Dir), ("f10", Kind::File)]);
		let (added, removed) = old.diff(&new);
		assert_eq!(old.patched(&added, &removed), new);
		assert_eq!(new.find(b"e", true), Some(0));
		assert_eq!(new.find(b"e", false), None);
		// Many removals among kept names, across folders and natural order.
		let names: Vec<(String, Kind)> = (0..300)
			.map(|i| (format!("f{i}"), if i % 7 == 0 { Kind::Dir } else { Kind::File }))
			.collect();
		let all: Vec<(&str, Kind)> = names.iter().map(|(n, k)| (n.as_str(), *k)).collect();
		let kept: Vec<(&str, Kind)> = all
			.iter()
			.copied()
			.enumerate()
			.filter(|(i, _)| i % 3 != 1)
			.map(|(_, e)| e)
			.collect();
		let (old, new) = (listing(&all), listing(&kept));
		let (added, removed) = old.diff(&new);
		assert_eq!(removed.len(), 100);
		assert_eq!(old.patched(&added, &removed), new);
	}

	#[test]
	fn reading_marks_kinds_dotfiles_ignores_and_skips_git() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		std::fs::create_dir_all(root.join("src/.git")).unwrap();
		std::fs::create_dir(root.join("target")).unwrap();
		std::fs::write(root.join(".env"), "").unwrap();
		std::fs::write(root.join("file10"), "").unwrap();
		std::fs::write(root.join("file9.rs"), "").unwrap();
		#[cfg(unix)]
		std::os::unix::fs::symlink(root.join("src"), root.join("link")).unwrap();
		let mut asked = Vec::new();
		let l = read(root, b"", false, &mut |rel, dir| {
			asked.push(String::from_utf8_lossy(rel).into_owned());
			rel == b"target" && dir
		})
		.unwrap();
		// Only Unix makes the `link` symlink, so only there is the order known.
		#[cfg(unix)]
		{
			let names: Vec<_> = l
				.iter()
				.map(|e| String::from_utf8_lossy(e.name).into_owned())
				.collect();
			assert_eq!(names, ["link", "src", "target", ".env", "file9.rs", "file10"]);
		}
		assert!(
			l.get(l.find(b"target", true).unwrap())
				.flags
				.has(Flags::IGNORED)
		);
		assert!(
			l.get(l.find(b".env", false).unwrap())
				.flags
				.has(Flags::HIDDEN)
		);
		assert!(asked.contains(&String::from("target")));
		let inner = read(&root.join("src"), b"src", false, &mut |_, _| false).unwrap();
		assert!(inner.is_empty(), ".git is never listed");
	}

	#[test]
	fn read_meta_populates_size_mtime_and_diffs_changes() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		std::fs::create_dir(root.join("sub")).unwrap();
		std::fs::write(root.join("hello.txt"), "hello world").unwrap();
		let first = read_meta(root, b"", false, &mut |_, _| false).unwrap();
		let file = first.get(first.find(b"hello.txt", false).unwrap());
		assert!(file.flags.has(Flags::META));
		assert_eq!(file.size, 11);
		assert!(file.mtime > 0);
		let sub = first.get(first.find(b"sub", true).unwrap());
		assert!(sub.flags.has(Flags::META));
		assert_eq!(sub.size, 0);

		std::fs::write(root.join("hello.txt"), "hello world, updated!").unwrap();
		let second = read_meta(root, b"", false, &mut |_, _| false).unwrap();
		let (added, removed) = first.diff(&second);
		assert!(removed.is_empty());
		assert_eq!(added.len(), 1);
		assert_eq!(added.get(0).size, 21);
		assert_eq!(first.patched(&added, &removed), second);
	}
}
