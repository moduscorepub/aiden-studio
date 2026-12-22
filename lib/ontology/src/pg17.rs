//! `PostgreSQL` 17 Class-A Append-Only Reconciliation Ledger & Guardrailed
//! Read-Only Query Builder aligned with `trade_recon.*` (`schema_pg17.sql`).
//!
//! Enforces institutional reconciliation invariants fail-closed:
//! 1. **Append-only Class-A evidence:** no in-place `UPDATE`/`DELETE` or
//!    duplicate primary IDs; corrections append superseding rows with linear
//!    `supersedes_id` lineage.
//! 2. **Single-count attribution (`single_count_attribution`):** total active
//!    attributed share across all desks per `(execution_event_id,
//!    method_version)` must never exceed `1.0`.
//! 3. **Proof-of-order & human review gates:** attribution requires
//!    `idea_recorded_at < earliest_exec_time`, and non-Tier-1 links cannot hold
//!    `evidence_label = LINKED` without `ACCEPTED` stage plus reviewer
//!    metadata.
//! 4. **Strictly `SELECT`-only parameterized `$1..$N` SQL:** rejects any
//!    DDL/DML keyword (`INSERT|UPDATE|DELETE|DROP|ALTER|TRUNCATE|GRANT|...`) or
//!    stacked semicolons.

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
use sha2::{Digest, Sha256};

/// Canonical `PostgreSQL` 17 reconciliation schema name.
pub const PG17_SCHEMA: &str = "trade_recon";
/// Hard upper bound on rows returned by a single read-only evidence query.
pub const MAX_PG17_LIMIT: usize = 1000;

const SHARE_EPSILON: f64 = 1e-9;

static FORBIDDEN_SQL_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(
		r"(?i)\b(INSERT|UPDATE|DELETE|DROP|ALTER|TRUNCATE|GRANT|REVOKE|CREATE|MERGE|COPY|CALL|EXECUTE)\b",
	)
	.expect("valid forbidden SQL regex")
});

/// Errors produced by Class-A ledger operations and read-only SQL guards.
#[derive(Debug, thiserror::Error)]
pub enum Pg17Error {
	/// Attempted in-place mutation or overwrite on an append-only Class-A table.
	#[error(
		"Class-A table '{table}' is append-only; {operation} on record {record_id} is forbidden \
		 (append a superseding row instead)"
	)]
	ImmutableMutationRejected {
		/// Target Class-A table name.
		table:     String,
		/// Record identifier.
		record_id: u64,
		/// Forbidden operation (`UPDATE`, `DELETE`, `OVERWRITE`).
		operation: &'static str,
	},
	/// Duplicate idempotency key on an append-only table.
	#[error("duplicate idempotency_key '{key}' on Class-A table '{table}'")]
	DuplicateIdempotencyKey {
		/// Table name.
		table: &'static str,
		/// Conflicting idempotency key.
		key:   String,
	},
	/// Supersession lineage was broken (missing target, self-reference, or
	/// fork).
	#[error(
		"invalid supersedes lineage on '{table}' (record {record_id} -> target {target_id}): \
		 {reason}"
	)]
	InvalidSupersedesLineage {
		/// Table name.
		table:     &'static str,
		/// Incoming record identifier.
		record_id: u64,
		/// Referenced superseded identifier.
		target_id: u64,
		/// Specific lineage violation.
		reason:    &'static str,
	},
	/// Single-count attribution invariant violated (`sum(share) > 1.0`).
	#[error(
		"single_count_attribution violated for execution_event_id={execution_event_id} \
		 (method='{method_version}'): existing={existing_share:.6} + requested={requested_share:.6} \
		 = {total_share:.6} > 1.0"
	)]
	DoubleCountAttribution {
		/// Execution event being over-attributed.
		execution_event_id: u64,
		/// Attribution method version.
		method_version:     String,
		/// Sum of already active shares on this execution event.
		existing_share:     f64,
		/// Newly requested desk share.
		requested_share:    f64,
		/// Resulting over-allocated sum.
		total_share:        f64,
	},
	/// Attribution share or domain constraint failed validation.
	#[error("invalid attribution record {attribution_id}: {reason}")]
	InvalidAttribution {
		/// Attribution record identifier.
		attribution_id: u64,
		/// Detailed rule violation.
		reason:         String,
	},
	/// `trade_chat_link` failed `chk_no_unreviewed_promotion` or
	/// `chk_review_fields_paired`.
	#[error("invalid trade_chat_link {link_id}: {reason}")]
	InvalidTradeChatLink {
		/// Link identifier.
		link_id: u64,
		/// Detailed rule violation.
		reason:  String,
	},
	/// Invalid `ISO-8601` `UTC` timestamp field.
	#[error("invalid UTC timestamp in field '{field}': '{value}'")]
	InvalidTimestamp {
		/// Field name.
		field: &'static str,
		/// Raw value.
		value: String,
	},
	/// Read-only `SQL` guard rejected a mutation keyword, non-`SELECT`
	/// statement, or stacked semicolon.
	#[error("read-only PG17 SQL guard rejected query: {reason}")]
	ReadOnlySqlRejected {
		/// Rejection reason.
		reason: String,
	},
	/// Filter combination or limit was invalid for the selected `trade_recon.*`
	/// table/view.
	#[error("invalid PG17 evidence query filter: {reason}")]
	InvalidQueryFilter {
		/// Detailed validation message.
		reason: String,
	},
	/// Persisted `JSONL` line failed `SHA-256` integrity check or
	/// deserialization.
	#[error("corrupted Class-A JSONL line {line}: {reason}")]
	CorruptedJsonl {
		/// 1-based line number.
		line:   usize,
		/// Integrity or parse failure detail.
		reason: String,
	},
	/// File I/O failure.
	#[error("PG17 ledger I/O error at {path}: {source}")]
	Io {
		/// File path.
		path:   PathBuf,
		/// Underlying I/O error.
		source: std::io::Error,
	},
}

/// Execution timestamp category matching
/// `trade_recon.execution_event.time_kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TimeKind {
	/// Chat message server clock timestamp.
	ChatMessageTs,
	/// Human-stated execution time inside chat text.
	ChatStatedTs,
	/// OMS or venue trade execution timestamp.
	TradeExecution,
	/// Booking entry creation timestamp.
	BookingEntry,
	/// OMS last-update column timestamp.
	LastUpdate,
	/// Regulatory trade-repository submission timestamp.
	ReportSubmitted,
	/// Trade-repository acknowledgement timestamp.
	RepoAck,
	/// Voice confirmation timestamp.
	VoiceConfirm,
}

