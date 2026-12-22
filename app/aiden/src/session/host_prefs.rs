//! A remote host's own host preferences ([`crate::settings::side`]) as the
//! Settings screen shows and edits them for a tab running there: read from
//! and saved through the host's daemon ([`Client::host_settings`]).

use serde_json::Value;

use super::{Session, hosts::HostId};
#[cfg(doc)]
use crate::daemon::client::Client;
use crate::settings::{Settings, side};

/// What the window knows of a remote host's host preferences.
#[derive(Debug, Default)]
pub struct HostPrefs {
	/// As its daemon last said them, over the defaults (only the host
	/// preferences mean anything); `None` until it answers.
	pub settings: Option<Settings>,
	/// Why the last save did not apply.
	pub error:    Option<String>,
	/// Bumped with each answer (the Settings screen rebuilds).
	pub rev:      u64,
	/// Requests sent to its daemon since it attached. Answers come in
	/// order, so the answer to the nth brings [`Self::rev`] to n.
	pub asked:    u64,
}

impl Session {
	/// Asks remote host `host`'s daemon for its host preferences unless
	/// asked since it attached; they arrive in [`Host::prefs`]. False when
	/// there is nothing to ask: no such remote host, no daemon, or one older
	/// than [`crate::daemon::wire::HOST_SETTINGS_LEVEL`].
	///
	/// [`Host::prefs`]: super::hosts::Host::prefs
	pub fn ask_host_prefs(&mut self, host: HostId) -> bool {
		match self.host(host) {
			Some(h) if !h.is_local() && h.prefs.is_some() => true,
			_ => self.request_host_prefs(host, None).is_ok(),
		}
	}

	/// Sends remote host `host`'s daemon `patch` (JSON in
	/// [`side::host_part`]'s shape, any subset) to apply and save, or with
	/// none just asks; either way it answers with its host preferences.
	/// Returns the request's ticket: [`HostPrefs::rev`] reaches it with the
	/// answer.
	///
	/// # Errors
	///
	/// No such remote host, one not attached, or one whose Aiden is older
	/// than [`crate::daemon::wire::HOST_SETTINGS_LEVEL`]; nothing is sent.
	pub fn request_host_prefs(
		&mut self,
		host: HostId,
		patch: Option<String>,
	) -> Result<u64, String> {
		let h = self
			.host_mut(host)
			.filter(|h| !h.is_local())
			.ok_or_else(|| aiden_i18n::tr!("cli.session_host_prefs.no_remote_host").into_owned())?;
		let client = h.link.client.as_ref().ok_or_else(|| {
			aiden_i18n::tr!(
				"cli.session_host_prefs.is_not_connected",
				value_1 = aiden_i18n::Arg::display(&h.name),
			)
		})?;
		if !client.host_settings(patch) {
			return Err(aiden_i18n::tr!(
				"cli.session_host_prefs.runs_a_aiden_too_old_to_share",
				value_1 = aiden_i18n::Arg::display(&h.name),
			));
		}
		let prefs = h.prefs.get_or_insert_default();
		prefs.asked += 1;
		Ok(prefs.asked)
	}

	/// The capability names the user approved for `plugin`'s UI entry
	/// `entry` on host `host` (its `plugin_grants`): this machine's settings
	/// for the local host, a remote host's as its daemon said them, none
	/// before it answered. The approving host is the one whose plugin runs.
	pub fn plugin_approvals(&self, host: HostId, plugin: &str, entry: &str) -> &[String] {
		let settings = match self.host(host) {
			Some(h) if h.is_local() => Some(&self.settings),
			Some(h) => h.prefs.as_ref().and_then(|p| p.settings.as_ref()),
			None => None,
		};
		let key = aiden_extensions::replica::cap::approval_key(plugin, entry);
		settings
			.and_then(|s| s.plugin_grants.get(&key))
			.map_or(&[], Vec::as_slice)
	}

	/// Remote host `host`'s host preferences to edit in place, once its
	/// daemon said them; [`Self::save_host_prefs`] sends the edit.
	pub fn host_prefs_mut(&mut self, host: HostId) -> Option<&mut Settings> {
		self.host_mut(host)?.prefs.as_mut()?.settings.as_mut()
	}

	/// Sends remote host `host`'s edited host preferences to its daemon,
	/// which saves them to its `settings.json` and answers with them as
	/// saved (or why it refused).
	pub fn save_host_prefs(&mut self, host: HostId) {
		let Some(settings) = self
			.host(host)
			.and_then(|h| h.prefs.as_ref()?.settings.as_ref())
		else {
			return;
		};
		let patch = Value::Object(side::host_part(settings)).to_string();
		if let Err(why) = self.request_host_prefs(host, Some(patch)) {
			tracing::warn!(host, why = %why, "host settings unsaved");
		}
	}

	/// Host `host`'s daemon said its host preferences (`json`), with why its
	/// last patch was refused (`error`, empty when it applied).
	pub(super) fn hear_host_prefs(&mut self, host: HostId, json: &str, error: String) {
		let Some(prefs) = self.host_mut(host).map(|h| h.prefs.get_or_insert_default()) else {
			return;
		};
		prefs.rev += 1;
		prefs.error = (!error.is_empty()).then_some(error);
		// Keys of a newer build's host preferences are ignored: serde skips
		// fields Settings lacks.
		let updates = match serde_json::from_str::<Settings>(json) {
			Ok(settings) => {
				let first = prefs.settings.is_none();
				let updates = first && settings.auto_update;
				prefs.settings = Some(settings);
				updates
			},
			Err(error) => {
				tracing::warn!(host, error = %error, "cannot decode host settings");
				prefs.error = Some(aiden_i18n::tr!(
					"cli.session_host_prefs.its_settings_did_not_decode",
					error = aiden_i18n::Arg::display(&error),
				));
				false
			},
		};
		if updates {
			self.out.auto_updates.push(host);
		}
		self.touch();
	}
}
