//! Sovereign `aiden://pair?v=amcp1&host=...&fp=...&entity=...&nonce=...`
//! pairing URI encoder, parser, and [`EffectivePolicy`] host-trust validator.

use std::net::{Ipv4Addr, Ipv6Addr};

use aiden_policy::EffectivePolicy;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use url::{Host, Url, form_urlencoded};

use crate::AmcpError;

/// Required URI scheme for sovereign Aiden Mobile Companion pairing links.
pub const PAIRING_URI_SCHEME: &str = "aiden";

/// Required query version tag (`v=amcp1`) for `amcp/v1` pairing links.
pub const PAIRING_URI_VERSION: &str = "amcp1";

/// Maximum accepted pairing URI length in bytes.
pub const MAX_PAIRING_URI_LEN: usize = 1024;

/// Number of cryptographic random bytes encoded in a freshly minted pairing
/// nonce.
pub const PAIRING_NONCE_BYTES: usize = 32;

/// Minimum accepted decoded nonce length in bytes when parsing a pairing URI.
const MIN_NONCE_BYTES: usize = 16;

/// Parsed and validated `amcp/v1` pairing URI payload.
///
/// Wire form:
/// `aiden://pair?v=amcp1&host=<host[:port]>&fp=<SHA256:base64url>&
/// entity=<entity>&nonce=<base64url>[&exp=<unix_s>]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingUri {
	/// Sovereign workstation host (RBC corporate domain or private LAN IP, with
	/// optional `:port`).
	pub host:            String,
	/// `SHA256:<base64url-no-pad>` fingerprint of the workstation's Ed25519
	/// verifying key.
	pub fingerprint:     String,
	/// Institutional legal-entity identifier (for example `CA-TOR`, `UK-LDN`).
	pub entity:          String,
	/// One-time Base64url-encoded cryptographic pairing nonce (at least 16 raw
	/// bytes).
	pub nonce:           String,
	/// Optional pairing offer expiry timestamp in Unix epoch seconds.
	pub expires_epoch_s: Option<u64>,
}

