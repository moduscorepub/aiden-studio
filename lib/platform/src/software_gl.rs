//! Mesa's software rasterizers for the CPU renderer on Linux.
//!
//! The renderer draws on the CPU only with an adapter of the CPU kind, which
//! on Linux is one of Mesa's: Vulkan's lavapipe or GL's llvmpipe.
//!
//! - The Vulkan loader lists lavapipe only when its driver manifest
//!   (`lvp_icd.<arch>.json`) is installed: Debian, Ubuntu and Fedora ship it in
//!   `mesa-vulkan-drivers`, Arch in `vulkan-swrast`, and machines that run a
//!   GPU vendor's own driver often lack it ([`lavapipe_installed`]).
//! - The renderer's GL adapter is EGL's display, which comes up on the GPU's
//!   driver unless Mesa is told to rasterize in software
//!   (`LIBGL_ALWAYS_SOFTWARE`, read as each display initializes). Under
//!   libglvnd the vendor that answers must be Mesa, too: NVIDIA's comes first
//!   and ignores that variable, so `__EGL_VENDOR_LIBRARY_FILENAMES` (read once,
//!   as libEGL first loads its vendors) leaves Mesa's alone ([`mesa_vendor`]).
//!
//! Mesa takes either only from the environment, so [`prepare`] sets them,
//! first thing as the process starts, when the CPU renderer is asked for and
//! lavapipe is missing. It names what it set in [`ADDED`], so the programs
//! the process starts go without them: a later instance of the app (a
//! restart) drops them as it starts ([`prepare`] again), and desktop
//! programs (`xdg-open` and what it opens) are started without them
//! ([`scrub`]). A terminal's panes never see them: they start from the
//! login's environment (`aiden_login::env`).

#[cfg(target_os = "linux")]
use std::process::Command;
use std::{
	ffi::{OsStr, OsString},
	path::{Path, PathBuf},
};

/// Names the variables [`prepare`] set, comma-separated, for the programs
/// this process starts to drop.
pub const ADDED: &str = "AIDEN_SOFTWARE_GL";

/// Mesa's switch to its software rasterizer (llvmpipe, else softpipe).
const SOFTWARE: &str = "LIBGL_ALWAYS_SOFTWARE";

/// libglvnd's list of the only EGL vendor manifests to load.
const VENDORS: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";

/// Every variable [`prepare`] may set: all [`ADDED`] may name.
const VARS: [&str; 2] = [SOFTWARE, VENDORS];

/// Where the Vulkan loader looks for driver manifests besides the XDG base
/// directories: the system configuration (`/etc`, `/usr/local/etc` for a
/// loader built under `/usr/local`) and NixOS's graphics drivers.
const ICD_ROOTS: [&str; 3] = ["/etc", "/usr/local/etc", "/run/opengl-driver/share"];

/// Where libglvnd looks for EGL vendor manifests: its configuration and
/// data directories, and NixOS's graphics drivers (which its libglvnd is
/// built to read).
const VENDOR_DIRS: [&str; 3] = [
	"/etc/glvnd/egl_vendor.d",
	"/usr/share/glvnd/egl_vendor.d",
	"/run/opengl-driver/share/glvnd/egl_vendor.d",
];

/// Readies the environment for the CPU renderer when `cpu` asks for it.
///
/// Drops the variables an earlier process [`ADDED`] (the app restarting
/// itself inherits them), then, when `cpu`, sets what puts the GL adapter
/// on Mesa's llvmpipe: unless lavapipe is installed, which Vulkan draws with,
/// and never over a value the user set.
///
/// # Safety
///
/// No other thread may run: it sets and removes environment variables,
/// which C code (Mesa, libglvnd, libc) reads without a lock. Call it first
/// thing in `main`.
#[cfg(target_os = "linux")]
pub unsafe fn prepare(cpu: bool) {
	if let Some(marker) = std::env::var_os(ADDED) {
		for var in added_in(&marker) {
			// SAFETY: the caller runs no other thread.
			unsafe { std::env::remove_var(var) };
		}
		// SAFETY: as above.
		unsafe { std::env::remove_var(ADDED) };
	}
	if !cpu {
		return;
	}
	let var = |name: &str| std::env::var_os(name);
	let set = plan(lavapipe_installed(&var), mesa_vendor(&var), |name| var(name).is_some());
	if set.is_empty() {
		return;
	}
	for (name, value) in &set {
		// SAFETY: the caller runs no other thread.
		unsafe { std::env::set_var(name, value) };
	}
	let names: Vec<&str> = set.iter().map(|(name, _)| *name).collect();
	// SAFETY: as above.
	unsafe { std::env::set_var(ADDED, names.join(",")) };
}

