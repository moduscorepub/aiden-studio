//! IDA Pro backend discovery, Python runtime resolution, and embedded worker
//! script.
//!
//! Discovers local IDA Pro installations shipping `idalib` (`libidalib.dylib` /
//! `idalib.dll` / `libidalib.so`) and locates a Python interpreter capable of
//! importing `ida_domain` and `idapro`.

use std::{
	cmp::Ordering,
	env, fs,
	path::{Path, PathBuf},
	process::{Command, Stdio},
};

use serde_json::Value;
use aiden_hash::HashSet;
use aiden_os::path::{executable, which};
use tracing::{debug, warn};

use crate::{
	error::{DisasmError, Result},
	types::{BackendConfig, BackendId, BackendProbe, WorkerRuntime},
};

/// Embedded NDJSON v2 Python worker script driving `idalib` + `ida_domain`.
pub const WORKER_SCRIPT: &str = include_str!("../workers/ida_worker.py");

/// Python one-liner verifying that both `ida_domain` and `idapro` are
/// importable.
const PYTHON_PROBE_CODE: &str = "import importlib.util as u,sys;sys.exit(0 if \
                                 u.find_spec('ida_domain') and u.find_spec('idapro') else 3)";

#[cfg(target_os = "macos")]
const IDALIB_NAME: &str = "libidalib.dylib";
#[cfg(windows)]
const IDALIB_NAME: &str = "idalib.dll";
#[cfg(not(any(target_os = "macos", windows)))]
const IDALIB_NAME: &str = "libidalib.so";

/// Locate a local IDA Pro installation directory containing `idalib`.
///
/// When `configured` is `Some` and non-empty it is authoritative: if it does
/// not contain `idalib`, no fallback paths are consulted. Otherwise checks
/// `$IDADIR`, `ida-config.json` in `$IDAUSR` and `~/.idapro` (or
/// `%APPDATA%/Hex-Rays/IDA Pro`), and platform default install directories
/// sorted newest version first.
pub fn locate_install(configured: Option<&Path>) -> Option<PathBuf> {
	if let Some(dir) = configured
		&& !dir.as_os_str().is_empty()
	{
		if let Some(found) = normalize_install_dir(dir) {
			return Some(found);
		}
		warn!(
			install_dir = %dir.display(),
			"configured IDA install directory does not contain {IDALIB_NAME}"
		);
		return None;
	}

	if let Some(idadir) = env::var_os("IDADIR")
		&& !idadir.is_empty()
		&& let Some(found) = normalize_install_dir(Path::new(&idadir))
	{
		return Some(found);
	}

	for dir in configured_install_dirs() {
		if let Some(found) = normalize_install_dir(&dir) {
			return Some(found);
		}
	}

	for dir in default_install_dirs() {
		if let Some(found) = normalize_install_dir(&dir) {
			return Some(found);
		}
	}

	None
}

/// Fast, non-blocking detection probe for IDA Pro (used in settings and
/// auto-selection).
pub fn probe(config: &BackendConfig) -> BackendProbe {
	if let Some(dir) = locate_install(config.ida_install_dir.as_deref()) {
		let version = extract_version(&dir);
		let detail = if let Some(ver) = &version {
			format!("IDA {ver} ({})", dir.display())
		} else {
			format!("IDA install found at {}", dir.display())
		};
		BackendProbe {
			backend: BackendId::Ida,
			available: true,
			provisionable: false,
			install_dir: Some(dir),
			version,
			detail,
		}
	} else {
		let detail = if let Some(dir) = config.ida_install_dir.as_deref()
			&& !dir.as_os_str().is_empty()
		{
			format!("Configured IDA directory {} does not contain {IDALIB_NAME}", dir.display())
		} else {
			format!(
				"No IDA Pro install with {IDALIB_NAME} found ($IDADIR, ida-config.json, standard \
				 paths)"
			)
		};
		BackendProbe {
			backend: BackendId::Ida,
			available: false,
			provisionable: false,
			install_dir: None,
			version: None,
			detail,
		}
	}
}

