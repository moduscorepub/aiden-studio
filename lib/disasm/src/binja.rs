//! Vector 35 Binary Ninja backend discovery, runtime resolution, and embedded
//! worker script.
//!
//! Ported from `/work/pi`'s `binja/install.ts` and `binja/runtime.ts`:
//! - [`locate_install`] discovers the directory holding Binary Ninja's core
//!   library (`libbinaryninjacore.dylib`, `binaryninjacore.dll`, or
//!   `libbinaryninjacore.so.1`).
//! - [`python_dir`] computes the corresponding Python API directory to prepend
//!   to `PYTHONPATH`.
//! - [`probe`] performs a fast filesystem check for Settings / status display
//!   without spawning Python.
//! - [`resolve_runtime`] finds a Python 3 interpreter that can `import
//!   binaryninja` and start the headless core with a valid license.

use std::{
	env,
	ffi::{OsStr, OsString},
	fs,
	io::Read as _,
	path::{Path, PathBuf},
	process::{Command, Stdio},
	time::{Duration, Instant},
};

use aiden_hash::HashSet;
use aiden_os::path::executable;
use aiden_thread::{Builder as ThreadBuilder, Qos};
use tracing::{debug, warn};

use crate::{
	error::{DisasmError, Result},
	types::{BackendConfig, BackendId, BackendProbe, WorkerRuntime},
};

/// Embedded NDJSON v2 Binary Ninja worker script (`workers/binja_worker.py`).
pub const WORKER_SCRIPT: &str = include_str!("../workers/binja_worker.py");

/// Python probe snippet that imports the API, prints `core_version()`, and
/// initializes the core (where Binary Ninja checks the headless license).
const BINJA_PROBE_CODE: &str =
	"import binaryninja as b; print(b.core_version() or ''); b.BinaryView.new(b'\\x00')";

/// Maximum time a single Python candidate gets to initialize the Binary Ninja
/// core.
const BINJA_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Substring reported on stderr when Binary Ninja refuses its license for
/// headless use.
const LICENSE_REFUSAL: &str = "License is not valid";

/// Outcome of probing one candidate Python interpreter with Binary Ninja.
enum ProbeOutcome {
	/// Interpreter imported `binaryninja` and initialized the headless core.
	Ok(Option<String>),
	/// Core refused its license; trying other Python interpreters cannot fix
	/// this.
	LicenseRefused,
	/// Interpreter could not import `binaryninja`, failed, or timed out.
	Unusable,
}

/// Core shared library filename for the current target platform.
const fn core_library_name() -> &'static str {
	#[cfg(target_os = "macos")]
	{
		"libbinaryninjacore.dylib"
	}
	#[cfg(windows)]
	{
		"binaryninjacore.dll"
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		"libbinaryninjacore.so.1"
	}
}

/// Directory containing the Binary Ninja core library, or `None` when no
/// installation is found.
///
/// An explicit `configured` path is authoritative: if it does not hold the core
/// library (or, on macOS, wrap `Contents/MacOS/libbinaryninjacore.dylib`), no
/// fallback locations are searched. Otherwise searches `$BN_INSTALL_DIR`,
/// Binary Ninja's `lastrun` file in the user directory (`$BN_USER_DIRECTORY` or
/// the platform default), and vendor default installation directories.
#[must_use]
pub fn locate_install(configured: Option<&Path>) -> Option<PathBuf> {
	if let Some(path) = configured.filter(|p| !p.as_os_str().is_empty()) {
		let expanded = expand_tilde(path);
		let resolved = core_dir(&expanded);
		if resolved.is_none() {
			warn!(
				install_dir = %expanded.display(),
				"binja_install_dir has no Binary Ninja core library"
			);
		}
		return resolved;
	}

	let mut candidates = Vec::new();
	if let Some(env_dir) = non_empty_env("BN_INSTALL_DIR") {
		candidates.push(expand_tilde(Path::new(&env_dir)));
	}
	if let Some(last_run) = last_run_dir() {
		candidates.push(expand_tilde(&last_run));
	}
	candidates.extend(default_install_dirs());

	candidates
		.into_iter()
		.find_map(|candidate| core_dir(&candidate))
}

