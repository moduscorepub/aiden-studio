//! Zero-PII institutional pilot telemetry schema, outbound secret scrubbing,
//! and tamper-evident `SHA-256` hash-chained append-only `JSONL` store.

use std::{
	collections::BTreeMap,
	fmt::{self, Write as _},
	fs::{self, OpenOptions},
	io::{BufRead, BufReader, Write as _},
	path::{Path, PathBuf},
};

use aiden_policy::{EffectivePolicy, RedactReport};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Canonical schema identifier embedded in every pilot telemetry record.
pub const TELEMETRY_SCHEMA_VERSION: &str = "aiden-pilot-telemetry/v1";

/// Genesis `prev_hash` value anchoring sequence number `1` of every ledger
/// chain.
pub const GENESIS_CHAIN_HASH: &str =
	"0000000000000000000000000000000000000000000000000000000000000000";

/// Errors returned while validating, appending, loading, or verifying a pilot
/// telemetry ledger.
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
	/// Filesystem read, write, or sync failed.
	#[error("pilot telemetry I/O error at {path}: {source}")]
	Io {
		/// File or directory path involved.
		path:   PathBuf,
		/// Underlying I/O error.
		source: std::io::Error,
	},
	/// A `JSONL` ledger line failed deserialization.
	#[error("pilot telemetry JSON parse error at line {line}: {source}")]
	JsonParse {
		/// 1-indexed line number in the `JSONL` file.
		line:   usize,
		/// Underlying `serde_json` error.
		source: serde_json::Error,
	},
	/// Canonical JSON serialization failed while sealing or formatting a record.
	#[error("pilot telemetry JSON serialization error: {0}")]
	Serialization(#[from] serde_json::Error),
	/// Sequence number gap or non-monotonic entry encountered during chain
	/// verification.
	#[error(
		"pilot telemetry sequence mismatch at record {index}: expected seq {expected}, found \
		 {actual}"
	)]
	InvalidSequence {
		/// 1-indexed record position in the chain.
		index:    usize,
		/// Expected strictly monotonic sequence number.
		expected: u64,
		/// Actual sequence number stored in the record.
		actual:   u64,
	},
	/// A record's `prev_hash` did not match the preceding record's
	/// `record_hash`.
	#[error(
		"pilot telemetry broken hash chain at seq {seq}: expected prev_hash {expected_prev}, found \
		 {actual_prev}"
	)]
	BrokenChainLink {
		/// Sequence number of the broken record.
		seq:           u64,
		/// Expected predecessor digest.
		expected_prev: String,
		/// Actual predecessor digest recorded on disk.
		actual_prev:   String,
	},
	/// Recomputed `SHA-256` record digest did not match the stored
	/// `record_hash`.
	#[error(
		"pilot telemetry tampered record at seq {seq}: expected hash {expected}, recomputed {actual}"
	)]
	TamperedRecordHash {
		/// Sequence number of the tampered record.
		seq:      u64,
		/// Stored `record_hash`.
		expected: String,
		/// Recomputed canonical `SHA-256` digest.
		actual:   String,
	},
	/// A metric value violated physical or domain invariants (e.g., `NaN` or
	/// negative hours).
	#[error("invalid pilot telemetry metric '{field}': {detail}")]
	InvalidMetric {
		/// Field name that failed validation.
		field:  &'static str,
		/// Diagnostic detail explaining why validation failed.
		detail: String,
	},
}

/// Institutional pilot cohort operating Aiden Studio during the Day 61–90
/// rollout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PilotPod {
	/// Pod 1: Core Engineering & Architecture running Aiden Code.
	CoreEngineeringAidenCode,
	/// Pod 2: Front-Office Alpha Desk (BA + Trader champions) running Aiden
	/// Workbench & Aiden Desk.
	FrontOfficeAlphaDesk,
}