/// Resolve an IDA Pro installation and a Python interpreter that can import
/// `ida_domain` and `idapro`.
pub fn resolve_runtime(config: &BackendConfig) -> Result<WorkerRuntime> {
	let Some(install_dir) = locate_install(config.ida_install_dir.as_deref()) else {
		return Err(DisasmError::Unavailable(format!(
			"IDA unavailable: no IDA install with {IDALIB_NAME} found (ida_install_dir, $IDADIR, \
			 ida-config.json, standard paths)."
		)));
	};

	let env_vars = build_worker_env(&install_dir);
	let candidates = collect_python_candidates(config, &install_dir);
	let mut tried = Vec::with_capacity(candidates.len());

	for candidate in candidates {
		tried.push(candidate.display().to_string());
		if probe_python(&candidate, &env_vars) {
			return Ok(WorkerRuntime {
				backend: BackendId::Ida,
				version: extract_version(&install_dir),
				install_dir,
				python_path: candidate,
				env: env_vars,
			});
		}
	}

	let tried_list = if tried.is_empty() {
		String::from("none")
	} else {
		tried.join(", ")
	};
	Err(DisasmError::Unavailable(format!(
		"IDA unavailable: no Python interpreter can import ida_domain and idapro (tried: \
		 {tried_list}). Install ida-domain into the Python targeted by IDA's idapyswitch, or set \
		 ida_python."
	)))
}

fn has_idalib(dir: &Path) -> bool {
	dir.join(IDALIB_NAME).is_file()
}

fn normalize_install_dir(dir: &Path) -> Option<PathBuf> {
	if has_idalib(dir) {
		return Some(dir.to_path_buf());
	}
	#[cfg(target_os = "macos")]
	{
		let is_app = dir
			.extension()
			.and_then(|ext| ext.to_str())
			.is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
		if is_app {
			let macos = dir.join("Contents").join("MacOS");
			if has_idalib(&macos) {
				return Some(macos);
			}
		}
	}
	None
}

fn home_dir() -> Option<PathBuf> {
	#[cfg(windows)]
	{
		env::var_os("USERPROFILE")
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
			.or_else(|| {
				let drive = env::var_os("HOMEDRIVE")?;
				let path = env::var_os("HOMEPATH")?;
				let mut full = PathBuf::from(drive);
				full.push(path);
				Some(full)
			})
	}
	#[cfg(not(windows))]
	{
		env::var_os("HOME")
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
	}
}

/// Read `Paths.ida-install-dir` from each `ida-config.json` that `idalib`
/// itself consults.
fn configured_install_dirs() -> Vec<PathBuf> {
	let mut user_dirs = Vec::new();
	if let Some(idausr) = env::var_os("IDAUSR") {
		for dir in env::split_paths(&idausr) {
			if !dir.as_os_str().is_empty() {
				user_dirs.push(dir);
			}
		}
	}
	if let Some(default_user_dir) = default_ida_user_dir() {
		user_dirs.push(default_user_dir);
	}

	let mut dirs = Vec::new();
	for user_dir in user_dirs {
		let config_path = user_dir.join("ida-config.json");
		let Ok(raw) = fs::read_to_string(&config_path) else {
			continue;
		};
		let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
			continue;
		};
		if let Some(dir) = parsed
			.get("Paths")
			.and_then(|paths| paths.get("ida-install-dir"))
			.and_then(Value::as_str)
			.filter(|s| !s.is_empty())
		{
			dirs.push(PathBuf::from(dir));
		}
	}
	dirs
}

fn default_ida_user_dir() -> Option<PathBuf> {
	#[cfg(windows)]
	{
		let base = env::var_os("APPDATA")
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
			.or_else(|| home_dir().map(|h| h.join("AppData").join("Roaming")))?;
		Some(base.join("Hex-Rays").join("IDA Pro"))
	}
	#[cfg(not(windows))]
	{
		home_dir().map(|h| h.join(".idapro"))
	}
}

