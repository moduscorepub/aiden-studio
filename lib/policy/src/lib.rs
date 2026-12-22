//! Sovereign 3-tier enterprise policy engine for RBC Aiden Studio.
//!
//! Evaluates configuration with strict monotonic precedence:
//! 1. **Tier 1 — IT / MDM System Policy** (`/etc/aiden/policy.toml` on Unix,
//!    `%ProgramData%\RBC\AidenStudio\policy.toml` on Windows, or
//!    `AIDEN_POLICY_SYSTEM_PATH`). Every setting present in Tier 1 is locked and
//!    cannot be weakened or overridden by Tier 2 or Tier 3.
//! 2. **Tier 2 — Line-of-Business / Repo Desk Pack** (`.aiden/workspace.toml`
//!    discovered walking up from the workspace directory, or
//!    `AIDEN_POLICY_WORKSPACE_PATH`).
//! 3. **Tier 3 — User Policy Preferences** (`~/.aiden/policy-user.toml` or
//!    `AIDEN_POLICY_USER_PATH`).

use std::{
	collections::{BTreeMap, BTreeSet},
	env, fs,
	path::{Path, PathBuf},
	sync::LazyLock,
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

/// Environment override for Tier 1 MDM policy path (CI, tests, enterprise packaging).
pub const SYSTEM_POLICY_ENV: &str = "AIDEN_POLICY_SYSTEM_PATH";
/// Environment override for Tier 2 workspace desk-pack path.
pub const WORKSPACE_POLICY_ENV: &str = "AIDEN_POLICY_WORKSPACE_PATH";
/// Environment override for Tier 3 user policy path.
pub const USER_POLICY_ENV: &str = "AIDEN_POLICY_USER_PATH";
/// Environment override supplying comma-separated Active Directory groups.
pub const AD_GROUPS_ENV: &str = "AIDEN_AD_GROUPS";

/// Role-native operational persona inside Aiden Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersonaMode {
	/// Aiden Code — full Engineering & Architecture desktop workstation.
	#[default]
	Code,
	/// Aiden Workbench — zero-terminal Business Analyst / Product studio.
	Workbench,
	/// Aiden Desk — zero-terminal Front-Office Trader & Sales studio.
	Desk,
	/// Aiden Governance — zero-terminal MD, Risk & Compliance observer/approver.
	Governance,
}

/// Workspace block capabilities subject to MDM policy and AD entitlements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
	/// Terminal emulator pane.
	Terminal,
	/// Coding Harness / ACP agent chat.
	Agent,
	/// Git client & review block.
	Git,
	/// Code editor & LSP block.
	Editor,
	/// Infinite whiteboard canvas (Spider-to-River / AIDLCx map).
	Canvas,
	/// Kanban markdown board.
	Board,
	/// Zero-egress local SQLite/Parquet/Arrow/XLSX database block.
	Db,
	/// Embedded webview (internal portals).
	Webview,
	/// Local stdlib Python notebook.
	Notebook,
	/// Live remote screen sharing.
	ScreenShare,
	/// Self-hosted internal cloud compute sandbox.
	ComputeSandbox,
	/// Aiden Companion assistant.
	Companion,
}

impl BlockKind {
	/// Parses a CLI or policy block identifier.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"terminal" | "shell" => Some(Self::Terminal),
			"agent" | "harness" => Some(Self::Agent),
			"git" => Some(Self::Git),
			"editor" | "file" => Some(Self::Editor),
			"canvas" | "whiteboard" => Some(Self::Canvas),
			"board" => Some(Self::Board),
			"db" | "database" | "sqlite" => Some(Self::Db),
			"webview" | "browser" => Some(Self::Webview),
			"notebook" => Some(Self::Notebook),
			"screen" | "screen_share" | "screenshare" => Some(Self::ScreenShare),
			"compute" | "compute_sandbox" | "cloud" | "sandbox" => Some(Self::ComputeSandbox),
			"companion" => Some(Self::Companion),
			_ => None,
		}
	}

	/// Canonical snake_case identifier used in policy files.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Terminal => "terminal",
			Self::Agent => "agent",
			Self::Git => "git",
			Self::Editor => "editor",
			Self::Canvas => "canvas",
			Self::Board => "board",
			Self::Db => "db",
			Self::Webview => "webview",
			Self::Notebook => "notebook",
			Self::ScreenShare => "screen_share",
			Self::ComputeSandbox => "compute_sandbox",
			Self::Companion => "companion",
		}
	}
}

/// Governance mode for an individual block capability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockAccessMode {
	/// Enabled for all users unless an AD group denies it.
	#[default]
	Enabled,
	/// Enabled strictly when target URLs satisfy `network.egress_allow`.
	AllowlistOnly,
	/// Enabled strictly for users whose AD groups explicitly permit it (or when no groups are enforced).
	Entitlement,
	/// Enabled strictly against a self-hosted enterprise endpoint.
	SelfHostedOnly,
	/// Hard-disabled across the organization.
	Disabled,
}

/// Result of a fail-closed policy evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PolicyDecision {
	/// Action is permitted.
	Allowed,
	/// Action is permitted strictly for hosts matching the allowlist.
	AllowlistOnly {
		/// Allowed host patterns.
		hosts: Vec<String>,
	},
	/// Action is blocked by policy.
	Denied {
		/// Human-readable audit reason.
		reason:        String,
		/// Whether the block originates from a non-overridable Tier 1 MDM lock.
		locked_by_mdm: bool,
	},
}

