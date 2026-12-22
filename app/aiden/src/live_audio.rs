//! Enterprise live-audio host interface (policy-gated zero-external-dep implementation).
//!
//! External WebRTC voice dependencies have been removed to maintain an air-gapped,
//! Artifactory-only supply chain. Wire protocol hooks remain intact for future
//! RBC-internal voice gateway integration.

use crate::{
	daemon::{
		client::Client,
		wire::{LiveAsk, LiveOp},
	},
	session::hosts::HostId,
	settings::Settings,
};

/// Audio processing switches persisted in Settings › Agents › Live voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioProcessing {
	/// Acoustic echo cancellation.
	pub echo_cancellation: bool,
	/// Background noise suppression.
	pub noise_suppression: bool,
	/// Automatic gain control.
	pub auto_gain:         bool,
}

/// An enumerated system audio device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
	/// Stable device identifier.
	pub id:   String,
	/// Human-readable device label.
	pub name: String,
}

/// Lists available microphone inputs (empty until RBC internal voice backend is enabled).
pub fn list_inputs() -> Result<Vec<AudioDevice>, String> {
	Ok(Vec::new())
}

/// Lists available speaker outputs (empty until RBC internal voice backend is enabled).
pub fn list_outputs() -> Result<Vec<AudioDevice>, String> {
	Ok(Vec::new())
}

/// The devices a call opens (`None`: the system default) and how its
/// microphone is cleaned (Settings › Agents › Live voice).
#[derive(Clone, Debug, Default)]
pub struct Media {
	/// The microphone's id.
	pub input:      Option<String>,
	/// The speaker's id.
	pub output:     Option<String>,
	/// Echo cancellation, noise suppression and auto gain.
	pub processing: AudioProcessing,
}

impl Media {
	/// What `settings` says.
	#[must_use]
	pub fn of(settings: &Settings) -> Self {
		let id = |id: &str| (!id.is_empty()).then(|| id.to_owned());
		Self {
			input:      id(&settings.live_input),
			output:     id(&settings.live_output),
			processing: AudioProcessing {
				echo_cancellation: settings.live_echo_cancellation,
				noise_suppression: settings.live_noise_suppression,
				auto_gain:         settings.live_auto_gain,
			},
		}
	}
}

/// The live audio calls this window hosts.
#[derive(Clone, Default)]
pub struct LiveAudio;

impl LiveAudio {
	/// Answers live-audio requests with an explicit enterprise-disabled status
	/// until an RBC-internal voice relay is configured.
	pub fn call(
		&self,
		_host: HostId,
		client: &Client,
		(pane, call, conn): (u64, String, u64),
		ask: LiveAsk,
		_media: &Media,
	) {
		if client.conn_id() != conn {
			return;
		}
		let op = match ask {
			LiveAsk::Offer => LiveOp::Offer,
			LiveAsk::Answer { .. } => LiveOp::Answer,
			LiveAsk::Mute { .. } => LiveOp::Mute,
			LiveAsk::Close => {
				client.answer_live(pane, call, LiveOp::Close, None, None);
				return;
			},
		};
		client.answer_live(
			pane,
			call,
			op,
			None,
			Some(String::from("live audio requires an RBC-approved internal voice backend")),
		);
	}

	/// No-op on reconnect while live audio is policy-disabled.
	pub fn reconnected(&self, _host: HostId, _conn: Option<u64>) {}
}