/// Children of `parent` whose names start with `prefix` (ASCII
/// case-insensitive), sorted newest version first.
fn child_dirs(parent: &Path, prefix: &str, suffix: &str) -> Vec<PathBuf> {
	let Ok(entries) = fs::read_dir(parent) else {
		return Vec::new();
	};
	let mut names: Vec<String> = entries
		.flatten()
		.filter_map(|entry| entry.file_name().into_string().ok())
		.filter(|name| {
			name.len() >= prefix.len()
				&& name.is_char_boundary(prefix.len())
				&& name[..prefix.len()].eq_ignore_ascii_case(prefix)
		})
		.collect();
	names.sort_by(|a, b| cmp_natural_desc(a, b));
	names
		.into_iter()
		.map(|name| {
			let mut path = parent.join(name);
			if !suffix.is_empty() {
				path.push(suffix);
			}
			path
		})
		.collect()
}

fn default_install_dirs() -> Vec<PathBuf> {
	#[cfg(target_os = "macos")]
	{
		let mut out = child_dirs(Path::new("/Applications"), "ida", "Contents/MacOS");
		if let Some(home) = home_dir() {
			out.extend(child_dirs(&home.join("Applications"), "ida", "Contents/MacOS"));
		}
		out
	}
	#[cfg(windows)]
	{
		let program_files = env::var_os("ProgramFiles")
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
			.unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
		child_dirs(&program_files, "ida", "")
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		let mut out = Vec::new();
		if let Some(home) = home_dir() {
			out.extend(child_dirs(&home, "ida", ""));
		}
		out.extend(child_dirs(Path::new("/opt"), "ida", ""));
		out
	}
}

/// Natural numeric descending comparator (e.g. `IDA 9.10` before `IDA 9.5`).
fn cmp_natural_desc(a: &str, b: &str) -> Ordering {
	cmp_natural_asc(b, a)
}

fn cmp_natural_asc(a: &str, b: &str) -> Ordering {
	let ab = a.as_bytes();
	let bb = b.as_bytes();
	let (mut i, mut j) = (0, 0);
	while i < ab.len() && j < bb.len() {
		if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
			let i0 = i;
			while i < ab.len() && ab[i].is_ascii_digit() {
				i += 1;
			}
			let j0 = j;
			while j < bb.len() && bb[j].is_ascii_digit() {
				j += 1;
			}
			let anum = a[i0..i].trim_start_matches('0');
			let bnum = b[j0..j].trim_start_matches('0');
			let ord = anum.len().cmp(&bnum.len()).then_with(|| anum.cmp(bnum));
			if ord != Ordering::Equal {
				return ord;
			}
		} else {
			let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
			if ord != Ordering::Equal {
				return ord;
			}
			i += 1;
			j += 1;
		}
	}
	ab.len().cmp(&bb.len())
}

/// Extract a dotted version string (e.g. `"9.5"`) from an IDA install path or
/// bundle name.
fn extract_version(install_dir: &Path) -> Option<String> {
	for ancestor in install_dir.ancestors().take(4) {
		let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) else {
			continue;
		};
		if !name.to_ascii_lowercase().contains("ida") {
			continue;
		}
		if let Some(ver) = find_dotted_version(name) {
			return Some(ver);
		}
	}
	None
}

fn find_dotted_version(s: &str) -> Option<String> {
	let bytes = s.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i].is_ascii_digit() {
			let start = i;
			while i < bytes.len() && bytes[i].is_ascii_digit() {
				i += 1;
			}
			let mut dots = 0usize;
			while i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
				dots += 1;
				i += 1;
				while i < bytes.len() && bytes[i].is_ascii_digit() {
					i += 1;
				}
			}
			if dots > 0 {
				return Some(s[start..i].to_string());
			}
		} else {
			i += 1;
		}
	}
	None
}