/// Provenance method matching `trade_recon.execution_event.derivation_method`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DerivationMethod {
	/// Machine clock captured directly at event time (rank 1).
	Captured,
	/// Human-typed timestamp (rank 3).
	Typed,
	/// Inferred from an OMS last-updated column (rank 5 — deprioritized).
	DerivedFromUpdate,
	/// Extracted from text by parser/model (rank 2).
	ModelExtracted,
	/// Provenance unavailable (rank 4).
	Unknown,
}

impl DerivationMethod {
	/// Credibility quality rank matching `v_trade_execution_times_ranked`
	/// (1 = highest credibility, 5 = lowest).
	#[must_use]
	pub const fn quality_rank(self) -> u8 {
		match self {
			Self::Captured => 1,
			Self::ModelExtracted => 2,
			Self::Typed => 3,
			Self::Unknown => 4,
			Self::DerivedFromUpdate => 5,
		}
	}
}

/// Class-A execution timestamp record matching `trade_recon.execution_event`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExecutionEvent {
	/// Monotonic Class-A execution event identifier.
	pub exec_event_id:     u64,
	/// UTI or OMS trade identifier (`None` for provisional chat agreements).
	pub trade_id:          Option<String>,
	/// Linked RFQ inquiry identifier, if present.
	pub inquiry_id:        Option<String>,
	/// Cross-hop pipeline correlation identifier.
	pub correlation_id:    Option<String>,
	/// Originating desk identifier.
	pub desk_id:           Option<String>,
	/// Source system (`CHAT_PARSER`, `OMS_RATES`, `OMS_CREDIT`, `TRADE_REPO`,
	/// ...).
	pub source_system:     String,
	/// Timestamp semantic category.
	pub time_kind:         TimeKind,
	/// Timestamp provenance derivation method.
	pub derivation_method: DerivationMethod,
	/// Normalized `UTC` event timestamp (`ISO-8601`).
	pub event_time_utc:    String,
	/// Source timezone before `UTC` normalization.
	pub original_tz:       String,
	/// Source clock label.
	pub source_clock:      String,
	/// Optional parser confidence score in `[0.0, 1.0]`.
	pub confidence:        Option<f64>,
	/// Optional supporting chat message identifier.
	pub evidence_msg_id:   Option<String>,
	/// Optional supporting verbatim quote excerpt.
	pub evidence_quote:    Option<String>,
	/// Optional prior `exec_event_id` superseded by this correction row.
	pub supersedes_id:     Option<u64>,
	/// Transaction recording time in `UTC` (`ISO-8601`).
	pub recorded_at_utc:   String,
	/// Idempotency key enforcing deduplicated append-only ingestion.
	pub idempotency_key:   String,
}

/// Two-tier link classification matching `trade_recon.trade_chat_link.tier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LinkTier {
	/// Exact carried link identifier (no manual review gate required).
	Tier1Id,
	/// Scored participant/window candidate (requires human `ACCEPTED` review
	/// before `LINKED`).
	Tier2Scored,
	/// Manual compliance/desk linkage (requires reviewer metadata before
	/// `LINKED`).
	Manual,
}

/// Evidence verdict label matching
/// `trade_recon.trade_chat_link.evidence_label`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceLabel {
	/// Authoritatively linked (Tier-1 ID or human-accepted review).
	Linked,
	/// High-confidence scored match pending review.
	Matched,
	/// Multiple colliding candidate rooms.
	Ambiguous,
	/// Rejected false-positive candidate.
	Rejected,
	/// Unclassified.
	Unknown,
}

/// Review workflow stage matching
/// `trade_recon.trade_chat_link.verification_stage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationStage {
	/// Automatically observed candidate.
	Observed,
	/// Preliminary automated checks passed.
	Checked,
	/// Human reviewer formally accepted the link.
	Accepted,
	/// Human reviewer rejected the link.
	Rejected,
	/// Superseded by a newer revision.
	Superseded,
}

/// Versioned two-tier trade-to-chat link matching
/// `trade_recon.trade_chat_link`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TradeChatLink {
	/// Monotonic link identifier.
	pub link_id:            u64,
	/// Booking or trade-repository trade identifier.
	pub trade_id:           String,
	/// Trade record origin (`TRADE_REPO`, `OMS_RATES`, `OMS_CREDIT`, ...).
	pub trade_source:       String,
	/// Optional inquiry identifier.
	pub inquiry_id:         Option<String>,
	/// Linked chat room identifier.
	pub room_id:            String,
	/// Two-tier linkage classification.
	pub tier:               LinkTier,
	/// Evidence label (`LINKED` guarded by `chk_no_unreviewed_promotion`).
	pub evidence_label:     EvidenceLabel,
	/// Linkage algorithm name.
	pub method:             String,
	/// Rule pack version tag.
	pub rule_pack_version:  String,
	/// Candidate collision count.
	pub collision_count:    u32,
	/// Optional relative score.
	pub relative_score:     Option<f64>,
	/// Human verification stage.
	pub verification_stage: VerificationStage,
	/// Approving reviewer identity (paired with `decided_at_utc`).
	pub reviewer_id:        Option<String>,
	/// Review decision `UTC` timestamp (paired with `reviewer_id`).
	pub decided_at_utc:     Option<String>,
	/// Optional prior `link_id` superseded by this revision.
	pub supersedes_link_id: Option<u64>,
	/// Transaction recording time in `UTC` (`ISO-8601`).
	pub recorded_at_utc:    String,
	/// Unique idempotency key.
	pub idempotency_key:    String,
}

/// Revenue recognition basis matching `trade_recon.attribution.revenue_basis`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RevenueBasis {
	/// Gross sales credit basis.
	GrossSalesCredit,
	/// Net desk revenue basis.
	NetRevenue,
}

