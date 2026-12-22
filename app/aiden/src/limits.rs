//! Resource ceilings for a tab (the tab menu's vCPU and RAM sliders) and
//! the sandbox its panes run in to be held to them.
//!
//! A tab with [`Limits`] starts each of its panes under `aiden sandbox`
//! ([`Sandbox::launcher`]), on the pane's host: every pane of the tab shares
//! one sandbox, named after the tab ([`TabLimits::sandbox`]), so the ceilings
//! hold for the tab as a whole. How a host enforces them is the launcher's
//! (`crate::sandbox`): on macOS a governor process per tab, which has Aiden's
//! root helper ([`HELPER`]) put the kernel's per-process caps on them, else
//! stops and kills them itself; a systemd scope's cgroup on Linux; a job
//! object on Windows. Changing a tab's ceilings restarts its panes in a
//! sandbox that has the new ones.

use std::{
	num::{NonZeroU16, NonZeroU32},
	path::PathBuf,
	sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use aiden_platform::{AgentError, Daemon};

/// A tab's resource ceilings; both `None` ([`Limits::is_none`]): its panes
/// run as any other's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Limits {
	/// Logical CPUs the tab's programs may keep busy together; `None`: no
	/// CPU ceiling.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cpus:       Option<NonZeroU16>,
	/// Memory the tab's programs may hold together, in MiB; `None`: no
	/// memory ceiling.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub memory_mib: Option<NonZeroU32>,
}

impl Limits {
	/// No ceiling: a new tab's.
	pub const NONE: Self = Self { cpus: None, memory_mib: None };

	/// No ceiling at all: the tab's panes run outside any sandbox.
	pub const fn is_none(&self) -> bool {
		self.cpus.is_none() && self.memory_mib.is_none()
	}

	/// These ceilings as tab `tab` (its id on the host) asks them of a pane
	/// it starts; `None` when there are none.
	pub const fn of_tab(self, tab: u64) -> Option<TabLimits> {
		if self.is_none() {
			None
		} else {
			Some(TabLimits { tab, limits: self })
		}
	}
}

/// The most a host's ceilings can be: its logical CPUs and physical memory
/// (the tab menu sliders' far ends).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
	/// Logical CPUs.
	pub cpus:       u16,
	/// Physical memory, in MiB.
	pub memory_mib: u32,
}

impl From<aiden_procs::Capacity> for Room {
	fn from(capacity: aiden_procs::Capacity) -> Self {
		Self {
			cpus:       u16::try_from(capacity.cpus).unwrap_or(u16::MAX),
			memory_mib: u32::try_from(capacity.memory >> 20).unwrap_or(u32::MAX),
		}
	}
}

/// This machine's [`Room`]; `None` where Aiden runs no programs of its own
/// (the web client, iOS).
#[cfg(desktop)]
pub fn this_room() -> Option<Room> {
	Some(Room::from(aiden_procs::capacity()))
}

/// This machine's [`Room`]: none, Aiden runs no programs here.
#[cfg(not(desktop))]
pub const fn this_room() -> Option<Room> {
	None
}

/// What a window asks of a pane it starts: the sandbox of its tab `tab`
/// (its id on the pane's host), held to `limits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabLimits {
	/// The tab (its id on the host, without the window's host tag).
	pub tab:    u64,
	/// Its ceilings; never [`Limits::is_none`].
	pub limits: Limits,
}

impl TabLimits {
	/// The sandbox the tab's panes share on the host whose session daemon
	/// listens at `scope` (its socket): `aiden-<scope hash>-<tab>`, so two
	/// daemons of one user (a development build beside the installed Aiden)
	/// never share one.
	pub fn sandbox(&self, scope: &str) -> Sandbox {
		Sandbox { name: format!("aiden-{:08x}-{}", fnv(scope), self.tab), limits: self.limits }
	}
}

/// A sandbox on a host: its name, which the panes of one tab share, and its
/// ceilings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sandbox {
	/// `aiden-<scope hash>-<tab>`: ASCII letters, digits and `-`, a valid
	/// systemd unit, job object and file name.
	pub name:   String,
	/// Its ceilings.
	pub limits: Limits,
}

impl Sandbox {
	/// The command line a pane's program runs under to be held to this
	/// sandbox: `exe sandbox --name NAME [--cpus N] [--memory MIB] --`,
	/// before the program and its arguments (`exe` is this host's `aiden`).
	pub fn launcher(&self, exe: &str) -> Vec<String> {
		let mut line = vec![exe.to_owned(), String::from("sandbox"), String::from("--name")];
		line.push(self.name.clone());
		if let Some(cpus) = self.limits.cpus {
			line.extend([String::from("--cpus"), cpus.to_string()]);
		}
		if let Some(memory) = self.limits.memory_mib {
			line.extend([String::from("--memory"), memory.to_string()]);
		}
		line.push(String::from("--"));
		line
	}
}

/// Aiden's root helper on macOS: `aiden sandbox --helper`, launch daemon
/// `ca.rbc.aidenstudio.sandbox`.
///
/// It sets the kernel's per-process CPU and memory caps on the tabs'
/// processes for their governors (`crate::sandbox`). Aiden's bundle metadata
/// (`view::world::BUNDLE`) bundles it; [`register_helper`] registers it, and
/// the user allows it in Login Items ([`allow_helper`]).
pub const HELPER: Daemon = Daemon::new("sandbox", &["sandbox", "--helper"]);