/// Generates a fresh 256-bit Base64url-encoded pairing nonce from OS entropy.
pub fn generate_pairing_nonce() -> Result<String, AmcpError> {
	let mut bytes = [0u8; PAIRING_NONCE_BYTES];
	getrandom::fill(&mut bytes)
		.map_err(|err| AmcpError::EntropyFailure(format!("OS randomness failed: {err}")))?;
	Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Returns `true` when `raw` begins with the `aiden://pair` pairing prefix.
#[must_use]
pub fn is_amcp_pair_uri(raw: &str) -> bool {
	let trimmed = raw.trim();
	let prefix = "aiden://pair";
	trimmed
		.get(..prefix.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(prefix))
		&& matches!(trimmed.as_bytes().get(prefix.len()), None | Some(b'?' | b'/'))
}

impl PairingUri {
	/// Constructs a new [`PairingUri`] candidate without yet validating against
	/// policy.
	#[must_use]
	pub fn new(
		host: impl Into<String>,
		fingerprint: impl Into<String>,
		entity: impl Into<String>,
		nonce: impl Into<String>,
		expires_epoch_s: Option<u64>,
	) -> Self {
		Self {
			host: host.into(),
			fingerprint: fingerprint.into(),
			entity: entity.into().trim().to_ascii_uppercase(),
			nonce: nonce.into(),
			expires_epoch_s,
		}
	}

	/// Validates every field of this pairing URI against `policy` and encodes it
	/// as a canonical `aiden://pair?v=amcp1&...` string.
	pub fn encode(&self, policy: &EffectivePolicy) -> Result<String, AmcpError> {
		self.validate(policy)?;
		let mut serializer = form_urlencoded::Serializer::new(String::new());
		serializer
			.append_pair("v", PAIRING_URI_VERSION)
			.append_pair("host", self.host.trim())
			.append_pair("fp", self.fingerprint.trim())
			.append_pair("entity", &self.entity.trim().to_ascii_uppercase())
			.append_pair("nonce", self.nonce.trim());
		if let Some(exp) = self.expires_epoch_s {
			serializer.append_pair("exp", &exp.to_string());
		}
		let uri = format!("{PAIRING_URI_SCHEME}://pair?{}", serializer.finish());
		if uri.len() > MAX_PAIRING_URI_LEN {
			return Err(AmcpError::InvalidPairingUri(format!(
				"pairing URI exceeds {MAX_PAIRING_URI_LEN} bytes"
			)));
		}
		Ok(uri)
	}

	/// Parses an `aiden://pair?v=amcp1&...` URI and enforces fail-closed scheme,
	/// parameter, fingerprint, entity, and [`EffectivePolicy`] host-trust
	/// checks.
	pub fn parse(raw: &str, policy: &EffectivePolicy) -> Result<Self, AmcpError> {
		let trimmed = raw.trim();
		if trimmed.is_empty() {
			return Err(AmcpError::InvalidPairingUri(String::from("empty pairing URI")));
		}
		if trimmed.len() > MAX_PAIRING_URI_LEN {
			return Err(AmcpError::InvalidPairingUri(format!(
				"pairing URI exceeds {MAX_PAIRING_URI_LEN} bytes"
			)));
		}

		let parsed = Url::parse(trimmed)
			.map_err(|err| AmcpError::InvalidPairingUri(format!("malformed URI: {err}")))?;

		if !parsed.scheme().eq_ignore_ascii_case(PAIRING_URI_SCHEME) {
			return Err(AmcpError::UntrustedPairingScheme { scheme: parsed.scheme().to_owned() });
		}

		if !parsed
			.host_str()
			.is_some_and(|h| h.eq_ignore_ascii_case("pair"))
			|| !matches!(parsed.path(), "" | "/")
			|| parsed.port().is_some()
			|| !parsed.username().is_empty()
			|| parsed.password().is_some()
			|| parsed.fragment().is_some()
		{
			return Err(AmcpError::InvalidPairingUri(String::from(
				"pairing URI authority must be exactly 'aiden://pair'",
			)));
		}

		let mut version: Option<String> = None;
		let mut host: Option<String> = None;
		let mut fp: Option<String> = None;
		let mut entity: Option<String> = None;
		let mut nonce: Option<String> = None;
		let mut exp: Option<String> = None;

		for (key, value) in parsed.query_pairs() {
			let slot = match key.as_ref() {
				"v" => &mut version,
				"host" => &mut host,
				"fp" => &mut fp,
				"entity" => &mut entity,
				"nonce" => &mut nonce,
				"exp" => &mut exp,
				other => {
					return Err(AmcpError::InvalidPairingUri(format!(
						"unexpected query parameter '{other}'"
					)));
				},
			};
			if slot.is_some() {
				return Err(AmcpError::InvalidPairingUri(format!("duplicate query parameter '{key}'")));
			}
			*slot = Some(value.into_owned());
		}

		let version = version.ok_or_else(|| {
			AmcpError::InvalidPairingUri(String::from("missing required parameter 'v'"))
		})?;
		if version != PAIRING_URI_VERSION {
			return Err(AmcpError::UnsupportedPairingVersion { version });
		}

		let host = host.ok_or_else(|| {
			AmcpError::InvalidPairingUri(String::from("missing required parameter 'host'"))
		})?;
		let fingerprint = fp.ok_or_else(|| {
			AmcpError::InvalidPairingUri(String::from("missing required parameter 'fp'"))
		})?;
		let entity = entity.ok_or_else(|| {
			AmcpError::InvalidPairingUri(String::from("missing required parameter 'entity'"))
		})?;
		let nonce = nonce.ok_or_else(|| {
			AmcpError::InvalidPairingUri(String::from("missing required parameter 'nonce'"))
		})?;
		let expires_epoch_s = match exp {
			Some(raw_exp) => Some(raw_exp.parse::<u64>().map_err(|_| {
				AmcpError::InvalidPairingUri(format!("invalid 'exp' unix timestamp '{raw_exp}'"))
			})?),
			None => None,
		};

		let candidate = Self::new(host, fingerprint, entity, nonce, expires_epoch_s);
		candidate.validate(policy)?;
		Ok(candidate)
	}

	/// Validates host trust, fingerprint formatting, entity registration, and
	/// nonce entropy against `policy`.
	pub fn validate(&self, policy: &EffectivePolicy) -> Result<(), AmcpError> {
		validate_pairing_host(&self.host, policy)?;
		validate_fingerprint(&self.fingerprint)?;
		validate_entity(&self.entity, policy)?;
		validate_nonce(&self.nonce)?;
		Ok(())
	}
}

fn validate_pairing_host(raw_host: &str, policy: &EffectivePolicy) -> Result<(), AmcpError> {
	let trimmed = raw_host.trim();
	if trimmed.is_empty()
		|| trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
		|| trimmed.contains('@')
		|| trimmed.contains('/')
		|| trimmed.contains('?')
		|| trimmed.contains('#')
	{
		return Err(AmcpError::UntrustedPairingHost {
			host:   raw_host.to_owned(),
			reason: String::from("malformed host or port authority"),
		});
	}

	let probe_url = format!("https://{trimmed}");
	let parsed = Url::parse(&probe_url).map_err(|err| AmcpError::UntrustedPairingHost {
		host:   raw_host.to_owned(),
		reason: format!("invalid host authority: {err}"),
	})?;

	if !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.path() != "/"
		|| parsed.query().is_some()
		|| parsed.fragment().is_some()
	{
		return Err(AmcpError::UntrustedPairingHost {
			host:   raw_host.to_owned(),
			reason: String::from("host must not include credentials, paths, or query strings"),
		});
	}

	// 1. Allow any host explicitly authorized by RBC `EffectivePolicy` egress
	//    allowlist (for example `*.rbc.com`, `localhost`, `127.0.0.1`, or
	//    MDM-added enterprise domains).
	if policy.is_url_allowed(&probe_url).is_allowed() {
		return Ok(());
	}

	// 2. Allow strictly private LAN / corporate overlay IP addresses for local
	//    workstation-to-mobile pairing over corporate Wi-Fi or USB/LAN bridges.
	let is_private_lan = match parsed.host() {
		Some(Host::Ipv4(ip)) => is_lan_ipv4(ip),
		Some(Host::Ipv6(ip)) => is_lan_ipv6(ip),
		Some(Host::Domain(_)) | None => false,
	};

	if is_private_lan {
		return Ok(());
	}

	Err(AmcpError::UntrustedPairingHost {
		host:   trimmed.to_owned(),
		reason: format!(
			"host is neither in RBC enterprise allowlist ({}) nor a private LAN IP address",
			policy.network.egress_allow.join(", ")
		),
	})
}

const fn is_lan_ipv4(ip: Ipv4Addr) -> bool {
	let [a, b, _, _] = ip.octets();
	let is_cgnat_overlay = a == 100 && (b & 0b1100_0000) == 64; // 100.64.0.0/10
	ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_cgnat_overlay
}

const fn is_lan_ipv6(ip: Ipv6Addr) -> bool {
	let seg0 = ip.segments()[0];
	let is_unique_local = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
	let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
	ip.is_loopback() || is_unique_local || is_link_local
}

fn validate_fingerprint(fp: &str) -> Result<(), AmcpError> {
	let trimmed = fp.trim();
	let Some(encoded) = trimmed.strip_prefix("SHA256:") else {
		return Err(AmcpError::InvalidPairingUri(String::from(
			"fingerprint 'fp' must begin with 'SHA256:'",
		)));
	};
	let decoded = URL_SAFE_NO_PAD.decode(encoded).map_err(|err| {
		AmcpError::InvalidPairingUri(format!("invalid Base64url fingerprint digest: {err}"))
	})?;
	if decoded.len() != 32 {
		return Err(AmcpError::InvalidPairingUri(format!(
			"fingerprint digest must decode to 32 bytes, got {}",
			decoded.len()
		)));
	}
	Ok(())
}

fn validate_entity(entity: &str, policy: &EffectivePolicy) -> Result<(), AmcpError> {
	let trimmed = entity.trim();
	if trimmed.is_empty() || trimmed.bytes().any(|b| b == b'|' || b < 0x20 || b == 0x7f) {
		return Err(AmcpError::InvalidPairingUri(String::from("invalid legal-entity identifier")));
	}
	if !policy.ring_fence.entities.is_empty()
		&& !policy
			.ring_fence
			.entities
			.iter()
			.any(|allowed| allowed.eq_ignore_ascii_case(trimmed))
	{
		return Err(AmcpError::InvalidPairingUri(format!(
			"unregistered legal entity '{trimmed}' (allowed: {})",
			policy.ring_fence.entities.join(", ")
		)));
	}
	Ok(())
}

fn validate_nonce(nonce: &str) -> Result<(), AmcpError> {
	let trimmed = nonce.trim();
	let decoded = URL_SAFE_NO_PAD.decode(trimmed).map_err(|err| {
		AmcpError::InvalidPairingUri(format!("invalid Base64url pairing nonce: {err}"))
	})?;
	if decoded.len() < MIN_NONCE_BYTES {
		return Err(AmcpError::InvalidPairingUri(format!(
			"pairing nonce must be at least {MIN_NONCE_BYTES} bytes, got {}",
			decoded.len()
		)));
	}
	Ok(())
}