/// The variables [`prepare`] set in this process ([`ADDED`]).
#[cfg(target_os = "linux")]
pub fn added() -> Vec<&'static str> {
	std::env::var_os(ADDED).map_or_default(|marker| added_in(&marker).collect())
}

/// Starts `command` without what [`prepare`] set: a desktop program draws
/// on its GPU whatever this app draws with.
#[cfg(target_os = "linux")]
pub fn scrub(command: &mut Command) -> &mut Command {
	for var in added() {
		command.env_remove(var);
	}
	command.env_remove(ADDED)
}

/// What to set for the CPU renderer: nothing when `lavapipe` is installed;
/// otherwise Mesa's software switch, and the EGL vendors narrowed to Mesa's
/// manifest `mesa` when another vendor would answer first; neither where
/// `is_set` says the user set it.
fn plan(
	lavapipe: bool,
	mesa: Option<PathBuf>,
	is_set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, OsString)> {
	if lavapipe {
		return Vec::new();
	}
	let mut set = Vec::new();
	if !is_set(SOFTWARE) {
		set.push((SOFTWARE, OsString::from("1")));
	}
	if let Some(mesa) = mesa
		&& !is_set(VENDORS)
	{
		set.push((VENDORS, mesa.into_os_string()));
	}
	set
}

/// The variables an [`ADDED`] value names: only ones [`prepare`] sets, so a
/// stray value never drops anything else.
fn added_in(marker: &OsStr) -> impl Iterator<Item = &'static str> {
	let marker = marker.to_string_lossy();
	VARS
		.into_iter()
		.filter(move |var| marker.split(',').any(|name| name == *var))
}

/// Whether the Vulkan loader finds lavapipe's manifest, with the
/// environment `var`. A loader told which drivers to select or disable
/// (`VK_LOADER_DRIVERS_SELECT`, `VK_LOADER_DRIVERS_DISABLE`) may skip it, so
/// it counts as missing then.
fn lavapipe_installed(var: &impl Fn(&str) -> Option<OsString>) -> bool {
	if var("VK_LOADER_DRIVERS_SELECT").is_some() || var("VK_LOADER_DRIVERS_DISABLE").is_some() {
		return false;
	}
	icd_paths(var).iter().any(|path| {
		if path.is_dir() {
			std::fs::read_dir(path).is_ok_and(|entries| {
				entries
					.filter_map(Result::ok)
					.any(|entry| is_lavapipe(&entry.file_name()))
			})
		} else {
			path.file_name().is_some_and(is_lavapipe) && path.is_file()
		}
	})
}