impl PolicyDecision {
	/// Returns `true` when the action is permitted (including allowlist-scoped allowance).
	#[must_use]
	pub const fn is_allowed(&self) -> bool {
		!matches!(self, Self::Denied { .. })
	}
}

/// Errors produced while loading policy layers.
#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
	/// A configured policy file could not be read.
	#[error("cannot read policy file {path}: {source}")]
	Io {
		/// File path.
		path:   PathBuf,
		/// Underlying I/O error.
		source: std::io::Error,
	},
	/// A configured policy file failed TOML parsing.
	#[error("invalid TOML in policy file {path}: {source}")]
	Parse {
		/// File path.
		path:   PathBuf,
		/// Underlying TOML parse error.
		source: toml::de::Error,
	},
}

/// Organization and localization settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgPolicy {
	/// Organization display name.
	pub name:            String,
	/// Primary corporate domain.
	pub domain:          String,
	/// Default BCP-47 locale tag.
	pub default_locale:  String,
	/// Approved BCP-47 locale tags.
	pub allowed_locales: Vec<String>,
}

impl Default for OrgPolicy {
	fn default() -> Self {
		Self {
			name:            String::from("RBC"),
			domain:          String::from("rbc.com"),
			default_locale:  String::from("en-CA"),
			allowed_locales: vec![
				String::from("en-CA"),
				String::from("fr-CA"),
				String::from("en-GB"),
				String::from("en-US"),
				String::from("fr"),
				String::from("en"),
			],
		}
	}
}

/// Enterprise LLM gateway routing configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayPolicy {
	/// Human-readable gateway label.
	pub name:             String,
	/// Internal gateway base URL.
	pub url:              String,
	/// HTTP client attribution header value.
	pub client_header:    String,
	/// Environment variable names holding gateway credentials.
	pub allowed_key_envs: Vec<String>,
}

impl Default for GatewayPolicy {
	fn default() -> Self {
		Self {
			name:             String::from("RBC LLM Gateway"),
			url:              String::from("https://llm-gateway.rbc.com"),
			client_header:    String::from("aiden-studio"),
			allowed_key_envs: vec![
				String::from("RBC_ANTHROPIC_API_KEY"),
				String::from("RBC_OPENAI_API_KEY"),
			],
		}
	}
}

/// Internal enterprise knowledge base search configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeBasePolicy {
	/// Display name.
	pub name:    String,
	/// Internal search API URL.
	pub url:     String,
	/// Credential environment variable name.
	pub key_env: String,
	/// Default passage retrieval depth.
	pub top_k:   u16,
}

impl Default for KnowledgeBasePolicy {
	fn default() -> Self {
		Self {
			name:    String::from("RBC Engineering KB"),
			url:     String::from("https://kb.rbc.com/api"),
			key_env: String::from("RBC_KB_API_KEY"),
			top_k:   5,
		}
	}
}

/// Internal Artifactory supply-chain & update configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactoryPolicy {
	/// Release & managed-binary base URL (`coding-harness`, `aidlcx`, `aiden-studio`).
	pub base_url:             String,
	/// Cargo sparse registry mirror URL.
	pub cargo_registry:       String,
	/// Trusted Ed25519 release / Desk Pack signing key IDs.
	pub trusted_signing_keys: Vec<String>,
	/// Automatic update channel (`"off"`, `"stable"`, `"canary"`).
	pub auto_update_channel:  String,
}

impl Default for ArtifactoryPolicy {
	fn default() -> Self {
		Self {
			base_url:             String::from(
				"https://artifactory.rbc.com/artifactory/aiden-release",
			),
			cargo_registry:       String::from(
				"https://artifactory.rbc.com/artifactory/api/cargo/rust-virtual",
			),
			trusted_signing_keys: vec![String::from("ed25519:rbc-aiden-release-2026")],
			auto_update_channel:  String::from("off"),
		}
	}
}

/// Network egress, internal relay, and external fetch guardrails.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicy {
	/// Allowed outbound host patterns (supports `*.domain` prefix wildcards).
	pub egress_allow:              Vec<String>,
	/// Strictly RBC-internal relay URL (external public relays are disallowed).
	pub relay_url:                 String,
	/// Whether installing extensions from non-allowlisted external URLs is permitted.
	pub allow_external_plugins:    bool,
	/// Whether importing themes from non-allowlisted external URLs is permitted.
	pub allow_public_theme_import: bool,
	/// Whether outbound telemetry export is permitted (locked false by default).
	pub telemetry_enabled:         bool,
}

impl Default for NetworkPolicy {
	fn default() -> Self {
		Self {
			egress_allow:              vec![
				String::from("*.rbc.com"),
				String::from("artifactory.rbc.com"),
				String::from("github.rbc.com"),
				String::from("jira.rbc.com"),
				String::from("confluence.rbc.com"),
				String::from("localhost"),
				String::from("127.0.0.1"),
			],
			relay_url:                 String::from("wss://aiden-relay.rbc.com"),
			allow_external_plugins:    false,
			allow_public_theme_import: false,
			telemetry_enabled:         false,
		}
	}
}

