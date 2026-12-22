//! `<app> bundle`: packages a macOS executable as an app bundle
//! (`<Name>.app`) declaring the app's identity, icon, URL schemes and file
//! types ([`aiden_platform::info_plist`]), so Launch Services, the Dock
//! and notifications know it. Any host writes it: a Linux build of the app
//! packages its cross-compiled macOS executable.

use std::{
	fmt, fs, io,
	path::{Path, PathBuf},
};

use aiden_platform::{AppIdentity, Associations};

/// Why a bundle could not be written.
#[derive(Debug)]
pub enum BundleError {
	/// The executable to bundle has no file name.
	Executable(PathBuf),
	/// The destination exists and is not an app bundle (it is left alone).
	NotABundle(PathBuf),
	/// The app has a helper ([`aiden_platform::MacBundle::helper`], at
	/// this path in the bundle) and no executable was given for it.
	Helper(String),
	/// A file type's document icon is missing or unreadable.
	Icon {
		/// The icon.
		path:   PathBuf,
		/// The I/O error.
		source: io::Error,
	},
	/// Writing the bundle failed.
	Write {
		/// What was being written.
		path:   PathBuf,
		/// The I/O error.
		source: io::Error,
	},
}

impl fmt::Display for BundleError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let text = match self {
			Self::Executable(path) => {
				aiden_i18n::tr!("bundle.executable", path = path.to_string_lossy(),)
			},
			Self::NotABundle(path) => {
				aiden_i18n::tr!("bundle.not_a_bundle", path = path.to_string_lossy(),)
			},
			Self::Helper(helper) => aiden_i18n::tr!("bundle.helper", helper = helper),
			Self::Icon { path, source } => aiden_i18n::tr!(
				"bundle.icon",
				path = path.to_string_lossy(),
				error = source.to_string(),
			),
			Self::Write { path, source } => aiden_i18n::tr!(
				"bundle.write",
				path = path.to_string_lossy(),
				error = source.to_string(),
			),
		};
		f.write_str(&text)
	}
}

impl std::error::Error for BundleError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Icon { source, .. } | Self::Write { source, .. } => Some(source),
			_ => None,
		}
	}
}

/// Attaches the path being written to an I/O error.
fn at(path: &Path) -> impl FnOnce(io::Error) -> BundleError + '_ {
	move |source| BundleError::Write { path: path.to_owned(), source }
}

/// Writes `<out>/<name>.app` for `app` (replacing an earlier bundle there):
/// `Contents/MacOS/<exe>` copied from `exe`, `Contents/Info.plist`
/// declaring `associations` at `version`, `Contents/PkgInfo`, the app's
/// launch agents in `Contents/Library/LaunchAgents`
/// ([`aiden_platform::agent_plist`]), its launch daemons in
/// `Contents/Library/LaunchDaemons` ([`aiden_platform::daemon_plist`]),
/// and the app icon (`<exe>.icns`
/// holding `icns`, when given) and the file types' document icons in
/// `Contents/Resources`. An app with a helper
/// ([`aiden_platform::MacBundle::helper`]) gets it as well
/// ([`aiden_platform::helper_bundle`]): `helper`, the helper's own
/// executable (Aiden's `aiden-tray`), named as the app's, its `Info.plist`
/// ([`aiden_platform::helper_plist`]), `PkgInfo` and app icon. Returns the
/// bundle's path.
///
/// # Errors
/// See [`BundleError`]; [`BundleError::Helper`] when the app has a helper
/// and `helper` is `None`.
pub fn write(
	app: &AppIdentity,
	associations: &Associations,
	exe: &Path,
	helper: Option<&Path>,
	icns: Option<&[u8]>,
	out: &Path,
	version: &str,
) -> Result<PathBuf, BundleError> {
	let exe_name = exe
		.file_name()
		.ok_or_else(|| BundleError::Executable(exe.to_owned()))?
		.to_string_lossy()
		.into_owned();
	let helper = match (aiden_platform::helper_bundle(app), helper) {
		(Some(path), Some(helper)) => Some((path, helper)),
		(Some(path), None) => return Err(BundleError::Helper(path)),
		(None, _) => None,
	};
	let bundle = out.join(format!("{}.app", app.name));
	if bundle.exists() {
		if !bundle.join("Contents/Info.plist").is_file() {
			return Err(BundleError::NotABundle(bundle));
		}
		fs::remove_dir_all(&bundle).map_err(at(&bundle))?;
	}
	let contents = bundle.join("Contents");
	let icon = icns.map(|_| exe_name.as_str());
	let text = aiden_platform::info_plist(app, associations, &exe_name, version, icon);
	write_app(&contents, exe, &exe_name, &text)?;
	if let Some((path, exe)) = helper
		&& let Some(text) = aiden_platform::helper_plist(app, &exe_name, version, icon)
	{
		let helper = bundle.join(&path).join("Contents");
		write_app(&helper, exe, &exe_name, &text)?;
		if let Some(icns) = icns {
			let resources = helper.join("Resources");
			fs::create_dir_all(&resources).map_err(at(&resources))?;
			let path = resources.join(format!("{exe_name}.icns"));
			fs::write(&path, icns).map_err(at(&path))?;
		}
	}
	if !app.bundle.agents.is_empty() {
		let agents = contents.join("Library/LaunchAgents");
		fs::create_dir_all(&agents).map_err(at(&agents))?;
		for agent in app.bundle.agents {
			let path = agents.join(format!("{}.plist", agent.label(&app.id)));
			let text = aiden_platform::agent_plist(app, agent, &exe_name);
			fs::write(&path, text).map_err(at(&path))?;
		}
	}
	if !app.bundle.daemons.is_empty() {
		let daemons = contents.join("Library/LaunchDaemons");
		fs::create_dir_all(&daemons).map_err(at(&daemons))?;
		for daemon in app.bundle.daemons {
			let path = daemons.join(format!("{}.plist", daemon.label(&app.id)));
			let text = aiden_platform::daemon_plist(app, daemon, &exe_name);
			fs::write(&path, text).map_err(at(&path))?;
		}
	}
	let icons: Vec<&PathBuf> = associations
		.file_types
		.iter()
		.filter_map(|kind| kind.icon.as_ref())
		.collect();
	if icns.is_some() || !icons.is_empty() {
		let resources = contents.join("Resources");
		fs::create_dir_all(&resources).map_err(at(&resources))?;
		if let Some(icns) = icns {
			let path = resources.join(format!("{exe_name}.icns"));
			fs::write(&path, icns).map_err(at(&path))?;
		}
		for icon in icons {
			let Some(name) = icon.file_name() else {
				let source = io::Error::new(
					io::ErrorKind::InvalidInput,
					aiden_i18n::tr!("bundle.not_a_file").into_owned(),
				);
				return Err(BundleError::Icon { path: icon.clone(), source });
			};
			fs::copy(icon, resources.join(name))
				.map_err(|source| BundleError::Icon { path: icon.clone(), source })?;
		}
	}
	Ok(bundle)
}