/// Single-count value ledger attribution record matching
/// `trade_recon.attribution`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttributionRecord {
	/// Monotonic attribution record identifier.
	pub attribution_id:         u64,
	/// Associated [`ExecutionEvent::exec_event_id`] subject to the `<= 1.0`
	/// `single_count_attribution` sum invariant across desks.
	pub execution_event_id:     u64,
	/// Associated trade identifier.
	pub trade_id:               String,
	/// Attribution methodology version (e.g. `"v1.0"`).
	pub method_version:         String,
	/// Supporting [`TradeChatLink::link_id`].
	pub link_id:                u64,
	/// Supporting evidence label (must be `Linked` or `Matched`).
	pub evidence_label:         EvidenceLabel,
	/// Credited desk identifier.
	pub desk_id:                String,
	/// Fractional attribution share in `(0.0, 1.0]` (sum across active desks
	/// per `execution_event_id` MUST NOT exceed `1.0`).
	pub attributed_share:       f64,
	/// Revenue recognition basis.
	pub revenue_basis:          RevenueBasis,
	/// Booked revenue attributed in USD.
	pub booked_revenue_usd:     f64,
	/// Quote/idea timestamp in `UTC` (MUST precede `earliest_exec_time_utc`).
	pub idea_recorded_at_utc:   String,
	/// Earliest credible execution timestamp in `UTC`.
	pub earliest_exec_time_utc: String,
	/// Optional prior `attribution_id` superseded by this revision.
	pub supersedes_id:          Option<u64>,
	/// Transaction recording time in `UTC`.
	pub recorded_at_utc:        String,
}

/// Tagged append-only Class-A evidence entry serialized in `JSONL` ledgers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "table", content = "record", rename_all = "snake_case")]
pub enum LedgerEntry {
	/// `trade_recon.execution_event` entry.
	ExecutionEvent(ExecutionEvent),
	/// `trade_recon.trade_chat_link` entry.
	TradeChatLink(TradeChatLink),
	/// `trade_recon.attribution` entry.
	Attribution(AttributionRecord),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SealedLedgerLine {
	entry_sha256: String,
	entry:        LedgerEntry,
}

/// Append-only Class-A in-memory + `JSONL` reconciliation ledger enforcing
/// `supersedes_id` linear lineage, immutability, and
/// `single_count_attribution`.
#[derive(Clone, Debug, Default)]
pub struct ClassAEvidenceLedger {
	entries:                Vec<LedgerEntry>,
	exec_events:            BTreeMap<u64, ExecutionEvent>,
	exec_idempotency:       BTreeSet<String>,
	exec_superseded:        BTreeSet<u64>,
	links:                  BTreeMap<u64, TradeChatLink>,
	link_idempotency:       BTreeSet<String>,
	link_superseded:        BTreeSet<u64>,
	attributions:           BTreeMap<u64, AttributionRecord>,
	attribution_superseded: BTreeSet<u64>,
}

impl ClassAEvidenceLedger {
	/// Creates a new empty Class-A append-only evidence ledger.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Total append-only rows across all three Class-A tables.
	#[must_use]
	pub const fn total_entries(&self) -> usize {
		self.entries.len()
	}

	/// Explicit fail-closed `UPDATE` rejection mirroring
	/// `reject_evidence_mutation()`.
	pub fn reject_update(&self, table: &str, record_id: u64) -> Result<(), Pg17Error> {
		Err(Pg17Error::ImmutableMutationRejected {
			table: table.to_owned(),
			record_id,
			operation: "UPDATE",
		})
	}

	/// Explicit fail-closed `DELETE` rejection mirroring
	/// `reject_evidence_mutation()`.
	pub fn reject_delete(&self, table: &str, record_id: u64) -> Result<(), Pg17Error> {
		Err(Pg17Error::ImmutableMutationRejected {
			table: table.to_owned(),
			record_id,
			operation: "DELETE",
		})
	}