impl PilotPod {
	/// Canonical `snake_case` identifier for serialization and CLI filters.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::CoreEngineeringAidenCode => "core_engineering_aiden_code",
			Self::FrontOfficeAlphaDesk => "front_office_alpha_desk",
		}
	}

	/// Human-readable institutional label for reports and dashboards.
	#[must_use]
	pub const fn display_name(self) -> &'static str {
		match self {
			Self::CoreEngineeringAidenCode => "Pod 1: Core Engineering (Aiden Code)",
			Self::FrontOfficeAlphaDesk => {
				"Pod 2: Front-Office Alpha Desk (Aiden Workbench / Aiden Desk)"
			},
		}
	}

	/// Parses a CLI or shorthand pod name into a [`PilotPod`].
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"pod1" | "pod-1" | "core" | "engineering" | "core_engineering_aiden_code" => {
				Some(Self::CoreEngineeringAidenCode)
			},
			"pod2" | "pod-2" | "desk" | "alpha" | "front_office_alpha_desk" => {
				Some(Self::FrontOfficeAlphaDesk)
			},
			_ => None,
		}
	}
}

impl fmt::Display for PilotPod {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.display_name())
	}
}

/// Tagged zero-PII Phase 4 pilot telemetry event.
///
/// Records productivity lead-time, second-reviewer governance, `TS-1`
/// regression catching, falsified `LMD` timing lift, shadow parity drills, and
/// legal-entity ring-fence `DLP` outcomes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PilotEvent {
	/// Metric 1: Business insight converted into a locked `SHA-256`
	/// specification.
	SpecLocked {
		/// Pilot pod that locked the specification.
		pod:                   PilotPod,
		/// Legal-entity context (e.g., `CA-TOR`, `US-NYC`, `UK-LDN`, `EU-FRA`).
		entity:                String,
		/// Elapsed hours from insight to locked specification under Aiden Studio.
		insight_to_spec_hours: f64,
		/// Pre-pilot baseline hours for comparable specification work.
		baseline_hours:        f64,
	},
	/// Metric 2: Formal second-reviewer gate completed or self-approval blocked.
	GateReviewed {
		/// Pilot pod submitting the gate.
		pod:                   PilotPod,
		/// Legal-entity context.
		entity:                String,
		/// Turnaround duration from gate open to second-reviewer decision in
		/// minutes.
		turnaround_minutes:    f64,
		/// Whether an author self-approval attempt was blocked fail-closed.
		self_approval_blocked: bool,
	},
	/// Metric 3: Executable `TS-1` simulator / regression probe check outcome.
	RegressionCheck {
		/// Pilot pod executing the regression check.
		pod:             PilotPod,
		/// Whether `TS-1` executable probes caught the regression prior to
		/// release.
		ts1_caught:      bool,
		/// Whether a regression escaped into production (mandatory rollback
		/// trigger).
		escaped_to_prod: bool,
	},
	/// Metric 4: Pure-Rust `LMD` held-out timing lift score (`bits/RFQ`).
	LmdSignalScored {
		/// Pilot pod evaluating the signal.
		pod:                 PilotPod,
		/// Legal-entity desk context.
		entity:              String,
		/// Held-out timing information gain (`chat_timing` in `bits/RFQ`).
		timing_bits_per_rfq: f64,
		/// Lower bound of the 95% bin-block bootstrap confidence interval.
		ci95_low:            f64,
		/// Whether time-shift falsification confirmed `VerifiedTimingLift`.
		verified_lift:       bool,
	},
	/// Bun-free cutover evidence: pure-Rust vs reference shadow parity run.
	ShadowParityRun {
		/// Number of bare-Git `TCK` drills passed in this run.
		drills_passed: usize,
		/// Total number of bare-Git `TCK` drills executed in this run.
		drills_total:  usize,
		/// Field-level snapshot fold divergences detected against the reference
		/// engine.
		divergences:   usize,
	},
	/// Legal-entity ring-fence clipboard or handoff `DLP` enforcement check.
	DlpEnforcement {
		/// Whether a cross-entity transfer attempt was blocked fail-closed.
		blocked: bool,
		/// Whether protected cross-entity data escaped ring-fence enforcement
		/// (rollback trigger).
		escaped: bool,
	},
}

impl PilotEvent {
	/// Returns the originating [`PilotPod`] for pod-scoped events.
	#[must_use]
	pub const fn pod(&self) -> Option<PilotPod> {
		match self {
			Self::SpecLocked { pod, .. }
			| Self::GateReviewed { pod, .. }
			| Self::RegressionCheck { pod, .. }
			| Self::LmdSignalScored { pod, .. } => Some(*pod),
			Self::ShadowParityRun { .. } | Self::DlpEnforcement { .. } => None,
		}
	}

