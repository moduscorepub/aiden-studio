//! Two-tier institutional counterparty identity resolver for OTC trade,
//! `GLEIF`, and chat reconciliation records.
//!
//! Strictly separates:
//! - [`LegalEntity`] — exact 20-character `LEI` (`^[A-Z0-9]{20}$`) and booking
//!   `client_ref_id`, preserving `LP` versus `LLC` legal-form distinctions for
//!   booking, regulatory reporting, and allocations.
//! - [`FirmGroup`] — parent asset manager / trading group used for chat-room
//!   participant recall.
//!
//! Every unseen alias or `LEI` is captured in the automatic [`UnmappedRecord`]
//! exception queue so newly onboarded counterparties never fail silently.

use std::{
	collections::{BTreeMap, BTreeSet},
	fmt::Write as _,
	fs,
	path::{Path, PathBuf},
	sync::LazyLock,
};

use jiff::Timestamp;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// Maximum depth walked along `GLEIF` Level-2 parent edges to guarantee
/// termination even under pathological relationship graphs.
pub const DEFAULT_MAX_GLEIF_DEPTH: usize = 8;

static LEI_RE: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"^[A-Z0-9]{20}$").expect("valid LEI regex"));

static NON_ALNUM_RE: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("valid non-alnum regex"));

static LEGAL_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(
		r"(?i)\b(l\.?p\.?|l\.?l\.?c\.?|l\.?l\.?p\.?|ltd\.?|limited|inc\.?|incorporated|corp\.?|corporation|plc|p\.l\.c\.|s\.?a\.?|s\.?a\.?r\.?l\.?|gmbh|ag|nv|bv|co\.?|company|holdings?|partners?|management|capital|advisors?|advisers?|asset|assets|global|group|fund|funds|master|feeder|offshore|onshore|international|intl|uk|us|usa|europe|emea|americas|asia|cayman|luxembourg|dac|icav)\b",
	)
	.expect("valid legal suffix regex")
});

static WHITESPACE_RE: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"\s+").expect("valid whitespace regex"));

/// Errors produced by [`CounterpartyResolver`] operations.
#[derive(Debug, thiserror::Error)]
pub enum CounterpartyError {
	/// An `LEI` failed strict 20-character uppercase alphanumeric validation.
	#[error("invalid 20-character LEI '{value}': must match ^[A-Z0-9]{{20}}$")]
	InvalidLei {
		/// Raw rejected `LEI` string.
		value: String,
	},
	/// A `GLEIF` parent link attempted to reference itself.
	#[error("self-referential GLEIF parent edge rejected for LEI '{lei}'")]
	SelfParentLei {
		/// The offending `LEI`.
		lei: String,
	},
	/// A legal entity lacked both an `LEI` and a `client_ref_id`.
	#[error("legal entity '{legal_name}' must supply at least one of lei or client_ref_id")]
	MissingEntityIdentifier {
		/// Entity legal name.
		legal_name: String,
	},
	/// An alias confidence score fell outside `(0.0, 1.0]`.
	#[error("alias confidence {confidence} out of valid range (0.0, 1.0]")]
	InvalidConfidence {
		/// Supplied confidence value.
		confidence: f64,
	},
	/// An alias token was empty after normalization.
	#[error("alias value for kind '{kind}' normalized to empty token")]
	EmptyAliasValue {
		/// Alias kind label.
		kind: &'static str,
	},
	/// Exporting or reading a file failed.
	#[error("counterparty I/O error at {path}: {source}")]
	Io {
		/// Target file path.
		path:   PathBuf,
		/// Underlying OS error.
		source: std::io::Error,
	},
}

/// Lowercases and collapses non-alphanumeric runs into single spaces for exact
/// canonical key lookups.
#[must_use]
pub fn normalize_token(value: &str) -> String {
	let lower = value.trim().to_ascii_lowercase();
	NON_ALNUM_RE.replace_all(&lower, " ").trim().to_owned()
}

/// Strips legal-form words (`LP`, `LLC`, `Ltd`, etc.) strictly as a
/// non-authoritative diagnostic hint for the human unmapped review queue.
#[must_use]
pub fn extract_core_name(value: &str) -> String {
	let lower = value.trim().to_ascii_lowercase();
	let cleaned = NON_ALNUM_RE.replace_all(&lower, " ");
	let stripped = LEGAL_SUFFIX_RE.replace_all(&cleaned, " ");
	WHITESPACE_RE.replace_all(&stripped, " ").trim().to_owned()
}

/// Validates and uppercases a 20-character `LEI` (`^[A-Z0-9]{20}$`).
#[must_use]
pub fn validate_lei(lei: &str) -> Option<String> {
	let candidate = lei.trim().to_ascii_uppercase();
	LEI_RE.is_match(&candidate).then_some(candidate)
}

/// Normalizes an email address or bare domain string into a canonical lowercase
/// domain key.
#[must_use]
pub fn normalize_email_domain(value: &str) -> String {
	let mut raw = value.trim().to_ascii_lowercase();
	if let Some((_, domain)) = raw.rsplit_once('@') {
		raw = domain.to_owned();
	}
	let trimmed = raw.trim_matches(|c: char| {
		matches!(c, ' ' | '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';')
	});
	if trimmed.contains('.') && trimmed.len() >= 4 {
		trimmed.to_owned()
	} else {
		normalize_token(trimmed)
	}
}

/// Parent asset-manager / institutional trading group (Tier 1 recall unit).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmGroup {
	/// Stable group identifier (e.g. `FG_THAMES_LDI`).
	pub firm_group_id:       String,
	/// Canonical institutional display name.
	pub canonical_name:      String,
	/// Optional 20-character ultimate parent `LEI`.
	pub ultimate_parent_lei: Option<String>,
	/// Reference data provenance (`REF_DATA`, `GLEIF`, `OMS_DIRECTORY`,
	/// `MANUAL_REVIEW`).
	pub source:              String,
}

/// Exact legal entity (Tier 2 booking / allocation unit preserving `LP` vs
/// `LLC`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegalEntity {
	/// Full registered legal name.
	pub legal_name:        String,
	/// Owning parent [`FirmGroup`] identifier.
	pub firm_group_id:     String,
	/// Exact 20-character `LEI` (`^[A-Z0-9]{20}$`), when known.
	pub lei:               Option<String>,
	/// Internal booking / OMS client reference identifier.
	pub client_ref_id:     Option<String>,
	/// Preserved legal form (`LP`, `LLC`, `LTD`, `PLC`, `GMBH`, `CORP`,
	/// `TRUST`).
	pub entity_form:       Option<String>,
	/// Optional ISO-3166 alpha-2 domicile country code (`CA`, `GB`, `US`, `DE`).
	pub domicile_country:  Option<String>,
	/// Optional direct parent 20-character `LEI` (`GLEIF` Level 2).
	pub direct_parent_lei: Option<String>,
	/// Reference data provenance (`REF_DATA`, `GLEIF_L1`, `GLEIF_L2`,
	/// `OMS_DIRECTORY`).
	pub source:            String,
}