	/// Appends a Class-A [`ExecutionEvent`] enforcing immutability, unique
	/// idempotency keys, valid `UTC` timestamps, and linear `supersedes_id`
	/// chains.
	pub fn append_execution_event(&mut self, event: ExecutionEvent) -> Result<(), Pg17Error> {
		parse_utc("event_time_utc", &event.event_time_utc)?;
		parse_utc("recorded_at_utc", &event.recorded_at_utc)?;

		if self.exec_events.contains_key(&event.exec_event_id) {
			return Err(Pg17Error::ImmutableMutationRejected {
				table:     String::from("execution_event"),
				record_id: event.exec_event_id,
				operation: "OVERWRITE",
			});
		}
		if self.exec_idempotency.contains(&event.idempotency_key) {
			return Err(Pg17Error::DuplicateIdempotencyKey {
				table: "execution_event",
				key:   event.idempotency_key,
			});
		}
		if let Some(prev_id) = event.supersedes_id {
			if prev_id == event.exec_event_id {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "execution_event",
					record_id: event.exec_event_id,
					target_id: prev_id,
					reason:    "self-supersession is forbidden",
				});
			}
			if !self.exec_events.contains_key(&prev_id) {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "execution_event",
					record_id: event.exec_event_id,
					target_id: prev_id,
					reason:    "superseded execution_event_id does not exist",
				});
			}
			if self.exec_superseded.contains(&prev_id) {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "execution_event",
					record_id: event.exec_event_id,
					target_id: prev_id,
					reason:    "target execution_event_id was already superseded (fork forbidden)",
				});
			}
			self.exec_superseded.insert(prev_id);
		}

		self.exec_idempotency.insert(event.idempotency_key.clone());
		self.exec_events.insert(event.exec_event_id, event.clone());
		self.entries.push(LedgerEntry::ExecutionEvent(event));
		Ok(())
	}

	/// Appends a Class-A [`TradeChatLink`] enforcing
	/// `chk_no_unreviewed_promotion`, `chk_review_fields_paired`, immutability,
	/// and linear supersession.
	pub fn append_trade_chat_link(&mut self, link: TradeChatLink) -> Result<(), Pg17Error> {
		parse_utc("recorded_at_utc", &link.recorded_at_utc)?;
		if let Some(ref decided) = link.decided_at_utc {
			parse_utc("decided_at_utc", decided)?;
		}

		let has_reviewer = link
			.reviewer_id
			.as_deref()
			.is_some_and(|r| !r.trim().is_empty());
		let has_decided = link.decided_at_utc.is_some();
		if has_reviewer != has_decided {
			return Err(Pg17Error::InvalidTradeChatLink {
				link_id: link.link_id,
				reason:  String::from(
					"chk_review_fields_paired violated: reviewer_id and decided_at_utc must both be \
					 set or both be None",
				),
			});
		}
		if link.evidence_label == EvidenceLabel::Linked
			&& link.tier != LinkTier::Tier1Id
			&& !(link.verification_stage == VerificationStage::Accepted && has_reviewer && has_decided)
		{
			return Err(Pg17Error::InvalidTradeChatLink {
				link_id: link.link_id,
				reason:  String::from(
					"chk_no_unreviewed_promotion violated: non-TIER_1_ID LINKED rows require ACCEPTED \
					 stage with reviewer_id and decided_at_utc",
				),
			});
		}

		if self.links.contains_key(&link.link_id) {
			return Err(Pg17Error::ImmutableMutationRejected {
				table:     String::from("trade_chat_link"),
				record_id: link.link_id,
				operation: "OVERWRITE",
			});
		}
		if self.link_idempotency.contains(&link.idempotency_key) {
			return Err(Pg17Error::DuplicateIdempotencyKey {
				table: "trade_chat_link",
				key:   link.idempotency_key,
			});
		}
		if let Some(prev_id) = link.supersedes_link_id {
			if prev_id == link.link_id {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "trade_chat_link",
					record_id: link.link_id,
					target_id: prev_id,
					reason:    "self-supersession is forbidden",
				});
			}
			if !self.links.contains_key(&prev_id) {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "trade_chat_link",
					record_id: link.link_id,
					target_id: prev_id,
					reason:    "superseded link_id does not exist",
				});
			}
			if self.link_superseded.contains(&prev_id) {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "trade_chat_link",
					record_id: link.link_id,
					target_id: prev_id,
					reason:    "target link_id was already superseded (fork forbidden)",
				});
			}
			self.link_superseded.insert(prev_id);
		}

		self.link_idempotency.insert(link.idempotency_key.clone());
		self.links.insert(link.link_id, link.clone());
		self.entries.push(LedgerEntry::TradeChatLink(link));
		Ok(())
	}

	/// Appends a Class-A [`AttributionRecord`] enforcing:
	/// - `single_count_attribution`: active shares across desks per
	///   `(execution_event_id, method_version)` MUST NOT exceed `1.0`.
	/// - `chk_idea_before_execution`: `idea_recorded_at_utc <
	///   earliest_exec_time_utc`.
	/// - Append-only immutability and linear `supersedes_id` lineage.
	pub fn append_attribution(&mut self, record: AttributionRecord) -> Result<(), Pg17Error> {
		let idea_ts = parse_utc("idea_recorded_at_utc", &record.idea_recorded_at_utc)?;
		let exec_ts = parse_utc("earliest_exec_time_utc", &record.earliest_exec_time_utc)?;
		parse_utc("recorded_at_utc", &record.recorded_at_utc)?;

		if idea_ts >= exec_ts {
			return Err(Pg17Error::InvalidAttribution {
				attribution_id: record.attribution_id,
				reason:         String::from(
					"chk_idea_before_execution violated: idea_recorded_at_utc must strictly precede \
					 earliest_exec_time_utc",
				),
			});
		}
		if !matches!(record.evidence_label, EvidenceLabel::Linked | EvidenceLabel::Matched) {
			return Err(Pg17Error::InvalidAttribution {
				attribution_id: record.attribution_id,
				reason:         String::from("attribution evidence_label must be LINKED or MATCHED"),
			});
		}
		if !record.attributed_share.is_finite()
			|| record.attributed_share <= 0.0
			|| record.attributed_share > 1.0
		{
			return Err(Pg17Error::InvalidAttribution {
				attribution_id: record.attribution_id,
				reason:         format!(
					"attributed_share {} must be finite and in (0.0, 1.0]",
					record.attributed_share
				),
			});
		}
		if self.attributions.contains_key(&record.attribution_id) {
			return Err(Pg17Error::ImmutableMutationRejected {
				table:     String::from("attribution"),
				record_id: record.attribution_id,
				operation: "OVERWRITE",
			});
		}

		if let Some(prev_id) = record.supersedes_id {
			if prev_id == record.attribution_id {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "attribution",
					record_id: record.attribution_id,
					target_id: prev_id,
					reason:    "self-supersession is forbidden",
				});
			}
			let Some(prev) = self.attributions.get(&prev_id) else {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "attribution",
					record_id: record.attribution_id,
					target_id: prev_id,
					reason:    "superseded attribution_id does not exist",
				});
			};
			if self.attribution_superseded.contains(&prev_id) {
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "attribution",
					record_id: record.attribution_id,
					target_id: prev_id,
					reason:    "target attribution_id was already superseded (fork forbidden)",
				});
			}
			if prev.execution_event_id != record.execution_event_id
				|| prev.method_version != record.method_version
			{
				return Err(Pg17Error::InvalidSupersedesLineage {
					table:     "attribution",
					record_id: record.attribution_id,
					target_id: prev_id,
					reason:    "superseding attribution must match execution_event_id and \
					            method_version",
				});
			}
		}

		// Fail-closed single_count_attribution check across all active desks.
		let existing_share: f64 = self
			.attributions
			.values()
			.filter(|a| {
				a.execution_event_id == record.execution_event_id
					&& a.method_version == record.method_version
					&& !self.attribution_superseded.contains(&a.attribution_id)
					&& record.supersedes_id != Some(a.attribution_id)
			})
			.map(|a| a.attributed_share)
			.sum();
		let total_share = existing_share + record.attributed_share;
		if total_share > 1.0 + SHARE_EPSILON {
			return Err(Pg17Error::DoubleCountAttribution {
				execution_event_id: record.execution_event_id,
				method_version: record.method_version,
				existing_share,
				requested_share: record.attributed_share,
				total_share,
			});
		}

		if let Some(prev_id) = record.supersedes_id {
			self.attribution_superseded.insert(prev_id);
		}
		self
			.attributions
			.insert(record.attribution_id, record.clone());
		self.entries.push(LedgerEntry::Attribution(record));
		Ok(())
	}

	/// Returns all active (non-superseded) [`ExecutionEvent`] rows
	/// (`v_current_execution_event`).
	#[must_use]
	pub fn active_execution_events(&self) -> Vec<&ExecutionEvent> {
		self
			.exec_events
			.values()
			.filter(|e| !self.exec_superseded.contains(&e.exec_event_id))
			.collect()
	}

	/// Returns all active (non-superseded) [`TradeChatLink`] rows
	/// (`v_current_trade_chat_link`).
	#[must_use]
	pub fn active_trade_chat_links(&self) -> Vec<&TradeChatLink> {
		self
			.links
			.values()
			.filter(|l| !self.link_superseded.contains(&l.link_id))
			.collect()
	}

	/// Returns all active (non-superseded) [`AttributionRecord`] rows.
	#[must_use]
	pub fn active_attributions(&self) -> Vec<&AttributionRecord> {
		self
			.attributions
			.values()
			.filter(|a| !self.attribution_superseded.contains(&a.attribution_id))
			.collect()
	}

	/// Computes the current active attributed share sum for
	/// `(execution_event_id, method_version)`.
	#[must_use]
	pub fn active_attribution_share(&self, execution_event_id: u64, method_version: &str) -> f64 {
		self
			.active_attributions()
			.into_iter()
			.filter(|a| {
				a.execution_event_id == execution_event_id && a.method_version == method_version
			})
			.map(|a| a.attributed_share)
			.sum()
	}

	/// Writes the complete append-only ledger to a `SHA-256`-sealed `JSONL`
	/// file.
	pub fn write_jsonl(&self, path: &Path) -> Result<usize, Pg17Error> {
		let mut out = String::new();
		for entry in &self.entries {
			let digest = entry_sha256(entry)?;
			let line = SealedLedgerLine { entry_sha256: digest, entry: entry.clone() };
			let serialized = serde_json::to_string(&line)
				.map_err(|err| Pg17Error::CorruptedJsonl { line: 0, reason: err.to_string() })?;
			out.push_str(&serialized);
			out.push('\n');
		}
		fs::write(path, out).map_err(|source| Pg17Error::Io { path: path.to_path_buf(), source })?;
		Ok(self.entries.len())
	}

	/// Replays a `SHA-256`-sealed `JSONL` ledger from disk, re-verifying every
	/// line digest and every Class-A append-only invariant fail-closed.
	pub fn read_jsonl(path: &Path) -> Result<Self, Pg17Error> {
		let raw = fs::read_to_string(path)
			.map_err(|source| Pg17Error::Io { path: path.to_path_buf(), source })?;
		let mut ledger = Self::new();
		for (idx, line) in raw.lines().enumerate() {
			let trimmed = line.trim();
			if trimmed.is_empty() {
				continue;
			}
			let lineno = idx + 1;
			let sealed: SealedLedgerLine = serde_json::from_str(trimmed)
				.map_err(|err| Pg17Error::CorruptedJsonl { line: lineno, reason: err.to_string() })?;
			let actual = entry_sha256(&sealed.entry)?;
			if actual != sealed.entry_sha256 {
				return Err(Pg17Error::CorruptedJsonl {
					line:   lineno,
					reason: format!(
						"entry_sha256 mismatch (expected {}, actual {actual})",
						sealed.entry_sha256
					),
				});
			}
			match sealed.entry {
				LedgerEntry::ExecutionEvent(e) => ledger.append_execution_event(e)?,
				LedgerEntry::TradeChatLink(l) => ledger.append_trade_chat_link(l)?,
				LedgerEntry::Attribution(a) => ledger.append_attribution(a)?,
			}
		}
		Ok(ledger)
	}
}