	/// Validates numeric and structural invariants before writing to the ledger.
	pub fn validate(&self) -> Result<(), TelemetryError> {
		match self {
			Self::SpecLocked { entity, insight_to_spec_hours, baseline_hours, .. } => {
				validate_entity(entity)?;
				validate_non_negative_finite("insight_to_spec_hours", *insight_to_spec_hours)?;
				validate_non_negative_finite("baseline_hours", *baseline_hours)?;
			},
			Self::GateReviewed { entity, turnaround_minutes, .. } => {
				validate_entity(entity)?;
				validate_non_negative_finite("turnaround_minutes", *turnaround_minutes)?;
			},
			Self::RegressionCheck { .. } | Self::DlpEnforcement { .. } => {},
			Self::LmdSignalScored { entity, timing_bits_per_rfq, ci95_low, .. } => {
				validate_entity(entity)?;
				validate_finite("timing_bits_per_rfq", *timing_bits_per_rfq)?;
				validate_finite("ci95_low", *ci95_low)?;
			},
			Self::ShadowParityRun { drills_passed, drills_total, .. } => {
				if drills_passed > drills_total {
					return Err(TelemetryError::InvalidMetric {
						field:  "drills_passed",
						detail: format!(
							"drills_passed ({drills_passed}) exceeds drills_total ({drills_total})"
						),
					});
				}
			},
		}
		Ok(())
	}

	/// Returns a sanitized clone with entity labels scrubbed via `policy` and
	/// reports how many sensitive tokens were redacted.
	#[must_use]
	pub fn sanitize(&self, policy: &EffectivePolicy) -> (Self, usize) {
		match self {
			Self::SpecLocked { pod, entity, insight_to_spec_hours, baseline_hours } => {
				let rep = scrub_telemetry_text(policy, entity.trim());
				(
					Self::SpecLocked {
						pod:                   *pod,
						entity:                rep.text,
						insight_to_spec_hours: *insight_to_spec_hours,
						baseline_hours:        *baseline_hours,
					},
					rep.redacted_count,
				)
			},
			Self::GateReviewed { pod, entity, turnaround_minutes, self_approval_blocked } => {
				let rep = scrub_telemetry_text(policy, entity.trim());
				(
					Self::GateReviewed {
						pod:                   *pod,
						entity:                rep.text,
						turnaround_minutes:    *turnaround_minutes,
						self_approval_blocked: *self_approval_blocked,
					},
					rep.redacted_count,
				)
			},
			Self::LmdSignalScored { pod, entity, timing_bits_per_rfq, ci95_low, verified_lift } => {
				let rep = scrub_telemetry_text(policy, entity.trim());
				(
					Self::LmdSignalScored {
						pod:                 *pod,
						entity:              rep.text,
						timing_bits_per_rfq: *timing_bits_per_rfq,
						ci95_low:            *ci95_low,
						verified_lift:       *verified_lift,
					},
					rep.redacted_count,
				)
			},
			Self::RegressionCheck { .. }
			| Self::ShadowParityRun { .. }
			| Self::DlpEnforcement { .. } => (self.clone(), 0),
		}
	}
}

/// Single tamper-evident, hash-chained entry stored as one `JSONL` line in
/// [`PilotTelemetryStore`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PilotTelemetryRecord {
	/// Schema version identifier (`aiden-pilot-telemetry/v1`).
	pub schema_version:  String,
	/// Strictly monotonic 1-indexed ledger sequence number.
	pub seq:             u64,
	/// RFC 3339 UTC timestamp when the record was sealed.
	pub recorded_at_iso: String,
	/// Strongly typed zero-PII pilot telemetry event.
	pub event:           PilotEvent,
	/// Optional free-text audit note scrubbed via
	/// [`EffectivePolicy::redact_outbound`].
	pub note:            Option<String>,
	/// Number of sensitive tokens or home paths scrubbed prior to persistence.
	pub redacted_tokens: usize,
	/// Lowercase `SHA-256` hex digest of the preceding record
	/// (`GENESIS_CHAIN_HASH` at `seq == 1`).
	pub prev_hash:       String,
	/// Lowercase `SHA-256` hex digest sealing this record's canonical payload
	/// and `prev_hash`.
	pub record_hash:     String,
}

