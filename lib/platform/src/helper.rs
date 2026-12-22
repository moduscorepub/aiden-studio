//! The app's helper ([`MacBundle::helper`](crate::MacBundle::helper)): a
//! background app inside its macOS bundle, at
//! [`helper_bundle`](crate::helper_bundle), whose executable of its own,
//! named as the app's, runs a long-lived process Launch Services must not
//! take for the app (Aiden's menu bar extra, `aiden-tray`).
//!
//! [`helper_program`] finds the helper's executable for the app's, and
//! [`app_program`] the app's executable for the helper's: a process of the
//! helper starts the app's own processes (its agents, its windows) as the
//! app.

use std::path::{Path, PathBuf};

use crate::AppIdentity;

/// The executable of `app`'s helper for the app's `exe`.
///
/// That is the helper's when `exe` is a macOS bundle's executable
/// (`<App>.app/Contents/MacOS/<exe>`) and the bundle carries the helper;
/// else `exe` (another system, a development build, an older bundle).
pub fn helper_program(app: &AppIdentity, exe: &Path) -> PathBuf {
	if let Some(helper) = crate::helper_bundle(app)
		&& let Some(name) = exe.file_name()
		&& let Some(bundle) = exe
			.parent()
			.filter(|dir| dir.ends_with("Contents/MacOS"))
			.and_then(Path::parent)
			.and_then(Path::parent)
	{
		let program = bundle.join(helper).join("Contents/MacOS").join(name);
		if program.is_file() {
			return program;
		}
	}
	exe.to_owned()
}

/// The app's own executable for `exe`: the enclosing bundle's
/// `Contents/MacOS/<exe>` when `exe` is the executable of `app`'s helper
/// ([`helper_program`]), else `exe`.
pub fn app_program(app: &AppIdentity, exe: &Path) -> PathBuf {
	if let Some(helper) = crate::helper_bundle(app)
		&& let Some(name) = exe.file_name()
		&& let Some(dir) = exe.parent()
	{
		let within = Path::new(&helper).join("Contents/MacOS");
		if dir.ends_with(&within)
			&& let Some(bundle) = dir.ancestors().nth(within.components().count())
		{
			let program = bundle.join("Contents/MacOS").join(name);
			if program.is_file() {
				return program;
			}
		}
	}
	exe.to_owned()
}

#[cfg(test)]
mod tests {
	use std::fs;

	use super::{app_program, helper_program};
	use crate::{AppIdentity, BundleConfig, MacBundle};

	fn app(helper: Option<&'static str>) -> AppIdentity {
		AppIdentity {
			id:     "ca.rbc.aidenstudio.example".into(),
			name:   "Example".into(),
			icon:   None,
			bundle: BundleConfig {
				mac: MacBundle { helper, ..MacBundle::DEFAULT },
				..BundleConfig::DEFAULT
			},
		}
	}

	#[test]
	fn the_app_and_its_helper_map_to_each_others_executable() {
		let root = tempfile::tempdir().expect("a temporary folder");
		let macos = root.path().join("Example.app/Contents/MacOS");
		fs::create_dir_all(&macos).expect("the bundle's folder");
		let exe = macos.join("example");
		fs::write(&exe, "").expect("the executable");
		let tray = app(Some("Tray"));
		// An older bundle carries no helper.
		assert_eq!(helper_program(&tray, &exe), exe);
		let helper = root
			.path()
			.join("Example.app/Contents/Helpers/Example Tray.app/Contents/MacOS");
		fs::create_dir_all(&helper).expect("the helper's folder");
		let own = helper.join("example");
		fs::write(&own, "").expect("the helper's executable");
		assert_eq!(helper_program(&tray, &exe), own);
		assert_eq!(app_program(&tray, &own), exe);
		// Each is its own program already.
		assert_eq!(helper_program(&tray, &own), own);
		assert_eq!(app_program(&tray, &exe), exe);
		// An app without a helper runs its executable everywhere.
		let plain = app(None);
		assert_eq!(helper_program(&plain, &exe), exe);
		assert_eq!(app_program(&plain, &own), own);
		// Outside a bundle, as a development build runs.
		let bare = root.path().join("example");
		assert_eq!(helper_program(&tray, &bare), bare);
		assert_eq!(app_program(&tray, &bare), bare);
	}
}