/// Where [`HELPER`] listens: `/var/run/ca.rbc.aidenstudio.sandbox.sock`.
pub fn helper_socket() -> PathBuf {
	HELPER.socket(&aiden_platform::app_identity().id)
}

/// Registers [`HELPER`] synchronously; for background workers.
fn register_helper_sync() {
	match aiden_platform::register_daemon(&HELPER) {
		Ok(()) | Err(AgentError::Unavailable | AgentError::Disabled) => {},
		Err(error) => tracing::warn!(error = %error, "the limits helper didn't register"),
	}
}

/// Has macOS know [`HELPER`], which asks the user once to allow it in Login
/// Items, off the UI thread (Service Management XPC can block for seconds).
///
/// A no-op when it knows it, outside a bundle carrying it (a development
/// build) and on other systems. Limiting a tab on this Mac does it
/// ([`crate::session::Session::limit_tab`]).
pub fn register_helper() {
	#[cfg(target_os = "macos")]
	if let Err(error) =
		aiden_thread::blocking::run(aiden_thread::Qos::User, register_helper_sync)
	{
		tracing::warn!(%error, "could not register limits helper");
	}
	#[cfg(not(target_os = "macos"))]
	register_helper_sync();
}

// Shared by the windows of one bundle. Service Management may take seconds
// to answer; opening a tab menu must never wait for it.
static HELD_BACK: AtomicBool = AtomicBool::new(false);

/// Refreshes the tab menu's helper status at launch and on return from System
/// Settings.
#[cfg(target_os = "macos")]
pub(crate) fn refresh_helper() {
	static CHECKING: AtomicBool = AtomicBool::new(false);
	if CHECKING.swap(true, Ordering::Acquire) {
		return;
	}
	if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::Utility, || {
		let held = matches!(
			aiden_platform::daemon_registered(&HELPER),
			Ok(false) | Err(AgentError::Disabled)
		);
		HELD_BACK.store(held, Ordering::Relaxed);
		CHECKING.store(false, Ordering::Release);
	}) {
		CHECKING.store(false, Ordering::Release);
		tracing::warn!(%error, "could not check limits helper status");
	}
}

/// Whether the last check found a bundled helper waiting for registration or
/// approval.
pub(crate) fn helper_held_back() -> bool {
	HELD_BACK.load(Ordering::Relaxed)
}

/// Asks the user to allow [`HELPER`]: registers it and opens Login Items off
/// the UI thread, where they do.
pub fn allow_helper() {
	#[cfg(target_os = "macos")]
	if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::User, || {
		register_helper_sync();
		aiden_platform::open_login_items();
	}) {
		tracing::warn!(%error, "could not open Login Items for limits helper");
	}
	#[cfg(not(target_os = "macos"))]
	{
		register_helper_sync();
		aiden_platform::open_login_items();
	}
}

/// The command line a pane's program runs under to be held to its tab's
/// ceilings `limits` on this machine; empty for no ceilings.
///
/// It is this executable's [`Sandbox::launcher`] for the sandbox named in
/// `scope` (the session daemon's socket, or the process starting the pane).
///
/// # Errors
/// When this executable's path cannot be read.
#[cfg(native)]
pub fn confine(limits: Option<&TabLimits>, scope: &str) -> Result<Vec<String>, String> {
	let Some(limits) = limits else {
		return Ok(Vec::new());
	};
	let exe = std::env::current_exe().map_err(|e| {
		aiden_i18n::tr!(
			"cli.limits.cannot_find_aiden_to_start_the_tab",
			e = aiden_i18n::Arg::display(&e),
		)
	})?;
	Ok(limits.sandbox(scope).launcher(&exe.to_string_lossy()))
}

/// FNV-1a over `text`, folded to 32 bits: a short stable tag, not a
/// security boundary.
fn fnv(text: &str) -> u32 {
	let hash = aiden_hash::fnv1a_64(text.as_bytes());
	#[expect(clippy::cast_possible_truncation, reason = "folding the halves together")]
	let folded = (hash ^ (hash >> 32)) as u32;
	folded
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The launcher passes only the ceilings that are set, and the program
	/// follows its `--`.
	#[test]
	fn launcher_names_only_the_set_ceilings() {
		let sandbox = Sandbox {
			name:   String::from("aiden-0-7"),
			limits: Limits { cpus: NonZeroU16::new(2), memory_mib: None },
		};
		assert_eq!(sandbox.launcher("/t"), [
			"/t", "sandbox", "--name", "aiden-0-7", "--cpus", "2", "--"
		]);
	}

	/// One tab's panes share a sandbox per daemon; another daemon's tab of
	/// the same id gets its own.
	#[test]
	fn sandboxes_are_per_tab_and_daemon() {
		let limits = Limits { cpus: NonZeroU16::new(1), memory_mib: None };
		let tab = TabLimits { tab: 9, limits };
		assert_eq!(tab.sandbox("/a.sock"), tab.sandbox("/a.sock"));
		assert_ne!(tab.sandbox("/a.sock").name, tab.sandbox("/b.sock").name);
		assert_ne!(tab.sandbox("/a.sock").name, TabLimits { tab: 8, limits }.sandbox("/a.sock").name);
	}
}