/// Summary returned after verifying every sequence number, link, and `SHA-256`
/// digest in a pilot telemetry ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainVerificationReport {
	/// Total verified records in the chain.
	pub record_count: usize,
	/// Head `SHA-256` hash (`GENESIS_CHAIN_HASH` when empty).
	pub head_hash:    String,
	/// Always `true` when returned inside `Ok(...)`.
	pub chain_valid:  bool,
}

#[derive(Serialize)]
struct SealableRecord<'a> {
	schema_version:  &'a str,
	seq:             u64,
	recorded_at_iso: &'a str,
	event:           &'a PilotEvent,
	note:            &'a Option<String>,
	redacted_tokens: usize,
	prev_hash:       &'a str,
}

/// Append-only, `SHA-256` hash-chained `JSONL` store for zero-PII institutional
/// pilot telemetry.
#[derive(Clone, Debug)]
pub struct PilotTelemetryStore {
	path: PathBuf,
}

impl PilotTelemetryStore {
	/// Opens (or prepares to create) an append-only `JSONL` ledger at `path`.
	#[must_use]
	pub fn open(path: impl Into<PathBuf>) -> Self {
		Self { path: path.into() }
	}

	/// Returns the filesystem path of the underlying `JSONL` ledger.
	#[must_use]
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// Reads every record from disk and verifies the entire `SHA-256` hash chain
	/// fail-closed.
	///
	/// Returns an empty vector when the ledger file does not exist yet.
	pub fn read_all(&self) -> Result<Vec<PilotTelemetryRecord>, TelemetryError> {
		if !self.path.exists() {
			return Ok(Vec::new());
		}
		let file = fs::File::open(&self.path)
			.map_err(|source| TelemetryError::Io { path: self.path.clone(), source })?;
		let reader = BufReader::new(file);
		let mut records = Vec::new();
		for (idx, line_result) in reader.lines().enumerate() {
			let line_no = idx + 1;
			let line =
				line_result.map_err(|source| TelemetryError::Io { path: self.path.clone(), source })?;
			let trimmed = line.trim();
			if trimmed.is_empty() {
				continue;
			}
			let rec: PilotTelemetryRecord = serde_json::from_str(trimmed)
				.map_err(|source| TelemetryError::JsonParse { line: line_no, source })?;
			records.push(rec);
		}
		let _ = verify_chain(&records)?;
		Ok(records)
	}

	/// Reads and cryptographically verifies the full ledger chain, returning its
	/// summary report.
	pub fn verify_ledger(&self) -> Result<ChainVerificationReport, TelemetryError> {
		let records = self.read_all()?;
		verify_chain(&records)
	}

	/// Validates `event`, scrubs `note` via
	/// [`EffectivePolicy::redact_outbound`], chains a `SHA-256` record hash onto
	/// the verified ledger head, and appends a single `JSONL` line to disk.
	pub fn append(
		&self,
		event: PilotEvent,
		note: Option<&str>,
		policy: &EffectivePolicy,
	) -> Result<PilotTelemetryRecord, TelemetryError> {
		let now_iso = Timestamp::now().to_string();
		self.append_at(event, note, now_iso, policy)
	}

	/// Appends a single scrubbed, hash-chained record using an explicit RFC 3339
	/// UTC timestamp (for deterministic replay and testing).
	pub fn append_at(
		&self,
		event: PilotEvent,
		note: Option<&str>,
		recorded_at_iso: impl Into<String>,
		policy: &EffectivePolicy,
	) -> Result<PilotTelemetryRecord, TelemetryError> {
		let entry = [(event, note.map(str::to_owned), recorded_at_iso.into())];
		let mut appended = self.append_batch_at(&entry, policy)?;
		Ok(appended.remove(0))
	}