/// Where the Vulkan loader looks for driver manifests (files or
/// directories), with the environment `var`: only `VK_DRIVER_FILES` (or the
/// older `VK_ICD_FILENAMES`) when set; else `VK_ADD_DRIVER_FILES`, then
/// `vulkan/icd.d` in the XDG configuration directories, the system
/// configuration, the XDG data directories and NixOS's drivers.
fn icd_paths(var: &impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
	let list = |name: &str| {
		var(name)
			.filter(|value| !value.is_empty())
			.map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
	};
	if let Some(only) = list("VK_DRIVER_FILES").or_else(|| list("VK_ICD_FILENAMES")) {
		return only;
	}
	let home = var("HOME").map(PathBuf::from);
	let user = |name: &str, fallback: &str| {
		list(name)
			.and_then(|dirs| dirs.into_iter().next())
			.or_else(|| home.as_ref().map(|home| home.join(fallback)))
	};
	let system = |name: &str, fallback: &str| {
		list(name).unwrap_or_else(|| std::env::split_paths(fallback).collect())
	};
	let mut roots = Vec::new();
	roots.extend(user("XDG_CONFIG_HOME", ".config"));
	roots.extend(system("XDG_CONFIG_DIRS", "/etc/xdg"));
	roots.extend(ICD_ROOTS.into_iter().map(PathBuf::from));
	roots.extend(user("XDG_DATA_HOME", ".local/share"));
	roots.extend(system("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
	let mut paths = list("VK_ADD_DRIVER_FILES").unwrap_or_default();
	paths.extend(roots.iter().map(|root| root.join("vulkan/icd.d")));
	paths
}

/// Whether `name` is lavapipe's driver manifest for this process's
/// architecture: `lvp_icd.json`, or `lvp_icd.<arch>.json` with Mesa's name
/// for it (`x86_64`, `aarch64`, which Rust's match), not a 32-bit one
/// installed beside it.
fn is_lavapipe(name: &OsStr) -> bool {
	let Some(name) = name.to_str() else {
		return false;
	};
	let Some(rest) = name.strip_circumfix("lvp_icd", ".json") else {
		return false;
	};
	rest.is_empty() || rest.strip_prefix('.') == Some(std::env::consts::ARCH)
}

/// libglvnd's manifest for Mesa's EGL when another vendor's would answer
/// before it, with the environment `var`: `None` without libglvnd, with Mesa
/// the only vendor, or with the user's own vendor list.
fn mesa_vendor(var: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
	if var(VENDORS).is_some() {
		return None;
	}
	let dirs = var("__EGL_VENDOR_LIBRARY_DIRS")
		.filter(|value| !value.is_empty())
		.map_or_else(
			|| VENDOR_DIRS.into_iter().map(PathBuf::from).collect(),
			|value| std::env::split_paths(&value).collect::<Vec<_>>(),
		);
	mesa_among(dirs.iter().flat_map(|dir| manifests(dir)))
}

/// The JSON manifests in `dir` with their text, in name order (libglvnd's
/// order); none when it cannot be read.
fn manifests(dir: &Path) -> Vec<(PathBuf, String)> {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return Vec::new();
	};
	let mut paths: Vec<PathBuf> = entries
		.filter_map(Result::ok)
		.map(|entry| entry.path())
		.filter(|path| path.extension().is_some_and(|ext| ext == "json"))
		.collect();
	paths.sort();
	paths
		.into_iter()
		.filter_map(|path| std::fs::read_to_string(&path).ok().map(|text| (path, text)))
		.collect()
}

/// Mesa's manifest among EGL vendor `manifests` (path and text), when
/// another vendor's is among them too.
fn mesa_among(manifests: impl IntoIterator<Item = (PathBuf, String)>) -> Option<PathBuf> {
	let mut mesa = None;
	let mut other = false;
	for (path, text) in manifests {
		// Its library is `libEGL_mesa.so.0`.
		if text.contains("libEGL_mesa") {
			mesa.get_or_insert(path);
		} else {
			other = true;
		}
	}
	mesa.filter(|_| other)
}

#[cfg(test)]
mod tests {
	use std::{
		collections::HashMap,
		ffi::{OsStr, OsString},
		path::PathBuf,
	};

	use super::{
		SOFTWARE, VENDORS, added_in, icd_paths, is_lavapipe, lavapipe_installed, mesa_among,
		mesa_vendor, plan,
	};

	/// An environment of `pairs` alone.
	fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
		let vars: HashMap<String, OsString> = pairs
			.iter()
			.map(|(name, value)| ((*name).to_owned(), OsString::from(value)))
			.collect();
		move |name| vars.get(name).cloned()
	}

	const MESA: &str =
		r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libEGL_mesa.so.0"}}"#;
	const NVIDIA: &str =
		r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libEGL_nvidia.so.0"}}"#;

	#[test]
	fn lavapipe_manifests_match_this_architecture_only() {
		let arch = std::env::consts::ARCH;
		assert!(is_lavapipe(OsStr::new(&format!("lvp_icd.{arch}.json"))));
		assert!(is_lavapipe(OsStr::new("lvp_icd.json")));
		// The 32-bit one installed beside it, and other drivers.
		assert!(!is_lavapipe(OsStr::new("lvp_icd.i686.json")));
		assert!(!is_lavapipe(OsStr::new(&format!("radeon_icd.{arch}.json"))));
		assert!(!is_lavapipe(OsStr::new("nvidia_icd.json")));
		assert!(!is_lavapipe(OsStr::new("lvp_icd.json.bak")));
	}

	#[test]
	fn the_loader_searches_xdg_and_system_dirs_unless_told_the_drivers() {
		let paths = icd_paths(&env(&[("HOME", "/home/u"), ("XDG_DATA_DIRS", "/nix/a:/nix/b")]));
		let expected: Vec<PathBuf> = [
			"/home/u/.config",
			"/etc/xdg",
			"/etc",
			"/usr/local/etc",
			"/run/opengl-driver/share",
			"/home/u/.local/share",
			"/nix/a",
			"/nix/b",
		]
		.iter()
		.map(|root| PathBuf::from(root).join("vulkan/icd.d"))
		.collect();
		assert_eq!(paths, expected);
		// Extra manifests come first; an explicit list replaces the search.
		let added = icd_paths(&env(&[("VK_ADD_DRIVER_FILES", "/opt/lvp.json")]));
		assert_eq!(added.first(), Some(&PathBuf::from("/opt/lvp.json")));
		let only = env(&[("VK_DRIVER_FILES", "/a.json:/b"), ("VK_ICD_FILENAMES", "/c.json")]);
		assert_eq!(icd_paths(&only), [PathBuf::from("/a.json"), PathBuf::from("/b")]);
		let legacy = icd_paths(&env(&[("VK_ICD_FILENAMES", "/c.json")]));
		assert_eq!(legacy, [PathBuf::from("/c.json")]);
	}

	#[test]
	fn lavapipe_is_found_in_a_manifest_directory_or_as_a_file() {
		let tmp = tempfile::tempdir().unwrap();
		let dir = tmp.path().join("icd.d");
		std::fs::create_dir(&dir).unwrap();
		std::fs::write(dir.join("radeon_icd.json"), "{}").unwrap();
		let listed = dir.to_string_lossy().into_owned();
		let listed = listed.as_str();
		assert!(!lavapipe_installed(&env(&[("VK_DRIVER_FILES", listed)])));
		std::fs::write(dir.join("lvp_icd.json"), "{}").unwrap();
		assert!(lavapipe_installed(&env(&[("VK_DRIVER_FILES", listed)])));
		let file = dir.join("lvp_icd.json").to_string_lossy().into_owned();
		assert!(lavapipe_installed(&env(&[("VK_DRIVER_FILES", file.as_str())])));
		// Driver selection may leave it out.
		let vars = [("VK_DRIVER_FILES", listed), ("VK_LOADER_DRIVERS_DISABLE", "*lvp*")];
		let disabled = env(&vars);
		assert!(!lavapipe_installed(&disabled));
	}

	#[test]
	fn mesa_is_singled_out_only_beside_another_vendor() {
		let mesa = || (PathBuf::from("/v/50_mesa.json"), MESA.to_owned());
		let nvidia = || (PathBuf::from("/v/10_nvidia.json"), NVIDIA.to_owned());
		assert_eq!(mesa_among([nvidia(), mesa()]), Some(PathBuf::from("/v/50_mesa.json")));
		assert_eq!(mesa_among([mesa()]), None);
		assert_eq!(mesa_among([nvidia()]), None);
	}

	#[test]
	fn vendor_manifests_are_read_from_glvnd_dirs() {
		let tmp = tempfile::tempdir().unwrap();
		std::fs::write(tmp.path().join("10_nvidia.json"), NVIDIA).unwrap();
		std::fs::write(tmp.path().join("50_mesa.json"), MESA).unwrap();
		let dirs = tmp.path().to_string_lossy().into_owned();
		let dirs = dirs.as_str();
		assert_eq!(
			mesa_vendor(&env(&[("__EGL_VENDOR_LIBRARY_DIRS", dirs)])),
			Some(tmp.path().join("50_mesa.json"))
		);
		// The user's own vendor list stays.
		let vars = [("__EGL_VENDOR_LIBRARY_DIRS", dirs), (VENDORS, "/x.json")];
		let chosen = env(&vars);
		assert_eq!(mesa_vendor(&chosen), None);
	}

	#[test]
	fn gl_goes_software_only_without_lavapipe_and_over_nothing_the_user_set() {
		let mesa = Some(PathBuf::from("/v/50_mesa.json"));
		let none = |_: &str| false;
		assert!(plan(true, mesa.clone(), none).is_empty());
		assert_eq!(plan(false, None, none), [(SOFTWARE, OsString::from("1"))]);
		assert_eq!(plan(false, mesa.clone(), none), [
			(SOFTWARE, OsString::from("1")),
			(VENDORS, OsString::from("/v/50_mesa.json")),
		]);
		assert!(plan(false, mesa, |name| name == SOFTWARE || name == VENDORS).is_empty());
	}

	#[test]
	fn the_marker_drops_only_what_prepare_sets() {
		let named: Vec<_> = added_in(OsStr::new("LIBGL_ALWAYS_SOFTWARE,PATH,")).collect();
		assert_eq!(named, [SOFTWARE]);
		let both: Vec<_> = added_in(OsStr::new(&format!("{VENDORS},{SOFTWARE}"))).collect();
		assert_eq!(both, [SOFTWARE, VENDORS]);
	}
}
