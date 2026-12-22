//! One child environment for shell integration, executable lookup and exec.

use std::ffi::{OsStr, OsString};

/// The final environment, with each variable present at most once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Env(Vec<(OsString, OsString)>);

impl Env {
	/// Starts from the supplied replacement, or inherits the native environment.
	pub(crate) fn new(base: Option<&[(String, String)]>) -> Self {
		if let Some(base) = base {
			let mut env = Self(Vec::with_capacity(base.len()));
			env.overlay(base);
			return env;
		}
		#[cfg(unix)]
		let vars = std::env::vars_os().collect();
		#[cfg(windows)]
		let vars = super::windows::base_environment();
		Self(vars)
	}

	/// Variables in the native representation passed to `execve` or
	/// `CreateProcessW`.
	pub(crate) fn entries(&self) -> &[(OsString, OsString)] {
		&self.0
	}

	/// Applies explicit overrides in order, keeping the last spelling and value.
	pub(super) fn overlay(&mut self, vars: &[(String, String)]) {
		for (key, value) in vars {
			self.set(key, value);
		}
	}

	/// Looks up a variable without decoding its value.
	pub(super) fn get(&self, key: &str) -> Option<&OsStr> {
		self
			.0
			.iter()
			.find(|(name, _)| same_name(name, key))
			.map(|(_, v)| v.as_os_str())
	}

	/// Looks up a Unicode value used by a shell integration script.
	pub(crate) fn text(&self, key: &str) -> Option<&str> {
		self.get(key)?.to_str()
	}

	/// Sets a variable, replacing the previous entry under the native lookup
	/// rules.
	pub(crate) fn set(&mut self, key: &str, value: impl AsRef<OsStr>) {
		let value = value.as_ref();
		if let Some((name, previous)) = self.0.iter_mut().find(|(name, _)| same_name(name, key)) {
			if name != key {
				OsStr::new(key).clone_into(name);
			}
			value.clone_into(previous);
		} else {
			self.0.push((key.into(), value.to_owned()));
		}
	}

	/// Removes per-pane variables before installing this pane's values.
	pub(super) fn remove(&mut self, keys: &[&str]) {
		self
			.0
			.retain(|(name, _)| !keys.iter().any(|key| same_name(name, key)));
	}
}

/// Native variable names are case-sensitive on Unix, lowercase-keyed on
/// Windows.
fn same_name(name: &OsStr, key: &str) -> bool {
	#[cfg(windows)]
	{
		if name.as_encoded_bytes().is_ascii() && key.is_ascii() {
			return name.eq_ignore_ascii_case(key);
		}
		super::conpty::fold(name) == super::conpty::fold(OsStr::new(key))
	}
	#[cfg(unix)]
	{
		name == key
	}
}
