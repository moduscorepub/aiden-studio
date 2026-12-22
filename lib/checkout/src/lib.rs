//! Locate a developer crate at run time, without recording its build checkout.

use std::{
	env,
	path::{Path, PathBuf},
};

/// A Cargo package and one of its source files, relative to its workspace.
#[derive(Clone, Copy, Debug)]
pub struct SourceCrate {
	/// The package name (`CARGO_PKG_NAME`).
	pub package: &'static str,
	/// One of its source files (`file!()`).
	pub source:  &'static str,
}

impl SourceCrate {
	/// Finds the crate selected by Cargo, including `cargo run --manifest-path`
	/// from elsewhere. Outside Cargo, prefer a checkout containing the working
	/// directory over the checkout containing a possibly reused executable.
	#[must_use]
	pub fn dir(self) -> Option<PathBuf> {
		if let Some(manifest) = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from) {
			if env::var_os("CARGO_PKG_NAME").is_some_and(|name| name == self.package) {
				return Some(manifest);
			}
			if let Some(dir) = self.dir_from(&manifest) {
				return Some(dir);
			}
		}
		env::current_dir()
			.ok()
			.and_then(|cwd| self.dir_from(&cwd))
			.or_else(|| {
				env::current_exe()
					.ok()
					.and_then(|exe| self.dir_from(exe.parent()?))
			})
	}

	fn dir_from(self, start: &Path) -> Option<PathBuf> {
		let source = start
			.ancestors()
			.map(|dir| dir.join(self.source))
			.find(|p| p.is_file())?;
		source
			.parent()?
			.ancestors()
			.find(|dir| dir.join("Cargo.toml").is_file())
			.map(Path::to_owned)
	}
}

/// Finds the calling example's crate directory at run time.
///
/// # Panics
/// When neither Cargo nor the working directory nor the executable identifies
/// the crate.
#[macro_export]
macro_rules! crate_dir {
	() => {
		$crate::SourceCrate { package: ::core::env!("CARGO_PKG_NAME"), source: ::core::file!() }
			.dir()
			.expect("cannot locate crate sources: run with cargo run or from the checkout")
	};
}

#[cfg(test)]
mod tests {
	use std::{env, path::PathBuf};

	use super::SourceCrate;

	#[test]
	fn cargo_selects_the_running_crate_without_a_source_search() {
		let running = SourceCrate { package: env!("CARGO_PKG_NAME"), source: "no/such/file.rs" };
		assert_eq!(running.dir(), env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from));
	}

	#[test]
	fn source_lookup_needs_no_git_metadata_or_build_directory() {
		let manifest = env::current_dir().unwrap();
		let source = SourceCrate { package: "another-crate", source: file!() };
		assert_eq!(
			source
				.dir_from(&manifest.join("src"))
				.unwrap()
				.canonicalize()
				.unwrap(),
			manifest.canonicalize().unwrap()
		);
		assert_eq!(SourceCrate { source: "no/such/file.rs", ..source }.dir_from(&manifest), None);
	}
}