/// Policy rule for a single block capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRule {
	/// Access mode (`enabled`, `allowlist_only`, `entitlement`, `self_hosted_only`, `disabled`).
	pub mode: BlockAccessMode,
	/// Optional self-hosted enterprise endpoint (e.g., internal sandbox API).
	pub url:  Option<String>,
}

/// Block-level kill-switches and enterprise access modes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlocksPolicy {
	/// Embedded webview (restricted to internal portals by default).
	pub webview:         BlockRule,
	/// Local Python notebooks (entitlement-governed by default).
	pub notebook:        BlockRule,
	/// Live remote screen sharing (entitlement-governed by default).
	pub screen_share:    BlockRule,
	/// Self-hosted enterprise compute sandbox.
	pub compute_sandbox: BlockRule,
}

impl Default for BlocksPolicy {
	fn default() -> Self {
		Self {
			webview:         BlockRule { mode: BlockAccessMode::AllowlistOnly, url: None },
			notebook:        BlockRule { mode: BlockAccessMode::Entitlement, url: None },
			screen_share:    BlockRule { mode: BlockAccessMode::Entitlement, url: None },
			compute_sandbox: BlockRule {
				mode: BlockAccessMode::SelfHostedOnly,
				url:  Some(String::from("https://sandbox.rbc.com")),
			},
		}
	}
}

/// Active Directory group entitlement entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupEntitlement {
	/// Optional default persona for members of this group.
	pub default_mode:          Option<PersonaMode>,
	/// Blocks explicitly denied to this group (wins over allow).
	#[serde(default)]
	pub deny_blocks:           Vec<String>,
	/// Blocks explicitly permitted for this group (`"*"` allows all non-disabled blocks).
	#[serde(default)]
	pub allow_blocks:          Vec<String>,
	/// Agent tools denied to this group (e.g. `devin_session`, `browser`).
	#[serde(default)]
	pub deny_tools:            Vec<String>,
	/// Whether members may switch into terminal/engineering mode from zero-terminal modes.
	pub allow_terminal_toggle: Option<bool>,
}

/// Legal-entity ring-fencing and DLP configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingFencePolicy {
	/// Enforce cross-entity clipboard DLP checks.
	pub enforce_clipboard_dlp:   bool,
	/// Redact credentials, keys, and home paths from outbound prompts and handoffs.
	pub redact_secrets_outbound: bool,
	/// Default legal-entity context for new sessions.
	pub default_entity:          String,
	/// Registered institutional legal entities.
	pub entities:                Vec<String>,
}

impl Default for RingFencePolicy {
	fn default() -> Self {
		Self {
			enforce_clipboard_dlp:   true,
			redact_secrets_outbound: true,
			default_entity:          String::from("CA-TOR"),
			entities:                vec![
				String::from("CA-TOR"),
				String::from("US-NYC"),
				String::from("UK-LDN"),
				String::from("EU-FRA"),
				String::from("ZERO-DATA-BLUEPRINT"),
			],
		}
	}
}

/// AIDLCx workspace defaults (commonly set in Tier 2 `.aiden/workspace.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AidlcxPolicy {
	/// Record root folder name (default `aidlcx`).
	pub root_dir:       String,
	/// Canonical slash command prefix (default `/aidlcx`).
	pub command_prefix: String,
	/// Canonical approved CLI binary name (default `aidlcx`).
	pub cli_bin:        String,
	/// Default persona mode for this workspace.
	pub default_mode:   PersonaMode,
}

impl Default for AidlcxPolicy {
	fn default() -> Self {
		Self {
			root_dir:       String::from("aidlcx"),
			command_prefix: String::from("/aidlcx"),
			cli_bin:        String::from("aidlcx"),
			default_mode:   PersonaMode::Code,
		}
	}
}

/// Provenance record describing which policy files contributed to the active policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicySources {
	/// Tier 1 MDM system policy path, if loaded.
	pub system_path:    Option<PathBuf>,
	/// Tier 2 workspace desk-pack path, if loaded.
	pub workspace_path: Option<PathBuf>,
	/// Tier 3 user policy path, if loaded.
	pub user_path:      Option<PathBuf>,
}

/// Resolved effective enterprise policy after 3-tier precedence merging.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePolicy {
	/// Organization and locale policy.
	pub org:            OrgPolicy,
	/// LLM gateway routing.
	pub gateway:        GatewayPolicy,
	/// Internal knowledge base.
	pub knowledge_base: KnowledgeBasePolicy,
	/// Artifactory supply chain & updates.
	pub artifactory:    ArtifactoryPolicy,
	/// Egress & relay guardrails.
	pub network:        NetworkPolicy,
	/// Block-level kill-switches.
	pub blocks:         BlocksPolicy,
	/// Active Directory group entitlements (`group_name -> rules`).
	pub groups:         BTreeMap<String, GroupEntitlement>,
	/// Legal-entity ring-fencing & DLP.
	pub ring_fence:     RingFencePolicy,
	/// AIDLCx workspace defaults.
	pub aidlcx:         AidlcxPolicy,
	/// Keys locked by Tier 1 MDM policy (cannot be weakened by Tier 2/3).
	pub locked_keys:    BTreeSet<String>,
	/// Loaded layer paths.
	pub sources:        PolicySources,
}

