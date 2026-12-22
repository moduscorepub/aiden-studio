//! Privacy permissions the user grants the app in the system's settings
//! (macOS's TCC: Privacy & Security), what needs them, and how to ask.
//!
//! Only macOS gates these; elsewhere [`permission`] answers `None`, requests
//! do nothing and there is no settings page.

/// A privacy permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
	/// Accessibility: controlling the computer and reading other apps'
	/// windows and input (`AXIsProcessTrusted`).
	Accessibility,
	/// Input Monitoring: listening to keyboard (and other) input meant for
	/// other apps (`CGPreflightListenEventAccess`), as the global input
	/// monitor does (`Host::set_input_monitor`).
	InputMonitoring,
	/// Full Disk Access: reading other apps' data (Mail, Messages, Safari,
	/// app containers) and Time Machine backups. macOS has no prompt for
	/// it, nor a query: [`permission`] tries a file only it opens.
	FullDiskAccess,
	/// Local Network: reaching devices on the local network (Apple's
	/// TN3179). macOS asks as a process first reaches one, and never says
	/// the answer ([`permission`] is `None`).
	LocalNetwork,
	/// Developer Tools: the programs the app starts run without the malware
	/// scan macOS gives each new executable. macOS has no prompt for it, nor
	/// a query ([`permission`] is `None`); its pane shows only once
	/// `sudo spctl developer-mode enable-terminal` ran.
	DeveloperTools,
}

impl Permission {
	/// Every permission, in declaration order.
	pub const ALL: [Self; 5] = [
		Self::Accessibility,
		Self::InputMonitoring,
		Self::FullDiskAccess,
		Self::LocalNetwork,
		Self::DeveloperTools,
	];

	/// Stable name for logs, inspection, scenario commands and the session
	/// daemon's protocol (`accessibility`, `input-monitoring`,
	/// `full-disk-access`, `local-network`, `developer-tools`).
	pub const fn name(self) -> &'static str {
		match self {
			Self::Accessibility => "accessibility",
			Self::InputMonitoring => "input-monitoring",
			Self::FullDiskAccess => "full-disk-access",
			Self::LocalNetwork => "local-network",
			Self::DeveloperTools => "developer-tools",
		}
	}

	/// The permission named `name` (see [`Permission::name`]).
	pub fn from_name(name: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|p| p.name() == name)
	}

	/// The URL opening the permission's pane of the system settings (macOS
	/// Privacy & Security); `None` where the platform has no such gate.
	pub const fn settings_url(self) -> Option<&'static str> {
		if !cfg!(target_os = "macos") {
			return None;
		}
		Some(match self {
			Self::Accessibility => {
				"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
			},
			Self::InputMonitoring => {
				"x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
			},
			Self::FullDiskAccess => {
				"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
			},
			Self::LocalNetwork => {
				"x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"
			},
			Self::DeveloperTools => {
				"x-apple.systempreferences:com.apple.preference.security?Privacy_DevTools"
			},
		})
	}
}

/// Whether the app holds `permission`; `None` where the platform has no
/// such gate (everything but macOS) or does not say.
///
/// macOS never says for Local Network and Developer Tools, and a Full Disk
/// Access probe may find no answer. Cheap: no prompt, safe on any thread.
///
/// macOS answers for the responsible process: the app bundle, or the
/// terminal an unbundled binary runs from.
#[cfg_attr(
	not(target_os = "macos"),
	expect(clippy::missing_const_for_fn, reason = "the macOS body asks the system")
)]
pub fn permission(permission: Permission) -> Option<bool> {
	#[cfg(target_os = "macos")]
	{
		crate::mac::permission::granted(permission)
	}
	#[cfg(not(target_os = "macos"))]
	{
		let _ = permission;
		None
	}
}

/// Asks the user for `permission` unless the app holds it.
///
/// macOS shows its prompt (`AXIsProcessTrustedWithOptions` with the prompt
/// option, `CGRequestListenEventAccess`, Local Network's), once per
/// permission and app until the user answers in the system settings. The
/// answer is not reported: read [`permission`] again later. Full Disk
/// Access and Developer Tools have no prompt: the user adds the app in
/// their panes ([`Permission::settings_url`]). No-op elsewhere.
///
/// Local Network has no call either: macOS asks when a process first
/// reaches a local address, and only one that lives on to see the answer,
/// so a background process whose short-lived children reach the network
/// (a terminal's session daemon) is never asked unless it asks itself.
/// This connects UDP sockets to random link-local addresses, which sends
/// nothing (Apple's TN3179).
#[cfg_attr(
	not(target_os = "macos"),
	expect(clippy::missing_const_for_fn, reason = "the macOS body asks the system")
)]
pub fn request_permission(permission: Permission) {
	#[cfg(target_os = "macos")]
	crate::mac::permission::request(permission);
	#[cfg(not(target_os = "macos"))]
	let _ = permission;
}