/// Directory containing Binary Ninja's Python API (`binaryninja` package) to
/// prepend to `PYTHONPATH`.
///
/// On macOS, `install_dir` is `.../Contents/MacOS` and the Python API lives in
/// `.../Contents/Resources/python`. Elsewhere it lives in
/// `<install_dir>/python`.
#[must_use]
pub fn python_dir(install_dir: &Path) -> PathBuf {
	#[cfg(target_os = "macos")]
	{
		install_dir
			.parent()
			.unwrap_or(install_dir)
			.join("Resources")
			.join("python")
	}
	#[cfg(not(target_os = "macos"))]
	{
		install_dir.join("python")
	}
}

/// Fast filesystem probe reporting whether Binary Ninja is installed on this
/// machine.
///
/// Never spawns Python or initializes the Binary Ninja core; license and
/// interpreter checks happen lazily in [`resolve_runtime`].
#[must_use]
pub fn probe(config: &BackendConfig) -> BackendProbe {
	let Some(install_dir) = locate_install(config.binja_install_dir.as_deref()) else {
		return BackendProbe {
			backend:       BackendId::Binja,
			available:     false,
			provisionable: false,
			install_dir:   None,
			version:       None,
			detail:        String::from(
				"Binary Ninja not found (checked binja_install_dir, $BN_INSTALL_DIR, lastrun, and \
				 default install paths)",
			),
		};
	};

	let py_dir = python_dir(&install_dir);
	let version = detect_version(&install_dir);
	let has_python_api = py_dir.join("binaryninja").is_dir() || py_dir.is_dir();
	let detail = if has_python_api {
		version.as_deref().map_or_else(
			|| {
				format!(
					"Binary Ninja found at {} (opt-in; headless requires a license permitting headless \
					 use)",
					install_dir.display()
				)
			},
			|ver| {
				format!(
					"Binary Ninja {ver} at {} (opt-in; headless requires a license permitting headless \
					 use)",
					install_dir.display()
				)
			},
		)
	} else {
		format!(
			"Binary Ninja core found at {}, but Python API directory {} is missing",
			install_dir.display(),
			py_dir.display()
		)
	};

	BackendProbe {
		backend: BackendId::Binja,
		available: has_python_api,
		provisionable: false,
		install_dir: Some(install_dir),
		version,
		detail,
	}
}

/// Resolve a Python 3 interpreter and worker environment capable of importing
/// `binaryninja` and initializing the headless core.
///
/// Checks `config.binja_python` (authoritative if set), `$BN_PYTHON`,
/// active/managed/project virtual environments, and standard `python3` /
/// `python` candidates on `PATH`.
///
/// # Errors
///
/// Returns [`DisasmError::Unavailable`] when no Binary Ninja installation is
/// found, the installation refuses its headless license, or no Python
/// interpreter can import `binaryninja`.
pub fn resolve_runtime(config: &BackendConfig) -> Result<WorkerRuntime> {
	let install_dir = locate_install(config.binja_install_dir.as_deref()).ok_or_else(|| {
		DisasmError::Unavailable(String::from(
			"Binary Ninja unavailable: no install with the core library found (binja_install_dir, \
			 $BN_INSTALL_DIR, lastrun, default install locations).",
		))
	})?;

	let py_dir = python_dir(&install_dir);
	if !py_dir.is_dir() {
		return Err(DisasmError::Unavailable(format!(
			"Binary Ninja unavailable: Python API directory {} does not exist.",
			py_dir.display()
		)));
	}

	let fallback_version = detect_version(&install_dir);
	let candidates = collect_python_candidates(config);
	let mut tried = Vec::with_capacity(candidates.len());

	for python_path in candidates {
		tried.push(python_path.display().to_string());
		let worker_env = build_binja_env(&python_path, &py_dir);
		match probe_python_candidate(&python_path, &worker_env) {
			ProbeOutcome::Ok(probed_version) => {
				return Ok(WorkerRuntime {
					backend: BackendId::Binja,
					version: probed_version.or(fallback_version),
					install_dir,
					python_path,
					env: worker_env,
				});
			},
			ProbeOutcome::LicenseRefused => {
				// The license belongs to the install and user folder, not the
				// interpreter.
				return Err(DisasmError::Unavailable(format!(
					"Binary Ninja unavailable: the install at {} refused its license ({}). Headless \
					 use needs a license that permits it, in license.dat in the Binary Ninja user \
					 folder ($BN_USER_DIRECTORY when set).",
					install_dir.display(),
					python_path.display()
				)));
			},
			ProbeOutcome::Unusable => {},
		}
	}

	let tried_list = if tried.is_empty() {
		String::from("none")
	} else {
		tried.join(", ")
	};
	Err(DisasmError::Unavailable(format!(
		"Binary Ninja unavailable: no Python interpreter can import binaryninja from {} (tried: \
		 {tried_list}). Set binja_python or $BN_PYTHON to a Python 3 interpreter supported by this \
		 Binary Ninja release.",
		py_dir.display()
	)))
}

