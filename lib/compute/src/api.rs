//! The E2B lifecycle subset used to send, pause, resume and discard Aiden
//! machines.
//!
//! Response status is part of the protocol: notably connect distinguishes an
//! already-running machine from one resumed from a snapshot.
//!
//! ```ignore
//! use aiden_compute::{Connected, NewSandbox};
//! let created = client.create(&NewSandbox {
//!     template_id: "aiden-default".into(), timeout_s: 3600, auto_pause: true,
//!     metadata: Default::default(),
//! }, "handoff123")?;
//! match client.connect(&created.sandbox_id, 3600)? {
//!     Connected::Running(machine) | Connected::Resumed(machine) => attach(machine),
//! }
//! ```

use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, Serialize};
use aiden_i18n::tr;

use crate::{Client, Error, Result, decode, encode, expect, form_encode, http_agent, send_api};

/// A sandbox's persisted lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
	/// The machine is executing and can accept envd traffic.
	Running,
	/// The machine is suspended and must be connected before envd access.
	Paused,
}

impl State {
	const fn wire(self) -> &'static str {
		match self {
			Self::Running => "running",
			Self::Paused => "paused",
		}
	}
}

/// Parameters for a new sandbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NewSandbox {
	/// Template identifier or alias.
	#[serde(rename = "templateID")]
	pub template_id: String,
	/// Time to live in seconds.
	#[serde(rename = "timeout")]
	pub timeout_s:   u64,
	/// Pause rather than delete the machine when its timeout expires.
	#[serde(rename = "autoPause")]
	pub auto_pause:  bool,
	/// Provider metadata, serialized deterministically in key order.
	pub metadata:    BTreeMap<String, String>,
}

/// Connection information returned by sandbox creation and connection.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Created {
	/// The machine's provider identifier.
	#[serde(rename = "sandboxID")]
	pub sandbox_id:        String,
	/// The template from which it was created.
	#[serde(rename = "templateID")]
	pub template_id:       String,
	/// Legacy E2B client identifier.
	#[serde(rename = "clientID")]
	pub client_id:         String,
	/// The sandbox's envd protocol version.
	#[serde(rename = "envdVersion")]
	pub envd_version:      String,
	/// Credential for envd and the optional self-keepalive extension.
	#[serde(rename = "envdAccessToken", default)]
	pub envd_access_token: Option<String>,
	/// Domain for host-based envd routing; absent on base-URL providers.
	#[serde(default)]
	pub domain:            Option<String>,
}

/// Current sandbox details, including its lifecycle and metadata.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Sandbox {
	/// The machine's provider identifier.
	#[serde(rename = "sandboxID")]
	pub sandbox_id:        String,
	/// The template from which it was created.
	#[serde(rename = "templateID")]
	pub template_id:       String,
	/// Whether the machine is running or paused.
	pub state:             State,
	/// Provider metadata; an omitted map means no metadata.
	#[serde(default)]
	pub metadata:          BTreeMap<String, String>,
	/// Provider timestamp when the sandbox started (RFC 3339).
	#[serde(rename = "startedAt")]
	pub started_at:        String,
	/// Provider expiration timestamp (RFC 3339).
	#[serde(rename = "endAt")]
	pub end_at:            String,
	/// Legacy client identifier, when supplied by the provider.
	#[serde(rename = "clientID", default)]
	pub client_id:         String,
	/// The sandbox's envd version, when supplied by the provider.
	#[serde(rename = "envdVersion", default)]
	pub envd_version:      String,
	/// Credential for envd, when returned by the provider.
	#[serde(rename = "envdAccessToken", default)]
	pub envd_access_token: Option<String>,
	/// Domain for host-based routing, when supplied.
	#[serde(default)]
	pub domain:            Option<String>,
}

/// Sandbox lifecycle information returned by the list endpoint.
pub type Listed = Sandbox;

/// Whether connect found an executing sandbox or resumed a suspended one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connected {
	/// HTTP 200: the machine was already running; its timeout was extended.
	Running(Created),
	/// HTTP 201: the machine resumed; its timeout was extended.
	Resumed(Created),
}

