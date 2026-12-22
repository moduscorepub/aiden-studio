//! Icons for files and folders by name: [`Icon::for_entry`].
//!
//! The `mi-*` glyphs and the tables are VS Code's Material Icon Theme as
//! Celestial Icons sets it up, in one color (`tools/icons/file-icons.ts`
//! imports them; `NOTICE.md`). A name resolves as VS Code resolves an icon
//! theme: the exact name (`fileNames`, `folderNames`), then the longest
//! extension (`fileExtensions`: `test.ts` before `ts`), then the language
//! VS Code's built-in extensions give it (`foo.gitignore`), then the default.
//! Names match lowercased.
//!
//! ```ignore
//! use aiden_icons::{Entry, Icon};
//! let icon = Icon::for_entry("main.rs", Entry::File { exec: false });
//! assert_eq!(icon, Icon::MiRust);
//! ```

#[rustfmt::skip]
mod table;

use crate::Icon;

/// What a name belongs to, for [`Icon::for_entry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
	/// A file.
	File {
		/// Executable: a console when nothing names it.
		exec: bool,
	},
	/// A folder.
	Folder {
		/// Expanded: the open folder icons.
		open: bool,
	},
}

/// The longest name tail matched: names are matched by their last this many
/// bytes, the part extensions are in.
const TAIL: usize = 64;

impl Icon {
	/// The icon for the file or folder named `name` (its last path segment,
	/// in any case); module docs for the order of matches.
	pub fn for_entry(name: &str, entry: Entry) -> Self {
		let mut buf = [0_u8; TAIL];
		let (name, whole) = lowercase(name, &mut buf);
		match entry {
			Entry::Folder { open } => {
				let (closed, expanded) = whole
					.then(|| find(&table::FOLDERS, name))
					.flatten()
					.unwrap_or((table::FOLDER, table::FOLDER_OPEN));
				if open { expanded } else { closed }
			},
			Entry::File { exec } => whole
				.then(|| find(&table::FILE_NAMES, name))
				.flatten()
				.or_else(|| extensions(name).find_map(|ext| find(&table::FILE_EXTS, ext)))
				.or_else(|| whole.then(|| find(&table::LANG_NAMES, name)).flatten())
				.or_else(|| extensions(name).find_map(|ext| find(&table::LANG_EXTS, ext)))
				.unwrap_or(if exec { table::EXEC } else { table::FILE }),
		}
	}
}

/// `name`'s last [`TAIL`] bytes (from a character boundary) ASCII-lowercased
/// into `buf`, and whether that is all of it.
fn lowercase<'a>(name: &str, buf: &'a mut [u8; TAIL]) -> (&'a str, bool) {
	let start = name.ceil_char_boundary(name.len().saturating_sub(TAIL));
	let tail = &mut buf[..name.len() - start];
	tail.copy_from_slice(&name.as_bytes()[start..]);
	tail.make_ascii_lowercase();
	// ASCII lowercasing keeps the UTF-8 the slice started as.
	(std::str::from_utf8(tail).unwrap_or_default(), start == 0)
}

/// The value for `key` in sorted `table`.
fn find<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
	table
		.binary_search_by(|(k, _)| k.cmp(&key))
		.ok()
		.map(|at| table[at].1)
}

/// `name`'s extensions as VS Code takes them, longest first: the text after
/// each of its dots (`a.tar.gz`: `tar.gz`, `gz`; `.env`: `env`).
fn extensions(name: &str) -> impl Iterator<Item = &str> {
	name
		.match_indices('.')
		.map(|(at, _)| &name[at + 1..])
		.filter(|ext| !ext.is_empty())
}

#[cfg(test)]
mod tests {
	use super::{Entry, Icon};

	const FILE: Entry = Entry::File { exec: false };

	#[test]
	fn names_beat_extensions_and_longer_extensions_beat_shorter() {
		assert_eq!(Icon::for_entry("Cargo.toml", FILE), Icon::MiRocket);
		assert_eq!(Icon::for_entry("zzz.toml", FILE), Icon::MiToml);
		assert_eq!(Icon::for_entry("rows.RS", FILE), Icon::MiRust);
		assert_eq!(Icon::for_entry("app.test.ts", FILE), Icon::MiTestTs);
		assert_eq!(Icon::for_entry("app.ts", FILE), Icon::MiTypescript);
		assert_eq!(Icon::for_entry("backup.tar.gz", FILE), Icon::MiZip);
		// A dotfile's name after the dot is an extension.
		assert_eq!(Icon::for_entry(".env", FILE), Icon::MiTune);
	}

	#[test]
	fn languages_come_after_the_theme_and_defaults_last() {
		assert_eq!(Icon::for_entry("site.gitignore", FILE), Icon::MiGit);
		assert_eq!(Icon::for_entry("notes.zzz", FILE), Icon::MiFile);
		assert_eq!(Icon::for_entry("deploy", Entry::File { exec: true }), Icon::MiConsole);
		assert_eq!(Icon::for_entry("deploy.rs", Entry::File { exec: true }), Icon::MiRust);
	}

	#[test]
	fn folders_resolve_by_name_and_open_state() {
		assert_eq!(Icon::for_entry("src", Entry::Folder { open: false }), Icon::MiFolderSrc);
		assert_eq!(Icon::for_entry("SRC", Entry::Folder { open: true }), Icon::MiFolderSrcOpen);
		assert_eq!(Icon::for_entry("zzz", Entry::Folder { open: false }), Icon::MiFolder);
		assert_eq!(Icon::for_entry("zzz", Entry::Folder { open: true }), Icon::MiFolderOpen);
		assert_eq!(Icon::for_entry("src", FILE), Icon::MiFile);
	}

	#[test]
	fn long_names_match_by_their_extension() {
		// 83 bytes, the tail cut inside an `é`.
		let long = format!("{}.rs", "é".repeat(40));
		assert_eq!(Icon::for_entry(&long, FILE), Icon::MiRust);
	}
}
