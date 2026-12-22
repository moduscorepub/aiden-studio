//! The Python kernel package, embedded in the binary and installed on
//! demand under a content-hashed directory so every build runs its own copy.

use std::{
	fs, io,
	path::{Path, PathBuf},
	sync::LazyLock,
	time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};
use aiden_encoding::hex;

/// Package name (`python -m aiden_kernel`).
pub const PACKAGE: &str = "aiden_kernel";

/// The package's files: name and contents.
const FILES: &[(&str, &str)] = &[
	("__init__.py", include_str!("../../kernel/aiden_kernel/__init__.py")),
	("__main__.py", include_str!("../../kernel/aiden_kernel/__main__.py")),
	("_wire.py", aiden_filetype::mime::PYTHON_CONSTANTS),
	("media.py", include_str!("../../kernel/aiden_kernel/media.py")),
	("autoreload.py", include_str!("../../kernel/aiden_kernel/autoreload.py")),
	("complete.py", include_str!("../../kernel/aiden_kernel/complete.py")),
	("display.py", include_str!("../../kernel/aiden_kernel/display.py")),
	("execute.py", include_str!("../../kernel/aiden_kernel/execute.py")),
	("inspection.py", include_str!("../../kernel/aiden_kernel/inspection.py")),
	("kernel.py", include_str!("../../kernel/aiden_kernel/kernel.py")),
	("magics.py", include_str!("../../kernel/aiden_kernel/magics.py")),
	("mpl_backend.py", include_str!("../../kernel/aiden_kernel/mpl_backend.py")),
	("protocol.py", include_str!("../../kernel/aiden_kernel/protocol.py")),
	("shim.py", include_str!("../../kernel/aiden_kernel/shim.py")),
	("tracebacks.py", include_str!("../../kernel/aiden_kernel/tracebacks.py")),
	("transform.py", include_str!("../../kernel/aiden_kernel/transform.py")),
	("variables.py", include_str!("../../kernel/aiden_kernel/variables.py")),
];

/// Hex digest of every file's name and contents (16 bytes' worth).
static HASH: LazyLock<String> = LazyLock::new(|| {
	let mut hasher = Sha256::new();
	for (name, contents) in FILES {
		hasher.update(name.as_bytes());
		hasher.update([0]);
		hasher.update(contents.as_bytes());
		hasher.update([0]);
	}
	hex::encode(&hasher.finalize()[..16])
});

fn hash() -> &'static str {
	&HASH
}

/// Whether `root` holds a complete install.
fn installed(root: &Path) -> bool {
	FILES
		.iter()
		.all(|(name, _)| root.join(PACKAGE).join(name).is_file())
}

/// Installs the package under `runtime/<hash>/` unless already there and
/// returns that directory (the one to put on `PYTHONPATH`).
///
/// Files are written to a temporary sibling that is then renamed into place,
/// so a concurrent start never sees a half-written package.
pub fn install(runtime: &Path) -> io::Result<PathBuf> {
	let root = runtime.join(hash());
	if installed(&root) {
		return Ok(root);
	}
	fs::create_dir_all(runtime)?;
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or_default(|since| since.as_nanos());
	let temp = runtime.join(format!(".{}-{}-{nanos}.tmp", hash(), std::process::id()));
	let written = write_files(&temp.join(PACKAGE));
	if let Err(error) = written {
		let _ = fs::remove_dir_all(&temp);
		return Err(error);
	}
	match fs::rename(&temp, &root) {
		Ok(()) => Ok(root),
		Err(error) => {
			let _ = fs::remove_dir_all(&temp);
			// Another process won the race, or a partial directory from a
			// crashed install sits in the way.
			if installed(&root) {
				return Ok(root);
			}
			if root.exists() {
				fs::remove_dir_all(&root)?;
				write_files(&root.join(PACKAGE))?;
				return Ok(root);
			}
			Err(error)
		},
	}
}

fn write_files(dir: &Path) -> io::Result<()> {
	fs::create_dir_all(dir)?;
	for (name, contents) in FILES {
		fs::write(dir.join(name), contents)?;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn install_reuses_the_hashed_directory() {
		let runtime = tempfile::tempdir().unwrap();
		let first = install(runtime.path()).unwrap();
		assert!(installed(&first));
		let main = first.join(PACKAGE).join("__main__.py");
		let stamp = fs::metadata(&main).unwrap().modified().unwrap();
		let second = install(runtime.path()).unwrap();
		assert_eq!(first, second);
		assert_eq!(fs::metadata(&main).unwrap().modified().unwrap(), stamp);
		let entries = fs::read_dir(runtime.path()).unwrap().count();
		assert_eq!(entries, 1, "no temporary directories left behind");
	}

	#[test]
	fn install_repairs_a_partial_directory() {
		let runtime = tempfile::tempdir().unwrap();
		let root = runtime.path().join(hash());
		fs::create_dir_all(root.join(PACKAGE)).unwrap();
		fs::write(root.join(PACKAGE).join("__init__.py"), "").unwrap();
		let installed_root = install(runtime.path()).unwrap();
		assert_eq!(installed_root, root);
		assert!(installed(&root));
	}
}