fn build_worker_env(install_dir: &Path) -> Vec<(String, String)> {
	let mut env_vars = vec![
		(String::from("PYTHONUNBUFFERED"), String::from("1")),
		(String::from("PYTHONIOENCODING"), String::from("utf-8")),
		(String::from("IDADIR"), install_dir.to_string_lossy().into_owned()),
	];
	if let Ok(idausr) = env::var("IDAUSR")
		&& !idausr.is_empty()
	{
		env_vars.push((String::from("IDAUSR"), idausr));
	}
	env_vars
}

fn resolve_explicit_python(spec: &Path) -> Option<PathBuf> {
	let s = spec.to_str()?;
	let trimmed = s.trim();
	if trimmed.is_empty() {
		return None;
	}
	let path_env = env::var_os("PATH").unwrap_or_default();
	which(trimmed, &path_env, env::current_dir().ok().as_deref()).or_else(|| {
		let p = PathBuf::from(trimmed);
		executable(&p).then_some(p)
	})
}

fn collect_python_candidates(config: &BackendConfig, install_dir: &Path) -> Vec<PathBuf> {
	// Explicit `config.ida_python` is authoritative when set.
	if let Some(explicit) = config.ida_python.as_deref()
		&& !explicit.as_os_str().is_empty()
	{
		return resolve_explicit_python(explicit).into_iter().collect();
	}

	let mut seen = HashSet::default();
	let mut out = Vec::new();
	let mut push = |candidate: PathBuf| {
		if !executable(&candidate) {
			return;
		}
		let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
		if seen.insert(key) {
			out.push(candidate);
		}
	};

	let path_env = env::var_os("PATH").unwrap_or_default();
	let cwd = env::current_dir().ok();

	// 1. `$IDA_PYTHON`
	if let Some(ida_py) = env::var_os("IDA_PYTHON")
		&& !ida_py.is_empty()
		&& let Some(resolved) = resolve_explicit_python(Path::new(&ida_py))
	{
		push(resolved);
	}

	// 2. Active virtualenv / conda environment
	if let Some(venv) = env::var_os("VIRTUAL_ENV")
		&& !venv.is_empty()
	{
		let venv_dir = PathBuf::from(venv);
		#[cfg(windows)]
		push(venv_dir.join("Scripts").join("python.exe"));
		#[cfg(not(windows))]
		{
			push(venv_dir.join("bin").join("python3"));
			push(venv_dir.join("bin").join("python"));
		}
	}
	if let Some(conda) = env::var_os("CONDA_PREFIX")
		&& !conda.is_empty()
	{
		let conda_dir = PathBuf::from(conda);
		#[cfg(windows)]
		push(conda_dir.join("python.exe"));
		#[cfg(not(windows))]
		{
			push(conda_dir.join("bin").join("python3"));
			push(conda_dir.join("bin").join("python"));
		}
	}

	// 3. IDA's own embedded Python framework, if shipped
	for bundled in ida_bundled_pythons(install_dir) {
		push(bundled);
	}

	// 4. `python3` / `python` on PATH
	for name in ["python3", "python"] {
		if let Some(found) = which(name, &path_env, cwd.as_deref()) {
			push(found);
		}
	}

	// 5. Standard Homebrew, Framework, pyenv, and system Python locations
	for standard in platform_standard_pythons() {
		push(standard);
	}

	out
}

fn ida_bundled_pythons(install_dir: &Path) -> Vec<PathBuf> {
	let mut out = Vec::new();
	#[cfg(target_os = "macos")]
	{
		out.push(install_dir.join("python3").join("bin").join("python3"));
		if let Some(contents) = install_dir.parent() {
			let versions = contents
				.join("Frameworks")
				.join("Python.framework")
				.join("Versions");
			out.push(versions.join("Current").join("bin").join("python3"));
			for dir in child_dirs(&versions, "3.", "bin/python3") {
				out.push(dir);
			}
		}
	}
	#[cfg(windows)]
	{
		out.push(install_dir.join("python3").join("python.exe"));
		out.push(install_dir.join("python").join("python.exe"));
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		out.push(install_dir.join("python3").join("bin").join("python3"));
		out.push(install_dir.join("python").join("bin").join("python3"));
	}
	out
}