impl Default for EffectivePolicy {
	fn default() -> Self {
		Self {
			org:            OrgPolicy::default(),
			gateway:        GatewayPolicy::default(),
			knowledge_base: KnowledgeBasePolicy::default(),
			artifactory:    ArtifactoryPolicy::default(),
			network:        NetworkPolicy::default(),
			blocks:         BlocksPolicy::default(),
			groups:         BTreeMap::new(),
			ring_fence:     RingFencePolicy::default(),
			aidlcx:         AidlcxPolicy::default(),
			locked_keys:    BTreeSet::new(),
			sources:        PolicySources::default(),
		}
	}
}

// --- Partial layer deserialization types ---

#[derive(Clone, Debug, Default, Deserialize)]
struct PolicyLayer {
	org:            Option<OrgLayer>,
	gateway:        Option<GatewayLayer>,
	knowledge_base: Option<KnowledgeBaseLayer>,
	artifactory:    Option<ArtifactoryLayer>,
	network:        Option<NetworkLayer>,
	blocks:         Option<BlocksLayer>,
	entitlements:   Option<EntitlementsLayer>,
	ring_fence:     Option<RingFenceLayer>,
	aidlcx:         Option<AidlcxLayer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct OrgLayer {
	name:            Option<String>,
	domain:          Option<String>,
	default_locale:  Option<String>,
	allowed_locales: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct GatewayLayer {
	name:             Option<String>,
	url:              Option<String>,
	client_header:    Option<String>,
	allowed_key_envs: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct KnowledgeBaseLayer {
	name:    Option<String>,
	url:     Option<String>,
	key_env: Option<String>,
	top_k:   Option<u16>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ArtifactoryLayer {
	base_url:             Option<String>,
	cargo_registry:       Option<String>,
	trusted_signing_keys: Option<Vec<String>>,
	auto_update_channel:  Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct NetworkLayer {
	egress_allow:              Option<Vec<String>>,
	relay_url:                 Option<String>,
	allow_external_plugins:    Option<bool>,
	allow_public_theme_import: Option<bool>,
	telemetry_enabled:         Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct BlocksLayer {
	policy: Option<BlocksPolicyLayer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct BlocksPolicyLayer {
	webview:         Option<BlockRule>,
	notebook:        Option<BlockRule>,
	screen_share:    Option<BlockRule>,
	compute_sandbox: Option<BlockRule>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct EntitlementsLayer {
	groups: Option<BTreeMap<String, GroupEntitlement>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RingFenceLayer {
	enforce_clipboard_dlp:   Option<bool>,
	redact_secrets_outbound: Option<bool>,
	default_entity:          Option<String>,
	entities:                Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct AidlcxLayer {
	root_dir:       Option<String>,
	command_prefix: Option<String>,
	cli_bin:        Option<String>,
	default_mode:   Option<PersonaMode>,
}

/// Output of fail-closed outbound secret & home-path redaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactReport {
	/// Sanitized text safe for outbound gateway / handoff transport.
	pub text:           String,
	/// Number of sensitive tokens redacted.
	pub redacted_count: usize,
}

impl EffectivePolicy {
	/// Loads the effective 3-tier policy for `cwd`, silently falling back to
	/// sovereign RBC defaults when a tier file is absent.
	///
	/// # Errors
	/// Returns an error if an existing policy file cannot be read or fails TOML parsing.
	pub fn load_for(cwd: Option<&Path>) -> Result<Self, PolicyError> {
		let system = default_system_policy_path();
		let workspace = discover_workspace_policy_path(cwd);
		let user = default_user_policy_path();
		Self::load_from_paths(system.as_deref(), workspace.as_deref(), user.as_deref())
	}

	/// Loads and merges explicit Tier 1 (MDM), Tier 2 (Workspace), and Tier 3 (User) files.
	///
	/// Precedence order is strictly `Tier 1 (locked) > Tier 2 > Tier 3 > Defaults`.
	///
	/// # Errors
	/// Returns an error if any provided existing file cannot be read or parsed.
	pub fn load_from_paths(
		system_path: Option<&Path>,
		workspace_path: Option<&Path>,
		user_path: Option<&Path>,
	) -> Result<Self, PolicyError> {
		let mut policy = Self::default();

		// Apply lowest precedence first, then higher precedence, recording Tier 1 locks.
		if let Some(path) = user_path.filter(|p| p.is_file()) {
			let layer = read_layer(path)?;
			policy.apply_layer(layer, false);
			policy.sources.user_path = Some(path.to_path_buf());
		}
		if let Some(path) = workspace_path.filter(|p| p.is_file()) {
			let layer = read_layer(path)?;
			policy.apply_layer(layer, false);
			policy.sources.workspace_path = Some(path.to_path_buf());
		}
		if let Some(path) = system_path.filter(|p| p.is_file()) {
			let layer = read_layer(path)?;
			policy.apply_layer(layer, true);
			policy.sources.system_path = Some(path.to_path_buf());
		}
		Ok(policy)
	}

	fn apply_layer(&mut self, layer: PolicyLayer, lock: bool) {
		macro_rules! set_field {
			($key:literal, $dst:expr, $val:expr) => {
				if let Some(v) = $val {
					if lock || !self.locked_keys.contains($key) {
						$dst = v;
						if lock {
							self.locked_keys.insert(String::from($key));
						}
					}
				}
			};
		}

		if let Some(org) = layer.org {
			set_field!("org.name", self.org.name, org.name);
			set_field!("org.domain", self.org.domain, org.domain);
			set_field!("org.default_locale", self.org.default_locale, org.default_locale);
			set_field!("org.allowed_locales", self.org.allowed_locales, org.allowed_locales);
		}
		if let Some(gw) = layer.gateway {
			set_field!("gateway.name", self.gateway.name, gw.name);
			set_field!("gateway.url", self.gateway.url, gw.url);
			set_field!("gateway.client_header", self.gateway.client_header, gw.client_header);
			set_field!(
				"gateway.allowed_key_envs",
				self.gateway.allowed_key_envs,
				gw.allowed_key_envs
			);
		}
		if let Some(kb) = layer.knowledge_base {
			set_field!("knowledge_base.name", self.knowledge_base.name, kb.name);
			set_field!("knowledge_base.url", self.knowledge_base.url, kb.url);
			set_field!("knowledge_base.key_env", self.knowledge_base.key_env, kb.key_env);
			set_field!("knowledge_base.top_k", self.knowledge_base.top_k, kb.top_k);
		}
		if let Some(art) = layer.artifactory {
			set_field!("artifactory.base_url", self.artifactory.base_url, art.base_url);
			set_field!(
				"artifactory.cargo_registry",
				self.artifactory.cargo_registry,
				art.cargo_registry
			);
			set_field!(
				"artifactory.trusted_signing_keys",
				self.artifactory.trusted_signing_keys,
				art.trusted_signing_keys
			);
			set_field!(
				"artifactory.auto_update_channel",
				self.artifactory.auto_update_channel,
				art.auto_update_channel
			);
		}
		if let Some(net) = layer.network {
			set_field!("network.egress_allow", self.network.egress_allow, net.egress_allow);
			set_field!("network.relay_url", self.network.relay_url, net.relay_url);
			set_field!(
				"network.allow_external_plugins",
				self.network.allow_external_plugins,
				net.allow_external_plugins
			);
			set_field!(
				"network.allow_public_theme_import",
				self.network.allow_public_theme_import,
				net.allow_public_theme_import
			);
			set_field!(
				"network.telemetry_enabled",
				self.network.telemetry_enabled,
				net.telemetry_enabled
			);
		}
		if let Some(blocks) = layer.blocks.and_then(|b| b.policy) {
			set_field!("blocks.webview", self.blocks.webview, blocks.webview);
			set_field!("blocks.notebook", self.blocks.notebook, blocks.notebook);
			set_field!("blocks.screen_share", self.blocks.screen_share, blocks.screen_share);
			set_field!(
				"blocks.compute_sandbox",
				self.blocks.compute_sandbox,
				blocks.compute_sandbox
			);
		}
		if let Some(groups) = layer.entitlements.and_then(|e| e.groups) {
			if lock || !self.locked_keys.contains("entitlements.groups") {
				for (group, ent) in groups {
					self.groups.insert(group, ent);
				}
				if lock {
					self.locked_keys.insert(String::from("entitlements.groups"));
				}
			}
		}
		if let Some(rf) = layer.ring_fence {
			set_field!(
				"ring_fence.enforce_clipboard_dlp",
				self.ring_fence.enforce_clipboard_dlp,
				rf.enforce_clipboard_dlp
			);
			set_field!(
				"ring_fence.redact_secrets_outbound",
				self.ring_fence.redact_secrets_outbound,
				rf.redact_secrets_outbound
			);
			set_field!(
				"ring_fence.default_entity",
				self.ring_fence.default_entity,
				rf.default_entity
			);
			set_field!("ring_fence.entities", self.ring_fence.entities, rf.entities);
		}
		if let Some(aidlcx) = layer.aidlcx {
			set_field!("aidlcx.root_dir", self.aidlcx.root_dir, aidlcx.root_dir);
			set_field!(
				"aidlcx.command_prefix",
				self.aidlcx.command_prefix,
				aidlcx.command_prefix
			);
			set_field!("aidlcx.cli_bin", self.aidlcx.cli_bin, aidlcx.cli_bin);
			set_field!("aidlcx.default_mode", self.aidlcx.default_mode, aidlcx.default_mode);
		}
	}

	/// Evaluates whether a given block capability is permitted for `user_groups`.
	#[must_use]
	pub fn is_block_allowed(&self, block: BlockKind, user_groups: &[String]) -> PolicyDecision {
		let block_name = block.as_str();
		let locked_groups = self.locked_keys.contains("entitlements.groups");

		// 1. Explicit AD group denials always win (fail-closed).
		for group in user_groups {
			if let Some(ent) = self.groups.get(group)
				&& ent
					.deny_blocks
					.iter()
					.any(|d| d == "*" || d.eq_ignore_ascii_case(block_name))
			{
				return PolicyDecision::Denied {
					reason:        format!(
						"block '{block_name}' is denied for AD group '{group}'"
					),
					locked_by_mdm: locked_groups,
				};
			}
		}

		// 2. Evaluate block-level mode.
		let (rule, lock_key) = match block {
			BlockKind::Webview => (&self.blocks.webview, "blocks.webview"),
			BlockKind::Notebook => (&self.blocks.notebook, "blocks.notebook"),
			BlockKind::ScreenShare => (&self.blocks.screen_share, "blocks.screen_share"),
			BlockKind::ComputeSandbox => (&self.blocks.compute_sandbox, "blocks.compute_sandbox"),
			_ => return PolicyDecision::Allowed,
		};
		let locked = self.locked_keys.contains(lock_key);

		match rule.mode {
			BlockAccessMode::Disabled => PolicyDecision::Denied {
				reason:        format!("block '{block_name}' is disabled by enterprise policy"),
				locked_by_mdm: locked,
			},
			BlockAccessMode::Enabled => PolicyDecision::Allowed,
			BlockAccessMode::AllowlistOnly => PolicyDecision::AllowlistOnly {
				hosts: self.network.egress_allow.clone(),
			},
			BlockAccessMode::SelfHostedOnly => {
				if rule.url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
					PolicyDecision::Allowed
				} else {
					PolicyDecision::Denied {
						reason:        format!(
							"block '{block_name}' requires a configured self-hosted enterprise URL"
						),
						locked_by_mdm: locked,
					}
				}
			},
			BlockAccessMode::Entitlement => {
				if self.groups.is_empty() {
					return PolicyDecision::Allowed;
				}
				let granted = user_groups.iter().any(|g| {
					self.groups.get(g).is_some_and(|ent| {
						ent.allow_blocks
							.iter()
							.any(|a| a == "*" || a.eq_ignore_ascii_case(block_name))
					})
				});
				if granted {
					PolicyDecision::Allowed
				} else {
					PolicyDecision::Denied {
						reason:        format!(
							"block '{block_name}' requires an authorized AD group entitlement"
						),
						locked_by_mdm: locked || locked_groups,
					}
				}
			},
		}
	}

	/// Evaluates whether an outbound URL satisfies `network.egress_allow`.
	#[must_use]
	pub fn is_url_allowed(&self, raw_url: &str) -> PolicyDecision {
		let Ok(parsed) = Url::parse(raw_url) else {
			return PolicyDecision::Denied {
				reason:        format!("malformed outbound URL '{raw_url}'"),
				locked_by_mdm: self.locked_keys.contains("network.egress_allow"),
			};
		};
		let Some(host) = parsed.host_str() else {
			return PolicyDecision::Denied {
				reason:        format!("outbound URL '{raw_url}' has no host"),
				locked_by_mdm: self.locked_keys.contains("network.egress_allow"),
			};
		};
		if host_matches_allowlist(host, &self.network.egress_allow) {
			PolicyDecision::Allowed
		} else {
			PolicyDecision::Denied {
				reason:        format!(
					"host '{host}' is outside RBC enterprise egress allowlist ({})",
					self.network.egress_allow.join(", ")
				),
				locked_by_mdm: self.locked_keys.contains("network.egress_allow"),
			}
		}
	}

	/// Evaluates whether an extension/plugin source is permitted.
	#[must_use]
	pub fn is_plugin_source_allowed(&self, source: &str) -> PolicyDecision {
		let trimmed = source.trim();
		let is_remote = ["https://", "http://", "git@", "ssh://", "github.com/"]
			.iter()
			.any(|prefix| trimmed.starts_with(prefix));
		if !is_remote {
			return PolicyDecision::Allowed;
		}
		if self.network.allow_external_plugins {
			return PolicyDecision::Allowed;
		}
		let normalized = if trimmed.starts_with("github.com/") {
			format!("https://{trimmed}")
		} else {
			trimmed.to_owned()
		};
		if self.is_url_allowed(&normalized).is_allowed() {
			PolicyDecision::Allowed
		} else {
			PolicyDecision::Denied {
				reason:        format!(
					"external plugin source '{trimmed}' is blocked by RBC policy; install signed Desk Packs from {}",
					self.artifactory.base_url
				),
				locked_by_mdm: self.locked_keys.contains("network.allow_external_plugins"),
			}
		}
	}

	/// Evaluates whether a theme import source is permitted.
	#[must_use]
	pub fn is_theme_import_allowed(&self, source: &str) -> PolicyDecision {
		let trimmed = source.trim();
		let is_url = trimmed.starts_with("https://")
			|| trimmed.starts_with("http://")
			|| trimmed.contains("terminalcolors.com")
			|| trimmed.starts_with("github.com/");
		if !is_url {
			return PolicyDecision::Allowed;
		}
		if self.network.allow_public_theme_import {
			return PolicyDecision::Allowed;
		}
		let normalized = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
			trimmed.to_owned()
		} else {
			format!("https://{trimmed}")
		};
		if self.is_url_allowed(&normalized).is_allowed() {
			PolicyDecision::Allowed
		} else {
			PolicyDecision::Denied {
				reason:        format!(
					"public theme import '{trimmed}' is blocked by RBC policy; import local files or internal Artifactory themes from {}",
					self.artifactory.base_url
				),
				locked_by_mdm: self.locked_keys.contains("network.allow_public_theme_import"),
			}
		}
	}

	/// Evaluates a cross-session clipboard or handoff transfer across legal entities.
	#[must_use]
	pub fn is_clipboard_transfer_allowed(
		&self,
		src_entity: &str,
		dst_entity: &str,
	) -> PolicyDecision {
		if !self.ring_fence.enforce_clipboard_dlp {
			return PolicyDecision::Allowed;
		}
		let src = src_entity.trim().to_ascii_uppercase();
		let dst = dst_entity.trim().to_ascii_uppercase();
		if src == dst || src == "ZERO-DATA-BLUEPRINT" || dst == "ZERO-DATA-BLUEPRINT" {
			return PolicyDecision::Allowed;
		}
		PolicyDecision::Denied {
			reason:        format!(
				"legal-entity ring-fence DLP blocked transfer from '{src}' to '{dst}'; clone via Zero-Data Blueprint instead"
			),
			locked_by_mdm: self.locked_keys.contains("ring_fence.enforce_clipboard_dlp"),
		}
	}

	/// Resolves the default persona mode for `user_groups`.
	#[must_use]
	pub fn default_persona(&self, user_groups: &[String]) -> PersonaMode {
		for group in user_groups {
			if let Some(mode) = self.groups.get(group).and_then(|ent| ent.default_mode) {
				return mode;
			}
		}
		self.aidlcx.default_mode
	}

	/// Returns environment variables injected into spawned Coding Harness & Aiden Companion processes.
	#[must_use]
	pub fn gateway_env(&self) -> Vec<(String, String)> {
		vec![
			(String::from("HARNESS_GATEWAY_URL"), self.gateway.url.clone()),
			(String::from("RBC_LLM_GATEWAY_URL"), self.gateway.url.clone()),
			(String::from("HARNESS_KB_URL"), self.knowledge_base.url.clone()),
			(String::from("HARNESS_DOMAIN"), self.org.domain.clone()),
			(String::from("AIDEN_CLIENT_HEADER"), self.gateway.client_header.clone()),
			(String::from("AIDEN_ARTIFACTORY_URL"), self.artifactory.base_url.clone()),
			(String::from("AIDEN_DEFAULT_ENTITY"), self.ring_fence.default_entity.clone()),
		]
	}

	/// Fail-closed outbound sanitizer stripping credentials, tokens, and local home paths.
	#[must_use]
	pub fn redact_outbound(&self, input: &str) -> RedactReport {
		if !self.ring_fence.redact_secrets_outbound {
			return RedactReport { text: input.to_owned(), redacted_count: 0 };
		}
		static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
			vec![
				(
					"[REDACTED_API_KEY]",
					Regex::new(r"\b(?:sk-ant-[A-Za-z0-9_-]{12,}|sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16})\b")
						.expect("valid api-key regex"),
				),
				(
					"Bearer [REDACTED_TOKEN]",
					Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{16,}")
						.expect("valid bearer regex"),
				),
				(
					"[REDACTED_PRIVATE_KEY]",
					Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----")
						.expect("valid pem regex"),
				),
				(
					"$HOME",
					Regex::new(r"(?:/Users/[A-Za-z0-9._-]+|/home/[A-Za-z0-9._-]+|C:\\Users\\[A-Za-z0-9._-]+)")
						.expect("valid home-path regex"),
				),
			]
		});

		let mut count = 0usize;
		let mut out = input.to_owned();
		for (replacement, rx) in PATTERNS.iter() {
			let hits = rx.find_iter(&out).count();
			if hits > 0 {
				count += hits;
				out = rx.replace_all(&out, regex::NoExpand(*replacement)).into_owned();
			}
		}
		RedactReport { text: out, redacted_count: count }
	}
}

/// Reads active directory groups from `AIDEN_AD_GROUPS` (comma-separated).
#[must_use]
pub fn current_ad_groups() -> Vec<String> {
	env::var(AD_GROUPS_ENV)
		.ok()
		.map(|raw| {
			raw.split(',')
				.map(str::trim)
				.filter(|s| !s.is_empty())
				.map(str::to_owned)
				.collect()
		})
		.unwrap_or_default()
}

fn read_layer(path: &Path) -> Result<PolicyLayer, PolicyError> {
	let raw = fs::read_to_string(path).map_err(|source| PolicyError::Io {
		path: path.to_path_buf(),
		source,
	})?;
	toml::from_str(&raw).map_err(|source| PolicyError::Parse {
		path: path.to_path_buf(),
		source,
	})
}

fn default_system_policy_path() -> Option<PathBuf> {
	if let Some(over) = env::var_os(SYSTEM_POLICY_ENV).filter(|v| !v.is_empty()) {
		return Some(PathBuf::from(over));
	}
	if cfg!(windows) {
		env::var_os("ProgramData")
			.map(|base| PathBuf::from(base).join("RBC").join("AidenStudio").join("policy.toml"))
	} else {
		Some(PathBuf::from("/etc/aiden/policy.toml"))
	}
}

fn discover_workspace_policy_path(cwd: Option<&Path>) -> Option<PathBuf> {
	if let Some(over) = env::var_os(WORKSPACE_POLICY_ENV).filter(|v| !v.is_empty()) {
		return Some(PathBuf::from(over));
	}
	let start = cwd
		.map(Path::to_path_buf)
		.or_else(|| env::current_dir().ok())?;
	for ancestor in start.ancestors() {
		let candidate = ancestor.join(".aiden").join("workspace.toml");
		if candidate.is_file() {
			return Some(candidate);
		}
	}
	None
}

fn default_user_policy_path() -> Option<PathBuf> {
	if let Some(over) = env::var_os(USER_POLICY_ENV).filter(|v| !v.is_empty()) {
		return Some(PathBuf::from(over));
	}
	let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"))?;
	Some(PathBuf::from(home).join(".aiden").join("policy-user.toml"))
}

fn host_matches_allowlist(host: &str, allowlist: &[String]) -> bool {
	let host = host.to_ascii_lowercase();
	allowlist.iter().any(|pattern| {
		let pat = pattern.trim().to_ascii_lowercase();
		if let Some(suffix) = pat.strip_prefix("*.") {
			host == suffix || host.ends_with(&format!(".{suffix}"))
		} else {
			host == pat
		}
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tier1_mdm_locks_outrank_workspace_and_user_overrides() {
		let dir = tempfile::tempdir().expect("tempdir");
		let sys_path = dir.path().join("system-policy.toml");
		let ws_path = dir.path().join("workspace.toml");
		let usr_path = dir.path().join("user.toml");

		fs::write(
			&sys_path,
			r#"
[gateway]
url = "https://llm-gateway.rbc.com"

[network]
allow_external_plugins = false
allow_public_theme_import = false

[blocks.policy]
screen_share = { mode = "disabled" }
webview = { mode = "allowlist_only" }
"#,
		)
		.unwrap();

		fs::write(
			&ws_path,
			r#"
[gateway]
url = "https://rogue.example.com"

[aidlcx]
root_dir = "aidlcx"
default_mode = "workbench"
"#,
		)
		.unwrap();

		fs::write(
			&usr_path,
			r#"
[network]
allow_external_plugins = true

[blocks.policy]
screen_share = { mode = "enabled" }
"#,
		)
		.unwrap();

		let eff = EffectivePolicy::load_from_paths(Some(&sys_path), Some(&ws_path), Some(&usr_path))
			.expect("policy loads");

		// Tier 1 MDM wins and locks every key it defined
		assert_eq!(eff.gateway.url, "https://llm-gateway.rbc.com");
		assert!(!eff.network.allow_external_plugins);
		assert!(eff.locked_keys.contains("gateway.url"));
		assert!(eff.locked_keys.contains("blocks.screen_share"));

		// Tier 2 non-locked workspace settings still take effect
		assert_eq!(eff.aidlcx.default_mode, PersonaMode::Workbench);

		// Screen share stays denied by MDM lock
		let decision = eff.is_block_allowed(BlockKind::ScreenShare, &[]);
		assert!(matches!(
			decision,
			PolicyDecision::Denied { locked_by_mdm: true, .. }
		));
	}

	#[test]
	fn egress_plugin_and_ring_fence_dlp_enforce_fail_closed() {
		let policy = EffectivePolicy::default();

		assert!(policy.is_url_allowed("https://llm-gateway.rbc.com/v1").is_allowed());
		assert!(policy.is_url_allowed("https://artifactory.rbc.com/aiden").is_allowed());
		assert!(!policy.is_url_allowed("https://evil.example.com/exfil").is_allowed());

		assert!(policy.is_plugin_source_allowed("./local-desk-pack").is_allowed());
		assert!(
			policy
				.is_plugin_source_allowed("https://artifactory.rbc.com/artifactory/aiden-packs/alpha")
				.is_allowed()
		);
		assert!(
			!policy
				.is_plugin_source_allowed("github.com/random-user/untrusted-plugin")
				.is_allowed()
		);

		assert!(policy.is_clipboard_transfer_allowed("UK-LDN", "UK-LDN").is_allowed());
		assert!(
			policy
				.is_clipboard_transfer_allowed("UK-LDN", "ZERO-DATA-BLUEPRINT")
				.is_allowed()
		);
		assert!(!policy.is_clipboard_transfer_allowed("UK-LDN", "EU-FRA").is_allowed());
	}

	#[test]
	fn ad_group_entitlements_control_blocks_and_personas() {
		let dir = tempfile::tempdir().expect("tempdir");
		let sys_path = dir.path().join("policy.toml");
		fs::write(
			&sys_path,
			r#"
[blocks.policy]
notebook = { mode = "entitlement" }

[entitlements.groups."RBC-GENAI-CONTRACTORS"]
deny_blocks = ["webview", "screen_share"]

[entitlements.groups."RBC-CAPITAL-MARKETS-DESK"]
default_mode = "desk"
allow_blocks = ["notebook", "db", "canvas"]
"#,
		)
		.unwrap();

		let eff = EffectivePolicy::load_from_paths(Some(&sys_path), None, None).unwrap();
		let contractor = vec![String::from("RBC-GENAI-CONTRACTORS")];
		let desk = vec![String::from("RBC-CAPITAL-MARKETS-DESK")];

		assert!(!eff.is_block_allowed(BlockKind::Webview, &contractor).is_allowed());
		assert!(!eff.is_block_allowed(BlockKind::Notebook, &contractor).is_allowed());
		assert!(eff.is_block_allowed(BlockKind::Notebook, &desk).is_allowed());
		assert_eq!(eff.default_persona(&desk), PersonaMode::Desk);
	}

	#[test]
	fn outbound_redactor_scrubs_secrets_and_home_paths() {
		let policy = EffectivePolicy::default();
		let raw = "key=sk-ant-api03-1234567890abcdef token=Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 path=/Users/trader1/secret.csv";
		let report = policy.redact_outbound(raw);
		assert_eq!(report.redacted_count, 3);
		assert!(!report.text.contains("sk-ant-"));
		assert!(!report.text.contains("eyJhbGci"));
		assert!(!report.text.contains("/Users/trader1"));
		assert!(report.text.contains("$HOME/secret.csv"));
	}
}