/// Directory holding the Binary Ninja core library for `candidate`, which may
/// be either that directory directly or (on macOS) the `.app` bundle wrapping
/// `Contents/MacOS`.
fn core_dir(candidate: &Path) -> Option<PathBuf> {
	let library = core_library_name();
	if candidate.join(library).is_file() {
		return Some(candidate.to_path_buf());
	}
	#[cfg(target_os = "macos")]
	{
		let bundled = candidate.join("Contents").join("MacOS");
		if bundled.join(library).is_file() {
			return Some(bundled);
		}
	}
	None
}

/// Binary Ninja user directory (`$BN_USER_DIRECTORY`, else platform default).
fn user_dir() -> Option<PathBuf> {
	if let Some(override_dir) = non_empty_env("BN_USER_DIRECTORY") {
		return Some(expand_tilde(Path::new(&override_dir)));
	}
	#[cfg(target_os = "macos")]
	{
		Some(
			home_dir()?
				.join("Library")
				.join("Application Support")
				.join("Binary Ninja"),
		)
	}
	#[cfg(windows)]
	{
		let base = non_empty_env("APPDATA")
			.map(PathBuf::from)
			.or_else(|| Some(home_dir()?.join("AppData").join("Roaming")))?;
		Some(base.join("Binary Ninja"))
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		Some(home_dir()?.join(".binaryninja"))
	}
}