	/// Validates, scrubs, seals, and appends a batch of `(event, note,
	/// timestamp)` entries onto the verified ledger head.
	pub fn append_batch_at(
		&self,
		entries: &[(PilotEvent, Option<String>, String)],
		policy: &EffectivePolicy,
	) -> Result<Vec<PilotTelemetryRecord>, TelemetryError> {
		let existing = self.read_all()?;
		let start_seq = existing.last().map_or(1, |rec| rec.seq + 1);
		let mut prev_hash = existing
			.last()
			.map_or_else(|| String::from(GENESIS_CHAIN_HASH), |rec| rec.record_hash.clone());

		let mut sealed = Vec::with_capacity(entries.len());
		let mut encoded_lines = Vec::with_capacity(entries.len());
		for (next_seq, (event, note, timestamp)) in (start_seq..).zip(entries.iter()) {
			let rec =
				seal_record(next_seq, &prev_hash, event, note.as_deref(), timestamp.as_str(), policy)?;
			let line = serde_json::to_string(&rec)?;
			prev_hash.clone_from(&rec.record_hash);
			sealed.push(rec);
			encoded_lines.push(line);
		}

		if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
			fs::create_dir_all(parent)
				.map_err(|source| TelemetryError::Io { path: parent.to_path_buf(), source })?;
		}
		let mut file = OpenOptions::new()
			.create(true)
			.append(true)
			.open(&self.path)
			.map_err(|source| TelemetryError::Io { path: self.path.clone(), source })?;
		for line in &encoded_lines {
			writeln!(file, "{line}")
				.map_err(|source| TelemetryError::Io { path: self.path.clone(), source })?;
		}
		file
			.flush()
			.map_err(|source| TelemetryError::Io { path: self.path.clone(), source })?;
		Ok(sealed)
	}
}

/// Computes the lowercase 64-character `SHA-256` hex digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
	let digest = Sha256::digest(bytes);
	let mut hex = String::with_capacity(64);
	for b in digest {
		let _ = write!(hex, "{b:02x}");
	}
	hex
}

/// Scrubs credentials, API keys, Bearer tokens, PEM private keys/headers, and
/// workstation home paths via [`EffectivePolicy::redact_outbound`] plus a
/// truncated-PEM defense-in-depth guard.
#[must_use]
pub fn scrub_telemetry_text(policy: &EffectivePolicy, raw: &str) -> RedactReport {
	let mut report = policy.redact_outbound(raw);
	if let Some(pos) = find_pem_header(&report.text) {
		let mut scrubbed = String::with_capacity(pos + 24);
		scrubbed.push_str(&report.text[..pos]);
		scrubbed.push_str("[REDACTED_PRIVATE_KEY]");
		report.text = scrubbed;
		report.redacted_count += 1;
	}
	report
}

/// Builds an in-memory, `SHA-256` hash-chained sequence of scrubbed telemetry
/// records starting from [`GENESIS_CHAIN_HASH`].
pub fn build_chained_records(
	entries: &[(PilotEvent, Option<String>, String)],
	policy: &EffectivePolicy,
) -> Result<Vec<PilotTelemetryRecord>, TelemetryError> {
	let mut records = Vec::with_capacity(entries.len());
	let mut prev_hash = String::from(GENESIS_CHAIN_HASH);
	for (idx, (event, note, timestamp)) in entries.iter().enumerate() {
		let seq = (idx + 1) as u64;
		let rec = seal_record(seq, &prev_hash, event, note.as_deref(), timestamp.as_str(), policy)?;
		prev_hash.clone_from(&rec.record_hash);
		records.push(rec);
	}
	Ok(records)
}

/// Recomputes the canonical `SHA-256` digest of `record` without comparing it
/// to `record.record_hash`.
pub fn compute_record_hash(record: &PilotTelemetryRecord) -> Result<String, TelemetryError> {
	let sealable = SealableRecord {
		schema_version:  &record.schema_version,
		seq:             record.seq,
		recorded_at_iso: &record.recorded_at_iso,
		event:           &record.event,
		note:            &record.note,
		redacted_tokens: record.redacted_tokens,
		prev_hash:       &record.prev_hash,
	};
	let value = serde_json::to_value(&sealable)?;
	let canonical = canonicalize_json(&value);
	let bytes = serde_json::to_vec(&canonical)?;
	Ok(sha256_hex(&bytes))
}

/// Verifies that `record.record_hash` matches its recomputed canonical
/// `SHA-256` digest.
pub fn verify_record_hash(record: &PilotTelemetryRecord) -> Result<(), TelemetryError> {
	let actual = compute_record_hash(record)?;
	if actual != record.record_hash {
		return Err(TelemetryError::TamperedRecordHash {
			seq: record.seq,
			expected: record.record_hash.clone(),
			actual,
		});
	}
	Ok(())
}