/// A reusable snapshot template returned by the snapshot endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SnapshotInfo {
	/// Snapshot template identifier, potentially including namespace and tag.
	#[serde(rename = "snapshotID")]
	pub snapshot_id: String,
	/// Fully qualified names of the snapshot template.
	pub names:       Vec<String>,
}

#[derive(Deserialize)]
struct TemplateAlias {
	#[serde(rename = "templateID")]
	_template_id: String,
	#[serde(rename = "public")]
	_public:      bool,
}

impl Client {
	/// Checks an alias. Only 404 means absent; a private team's 403 is an error.
	///
	/// # Errors
	/// The provider refused access, returned an invalid answer or was
	/// unreachable.
	pub fn template_exists(&self, alias: &str) -> Result<bool> {
		match self.request("GET", &format!("/templates/aliases/{}", encode(alias)), "", None) {
			Ok((status, body)) => {
				decode::<TemplateAlias>(status, 200, &body)?;
				Ok(true)
			},
			Err(Error::NotFound) => Ok(false),
			Err(error) => Err(error),
		}
	}

	/// Creates a sandbox with a caller-owned idempotency key.
	///
	/// # Errors
	/// The provider refused, returned an invalid answer or was unreachable.
	pub fn create(&self, new: &NewSandbox, idempotency_key: &str) -> Result<Created> {
		let body = serde_json::to_string(new).map_err(|error| Error::Malformed(error.to_string()))?;
		let (status, body) = self.request("POST", "/v2/sandboxes", &body, Some(idempotency_key))?;
		decode(status, 201, &body)
	}

	/// Lists sandboxes matching all metadata entries and any requested state.
	/// Empty metadata or states omit that filter; metadata keys remain sorted.
	///
	/// # Errors
	/// The provider refused, returned an invalid answer or was unreachable.
	pub fn list(
		&self,
		metadata: &BTreeMap<String, String>,
		states: &[State],
	) -> Result<Vec<Listed>> {
		let mut path = String::from("/v2/sandboxes");
		if !metadata.is_empty() {
			// E2B's SDK quotes the components, form-encodes that map, then
			// encodes the resulting string as the outer metadata query value.
			let mut filter = String::new();
			for (index, (key, value)) in metadata.iter().enumerate() {
				if index != 0 {
					filter.push('&');
				}
				filter.push_str(&form_encode(&encode(key)));
				filter.push('=');
				filter.push_str(&form_encode(&encode(value)));
			}
			path.push_str("?metadata=");
			path.push_str(&encode(&filter));
		}
		if !states.is_empty() {
			path.push(if metadata.is_empty() { '?' } else { '&' });
			path.push_str("state=");
			for (index, state) in states.iter().enumerate() {
				if index != 0 {
					path.push(',');
				}
				path.push_str(state.wire());
			}
		}
		let (status, body) = self.request("GET", &path, "", None)?;
		decode(status, 200, &body)
	}

	/// Returns a sandbox's current state and metadata.
	///
	/// # Errors
	/// The sandbox is absent, the provider refused or its answer was invalid.
	pub fn get(&self, id: &str) -> Result<Sandbox> {
		let (status, body) = self.request("GET", &sandbox_path(id), "", None)?;
		decode(status, 200, &body)
	}

	/// Sets expiration to now plus `secs` (this may shorten its remaining life).
	///
	/// # Errors
	/// The sandbox is absent, the provider refused or was unreachable.
	pub fn set_timeout(&self, id: &str, secs: u64) -> Result<()> {
		let (status, _) = self.request(
			"POST",
			&format!("{}/timeout", sandbox_path(id)),
			&timeout_body(secs),
			None,
		)?;
		expect(status, 204)
	}

	/// Pauses a running sandbox; an already-paused machine returns Conflict.
	///
	/// # Errors
	/// The sandbox is absent, cannot pause, or the provider was unreachable.
	pub fn pause(&self, id: &str) -> Result<()> {
		let (status, _) = self.request("POST", &format!("{}/pause", sandbox_path(id)), "", None)?;
		expect(status, 204)
	}