fn platform_standard_pythons() -> Vec<PathBuf> {
	let mut out = Vec::new();
	#[cfg(target_os = "macos")]
	{
		out.push(PathBuf::from("/opt/homebrew/bin/python3"));
		out.push(PathBuf::from("/usr/local/bin/python3"));
		for opt_dir in child_dirs(Path::new("/opt/homebrew/opt"), "python@3.", "bin") {
			out.push(opt_dir.join("python3"));
			for bin in child_dirs(&opt_dir, "python3.", "") {
				out.push(bin);
			}
		}
		let fw_versions = Path::new("/Library/Frameworks/Python.framework/Versions");
		out.push(fw_versions.join("Current").join("bin").join("python3"));
		out.extend(child_dirs(fw_versions, "3.", "bin/python3"));
		if let Some(home) = home_dir() {
			out.push(home.join(".pyenv").join("shims").join("python3"));
			out.extend(child_dirs(&home.join(".pyenv").join("versions"), "3.", "bin/python3"));
			out.push(home.join(".local").join("bin").join("python3"));
		}
		out.push(PathBuf::from("/usr/bin/python3"));
	}
	#[cfg(windows)]
	{
		if let Some(local_app) = env::var_os("LOCALAPPDATA")
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
		{
			out.extend(child_dirs(
				&local_app.join("Programs").join("Python"),
				"python3",
				"python.exe",
			));
		}
		out.extend(child_dirs(Path::new(r"C:\"), "python3", "python.exe"));
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		if let Some(home) = home_dir() {
			out.push(home.join(".pyenv").join("shims").join("python3"));
			out.extend(child_dirs(&home.join(".pyenv").join("versions"), "3.", "bin/python3"));
			out.push(home.join(".local").join("bin").join("python3"));
		}
		out.push(PathBuf::from("/usr/local/bin/python3"));
		out.push(PathBuf::from("/usr/bin/python3"));
	}
	out
}

fn probe_python(python_path: &Path, env_vars: &[(String, String)]) -> bool {
	let mut cmd = Command::new(python_path);
	cmd.args(["-c", PYTHON_PROBE_CODE])
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null());
	for (key, value) in env_vars {
		cmd.env(key, value);
	}
	match cmd.status() {
		Ok(status) => status.success(),
		Err(err) => {
			debug!(python = %python_path.display(), %err, "IDA Python probe failed");
			false
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn natural_sort_orders_newest_version_first() {
		let mut items = vec![
			"IDA Pro 8.4.app",
			"IDA Professional 9.5.app",
			"IDA Professional 9.10.app",
			"IDA Pro 9.0.app",
		];
		items.sort_by(|a, b| cmp_natural_desc(a, b));
		assert_eq!(items, vec![
			"IDA Professional 9.10.app",
			"IDA Professional 9.5.app",
			"IDA Pro 9.0.app",
			"IDA Pro 8.4.app",
		]);
	}

	#[test]
	fn extracts_version_from_bundle_and_dir_names() {
		assert_eq!(
			extract_version(Path::new("/Applications/IDA Professional 9.5.app/Contents/MacOS"))
				.as_deref(),
			Some("9.5")
		);
		assert_eq!(extract_version(Path::new("/opt/ida-9.2.1")).as_deref(), Some("9.2.1"));
		assert_eq!(extract_version(Path::new("/opt/custom-tools/bin")), None);
	}

	#[test]
	fn locate_install_configured_is_authoritative() {
		let dir = tempfile::tempdir().expect("tempdir");
		assert_eq!(locate_install(Some(dir.path())), None);

		fs::write(dir.path().join(IDALIB_NAME), b"").expect("write dummy idalib");
		assert_eq!(locate_install(Some(dir.path())), Some(dir.path().to_path_buf()));
	}
}