/// Verifies monotonic sequence numbers, `prev_hash` linkage from
/// [`GENESIS_CHAIN_HASH`], and every record's canonical `SHA-256` digest.
pub fn verify_chain(
	records: &[PilotTelemetryRecord],
) -> Result<ChainVerificationReport, TelemetryError> {
	let mut expected_prev = GENESIS_CHAIN_HASH;
	for (idx, record) in records.iter().enumerate() {
		let expected_seq = (idx + 1) as u64;
		if record.seq != expected_seq {
			return Err(TelemetryError::InvalidSequence {
				index:    idx + 1,
				expected: expected_seq,
				actual:   record.seq,
			});
		}
		if record.prev_hash != expected_prev {
			return Err(TelemetryError::BrokenChainLink {
				seq:           record.seq,
				expected_prev: expected_prev.to_owned(),
				actual_prev:   record.prev_hash.clone(),
			});
		}
		verify_record_hash(record)?;
		expected_prev = record.record_hash.as_str();
	}
	Ok(ChainVerificationReport {
		record_count: records.len(),
		head_hash:    expected_prev.to_owned(),
		chain_valid:  true,
	})
}

fn seal_record(
	seq: u64,
	prev_hash: &str,
	event: &PilotEvent,
	note: Option<&str>,
	recorded_at_iso: &str,
	policy: &EffectivePolicy,
) -> Result<PilotTelemetryRecord, TelemetryError> {
	event.validate()?;
	let (clean_event, entity_redactions) = event.sanitize(policy);
	let (clean_note, note_redactions) = match note {
		Some(raw) => {
			let rep = scrub_telemetry_text(policy, raw);
			(Some(rep.text), rep.redacted_count)
		},
		None => (None, 0),
	};
	let mut record = PilotTelemetryRecord {
		schema_version: String::from(TELEMETRY_SCHEMA_VERSION),
		seq,
		recorded_at_iso: recorded_at_iso.to_owned(),
		event: clean_event,
		note: clean_note,
		redacted_tokens: entity_redactions + note_redactions,
		prev_hash: prev_hash.to_owned(),
		record_hash: String::new(),
	};
	record.record_hash = compute_record_hash(&record)?;
	Ok(record)
}

fn canonicalize_json(value: &Value) -> Value {
	match value {
		Value::Object(map) => {
			let mut sorted = BTreeMap::new();
			for (k, v) in map {
				sorted.insert(k.clone(), canonicalize_json(v));
			}
			let mut out = serde_json::Map::with_capacity(sorted.len());
			for (k, v) in sorted {
				out.insert(k, v);
			}
			Value::Object(out)
		},
		Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
		_ => value.clone(),
	}
}

fn find_pem_header(text: &str) -> Option<usize> {
	let mut search_from = 0usize;
	while let Some(rel) = text[search_from..].find("-----BEGIN ") {
		let start = search_from + rel;
		let rest = &text[start + "-----BEGIN ".len()..];
		if let Some(end_marker) = rest.find("-----") {
			let label = &rest[..end_marker];
			if label.contains("PRIVATE KEY")
				&& label.bytes().all(|b| b.is_ascii_uppercase() || b == b' ')
			{
				return Some(start);
			}
		}
		search_from = start + 1;
	}
	None
}

fn validate_entity(entity: &str) -> Result<(), TelemetryError> {
	if entity.trim().is_empty() {
		return Err(TelemetryError::InvalidMetric {
			field:  "entity",
			detail: String::from("legal-entity identifier must not be empty"),
		});
	}
	Ok(())
}

fn validate_finite(field: &'static str, value: f64) -> Result<(), TelemetryError> {
	if !value.is_finite() {
		return Err(TelemetryError::InvalidMetric {
			field,
			detail: format!("expected finite number, got {value}"),
		});
	}
	Ok(())
}

fn validate_non_negative_finite(field: &'static str, value: f64) -> Result<(), TelemetryError> {
	validate_finite(field, value)?;
	if value < 0.0 {
		return Err(TelemetryError::InvalidMetric {
			field,
			detail: format!("expected non-negative number, got {value}"),
		});
	}
	Ok(())
}