	/// Extends a running sandbox or resumes a paused sandbox, preserving HTTP
	/// status.
	///
	/// # Errors
	/// The sandbox is absent, the provider refused or its answer was invalid.
	pub fn connect(&self, id: &str, secs: u64) -> Result<Connected> {
		let path = format!("/v2/sandboxes/{}/connect", encode(id));
		let (status, body) = self.request("POST", &path, &timeout_body(secs), None)?;
		match status {
			200 => Ok(Connected::Running(decode(status, 200, &body)?)),
			201 => Ok(Connected::Resumed(decode(status, 201, &body)?)),
			_ => Err(Error::Malformed(tr!("error.expected-connect-http", status = status))),
		}
	}

	/// Permanently discards a sandbox.
	///
	/// # Errors
	/// The sandbox is absent, the provider refused or was unreachable.
	pub fn kill(&self, id: &str) -> Result<()> {
		let (status, _) = self.request("DELETE", &sandbox_path(id), "", None)?;
		expect(status, 204)
	}

	/// Saves the sandbox as a reusable named snapshot template.
	///
	/// # Errors
	/// The sandbox is absent, the provider refused or its answer was invalid.
	pub fn snapshot(&self, id: &str, name: &str) -> Result<SnapshotInfo> {
		let body = serde_json::json!({"name": name}).to_string();
		let (status, body) =
			self.request("POST", &format!("{}/snapshots", sandbox_path(id)), &body, None)?;
		decode(status, 201, &body)
	}

	/// Drops a template, including a previously saved snapshot.
	///
	/// # Errors
	/// The template is absent, the provider refused or was unreachable.
	pub fn delete_template(&self, id: &str) -> Result<()> {
		let (status, _) = self.request("DELETE", &format!("/templates/{}", encode(id)), "", None)?;
		expect(status, 204)
	}
}

fn sandbox_path(id: &str) -> String {
	format!("/sandboxes/{}", encode(id))
}

fn timeout_body(secs: u64) -> String {
	format!("{{\"timeout\":{secs}}}")
}

/// A sandbox-scoped client for the self-keepalive extension only.
/// No API key or account token is needed or sent.
#[derive(Clone)]
pub struct Keepalive {
	api:        String,
	id:         String,
	envd_token: String,
	agent:      ureq::Agent,
}

impl Keepalive {
	/// Creates a keepalive client limited to this sandbox's envd token.
	pub fn new(
		api: impl Into<String>,
		id: impl Into<String>,
		envd_token: impl Into<String>,
		timeout: Duration,
	) -> Self {
		Self {
			api:        api.into(),
			id:         id.into(),
			envd_token: envd_token.into(),
			agent:      http_agent(timeout),
		}
	}

	/// Sets this sandbox's expiration to now plus `secs`.
	///
	/// # Errors
	/// Unauthorized includes providers without the self-keepalive extension.
	pub fn extend(&self, secs: u64) -> Result<()> {
		let (status, _) = self.request("POST", "/timeout", &timeout_body(secs))?;
		expect(status, 204)
	}

	/// Reads this sandbox's lifecycle state without account credentials.
	///
	/// # Errors
	/// The sandbox is absent, refuses the token or returns an invalid state.
	pub fn state(&self) -> Result<State> {
		#[derive(Deserialize)]
		struct Answer {
			state: State,
		}
		let (status, body) = self.request("GET", "", "")?;
		decode::<Answer>(status, 200, &body).map(|answer| answer.state)
	}

	fn request(&self, method: &str, suffix: &str, body: &str) -> Result<(u16, Vec<u8>)> {
		let _span = tracing::debug_span!("e2b_keepalive", method).entered();
		let url = format!("{}{}{suffix}", self.api.trim_end_matches('/'), sandbox_path(&self.id));
		send_api(&self.agent, method, &url, body, "X-Access-Token", &self.envd_token, None)
	}
}