/// Supported chat / desk alias kinds matching `trade_recon.bbg_firm_alias`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AliasKind {
	/// Explicit bilateral room-to-group override (highest chat precedence).
	RoomBilateralOverride,
	/// Numeric or alphanumeric `Bloomberg` firm identifier.
	BbgFirmId,
	/// Individual `Bloomberg` user UUID.
	BbgUserUuid,
	/// Counterparty corporate email domain.
	EmailDomain,
	/// `Bloomberg` IB `sender_firm` display token.
	BbgSenderFirm,
	/// Compliance-approved manual alias mapping.
	ManualAlias,
}

impl AliasKind {
	/// Canonical uppercase identifier matching the `PostgreSQL` schema.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::RoomBilateralOverride => "ROOM_BILATERAL_OVERRIDE",
			Self::BbgFirmId => "BBG_FIRM_ID",
			Self::BbgUserUuid => "BBG_USER_UUID",
			Self::EmailDomain => "EMAIL_DOMAIN",
			Self::BbgSenderFirm => "BBG_SENDER_FIRM",
			Self::ManualAlias => "MANUAL_ALIAS",
		}
	}

	/// Parses a string label into an [`AliasKind`].
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_uppercase().as_str() {
			"ROOM_BILATERAL_OVERRIDE" => Some(Self::RoomBilateralOverride),
			"BBG_FIRM_ID" => Some(Self::BbgFirmId),
			"BBG_USER_UUID" => Some(Self::BbgUserUuid),
			"EMAIL_DOMAIN" => Some(Self::EmailDomain),
			"BBG_SENDER_FIRM" => Some(Self::BbgSenderFirm),
			"MANUAL_ALIAS" => Some(Self::ManualAlias),
			_ => None,
		}
	}
}

/// Deterministic resolution method ordered along the institutional precedence
/// ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResolutionMethod {
	/// Matched an exact 20-character legal-entity `LEI`.
	ExactLei,
	/// Matched via cycle-safe `GLEIF` parent `LEI` chain or
	/// `FirmGroup.ultimate_parent_lei`.
	GleifParentLei,
	/// Matched an exact internal booking `client_ref_id`.
	ExactClientRef,
	/// Matched a bilateral chat room override.
	RoomBilateralOverride,
	/// Matched a `Bloomberg` firm identifier.
	BbgFirmId,
	/// Matched a `Bloomberg` user UUID.
	BbgUserUuid,
	/// Matched a corporate email domain.
	EmailDomain,
	/// Matched a `Bloomberg` `sender_firm` string.
	BbgSenderFirm,
	/// Matched a compliance-approved manual alias.
	ManualAlias,
	/// Matched an exact normalized legal entity name.
	ExactName,
	/// No deterministic mapping existed; queued in [`UnmappedRecord`].
	Unmapped,
}

impl ResolutionMethod {
	/// Numeric precedence rank (1 = highest specificity, 11 = unmapped).
	#[must_use]
	pub const fn precedence_rank(self) -> u8 {
		match self {
			Self::ExactLei => 1,
			Self::GleifParentLei => 2,
			Self::ExactClientRef => 3,
			Self::RoomBilateralOverride => 4,
			Self::BbgFirmId => 5,
			Self::BbgUserUuid => 6,
			Self::EmailDomain => 7,
			Self::BbgSenderFirm => 8,
			Self::ManualAlias => 9,
			Self::ExactName => 10,
			Self::Unmapped => 11,
		}
	}

	/// Canonical uppercase method name.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::ExactLei => "EXACT_LEI",
			Self::GleifParentLei => "GLEIF_PARENT_LEI",
			Self::ExactClientRef => "EXACT_CLIENT_REF",
			Self::RoomBilateralOverride => "ROOM_BILATERAL_OVERRIDE",
			Self::BbgFirmId => "BBG_FIRM_ID",
			Self::BbgUserUuid => "BBG_USER_UUID",
			Self::EmailDomain => "EMAIL_DOMAIN",
			Self::BbgSenderFirm => "BBG_SENDER_FIRM",
			Self::ManualAlias => "MANUAL_ALIAS",
			Self::ExactName => "EXACT_NAME",
			Self::Unmapped => "UNMAPPED",
		}
	}
}

/// Outcome of a counterparty identity lookup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolutionResult {
	/// `true` when resolved deterministically to a [`FirmGroup`].
	pub matched:       bool,
	/// Resolved parent [`FirmGroup`] identifier, if matched.
	pub firm_group_id: Option<String>,
	/// Exact [`LegalEntity`] when an entity-level key (`LEI`, `client_ref_id`,
	/// or exact legal name) matched. Preserves `LP` vs `LLC`.
	pub legal_entity:  Option<LegalEntity>,
	/// Winning method on the precedence ladder.
	pub method:        ResolutionMethod,
	/// Resolution confidence score in `[0.0, 1.0]`.
	pub confidence:    f64,
	/// Raw input token that matched (or was queued as unmapped).
	pub raw_input:     String,
	/// Audit note explaining `GLEIF` parent traversal, ambiguity, or queueing.
	pub note:          String,
}

/// Exception-queue record for unseen counterparties awaiting human review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmappedRecord {
	/// Source lookup category (`TRADE_COUNTERPARTY`, `BBG_FIRM`,
	/// `COUNTERPARTY_TOKEN`).
	pub kind:               String,
	/// First observed raw value.
	pub raw_value:          String,
	/// Canonical normalized lookup key.
	pub normalized:         String,
	/// Sample desk / room context for reviewer triage.
	pub sample_context:     String,
	/// First observation timestamp in UTC (`ISO-8601`).
	pub first_seen_utc:     String,
	/// Most recent observation timestamp in UTC (`ISO-8601`).
	pub last_seen_utc:      String,
	/// Total observed occurrence count.
	pub count:              u64,
	/// Non-authoritative core-name suggestion when uniquely matched.
	pub suggested_group_id: Option<String>,
}

/// Structured multi-field query evaluated strictly along the full precedence
/// ladder (`EXACT_LEI` -> ... -> `MANUAL_ALIAS` -> `EXACT_NAME`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CounterpartyQuery<'a> {
	/// Candidate 20-character `LEI`.
	pub lei:           Option<&'a str>,
	/// Candidate internal booking `client_ref_id`.
	pub client_ref_id: Option<&'a str>,
	/// Candidate chat room identifier for bilateral overrides.
	pub room_id:       Option<&'a str>,
	/// Candidate `Bloomberg` firm identifier.
	pub bbg_firm_id:   Option<&'a str>,
	/// Candidate `Bloomberg` user UUID.
	pub bbg_user_uuid: Option<&'a str>,
	/// Candidate email address or corporate domain.
	pub email:         Option<&'a str>,
	/// Candidate `Bloomberg` `sender_firm` display token.
	pub sender_firm:   Option<&'a str>,
	/// Candidate manual alias string.
	pub manual_alias:  Option<&'a str>,
	/// Candidate exact legal entity name.
	pub legal_name:    Option<&'a str>,
	/// Context tag recorded if the lookup lands in the unmapped queue.
	pub context:       &'a str,
}