/// Strictly allowlisted `trade_recon.*` tables and views queryable via
/// [`build_pg17_readonly_evidence_query`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pg17EvidenceTable {
	/// `trade_recon.execution_event`
	ExecutionEvent,
	/// `trade_recon.v_current_execution_event`
	CurrentExecutionEvent,
	/// `trade_recon.trade_chat_link`
	TradeChatLink,
	/// `trade_recon.v_current_trade_chat_link`
	CurrentTradeChatLink,
	/// `trade_recon.attribution`
	Attribution,
	/// `trade_recon.v_supervision_delay_summary`
	SupervisionDelaySummary,
}

impl Pg17EvidenceTable {
	/// Schema-qualified table or view name under `trade_recon.*`.
	#[must_use]
	pub const fn qualified_name(self) -> &'static str {
		match self {
			Self::ExecutionEvent => "trade_recon.execution_event",
			Self::CurrentExecutionEvent => "trade_recon.v_current_execution_event",
			Self::TradeChatLink => "trade_recon.trade_chat_link",
			Self::CurrentTradeChatLink => "trade_recon.v_current_trade_chat_link",
			Self::Attribution => "trade_recon.attribution",
			Self::SupervisionDelaySummary => "trade_recon.v_supervision_delay_summary",
		}
	}

	const fn select_columns(self) -> &'static str {
		match self {
			Self::ExecutionEvent | Self::CurrentExecutionEvent => {
				"exec_event_id, trade_id, inquiry_id, desk_id, source_system, time_kind, \
				 derivation_method, event_time, original_tz, supersedes_id, recorded_at"
			},
			Self::TradeChatLink | Self::CurrentTradeChatLink => {
				"link_id, trade_id, trade_source, inquiry_id, room_id, tier, evidence_label, method, \
				 rule_pack_version, verification_stage, reviewer_id, decided_at, supersedes_link_id, \
				 recorded_at"
			},
			Self::Attribution => {
				"attribution_id, trade_id, method_version, link_id, evidence_label, desk_id, \
				 revenue_basis, booked_revenue_usd, idea_recorded_at, earliest_exec_time, \
				 supersedes_id, recorded_at"
			},
			Self::SupervisionDelaySummary => {
				"trade_id, room_id, evidence_label, verification_stage, chat_agreed_utc, sys_exec_utc, \
				 booked_utc, reported_utc, chat_to_book_seconds, chat_to_report_seconds"
			},
		}
	}

	const fn order_by(self) -> &'static str {
		match self {
			Self::ExecutionEvent | Self::CurrentExecutionEvent => {
				"event_time DESC, exec_event_id DESC"
			},
			Self::TradeChatLink | Self::CurrentTradeChatLink => "recorded_at DESC, link_id DESC",
			Self::Attribution => "recorded_at DESC, attribution_id DESC",
			Self::SupervisionDelaySummary => "trade_id ASC",
		}
	}

	const fn has_desk_id(self) -> bool {
		matches!(self, Self::ExecutionEvent | Self::CurrentExecutionEvent | Self::Attribution)
	}

	const fn has_room_id(self) -> bool {
		matches!(
			self,
			Self::TradeChatLink | Self::CurrentTradeChatLink | Self::SupervisionDelaySummary
		)
	}

	const fn has_method_version(self) -> bool {
		matches!(self, Self::Attribution)
	}

	const fn has_recorded_at(self) -> bool {
		!matches!(self, Self::SupervisionDelaySummary)
	}
}