/// Install directory recorded by the Binary Ninja UI in `<user_dir>/lastrun`.
fn last_run_dir() -> Option<PathBuf> {
	let path = user_dir()?.join("lastrun");
	let content = fs::read_to_string(path).ok()?;
	let trimmed = content.trim();
	(!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// Platform-specific default Binary Ninja installation locations.
fn default_install_dirs() -> Vec<PathBuf> {
	let mut dirs = Vec::new();
	#[cfg(target_os = "macos")]
	{
		dirs.push(PathBuf::from("/Applications/Binary Ninja.app"));
		if let Some(home) = home_dir() {
			dirs.push(home.join("Applications").join("Binary Ninja.app"));
		}
	}
	#[cfg(windows)]
	{
		let program_files =
			non_empty_env("ProgramFiles").unwrap_or_else(|| String::from(r"C:\Program Files"));
		dirs.push(
			PathBuf::from(program_files)
				.join("Vector35")
				.join("BinaryNinja"),
		);
		let local_app_data = non_empty_env("LOCALAPPDATA")
			.map(PathBuf::from)
			.or_else(|| home_dir().map(|h| h.join("AppData").join("Local")));
		if let Some(local) = local_app_data {
			dirs.push(local.join("Vector35").join("BinaryNinja"));
			dirs.push(local.join("Programs").join("Vector35").join("BinaryNinja"));
		}
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		if let Some(home) = home_dir() {
			dirs.push(home.join("binaryninja"));
		}
		dirs.push(PathBuf::from("/opt/binaryninja"));
	}
	dirs
}

/// Fast best-effort version lookup from bundle metadata without spawning
/// Python.
fn detect_version(install_dir: &Path) -> Option<String> {
	#[cfg(target_os = "macos")]
	{
		let plist_path = install_dir.parent()?.join("Info.plist");
		if let Ok(plist) = fs::read_to_string(plist_path)
			&& let Some(ver) = plist_string_value(&plist, "CFBundleShortVersionString")
				.or_else(|| plist_string_value(&plist, "CFBundleVersion"))
		{
			return Some(ver);
		}
	}
	let version_txt = install_dir.join("version.txt");
	if let Ok(content) = fs::read_to_string(version_txt) {
		let trimmed = content.trim();
		if !trimmed.is_empty() {
			return Some(trimmed.to_owned());
		}
	}
	None
}

/// Extract a `<string>...</string>` value following `<key>KEY</key>` in an XML
/// `Info.plist`.
#[cfg(any(target_os = "macos", test))]
fn plist_string_value(plist: &str, key: &str) -> Option<String> {
	let needle = format!("<key>{key}</key>");
	let after_key = plist.split_once(&needle)?.1;
	let after_open = after_key.split_once("<string>")?.1;
	let value = after_open.split_once("</string>")?.0.trim();
	(!value.is_empty()).then(|| value.to_owned())
}

/// Collect candidate Python interpreters in priority order.
///
/// An explicit `config.binja_python` is authoritative (only that interpreter is
/// returned). Otherwise checks `$BN_PYTHON`, active/managed/local virtual
/// environments, and standard `python3` / `python` executables on `PATH` and
/// common system locations.
fn collect_python_candidates(config: &BackendConfig) -> Vec<PathBuf> {
	if let Some(explicit) = config
		.binja_python
		.as_deref()
		.filter(|p| !p.as_os_str().is_empty())
	{
		return vec![expand_tilde(explicit)];
	}

	let mut out = Vec::new();
	let mut seen = HashSet::default();
	if let Some(env_py) = non_empty_env("BN_PYTHON") {
		let expanded = expand_tilde(Path::new(&env_py));
		if seen.insert(expanded.clone()) {
			out.push(expanded);
		}
	}

	let mut push = |candidate: PathBuf| {
		if executable(&candidate) && seen.insert(candidate.clone()) {
			out.push(candidate);
		}
	};

	// Active virtual environments ($VIRTUAL_ENV, $CONDA_PREFIX).
	for var in ["VIRTUAL_ENV", "CONDA_PREFIX"] {
		if let Some(venv) = non_empty_env(var) {
			for py in venv_python_paths(Path::new(&venv)) {
				push(py);
			}
		}
	}

	// Shared managed Python environment (~/.omp/python-env) and project-local
	// venvs.
	if let Some(home) = home_dir() {
		let managed_venv = home.join(".omp").join("python-env");
		for py in venv_python_paths(&managed_venv) {
			push(py);
		}
	}
	if let Ok(cwd) = env::current_dir() {
		for dir_name in [".venv", "venv"] {
			for py in venv_python_paths(&cwd.join(dir_name)) {
				push(py);
			}
		}
	}

	// Every `python3` / `python` on PATH (scanning all directories so a broken
	// shim does not shadow a working interpreter further down PATH).
	let path_names: &[&str] = if cfg!(windows) {
		&["python.exe", "python3.exe"]
	} else {
		&["python3", "python"]
	};
	if let Some(path_var) = env::var_os("PATH") {
		for dir in env::split_paths(&path_var) {
			for name in path_names {
				push(dir.join(name));
			}
		}
	}

	// Common fallback locations on macOS / Linux.
	#[cfg(unix)]
	{
		for fallback in [
			"/opt/homebrew/bin/python3",
			"/usr/local/bin/python3",
			"/usr/bin/python3",
			"/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
		] {
			push(PathBuf::from(fallback));
		}
	}

	out
}

/// Candidate Python executable paths inside a virtualenv root.
fn venv_python_paths(venv_root: &Path) -> Vec<PathBuf> {
	#[cfg(windows)]
	{
		vec![venv_root.join("Scripts").join("python.exe"), venv_root.join("python.exe")]
	}
	#[cfg(not(windows))]
	{
		vec![venv_root.join("bin").join("python3"), venv_root.join("bin").join("python")]
	}
}

/// Build the worker environment variables for Binary Ninja.
///
/// Prepends `py_dir` to `PYTHONPATH`, disables user and repository plugins for
/// clean headless startup, forwards `BN_USER_DIRECTORY` when set, and never
/// carries `BN_LICENSE` (the worker reads `license.dat` from the user folder).
fn build_binja_env(python_path: &Path, py_dir: &Path) -> Vec<(String, String)> {
	let pythonpath = prepend_pythonpath(py_dir, env::var_os("PYTHONPATH").as_deref());
	let mut env_vars = vec![
		(String::from("PYTHONUNBUFFERED"), String::from("1")),
		(String::from("PYTHONIOENCODING"), String::from("utf-8")),
		(String::from("PYTHONPATH"), pythonpath),
		(String::from("BN_DISABLE_USER_PLUGINS"), String::from("1")),
		(String::from("BN_DISABLE_REPOSITORY_PLUGINS"), String::from("1")),
	];
	if let Some(user_override) = non_empty_env("BN_USER_DIRECTORY") {
		env_vars.push((String::from("BN_USER_DIRECTORY"), user_override));
	}
	if let Some(venv_root) = detect_venv_root(python_path) {
		env_vars.push((String::from("VIRTUAL_ENV"), venv_root.to_string_lossy().into_owned()));
	}
	env_vars
}

/// Prepend `py_dir` onto an existing `PYTHONPATH` value using the platform path
/// separator.
fn prepend_pythonpath(py_dir: &Path, existing: Option<&OsStr>) -> String {
	let mut entries = vec![py_dir.to_path_buf()];
	if let Some(cur) = existing
		&& !cur.is_empty()
	{
		entries.extend(env::split_paths(cur));
	}
	env::join_paths(&entries)
		.unwrap_or_else(|_| OsString::from(py_dir.as_os_str()))
		.to_string_lossy()
		.into_owned()
}

/// If `python_path` sits inside a virtualenv (`pyvenv.cfg` next to its parent
/// bin directory), return that virtualenv root.
fn detect_venv_root(python_path: &Path) -> Option<PathBuf> {
	let bin_dir = python_path.parent()?;
	let venv_root = bin_dir.parent()?;
	venv_root
		.join("pyvenv.cfg")
		.is_file()
		.then(|| venv_root.to_path_buf())
}

/// Spawn `python_path` to verify `import binaryninja` and core initialization
/// within [`BINJA_PROBE_TIMEOUT`].
fn probe_python_candidate(python_path: &Path, worker_env: &[(String, String)]) -> ProbeOutcome {
	let mut cmd = Command::new(python_path);
	cmd.args(["-c", BINJA_PROBE_CODE])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.env_remove("BN_LICENSE");
	for (key, val) in worker_env {
		cmd.env(key, val);
	}

	let Ok(mut child) = cmd.spawn() else {
		debug!(python = %python_path.display(), "failed to spawn Binary Ninja python probe");
		return ProbeOutcome::Unusable;
	};

	let stdout_handle = child.stdout.take().and_then(|mut pipe| {
		ThreadBuilder::new("binja-probe-out", Qos::User)
			.spawn(move || {
				let mut buf = String::new();
				let _ = pipe.read_to_string(&mut buf);
				buf
			})
			.ok()
	});
	let stderr_handle = child.stderr.take().and_then(|mut pipe| {
		ThreadBuilder::new("binja-probe-err", Qos::User)
			.spawn(move || {
				let mut buf = String::new();
				let _ = pipe.read_to_string(&mut buf);
				buf
			})
			.ok()
	});

	let deadline = Instant::now() + BINJA_PROBE_TIMEOUT;
	let exit_status = loop {
		match child.try_wait() {
			Ok(Some(status)) => break Some(status),
			Ok(None) => {
				if Instant::now() >= deadline {
					let _ = child.kill();
					let _ = child.wait();
					debug!(
						python = %python_path.display(),
						"Binary Ninja python probe timed out"
					);
					break None;
				}
				std::thread::sleep(Duration::from_millis(20));
			},
			Err(err) => {
				debug!(python = %python_path.display(), %err, "Binary Ninja probe wait failed");
				let _ = child.kill();
				let _ = child.wait();
				break None;
			},
		}
	};

	let stdout = stdout_handle
		.and_then(|h| h.join().ok())
		.unwrap_or_default();
	let stderr = stderr_handle
		.and_then(|h| h.join().ok())
		.unwrap_or_default();

	let Some(status) = exit_status else {
		return ProbeOutcome::Unusable;
	};
	if status.success() {
		let ver = stdout
			.lines()
			.next()
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(str::to_owned);
		return ProbeOutcome::Ok(ver);
	}
	debug!(
		python = %python_path.display(),
		code = ?status.code(),
		stderr = %stderr.trim(),
		"Binary Ninja python probe rejected"
	);
	if stderr.contains(LICENSE_REFUSAL) {
		ProbeOutcome::LicenseRefused
	} else {
		ProbeOutcome::Unusable
	}
}

/// Read an environment variable, returning `None` when unset or blank.
fn non_empty_env(name: &str) -> Option<String> {
	let val = env::var(name).ok()?;
	let trimmed = val.trim();
	(!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Current user's home directory.
fn home_dir() -> Option<PathBuf> {
	#[cfg(windows)]
	{
		if let Some(profile) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
			return Some(PathBuf::from(profile));
		}
		let drive = env::var_os("HOMEDRIVE")?;
		let path = env::var_os("HOMEPATH")?;
		let mut full = OsString::from(drive);
		full.push(path);
		Some(PathBuf::from(full))
	}
	#[cfg(not(windows))]
	{
		env::var_os("HOME")
			.filter(|v| !v.is_empty())
			.map(PathBuf::from)
	}
}

/// Expand leading `~` or `~/` against the user's home directory.
fn expand_tilde(path: &Path) -> PathBuf {
	let Some(text) = path.to_str() else {
		return path.to_path_buf();
	};
	if text == "~" {
		return home_dir().unwrap_or_else(|| path.to_path_buf());
	}
	if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"))
		&& let Some(home) = home_dir()
	{
		return home.join(rest);
	}
	path.to_path_buf()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn locate_install_authoritative_configured_rejects_missing_core() {
		let dir = tempfile::tempdir().unwrap();
		assert_eq!(locate_install(Some(dir.path())), None);
	}

	#[test]
	fn locate_install_finds_direct_core_dir_and_python_dir() {
		let dir = tempfile::tempdir().unwrap();
		#[cfg(target_os = "macos")]
		let core_parent = dir.path().join("Contents").join("MacOS");
		#[cfg(not(target_os = "macos"))]
		let core_parent = dir.path().to_path_buf();

		fs::create_dir_all(&core_parent).unwrap();
		fs::write(core_parent.join(core_library_name()), b"").unwrap();

		assert_eq!(locate_install(Some(&core_parent)), Some(core_parent.clone()));
		#[cfg(target_os = "macos")]
		{
			assert_eq!(locate_install(Some(dir.path())), Some(core_parent.clone()));
			assert_eq!(
				python_dir(&core_parent),
				dir.path().join("Contents").join("Resources").join("python")
			);
		}
		#[cfg(not(target_os = "macos"))]
		{
			assert_eq!(python_dir(&core_parent), core_parent.join("python"));
		}
	}

	#[test]
	fn plist_version_extraction() {
		let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
	<key>CFBundleShortVersionString</key>
	<string>4.2.6455</string>
</dict></plist>"#;
		assert_eq!(
			plist_string_value(plist, "CFBundleShortVersionString").as_deref(),
			Some("4.2.6455")
		);
		assert_eq!(plist_string_value(plist, "MissingKey"), None);
	}

	#[test]
	fn prepend_pythonpath_keeps_existing_entries() {
		let py_dir = Path::new("/opt/binja/python");
		let joined = prepend_pythonpath(py_dir, Some(OsStr::new("/extra/one")));
		let parts: Vec<PathBuf> = env::split_paths(&joined).collect();
		assert_eq!(parts, vec![PathBuf::from("/opt/binja/python"), PathBuf::from("/extra/one")]);
	}

	#[test]
	fn worker_script_is_embedded() {
		assert!(WORKER_SCRIPT.contains("OMP_DISASM_WORKER_TOKEN"));
		assert!(WORKER_SCRIPT.contains("_ORPHAN_S = 600.0"));
	}
}
