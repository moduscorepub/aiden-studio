//! Companion's preferences (Settings › Companion): the model she thinks with, her
//! voice, whether opening her starts it, and the interval of the scheduler's
//! built-in heartbeat task (id 0).

use serde::{Deserialize, Serialize};
use aiden_settings::settings;

/// The model Companion uses by default: omp's fast role.
pub const DEFAULT_MODEL: &str = "@smol";

/// The heartbeat's default interval (minutes).
pub const DEFAULT_HEARTBEAT_MINUTES: u32 = 30;

/// The longest heartbeat interval (minutes): a day.
pub const MAX_HEARTBEAT_MINUTES: u32 = 24 * 60;

/// Companion's preferences.
#[settings]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionSettings {
	/// The omp model selector her agent runs on (`@smol`, `@default`, a
	/// model name); empty: the machine running Companion picks its own model.
	pub model:         String,
	/// Minutes between runs of built-in scheduled task 0 (0: off; otherwise at
	/// least 5, at most [`MAX_HEARTBEAT_MINUTES`]). The heartbeat runs only
	/// while `HEARTBEAT.md` holds a task; its interval remains a setting, not a
	/// custom task spec.
	pub heartbeat:     u32 = DEFAULT_HEARTBEAT_MINUTES,
	/// The realtime voice (`sol`, `maple`, …); empty: omp's `live.voice`.
	pub voice:         String,
	/// Opening Companion (⌘ twice, the palette) turns her microphone on, as a
	/// click on it does (default off).
	pub voice_on_open: bool,
}

impl CompanionSettings {
	/// The model selector to run (the default for an empty one).
	pub fn model(&self) -> &str {
		match self.model.trim() {
			"" => DEFAULT_MODEL,
			model => model,
		}
	}

	/// Keeps values in range.
	pub fn clamp(&mut self) {
		if self.heartbeat > 0 {
			self.heartbeat = self.heartbeat.clamp(5, MAX_HEARTBEAT_MINUTES);
		}
	}
}