/// Filter specification for [`build_pg17_readonly_evidence_query`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pg17EvidenceQueryFilter {
	/// Target `trade_recon.*` table or view.
	pub table:          Pg17EvidenceTable,
	/// Optional exact `trade_id` filter (`$k`).
	pub trade_id:       Option<String>,
	/// Optional exact `desk_id` filter (`$k`).
	pub desk_id:        Option<String>,
	/// Optional exact `room_id` filter (`$k`).
	pub room_id:        Option<String>,
	/// Optional exact `method_version` filter (valid on `attribution`).
	pub method_version: Option<String>,
	/// Optional bitemporal `recorded_at <= $k` `UTC` cutoff (`ISO-8601`).
	pub as_of_utc:      Option<String>,
	/// Hard-bounded row limit (`1..=1000`).
	pub limit:          usize,
}

impl Pg17EvidenceQueryFilter {
	/// Creates a read-only filter for `table` with a default `LIMIT 100`.
	#[must_use]
	pub const fn for_table(table: Pg17EvidenceTable) -> Self {
		Self {
			table,
			trade_id: None,
			desk_id: None,
			room_id: None,
			method_version: None,
			as_of_utc: None,
			limit: 100,
		}
	}
}

/// Typed positional `$1..$N` query parameter bound separately from `SQL` text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Pg17Param {
	/// `TEXT` parameter.
	Text(String),
	/// `BIGINT` / `INTEGER` parameter.
	Int(i64),
	/// `TIMESTAMPTZ` (`UTC` `ISO-8601`) parameter.
	TimestampUtc(String),
}

/// Parameterized strictly `SELECT`-only `PostgreSQL` 17 query paired with
/// `$1..$N` parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pg17Query {
	/// Strictly `SELECT`-only `SQL` string referencing `trade_recon.*`.
	pub sql:    String,
	/// Positional bind values corresponding 1-to-1 with `$1..$N`.
	pub params: Vec<Pg17Param>,
}

/// Fail-closed read-only `SQL` guard rejecting any non-`SELECT` statement,
/// stacked semicolon, or DDL/DML keyword
/// (`INSERT|UPDATE|DELETE|DROP|ALTER|TRUNCATE|GRANT|...`).
pub fn assert_read_only_sql(sql: &str) -> Result<(), Pg17Error> {
	let trimmed = sql.trim();
	if trimmed.is_empty() {
		return Err(Pg17Error::ReadOnlySqlRejected { reason: String::from("empty SQL query") });
	}
	if trimmed.contains(';') {
		return Err(Pg17Error::ReadOnlySqlRejected {
			reason: String::from("stacked SQL semicolons are forbidden"),
		});
	}
	if trimmed.contains("--") || trimmed.contains("/*") {
		return Err(Pg17Error::ReadOnlySqlRejected {
			reason: String::from("SQL comment tokens are forbidden in guardrailed queries"),
		});
	}
	let upper = trimmed.to_ascii_uppercase();
	if !(upper.starts_with("SELECT ") || upper.starts_with("SELECT\n") || upper.starts_with("WITH "))
	{
		return Err(Pg17Error::ReadOnlySqlRejected {
			reason: String::from("query must start with SELECT (or read-only WITH ... SELECT)"),
		});
	}
	if !upper.contains("SELECT") {
		return Err(Pg17Error::ReadOnlySqlRejected {
			reason: String::from("query must contain a SELECT projection"),
		});
	}
	if let Some(mat) = FORBIDDEN_SQL_RE.find(trimmed) {
		return Err(Pg17Error::ReadOnlySqlRejected {
			reason: format!("forbidden DDL/DML keyword '{}'", mat.as_str().to_ascii_uppercase()),
		});
	}
	Ok(())
}

/// Generates a strictly `SELECT`-only parameterized `$1..$N` `PostgreSQL` 17
/// query against `trade_recon.*`.
pub fn build_pg17_readonly_evidence_query(
	filter: &Pg17EvidenceQueryFilter,
) -> Result<Pg17Query, Pg17Error> {
	if !(1..=MAX_PG17_LIMIT).contains(&filter.limit) {
		return Err(Pg17Error::InvalidQueryFilter {
			reason: format!("limit {} must be between 1 and {MAX_PG17_LIMIT}", filter.limit),
		});
	}

	let mut predicates: Vec<String> = Vec::new();
	let mut params: Vec<Pg17Param> = Vec::new();

	if let Some(ref trade_id) = filter.trade_id {
		let trimmed = trade_id.trim();
		if trimmed.is_empty() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: String::from("trade_id filter cannot be blank"),
			});
		}
		params.push(Pg17Param::Text(trimmed.to_owned()));
		predicates.push(format!("trade_id = ${}", params.len()));
	}

	if let Some(ref desk_id) = filter.desk_id {
		if !filter.table.has_desk_id() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: format!("desk_id filter is not supported on {}", filter.table.qualified_name()),
			});
		}
		let trimmed = desk_id.trim();
		if trimmed.is_empty() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: String::from("desk_id filter cannot be blank"),
			});
		}
		params.push(Pg17Param::Text(trimmed.to_owned()));
		predicates.push(format!("desk_id = ${}", params.len()));
	}

	if let Some(ref room_id) = filter.room_id {
		if !filter.table.has_room_id() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: format!("room_id filter is not supported on {}", filter.table.qualified_name()),
			});
		}
		let trimmed = room_id.trim();
		if trimmed.is_empty() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: String::from("room_id filter cannot be blank"),
			});
		}
		params.push(Pg17Param::Text(trimmed.to_owned()));
		predicates.push(format!("room_id = ${}", params.len()));
	}

	if let Some(ref method_version) = filter.method_version {
		if !filter.table.has_method_version() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: format!(
					"method_version filter is not supported on {}",
					filter.table.qualified_name()
				),
			});
		}
		let trimmed = method_version.trim();
		if trimmed.is_empty() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: String::from("method_version filter cannot be blank"),
			});
		}
		params.push(Pg17Param::Text(trimmed.to_owned()));
		predicates.push(format!("method_version = ${}", params.len()));
	}

	if let Some(ref as_of_utc) = filter.as_of_utc {
		if !filter.table.has_recorded_at() {
			return Err(Pg17Error::InvalidQueryFilter {
				reason: format!(
					"as_of_utc bitemporal filter is not supported on {}",
					filter.table.qualified_name()
				),
			});
		}
		let parsed = parse_utc("as_of_utc", as_of_utc)?;
		params.push(Pg17Param::TimestampUtc(parsed.to_string()));
		predicates.push(format!("recorded_at <= ${}", params.len()));
	}

	params.push(Pg17Param::Int(filter.limit as i64));
	let limit_placeholder = params.len();

	let where_clause = if predicates.is_empty() {
		String::new()
	} else {
		format!(" WHERE {}", predicates.join(" AND "))
	};

	let sql = format!(
		"SELECT {} FROM {}{} ORDER BY {} LIMIT ${limit_placeholder}",
		filter.table.select_columns(),
		filter.table.qualified_name(),
		where_clause,
		filter.table.order_by(),
	);

	assert_read_only_sql(&sql)?;
	Ok(Pg17Query { sql, params })
}