/// Writes an app bundle's `contents` (its `Contents` folder):
/// `MacOS/<exe_name>` copied from `exe`, `Info.plist` holding `info` and
/// `PkgInfo`.
fn write_app(contents: &Path, exe: &Path, exe_name: &str, info: &str) -> Result<(), BundleError> {
	let macos = contents.join("MacOS");
	fs::create_dir_all(&macos).map_err(at(&macos))?;
	let binary = macos.join(exe_name);
	fs::copy(exe, &binary).map_err(at(&binary))?;
	let plist = contents.join("Info.plist");
	fs::write(&plist, info).map_err(at(&plist))?;
	let pkg_info = contents.join("PkgInfo");
	fs::write(&pkg_info, "APPL????").map_err(at(&pkg_info))?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use std::fs;

	use aiden_platform::{Agent, AppIdentity, Associations, BundleConfig, Daemon, MacBundle};

	#[test]
	fn the_helper_app_runs_its_own_executable_and_agents_and_daemons_run_the_app() {
		const AGENTS: &[Agent] =
			&[Agent::new("daemon", &["daemon"]), Agent::login("login", &["daemon", "--login"])];
		const DAEMONS: &[Daemon] = &[Daemon::new("root", &["root"])];
		let app = AppIdentity {
			id:     "ca.rbc.aidenstudio.example".into(),
			name:   "Example".into(),
			icon:   None,
			bundle: BundleConfig {
				agents: AGENTS,
				daemons: DAEMONS,
				mac: MacBundle { helper: Some("Tray"), ..MacBundle::DEFAULT },
				..BundleConfig::DEFAULT
			},
		};
		let root = tempfile::tempdir().expect("a temporary folder");
		let exe = root.path().join("example");
		fs::write(&exe, "the app").expect("the executable");
		let tray = root.path().join("example-tray");
		fs::write(&tray, "the tray").expect("the helper's executable");
		let out = root.path().join("out");
		let associations = Associations::default();
		let missing = super::write(&app, &associations, &exe, None, Some(b"icon"), &out, "1.2");
		assert!(matches!(missing, Err(super::BundleError::Helper(_))), "{missing:?}");
		let bundle = super::write(&app, &associations, &exe, Some(&tray), Some(b"icon"), &out, "1.2")
			.expect("the bundle is written");
		let read = |path: &str| fs::read_to_string(bundle.join(path)).expect(path);
		let helper = "Contents/Helpers/Example Tray.app/Contents";
		assert_eq!(read(&format!("{helper}/MacOS/example")), "the tray");
		assert_eq!(read(&format!("{helper}/Resources/example.icns")), "icon");
		assert_eq!(read(&format!("{helper}/PkgInfo")), "APPL????");
		let info = read(&format!("{helper}/Info.plist"));
		assert!(info.contains("<string>ca.rbc.aidenstudio.example.tray</string>"), "{info}");
		assert!(info.contains("<key>LSBackgroundOnly</key>"), "{info}");
		let daemon = read("Contents/Library/LaunchAgents/ca.rbc.aidenstudio.example.daemon.plist");
		assert!(daemon.contains("<string>Contents/MacOS/example</string>"), "{daemon}");
		let login = read("Contents/Library/LaunchAgents/ca.rbc.aidenstudio.example.login.plist");
		assert!(login.contains("<string>Contents/MacOS/example</string>"), "{login}");
		let root = read("Contents/Library/LaunchDaemons/ca.rbc.aidenstudio.example.root.plist");
		assert!(root.contains("<string>Contents/MacOS/example</string>"), "{root}");
		assert_eq!(read("Contents/MacOS/example"), "the app");
		assert!(read("Contents/Info.plist").contains("<string>ca.rbc.aidenstudio.example</string>"));
	}
}