/// In-memory two-tier counterparty directory with cycle-safe `GLEIF` parent
/// resolution and automatic exception queueing.
#[derive(Clone, Debug, Default)]
pub struct CounterpartyResolver {
	groups: BTreeMap<String, FirmGroup>,
	by_lei: BTreeMap<String, LegalEntity>,
	by_ultimate_parent_lei: BTreeMap<String, String>,
	ambiguous_ultimate_parent_leis: BTreeSet<String>,
	by_client_ref: BTreeMap<String, LegalEntity>,
	by_legal_name: BTreeMap<String, LegalEntity>,
	gleif_parent_of: BTreeMap<String, String>,
	room_override_to_group: BTreeMap<String, (String, f64)>,
	bbg_firm_id_to_group: BTreeMap<String, (String, f64)>,
	bbg_user_uuid_to_group: BTreeMap<String, (String, f64)>,
	email_domain_to_group: BTreeMap<String, (String, f64)>,
	bbg_sender_to_group: BTreeMap<String, (String, f64)>,
	manual_alias_to_group: BTreeMap<String, (String, f64)>,
	group_core_index: BTreeMap<String, Vec<String>>,
	unmapped: BTreeMap<(String, String), UnmappedRecord>,
	epoch: u64,
}

impl CounterpartyResolver {
	/// Creates an empty two-tier counterparty resolver.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Pre-seeds an offline RBC Day-1 pilot institutional desk directory with
	/// realistic parent groups, distinct `LP` vs `LLC` legal entities, `GLEIF`
	/// parent chains, and typed `Bloomberg` aliases.
	#[must_use]
	pub fn rbc_pilot_directory() -> Self {
		let mut resolver = Self::new();

		// 1. Ontario Pension Asset Mgmt (CA-TOR rates & sovereign mandate)
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_ONTARIO_PENSION"),
			canonical_name:      String::from("Ontario Pension Asset Mgmt"),
			ultimate_parent_lei: Some(String::from("549300ONTARIOPENS001")),
			source:              String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Ontario Pension Asset Management Corp"),
			firm_group_id:     String::from("FG_ONTARIO_PENSION"),
			lei:               Some(String::from("549300ONTARIOPENS001")),
			client_ref_id:     Some(String::from("CL-OPAM-CORE")),
			entity_form:       Some(String::from("CORP")),
			domicile_country:  Some(String::from("CA")),
			direct_parent_lei: None,
			source:            String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Ontario Pension Fixed Income Trust"),
			firm_group_id:     String::from("FG_ONTARIO_PENSION"),
			lei:               Some(String::from("549300ONTARIOFINT002")),
			client_ref_id:     Some(String::from("CL-OPAM-FI")),
			entity_form:       Some(String::from("TRUST")),
			domicile_country:  Some(String::from("CA")),
			direct_parent_lei: Some(String::from("549300ONTARIOPENS001")),
			source:            String::from("GLEIF_L2"),
		});
		let _ = resolver.add_typed_alias(AliasKind::BbgFirmId, "88101", "FG_ONTARIO_PENSION", 1.0);
		let _ = resolver.add_typed_alias(
			AliasKind::EmailDomain,
			"ontariopension.ca",
			"FG_ONTARIO_PENSION",
			0.95,
		);
		let _ = resolver.add_typed_alias(
			AliasKind::BbgSenderFirm,
			"ONTARIO PENSION",
			"FG_ONTARIO_PENSION",
			0.95,
		);
		let _ =
			resolver.add_typed_alias(AliasKind::ManualAlias, "opam rates", "FG_ONTARIO_PENSION", 0.90);

		// 2. Thames Liability Driven Fund LP / LLC (canonical LP vs LLC booking
		//    separation)
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_THAMES_LDI"),
			canonical_name:      String::from("Thames Liability Driven Fund Group"),
			ultimate_parent_lei: Some(String::from("213800THAMESHOLDG001")),
			source:              String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Thames Liability Driven Fund LP"),
			firm_group_id:     String::from("FG_THAMES_LDI"),
			lei:               Some(String::from("213800THAMESLDFLP001")),
			client_ref_id:     Some(String::from("CL-THAMES-LP")),
			entity_form:       Some(String::from("LP")),
			domicile_country:  Some(String::from("GB")),
			direct_parent_lei: Some(String::from("213800THAMESHOLDG001")),
			source:            String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Thames Liability Driven Fund LLC"),
			firm_group_id:     String::from("FG_THAMES_LDI"),
			lei:               Some(String::from("213800THAMESLDFLL002")),
			client_ref_id:     Some(String::from("CL-THAMES-LLC")),
			entity_form:       Some(String::from("LLC")),
			domicile_country:  Some(String::from("US")),
			direct_parent_lei: Some(String::from("213800THAMESHOLDG001")),
			source:            String::from("REF_DATA"),
		});
		// GLEIF L2 child feeder fund linked to LP parent
		let _ = resolver.add_gleif_parent("213800THAMESSUBFD003", "213800THAMESLDFLP001");
		let _ = resolver.add_typed_alias(
			AliasKind::RoomBilateralOverride,
			"RM-THAMES-GILT-01",
			"FG_THAMES_LDI",
			1.0,
		);
		let _ = resolver.add_typed_alias(AliasKind::BbgFirmId, "90422", "FG_THAMES_LDI", 1.0);
		let _ = resolver.add_typed_alias(
			AliasKind::BbgUserUuid,
			"bbg-u-thames-4410",
			"FG_THAMES_LDI",
			0.98,
		);
		let _ =
			resolver.add_typed_alias(AliasKind::EmailDomain, "thamesldi.co.uk", "FG_THAMES_LDI", 0.95);
		let _ =
			resolver.add_typed_alias(AliasKind::BbgSenderFirm, "THAMES LDI", "FG_THAMES_LDI", 0.95);
		let _ = resolver.add_typed_alias(
			AliasKind::ManualAlias,
			"Thames LDF LP",
			"FG_THAMES_LDI",
			0.95,
		);
		let _ = resolver.add_typed_alias(
			AliasKind::ManualAlias,
			"Thames LDF LLC",
			"FG_THAMES_LDI",
			0.95,
		);
		let _ =
			resolver.add_typed_alias(AliasKind::ManualAlias, "thames gilts", "FG_THAMES_LDI", 0.90);

		// 3. Rhein Sovereign Mandate (EU-FRA sovereign / rates desk)
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_RHEIN_SOVEREIGN"),
			canonical_name:      String::from("Rhein Sovereign Mandate"),
			ultimate_parent_lei: Some(String::from("529900RHEINSOVMND001")),
			source:              String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Rhein Sovereign Mandate GmbH"),
			firm_group_id:     String::from("FG_RHEIN_SOVEREIGN"),
			lei:               Some(String::from("529900RHEINSOVMND001")),
			client_ref_id:     Some(String::from("CL-RHEIN-SOV")),
			entity_form:       Some(String::from("GMBH")),
			domicile_country:  Some(String::from("DE")),
			direct_parent_lei: None,
			source:            String::from("REF_DATA"),
		});
		let _ = resolver.add_typed_alias(AliasKind::BbgFirmId, "77305", "FG_RHEIN_SOVEREIGN", 1.0);
		let _ = resolver.add_typed_alias(
			AliasKind::EmailDomain,
			"rheinmandate.de",
			"FG_RHEIN_SOVEREIGN",
			0.95,
		);
		let _ = resolver.add_typed_alias(
			AliasKind::BbgSenderFirm,
			"RHEIN SOVEREIGN",
			"FG_RHEIN_SOVEREIGN",
			0.95,
		);

		// 4. Northstar Fixed Income Group (US-NYC credit & rates master/advisors)
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_NORTHSTAR_FI"),
			canonical_name:      String::from("Northstar Fixed Income Group"),
			ultimate_parent_lei: Some(String::from("549300NORTHSTARFI001")),
			source:              String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Northstar Fixed Income Master Fund LP"),
			firm_group_id:     String::from("FG_NORTHSTAR_FI"),
			lei:               Some(String::from("549300NORTHSTARLP001")),
			client_ref_id:     Some(String::from("CL-NORTHSTAR-LP")),
			entity_form:       Some(String::from("LP")),
			domicile_country:  Some(String::from("KY")),
			direct_parent_lei: Some(String::from("549300NORTHSTARFI001")),
			source:            String::from("REF_DATA"),
		});
		let _ = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Northstar Fixed Income Advisors LLC"),
			firm_group_id:     String::from("FG_NORTHSTAR_FI"),
			lei:               Some(String::from("549300NORTHSTARLL002")),
			client_ref_id:     Some(String::from("CL-NORTHSTAR-LLC")),
			entity_form:       Some(String::from("LLC")),
			domicile_country:  Some(String::from("US")),
			direct_parent_lei: Some(String::from("549300NORTHSTARFI001")),
			source:            String::from("REF_DATA"),
		});
		let _ = resolver.add_typed_alias(AliasKind::BbgFirmId, "61290", "FG_NORTHSTAR_FI", 1.0);
		let _ = resolver.add_typed_alias(
			AliasKind::EmailDomain,
			"northstarfi.com",
			"FG_NORTHSTAR_FI",
			0.95,
		);
		let _ = resolver.add_typed_alias(
			AliasKind::BbgSenderFirm,
			"NORTHSTAR FI",
			"FG_NORTHSTAR_FI",
			0.95,
		);
		let _ = resolver.add_typed_alias(
			AliasKind::ManualAlias,
			"northstar credit",
			"FG_NORTHSTAR_FI",
			0.90,
		);

		resolver
	}

	/// Monotonic mutation epoch incremented whenever reference mappings change.
	#[must_use]
	pub const fn epoch(&self) -> u64 {
		self.epoch
	}

	/// Number of registered parent [`FirmGroup`] entries.
	#[must_use]
	pub const fn group_count(&self) -> usize {
		self.groups.len()
	}

	/// Number of registered exact [`LegalEntity`] entries indexed by `LEI`.
	#[must_use]
	pub const fn legal_entity_lei_count(&self) -> usize {
		self.by_lei.len()
	}

	/// Looks up a registered [`FirmGroup`] by its canonical identifier.
	#[must_use]
	pub fn group(&self, firm_group_id: &str) -> Option<&FirmGroup> {
		self.groups.get(firm_group_id)
	}

	/// Registers or updates a parent [`FirmGroup`].
	pub fn add_group(&mut self, group: FirmGroup) {
		self.epoch += 1;
		if let Some(ref raw_lei) = group.ultimate_parent_lei {
			self.register_ultimate_parent_lei(raw_lei, &group.firm_group_id);
		}
		let core = extract_core_name(&group.canonical_name);
		if core.len() >= 3 {
			let bucket = self.group_core_index.entry(core).or_default();
			if !bucket.contains(&group.firm_group_id) {
				bucket.push(group.firm_group_id.clone());
			}
		}
		self.groups.insert(group.firm_group_id.clone(), group);
	}

	/// Registers a [`LegalEntity`] after validating its `LEI` / `client_ref_id`
	/// invariants.
	pub fn add_legal_entity(&mut self, mut entity: LegalEntity) -> Result<(), CounterpartyError> {
		let validated_lei = match entity.lei.as_deref() {
			Some(raw) if !raw.trim().is_empty() => Some(
				validate_lei(raw)
					.ok_or_else(|| CounterpartyError::InvalidLei { value: raw.to_owned() })?,
			),
			_ => None,
		};
		let validated_parent = match entity.direct_parent_lei.as_deref() {
			Some(raw) if !raw.trim().is_empty() => Some(
				validate_lei(raw)
					.ok_or_else(|| CounterpartyError::InvalidLei { value: raw.to_owned() })?,
			),
			_ => None,
		};
		let clean_ref = entity
			.client_ref_id
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(str::to_ascii_uppercase);

		if validated_lei.is_none() && clean_ref.is_none() {
			return Err(CounterpartyError::MissingEntityIdentifier { legal_name: entity.legal_name });
		}

		entity.lei.clone_from(&validated_lei);
		entity.direct_parent_lei.clone_from(&validated_parent);
		entity.client_ref_id.clone_from(&clean_ref);

		self.epoch += 1;
		if !self.groups.contains_key(&entity.firm_group_id) {
			self.add_group(FirmGroup {
				firm_group_id:       entity.firm_group_id.clone(),
				canonical_name:      entity.legal_name.clone(),
				ultimate_parent_lei: validated_parent.clone(),
				source:              entity.source.clone(),
			});
		}
		if let Some(ref lei) = validated_lei {
			self.by_lei.insert(lei.clone(), entity.clone());
			if let Some(ref parent) = validated_parent
				&& lei != parent
			{
				self.gleif_parent_of.insert(lei.clone(), parent.clone());
			}
		}
		if let Some(ref client_ref) = clean_ref {
			self
				.by_client_ref
				.insert(client_ref.clone(), entity.clone());
		}
		let norm_name = normalize_token(&entity.legal_name);
		if !norm_name.is_empty() {
			self.by_legal_name.insert(norm_name, entity);
		}
		Ok(())
	}

	/// Adds a directed `GLEIF` Level-2 relationship (`child_lei -> parent_lei`).
	pub fn add_gleif_parent(
		&mut self,
		child_lei: &str,
		parent_lei: &str,
	) -> Result<(), CounterpartyError> {
		let child = validate_lei(child_lei)
			.ok_or_else(|| CounterpartyError::InvalidLei { value: child_lei.to_owned() })?;
		let parent = validate_lei(parent_lei)
			.ok_or_else(|| CounterpartyError::InvalidLei { value: parent_lei.to_owned() })?;
		if child == parent {
			return Err(CounterpartyError::SelfParentLei { lei: child });
		}
		self.epoch += 1;
		self.gleif_parent_of.insert(child, parent);
		Ok(())
	}

	/// Adds a typed `Bloomberg` / desk alias mapped to a parent [`FirmGroup`].
	pub fn add_typed_alias(
		&mut self,
		kind: AliasKind,
		alias_value: &str,
		firm_group_id: &str,
		confidence: f64,
	) -> Result<(), CounterpartyError> {
		if !confidence.is_finite() || confidence <= 0.0 || confidence > 1.0 {
			return Err(CounterpartyError::InvalidConfidence { confidence });
		}
		let key = match kind {
			AliasKind::EmailDomain => normalize_email_domain(alias_value),
			_ => normalize_token(alias_value),
		};
		if key.is_empty() {
			return Err(CounterpartyError::EmptyAliasValue { kind: kind.as_str() });
		}
		self.epoch += 1;
		let target = match kind {
			AliasKind::RoomBilateralOverride => &mut self.room_override_to_group,
			AliasKind::BbgFirmId => &mut self.bbg_firm_id_to_group,
			AliasKind::BbgUserUuid => &mut self.bbg_user_uuid_to_group,
			AliasKind::EmailDomain => &mut self.email_domain_to_group,
			AliasKind::BbgSenderFirm => &mut self.bbg_sender_to_group,
			AliasKind::ManualAlias => &mut self.manual_alias_to_group,
		};
		target.insert(key, (firm_group_id.to_owned(), confidence));
		Ok(())
	}

	/// Walks `GLEIF` parent edges safely, breaking immediately on any cycle or
	/// once `max_depth` ancestors are collected.
	#[must_use]
	pub fn gleif_ancestors(&self, lei: &str, max_depth: usize) -> Vec<String> {
		let Some(start) = validate_lei(lei) else {
			return Vec::new();
		};
		let mut seen = BTreeSet::new();
		seen.insert(start.clone());
		let mut ancestors = Vec::new();
		let mut cur = start;
		for _ in 0..max_depth {
			let Some(next) = self.gleif_parent_of.get(&cur) else {
				break;
			};
			if !seen.insert(next.clone()) {
				break;
			}
			ancestors.push(next.clone());
			cur.clone_from(next);
		}
		ancestors
	}

	/// Resolves a trade-side counterparty strictly from deterministic IDs first
	/// (`EXACT_LEI` -> `GLEIF_PARENT_LEI` -> `EXACT_CLIENT_REF` ->
	/// `EXACT_NAME`).
	pub fn resolve_trade_counterparty(
		&mut self,
		lei: Option<&str>,
		client_ref_id: Option<&str>,
		legal_name: Option<&str>,
		context: &str,
	) -> ResolutionResult {
		let mut ambiguous_note = String::new();
		if let Some(raw_lei) = lei
			&& let Some(res) = self.try_resolve_lei(raw_lei, &mut ambiguous_note)
		{
			return res;
		}
		if let Some(raw_ref) = client_ref_id
			&& let Some(res) = self.try_resolve_client_ref(raw_ref)
		{
			return res;
		}
		if let Some(raw_name) = legal_name
			&& let Some(res) = self.try_resolve_exact_name(raw_name)
		{
			return res;
		}

		let raw = lei
			.and_then(validate_lei)
			.or_else(|| {
				client_ref_id
					.map(str::trim)
					.filter(|s| !s.is_empty())
					.map(str::to_owned)
			})
			.or_else(|| {
				legal_name
					.map(str::trim)
					.filter(|s| !s.is_empty())
					.map(str::to_owned)
			})
			.or_else(|| {
				lei.map(str::trim)
					.filter(|s| !s.is_empty())
					.map(str::to_owned)
			})
			.unwrap_or_default();
		if !raw.is_empty() {
			self.record_unmapped("TRADE_COUNTERPARTY", &raw, context);
		}
		ResolutionResult {
			matched:       false,
			firm_group_id: None,
			legal_entity:  None,
			method:        ResolutionMethod::Unmapped,
			confidence:    0.0,
			raw_input:     raw,
			note:          format!(
				"{ambiguous_note}Queued for one-time human mapping; never guessed silently."
			),
		}
	}

	/// Resolves a `Bloomberg` chat participant strictly along chat specificity
	/// order (`ROOM_BILATERAL_OVERRIDE` -> `BBG_FIRM_ID` -> `BBG_USER_UUID` ->
	/// `EMAIL_DOMAIN` -> `BBG_SENDER_FIRM` -> `MANUAL_ALIAS` -> `EXACT_NAME`).
	pub fn resolve_bbg_firm(
		&mut self,
		bbg_firm_id: Option<&str>,
		sender_firm: Option<&str>,
		sender_id: Option<&str>,
		room_id: Option<&str>,
		context: &str,
	) -> ResolutionResult {
		let query = CounterpartyQuery {
			room_id,
			bbg_firm_id,
			bbg_user_uuid: sender_id,
			email: None,
			sender_firm,
			manual_alias: None,
			legal_name: None,
			lei: None,
			client_ref_id: None,
			context,
		};
		self.resolve_unified_inner(&query, "BBG_FIRM")
	}

	/// Resolves a structured multi-field [`CounterpartyQuery`] strictly along
	/// the complete institutional precedence ladder:
	/// `EXACT_LEI` -> `GLEIF_PARENT_LEI` -> `EXACT_CLIENT_REF` ->
	/// `ROOM_BILATERAL_OVERRIDE` -> `BBG_FIRM_ID` -> `BBG_USER_UUID` ->
	/// `EMAIL_DOMAIN` -> `BBG_SENDER_FIRM` -> `MANUAL_ALIAS` -> `EXACT_NAME`.
	pub fn resolve_unified(&mut self, query: &CounterpartyQuery<'_>) -> ResolutionResult {
		self.resolve_unified_inner(query, "COUNTERPARTY_QUERY")
	}

	/// Resolves a single arbitrary token (e.g. `LEI`, `client_ref_id`, room ID,
	/// `Bloomberg` firm number, email, or alias) along the full precedence
	/// ladder.
	pub fn resolve_token(&mut self, token: &str, context: &str) -> ResolutionResult {
		let trimmed = token.trim();
		let query = CounterpartyQuery {
			lei: Some(trimmed),
			client_ref_id: Some(trimmed),
			room_id: Some(trimmed),
			bbg_firm_id: Some(trimmed),
			bbg_user_uuid: Some(trimmed),
			email: Some(trimmed),
			sender_firm: Some(trimmed),
			manual_alias: Some(trimmed),
			legal_name: Some(trimmed),
			context,
		};
		self.resolve_unified_inner(&query, "COUNTERPARTY_TOKEN")
	}

	/// Returns all captured unmapped records sorted by descending occurrence
	/// count.
	#[must_use]
	pub fn unmapped_records(&self) -> Vec<&UnmappedRecord> {
		let mut rows: Vec<&UnmappedRecord> = self.unmapped.values().collect();
		rows.sort_by(|a, b| {
			b.count
				.cmp(&a.count)
				.then_with(|| a.kind.cmp(&b.kind))
				.then_with(|| a.normalized.cmp(&b.normalized))
		});
		rows
	}

	/// Returns the number of distinct entries currently in the unmapped queue.
	#[must_use]
	pub const fn unmapped_count(&self) -> usize {
		self.unmapped.len()
	}

	/// Exports the unmapped counterparty exception queue to a CSV file for
	/// human-in-the-loop compliance review.
	pub fn export_unmapped_csv(&self, path: &Path) -> Result<usize, CounterpartyError> {
		let rows = self.unmapped_records();
		let mut out = String::from(
			"kind,raw_value,normalized,occurrence_count,suggested_group_id_hint,sample_context,\
			 first_seen_utc,last_seen_utc,approved_firm_group_id,reviewer\n",
		);
		for rec in &rows {
			let _ = writeln!(
				out,
				"{},{},{},{},{},{},{},{},,",
				csv_escape(&rec.kind),
				csv_escape(&rec.raw_value),
				csv_escape(&rec.normalized),
				rec.count,
				csv_escape(rec.suggested_group_id.as_deref().unwrap_or("")),
				csv_escape(&rec.sample_context),
				csv_escape(&rec.first_seen_utc),
				csv_escape(&rec.last_seen_utc),
			);
		}
		fs::write(path, out)
			.map_err(|source| CounterpartyError::Io { path: path.to_path_buf(), source })?;
		Ok(rows.len())
	}

	fn register_ultimate_parent_lei(&mut self, raw_lei: &str, firm_group_id: &str) {
		let Some(ulei) = validate_lei(raw_lei) else {
			return;
		};
		if self.ambiguous_ultimate_parent_leis.contains(&ulei) {
			return;
		}
		match self.by_ultimate_parent_lei.get(&ulei) {
			Some(existing) if existing != firm_group_id => {
				self.by_ultimate_parent_lei.remove(&ulei);
				self.ambiguous_ultimate_parent_leis.insert(ulei);
			},
			_ => {
				self
					.by_ultimate_parent_lei
					.insert(ulei, firm_group_id.to_owned());
			},
		}
	}

	fn try_resolve_lei(
		&self,
		raw_lei: &str,
		ambiguous_note: &mut String,
	) -> Option<ResolutionResult> {
		let clean_lei = validate_lei(raw_lei)?;

		// 1. EXACT_LEI
		if let Some(ent) = self.by_lei.get(&clean_lei) {
			return Some(ResolutionResult {
				matched:       true,
				firm_group_id: Some(ent.firm_group_id.clone()),
				legal_entity:  Some(ent.clone()),
				method:        ResolutionMethod::ExactLei,
				confidence:    1.0,
				raw_input:     clean_lei,
				note:          String::new(),
			});
		}

		// 2. GLEIF_PARENT_LEI (direct ultimate parent + cycle-safe ancestor walk)
		if let Some(gid) = self.by_ultimate_parent_lei.get(&clean_lei) {
			return Some(ResolutionResult {
				matched:       true,
				firm_group_id: Some(gid.clone()),
				legal_entity:  None,
				method:        ResolutionMethod::GleifParentLei,
				confidence:    0.95,
				raw_input:     clean_lei.clone(),
				note:          format!(
					"Resolved parent LEI {clean_lei} via FirmGroup.ultimate_parent_lei"
				),
			});
		}
		if self.ambiguous_ultimate_parent_leis.contains(&clean_lei) {
			let _ = write!(
				ambiguous_note,
				"Ambiguous ultimate_parent_lei {clean_lei} shared across multiple groups; "
			);
		}

		let ancestors = self.gleif_ancestors(&clean_lei, DEFAULT_MAX_GLEIF_DEPTH);
		for anc_lei in ancestors.iter().rev() {
			if let Some(parent_ent) = self.by_lei.get(anc_lei) {
				return Some(ResolutionResult {
					matched:       true,
					firm_group_id: Some(parent_ent.firm_group_id.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::GleifParentLei,
					confidence:    0.95,
					raw_input:     clean_lei.clone(),
					note:          format!("Resolved child LEI {clean_lei} via GLEIF parent {anc_lei}"),
				});
			}
			if let Some(gid) = self.by_ultimate_parent_lei.get(anc_lei) {
				return Some(ResolutionResult {
					matched:       true,
					firm_group_id: Some(gid.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::GleifParentLei,
					confidence:    0.95,
					raw_input:     clean_lei.clone(),
					note:          format!(
						"Resolved child LEI {clean_lei} via FirmGroup.ultimate_parent_lei {anc_lei}"
					),
				});
			}
			if self.ambiguous_ultimate_parent_leis.contains(anc_lei) {
				let _ = write!(
					ambiguous_note,
					"Ambiguous ultimate_parent_lei {anc_lei} shared across multiple groups; "
				);
			}
		}
		None
	}

	fn try_resolve_client_ref(&self, raw_ref: &str) -> Option<ResolutionResult> {
		let clean = raw_ref.trim().to_ascii_uppercase();
		if clean.is_empty() {
			return None;
		}
		let ent = self.by_client_ref.get(&clean)?;
		Some(ResolutionResult {
			matched:       true,
			firm_group_id: Some(ent.firm_group_id.clone()),
			legal_entity:  Some(ent.clone()),
			method:        ResolutionMethod::ExactClientRef,
			confidence:    1.0,
			raw_input:     clean,
			note:          String::new(),
		})
	}

	fn try_resolve_exact_name(&self, raw_name: &str) -> Option<ResolutionResult> {
		let norm = normalize_token(raw_name);
		if norm.is_empty() {
			return None;
		}
		let ent = self.by_legal_name.get(&norm)?;
		Some(ResolutionResult {
			matched:       true,
			firm_group_id: Some(ent.firm_group_id.clone()),
			legal_entity:  Some(ent.clone()),
			method:        ResolutionMethod::ExactName,
			confidence:    0.90,
			raw_input:     raw_name.to_owned(),
			note:          String::new(),
		})
	}

	fn resolve_unified_inner(
		&mut self,
		query: &CounterpartyQuery<'_>,
		unmapped_kind: &str,
	) -> ResolutionResult {
		let mut ambiguous_note = String::new();

		// 1 & 2. EXACT_LEI -> GLEIF_PARENT_LEI
		if let Some(lei) = query.lei
			&& let Some(res) = self.try_resolve_lei(lei, &mut ambiguous_note)
		{
			return res;
		}

		// 3. EXACT_CLIENT_REF
		if let Some(client_ref) = query.client_ref_id
			&& let Some(res) = self.try_resolve_client_ref(client_ref)
		{
			return res;
		}

		// 4. ROOM_BILATERAL_OVERRIDE
		if let Some(room_id) = query.room_id {
			let key = normalize_token(room_id);
			if let Some((gid, conf)) = self.room_override_to_group.get(&key) {
				return ResolutionResult {
					matched:       true,
					firm_group_id: Some(gid.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::RoomBilateralOverride,
					confidence:    *conf,
					raw_input:     room_id.to_owned(),
					note:          String::new(),
				};
			}
		}

		// 5. BBG_FIRM_ID
		if let Some(firm_id) = query.bbg_firm_id {
			let key = normalize_token(firm_id);
			if let Some((gid, conf)) = self.bbg_firm_id_to_group.get(&key) {
				return ResolutionResult {
					matched:       true,
					firm_group_id: Some(gid.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::BbgFirmId,
					confidence:    *conf,
					raw_input:     firm_id.to_owned(),
					note:          String::new(),
				};
			}
		}

		// 6. BBG_USER_UUID
		if let Some(uuid) = query.bbg_user_uuid {
			let key = normalize_token(uuid);
			if let Some((gid, conf)) = self.bbg_user_uuid_to_group.get(&key) {
				return ResolutionResult {
					matched:       true,
					firm_group_id: Some(gid.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::BbgUserUuid,
					confidence:    *conf,
					raw_input:     uuid.to_owned(),
					note:          String::new(),
				};
			}
		}

		// 7. EMAIL_DOMAIN
		if !self.email_domain_to_group.is_empty() {
			for cand in [query.email, query.bbg_user_uuid, query.sender_firm]
				.into_iter()
				.flatten()
			{
				if cand.contains('@') || cand.contains('.') {
					let dom = normalize_email_domain(cand);
					if let Some((gid, conf)) = self.email_domain_to_group.get(&dom) {
						return ResolutionResult {
							matched:       true,
							firm_group_id: Some(gid.clone()),
							legal_entity:  None,
							method:        ResolutionMethod::EmailDomain,
							confidence:    *conf,
							raw_input:     cand.to_owned(),
							note:          String::new(),
						};
					}
				}
			}
		}

		// 8. BBG_SENDER_FIRM
		if let Some(sender_firm) = query.sender_firm {
			let key = normalize_token(sender_firm);
			if let Some((gid, conf)) = self.bbg_sender_to_group.get(&key) {
				return ResolutionResult {
					matched:       true,
					firm_group_id: Some(gid.clone()),
					legal_entity:  None,
					method:        ResolutionMethod::BbgSenderFirm,
					confidence:    *conf,
					raw_input:     sender_firm.to_owned(),
					note:          String::new(),
				};
			}
		}

		// 9. MANUAL_ALIAS
		if !self.manual_alias_to_group.is_empty() {
			for cand in [query.manual_alias, query.bbg_firm_id, query.sender_firm, query.bbg_user_uuid]
				.into_iter()
				.flatten()
			{
				let key = normalize_token(cand);
				if let Some((gid, conf)) = self.manual_alias_to_group.get(&key) {
					return ResolutionResult {
						matched:       true,
						firm_group_id: Some(gid.clone()),
						legal_entity:  None,
						method:        ResolutionMethod::ManualAlias,
						confidence:    *conf,
						raw_input:     cand.to_owned(),
						note:          String::new(),
					};
				}
			}
		}

		// 10. EXACT_NAME
		for cand in [query.legal_name, query.sender_firm].into_iter().flatten() {
			if let Some(res) = self.try_resolve_exact_name(cand) {
				return res;
			}
		}

		// 11. UNMAPPED — record into exception queue so nothing fails silently
		let raw = [
			query.lei,
			query.client_ref_id,
			query.bbg_firm_id,
			query.sender_firm,
			query.bbg_user_uuid,
			query.email,
			query.manual_alias,
			query.legal_name,
			query.room_id,
		]
		.into_iter()
		.flatten()
		.map(str::trim)
		.find(|s| !s.is_empty())
		.unwrap_or("")
		.to_owned();

		if !raw.is_empty() {
			self.record_unmapped(unmapped_kind, &raw, query.context);
		}
		ResolutionResult {
			matched:       false,
			firm_group_id: None,
			legal_entity:  None,
			method:        ResolutionMethod::Unmapped,
			confidence:    0.0,
			raw_input:     raw,
			note:          format!(
				"{ambiguous_note}Queued in unmapped exception queue; never guessed silently."
			),
		}
	}

	fn record_unmapped(&mut self, kind: &str, raw_value: &str, context: &str) {
		let norm = normalize_token(raw_value);
		if norm.is_empty() {
			return;
		}
		let now = Timestamp::now().to_string();
		let key = (kind.to_owned(), norm.clone());
		if let Some(existing) = self.unmapped.get_mut(&key) {
			existing.count += 1;
			existing.last_seen_utc = now;
			return;
		}
		let core = extract_core_name(raw_value);
		let hint = self
			.group_core_index
			.get(&core)
			.filter(|list| list.len() == 1)
			.map(|list| list[0].clone());
		self.unmapped.insert(key, UnmappedRecord {
			kind:               kind.to_owned(),
			raw_value:          raw_value.to_owned(),
			normalized:         norm,
			sample_context:     context.to_owned(),
			first_seen_utc:     now.clone(),
			last_seen_utc:      now,
			count:              1,
			suggested_group_id: hint,
		});
	}
}

fn csv_escape(field: &str) -> String {
	if field.contains([',', '"', '\n', '\r']) {
		format!("\"{}\"", field.replace('"', "\"\""))
	} else {
		field.to_owned()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn two_tier_preserves_lp_vs_llc_under_shared_parent_group() {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();

		let lp = resolver.resolve_trade_counterparty(
			Some("213800THAMESLDFLP001"),
			None,
			None,
			"gilt-trade-1",
		);
		let llc = resolver.resolve_trade_counterparty(
			Some("213800THAMESLDFLL002"),
			None,
			None,
			"gilt-trade-2",
		);

		assert!(lp.matched);
		assert!(llc.matched);
		assert_eq!(lp.method, ResolutionMethod::ExactLei);
		assert_eq!(llc.method, ResolutionMethod::ExactLei);

		// Same parent FirmGroup for chat room recall
		assert_eq!(lp.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));
		assert_eq!(llc.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));

		// Distinct exact LegalEntity forms and booking refs preserved
		let lp_ent = lp.legal_entity.expect("LP legal entity");
		let llc_ent = llc.legal_entity.expect("LLC legal entity");
		assert_eq!(lp_ent.entity_form.as_deref(), Some("LP"));
		assert_eq!(llc_ent.entity_form.as_deref(), Some("LLC"));
		assert_ne!(lp_ent.lei, llc_ent.lei);
		assert_ne!(lp_ent.client_ref_id, llc_ent.client_ref_id);
	}

	#[test]
	fn gleif_parent_chain_resolves_and_survives_cycles() {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();

		// Pilot GLEIF L2 child feeder walks to LP parent -> FG_THAMES_LDI
		let child = resolver.resolve_trade_counterparty(
			Some("213800THAMESSUBFD003"),
			None,
			None,
			"feeder-allocation",
		);
		assert!(child.matched);
		assert_eq!(child.method, ResolutionMethod::GleifParentLei);
		assert_eq!(child.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));
		assert!(child.legal_entity.is_none());

		// Inject a 3-node cycle A -> B -> C -> A and prove cycle-safe termination
		resolver
			.add_gleif_parent("999900CYCLEAAAAAA001", "999900CYCLEBBBBBB002")
			.unwrap();
		resolver
			.add_gleif_parent("999900CYCLEBBBBBB002", "999900CYCLECCCCCC003")
			.unwrap();
		resolver
			.add_gleif_parent("999900CYCLECCCCCC003", "999900CYCLEAAAAAA001")
			.unwrap();

		let ancestors = resolver.gleif_ancestors("999900CYCLEAAAAAA001", DEFAULT_MAX_GLEIF_DEPTH);
		assert_eq!(ancestors, vec![
			String::from("999900CYCLEBBBBBB002"),
			String::from("999900CYCLECCCCCC003"),
		]);

		let unmapped = resolver.resolve_trade_counterparty(
			Some("999900CYCLEAAAAAA001"),
			None,
			None,
			"cycle-check",
		);
		assert!(!unmapped.matched);
		assert_eq!(unmapped.method, ResolutionMethod::Unmapped);
	}

	#[test]
	fn full_precedence_ladder_orders_every_resolution_tier() {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();

		// 1. EXACT_LEI outranks everything else
		let r1 = resolver.resolve_unified(&CounterpartyQuery {
			lei: Some("549300ONTARIOPENS001"),
			client_ref_id: Some("CL-THAMES-LP"),
			room_id: Some("RM-THAMES-GILT-01"),
			bbg_firm_id: Some("90422"),
			context: "ladder-1",
			..CounterpartyQuery::default()
		});
		assert_eq!(r1.method, ResolutionMethod::ExactLei);
		assert_eq!(r1.firm_group_id.as_deref(), Some("FG_ONTARIO_PENSION"));

		// 2. GLEIF_PARENT_LEI outranks EXACT_CLIENT_REF
		let r2 = resolver.resolve_unified(&CounterpartyQuery {
			lei: Some("213800THAMESSUBFD003"),
			client_ref_id: Some("CL-OPAM-CORE"),
			context: "ladder-2",
			..CounterpartyQuery::default()
		});
		assert_eq!(r2.method, ResolutionMethod::GleifParentLei);
		assert_eq!(r2.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));

		// 3. EXACT_CLIENT_REF outranks ROOM_BILATERAL_OVERRIDE
		let r3 = resolver.resolve_unified(&CounterpartyQuery {
			client_ref_id: Some("CL-RHEIN-SOV"),
			room_id: Some("RM-THAMES-GILT-01"),
			context: "ladder-3",
			..CounterpartyQuery::default()
		});
		assert_eq!(r3.method, ResolutionMethod::ExactClientRef);
		assert_eq!(r3.firm_group_id.as_deref(), Some("FG_RHEIN_SOVEREIGN"));

		// 4. ROOM_BILATERAL_OVERRIDE outranks BBG_FIRM_ID
		let r4 = resolver.resolve_bbg_firm(
			Some("88101"),
			Some("ONTARIO PENSION"),
			Some("trader@ontariopension.ca"),
			Some("RM-THAMES-GILT-01"),
			"ladder-4",
		);
		assert_eq!(r4.method, ResolutionMethod::RoomBilateralOverride);
		assert_eq!(r4.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));

		// 5. BBG_FIRM_ID outranks BBG_USER_UUID
		let r5 = resolver.resolve_bbg_firm(
			Some("77305"),
			Some("THAMES LDI"),
			Some("bbg-u-thames-4410"),
			None,
			"ladder-5",
		);
		assert_eq!(r5.method, ResolutionMethod::BbgFirmId);
		assert_eq!(r5.firm_group_id.as_deref(), Some("FG_RHEIN_SOVEREIGN"));

		// 6. BBG_USER_UUID outranks EMAIL_DOMAIN
		let r6 = resolver.resolve_bbg_firm(
			None,
			Some("desk@rheinmandate.de"),
			Some("bbg-u-thames-4410"),
			None,
			"ladder-6",
		);
		assert_eq!(r6.method, ResolutionMethod::BbgUserUuid);
		assert_eq!(r6.firm_group_id.as_deref(), Some("FG_THAMES_LDI"));

		// 7. EMAIL_DOMAIN outranks BBG_SENDER_FIRM
		let r7 = resolver.resolve_bbg_firm(
			None,
			Some("THAMES LDI"),
			Some("pm@northstarfi.com"),
			None,
			"ladder-7",
		);
		assert_eq!(r7.method, ResolutionMethod::EmailDomain);
		assert_eq!(r7.firm_group_id.as_deref(), Some("FG_NORTHSTAR_FI"));

		// 8. BBG_SENDER_FIRM outranks MANUAL_ALIAS
		let r8 = resolver.resolve_bbg_firm(None, Some("ONTARIO PENSION"), None, None, "ladder-8");
		assert_eq!(r8.method, ResolutionMethod::BbgSenderFirm);
		assert_eq!(r8.firm_group_id.as_deref(), Some("FG_ONTARIO_PENSION"));

		// 9. MANUAL_ALIAS resolves cleanly
		let r9 = resolver.resolve_token("northstar credit", "ladder-9");
		assert_eq!(r9.method, ResolutionMethod::ManualAlias);
		assert_eq!(r9.firm_group_id.as_deref(), Some("FG_NORTHSTAR_FI"));
	}

	#[test]
	fn unmapped_exception_queue_captures_and_exports_csv() {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();
		let r1 = resolver.resolve_bbg_firm(
			None,
			Some("Thames Liability Driven Offshore Feeder"),
			None,
			None,
			"room:RM-NEW-99",
		);
		let r2 = resolver.resolve_bbg_firm(
			None,
			Some("Thames Liability Driven Offshore Feeder"),
			None,
			None,
			"room:RM-NEW-99",
		);
		let r3 = resolver.resolve_trade_counterparty(
			Some("549300UNSEENENTITY99"),
			None,
			None,
			"oms:TRADE-777",
		);

		assert!(!r1.matched);
		assert!(!r2.matched);
		assert!(!r3.matched);
		assert_eq!(resolver.unmapped_count(), 2);

		let queue = resolver.unmapped_records();
		assert_eq!(queue[0].count, 2);
		assert_eq!(queue[0].suggested_group_id.as_deref(), Some("FG_THAMES_LDI"));
		assert_eq!(queue[1].count, 1);

		let dir = tempfile::tempdir().expect("tempdir");
		let csv_path = dir.path().join("unmapped_firm_queue.csv");
		let exported = resolver.export_unmapped_csv(&csv_path).expect("export csv");
		assert_eq!(exported, 2);
		let content = fs::read_to_string(&csv_path).expect("read csv");
		assert!(content.contains("FG_THAMES_LDI"));
		assert!(content.contains("549300UNSEENENTITY99"));
	}

	#[test]
	fn invalid_lei_is_rejected_fail_closed() {
		let mut resolver = CounterpartyResolver::new();
		let err = resolver.add_legal_entity(LegalEntity {
			legal_name:        String::from("Bad Entity LP"),
			firm_group_id:     String::from("FG_BAD"),
			lei:               Some(String::from("SHORT-LEI")),
			client_ref_id:     Some(String::from("CL-BAD")),
			entity_form:       Some(String::from("LP")),
			domicile_country:  None,
			direct_parent_lei: None,
			source:            String::from("REF_DATA"),
		});
		assert!(matches!(err, Err(CounterpartyError::InvalidLei { .. })));
	}

	#[test]
	fn pilot_directory_seeds_all_four_groups_and_guards_ambiguous_parent_lei() {
		let mut resolver = CounterpartyResolver::rbc_pilot_directory();
		assert_eq!(resolver.group_count(), 4);
		assert!(resolver.group("FG_ONTARIO_PENSION").is_some());
		assert!(resolver.group("FG_THAMES_LDI").is_some());
		assert!(resolver.group("FG_RHEIN_SOVEREIGN").is_some());
		assert!(resolver.group("FG_NORTHSTAR_FI").is_some());
		assert_eq!(resolver.legal_entity_lei_count(), 7);

		// Two groups sharing one ultimate_parent_lei must fail closed as
		// ambiguous
		let shared_parent = "549300SHAREDPARENT01";
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_AMBIG_A"),
			canonical_name:      String::from("Ambiguous Holding Alpha"),
			ultimate_parent_lei: Some(String::from(shared_parent)),
			source:              String::from("GLEIF"),
		});
		resolver.add_group(FirmGroup {
			firm_group_id:       String::from("FG_AMBIG_B"),
			canonical_name:      String::from("Ambiguous Holding Beta"),
			ultimate_parent_lei: Some(String::from(shared_parent)),
			source:              String::from("GLEIF"),
		});
		let res = resolver.resolve_trade_counterparty(Some(shared_parent), None, None, "ambig");
		assert!(!res.matched);
		assert_eq!(res.method, ResolutionMethod::Unmapped);
		assert!(res.note.contains("Ambiguous ultimate_parent_lei"));
	}
}