fn parse_utc(field: &'static str, raw: &str) -> Result<Timestamp, Pg17Error> {
	raw.trim()
		.parse::<Timestamp>()
		.map_err(|_| Pg17Error::InvalidTimestamp { field, value: raw.to_owned() })
}

fn entry_sha256(entry: &LedgerEntry) -> Result<String, Pg17Error> {
	let bytes = serde_json::to_vec(entry)
		.map_err(|err| Pg17Error::CorruptedJsonl { line: 0, reason: err.to_string() })?;
	let digest = Sha256::digest(&bytes);
	let mut hex = String::with_capacity(64);
	for b in digest {
		let _ = write!(hex, "{b:02x}");
	}
	Ok(hex)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample_exec(id: u64, supersedes_id: Option<u64>) -> ExecutionEvent {
		ExecutionEvent {
			exec_event_id: id,
			trade_id: Some(String::from("UTI-20261207-001")),
			inquiry_id: Some(String::from("INQ-9001")),
			correlation_id: Some(String::from("CORR-9001")),
			desk_id: Some(String::from("UK_GILT_RATES")),
			source_system: String::from("OMS_RATES"),
			time_kind: TimeKind::TradeExecution,
			derivation_method: DerivationMethod::Captured,
			event_time_utc: String::from("2026-12-07T09:15:00Z"),
			original_tz: String::from("Europe/London"),
			source_clock: String::from("OMS_SERVER_CLOCK"),
			confidence: Some(1.0),
			evidence_msg_id: Some(String::from("MSG-101")),
			evidence_quote: Some(String::from("done 25mm 10y gilts")),
			supersedes_id,
			recorded_at_utc: String::from("2026-12-07T09:15:02Z"),
			idempotency_key: format!("OMS_RATES:UTI-20261207-001:{id}"),
		}
	}

	fn sample_link(id: u64, tier: LinkTier, label: EvidenceLabel, accepted: bool) -> TradeChatLink {
		TradeChatLink {
			link_id: id,
			trade_id: String::from("UTI-20261207-001"),
			trade_source: String::from("OMS_RATES"),
			inquiry_id: Some(String::from("INQ-9001")),
			room_id: String::from("RM-THAMES-GILT-01"),
			tier,
			evidence_label: label,
			method: String::from("participant_score_v1"),
			rule_pack_version: String::from("rp-2026.12"),
			collision_count: 0,
			relative_score: Some(0.96),
			verification_stage: if accepted {
				VerificationStage::Accepted
			} else {
				VerificationStage::Observed
			},
			reviewer_id: accepted.then(|| String::from("m.compliance@rbc.com")),
			decided_at_utc: accepted.then(|| String::from("2026-12-07T09:20:00Z")),
			supersedes_link_id: None,
			recorded_at_utc: String::from("2026-12-07T09:20:01Z"),
			idempotency_key: format!("LINK:UTI-20261207-001:{id}"),
		}
	}

	fn sample_attr(
		id: u64,
		exec_id: u64,
		desk: &str,
		share: f64,
		supersedes_id: Option<u64>,
	) -> AttributionRecord {
		AttributionRecord {
			attribution_id: id,
			execution_event_id: exec_id,
			trade_id: String::from("UTI-20261207-001"),
			method_version: String::from("v1.0"),
			link_id: 10,
			evidence_label: EvidenceLabel::Linked,
			desk_id: desk.to_owned(),
			attributed_share: share,
			revenue_basis: RevenueBasis::GrossSalesCredit,
			booked_revenue_usd: 100_000.0 * share,
			idea_recorded_at_utc: String::from("2026-12-07T09:10:00Z"),
			earliest_exec_time_utc: String::from("2026-12-07T09:15:00Z"),
			supersedes_id,
			recorded_at_utc: String::from("2026-12-07T09:25:00Z"),
		}
	}

	#[test]
	fn single_count_attribution_rejects_double_counting_across_desks() {
		let mut ledger = ClassAEvidenceLedger::new();
		ledger
			.append_execution_event(sample_exec(100, None))
			.unwrap();
		ledger
			.append_trade_chat_link(sample_link(
				10,
				LinkTier::Tier2Scored,
				EvidenceLabel::Linked,
				true,
			))
			.unwrap();

		// Desk A claims 0.60 -> ok
		ledger
			.append_attribution(sample_attr(1, 100, "UK_GILT_SALES", 0.60, None))
			.unwrap();
		// Desk B claims 0.40 -> ok (total = 1.00)
		ledger
			.append_attribution(sample_attr(2, 100, "UK_GILT_TRADING", 0.40, None))
			.unwrap();

		// Desk C tries to claim 0.05 -> FAIL CLOSED (total = 1.05 > 1.0)
		let err = ledger.append_attribution(sample_attr(3, 100, "EU_RATES_SALES", 0.05, None));
		assert!(matches!(
			err,
			Err(Pg17Error::DoubleCountAttribution { execution_event_id: 100, .. })
		));

		// Desk A supersedes row 1 downwards to 0.50 -> active total becomes 0.90
		ledger
			.append_attribution(sample_attr(4, 100, "UK_GILT_SALES", 0.50, Some(1)))
			.unwrap();
		assert!((ledger.active_attribution_share(100, "v1.0") - 0.90).abs() < 1e-9);

		// Now Desk C can claim the remaining 0.10 cleanly
		ledger
			.append_attribution(sample_attr(5, 100, "EU_RATES_SALES", 0.10, None))
			.unwrap();
		assert!((ledger.active_attribution_share(100, "v1.0") - 1.00).abs() < 1e-9);
	}

	#[test]
	fn append_only_supersedes_lineage_and_jsonl_round_trip() {
		let mut ledger = ClassAEvidenceLedger::new();
		ledger
			.append_execution_event(sample_exec(100, None))
			.unwrap();

		// In-place overwrite, update, and delete are refused
		assert!(matches!(
			ledger.append_execution_event(sample_exec(100, None)),
			Err(Pg17Error::ImmutableMutationRejected { operation: "OVERWRITE", .. })
		));
		assert!(matches!(
			ledger.reject_update("execution_event", 100),
			Err(Pg17Error::ImmutableMutationRejected { operation: "UPDATE", .. })
		));
		assert!(matches!(
			ledger.reject_delete("execution_event", 100),
			Err(Pg17Error::ImmutableMutationRejected { operation: "DELETE", .. })
		));

		// Unreviewed Tier-2 LINKED promotion rejected
		assert!(matches!(
			ledger.append_trade_chat_link(sample_link(
				11,
				LinkTier::Tier2Scored,
				EvidenceLabel::Linked,
				false
			)),
			Err(Pg17Error::InvalidTradeChatLink { .. })
		));

		// Valid superseding execution event
		ledger
			.append_execution_event(sample_exec(101, Some(100)))
			.unwrap();
		// Forking supersession on already-superseded 100 rejected
		assert!(matches!(
			ledger.append_execution_event(sample_exec(102, Some(100))),
			Err(Pg17Error::InvalidSupersedesLineage { .. })
		));

		assert_eq!(ledger.active_execution_events().len(), 1);
		assert_eq!(ledger.active_execution_events()[0].exec_event_id, 101);

		// Round-trip through sealed JSONL on disk and verify tamper detection
		let dir = tempfile::tempdir().expect("tempdir");
		let path = dir.path().join("class_a_evidence.jsonl");
		let written = ledger.write_jsonl(&path).expect("write jsonl");
		assert_eq!(written, 2);

		let reloaded = ClassAEvidenceLedger::read_jsonl(&path).expect("reload jsonl");
		assert_eq!(reloaded.total_entries(), 2);
		assert_eq!(reloaded.active_execution_events()[0].exec_event_id, 101);

		// Mutating a byte in the JSONL breaks the SHA-256 line seal fail-closed
		let tampered = fs::read_to_string(&path)
			.unwrap()
			.replace("OMS_RATES", "OMS_TAMPERED");
		fs::write(&path, tampered).unwrap();
		assert!(matches!(
			ClassAEvidenceLedger::read_jsonl(&path),
			Err(Pg17Error::CorruptedJsonl { line: 1, .. })
		));
	}

	#[test]
	fn readonly_pg17_sql_builder_and_mutation_guard() {
		for bad_sql in [
			"INSERT INTO trade_recon.attribution VALUES (1)",
			"UPDATE trade_recon.execution_event SET desk_id = 'X'",
			"DELETE FROM trade_recon.trade_chat_link WHERE link_id = 1",
			"DROP TABLE trade_recon.execution_event",
			"ALTER TABLE trade_recon.attribution ADD COLUMN x INT",
			"TRUNCATE trade_recon.execution_event",
			"GRANT ALL ON trade_recon.attribution TO public",
			"SELECT * FROM trade_recon.attribution; DROP TABLE trade_recon.attribution",
		] {
			assert!(
				matches!(assert_read_only_sql(bad_sql), Err(Pg17Error::ReadOnlySqlRejected { .. })),
				"expected SQL rejection for: {bad_sql}"
			);
		}

		let mut filter = Pg17EvidenceQueryFilter::for_table(Pg17EvidenceTable::Attribution);
		filter.trade_id = Some(String::from("UTI-20261207-001"));
		filter.desk_id = Some(String::from("UK_GILT_SALES"));
		filter.method_version = Some(String::from("v1.0"));
		filter.as_of_utc = Some(String::from("2026-12-07T23:59:59Z"));
		filter.limit = 50;

		let query = build_pg17_readonly_evidence_query(&filter).expect("valid PG17 query");
		assert!(assert_read_only_sql(&query.sql).is_ok());
		assert!(query.sql.starts_with("SELECT "));
		assert!(query.sql.contains("FROM trade_recon.attribution WHERE "));
		assert!(query.sql.contains("trade_id = $1"));
		assert!(query.sql.contains("desk_id = $2"));
		assert!(query.sql.contains("method_version = $3"));
		assert!(query.sql.contains("recorded_at <= $4"));
		assert!(query.sql.contains("LIMIT $5"));
		// Zero raw filter values interpolated into SQL string
		assert!(!query.sql.contains("UTI-20261207-001"));
		assert!(!query.sql.contains("UK_GILT_SALES"));
		assert_eq!(query.params.len(), 5);
	}

	#[test]
	fn proof_of_order_and_table_filter_guards_fail_closed() {
		let mut ledger = ClassAEvidenceLedger::new();

		// idea_recorded_at >= earliest_exec_time violates
		// chk_idea_before_execution
		let mut reversed = sample_attr(9, 100, "UK_GILT_SALES", 0.50, None);
		reversed.idea_recorded_at_utc = String::from("2026-12-07T09:15:00Z");
		reversed.earliest_exec_time_utc = String::from("2026-12-07T09:15:00Z");
		assert!(matches!(
			ledger.append_attribution(reversed),
			Err(Pg17Error::InvalidAttribution { attribution_id: 9, .. })
		));

		// Unpaired reviewer_id without decided_at_utc fails
		// chk_review_fields_paired
		let mut unpaired = sample_link(20, LinkTier::Tier1Id, EvidenceLabel::Linked, false);
		unpaired.reviewer_id = Some(String::from("r.auditor@rbc.com"));
		assert!(matches!(
			ledger.append_trade_chat_link(unpaired),
			Err(Pg17Error::InvalidTradeChatLink { link_id: 20, .. })
		));

		// Unsupported column filter or limit > MAX_PG17_LIMIT fails closed
		let mut bad_filter = Pg17EvidenceQueryFilter::for_table(Pg17EvidenceTable::ExecutionEvent);
		bad_filter.method_version = Some(String::from("v1.0"));
		assert!(matches!(
			build_pg17_readonly_evidence_query(&bad_filter),
			Err(Pg17Error::InvalidQueryFilter { .. })
		));

		let mut over_limit = Pg17EvidenceQueryFilter::for_table(Pg17EvidenceTable::ExecutionEvent);
		over_limit.limit = MAX_PG17_LIMIT + 1;
		assert!(matches!(
			build_pg17_readonly_evidence_query(&over_limit),
			Err(Pg17Error::InvalidQueryFilter { .. })
		));
	}
}
