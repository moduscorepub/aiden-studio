//! Deterministic 120fps Executable Specification Simulator (Aiden Workbench)
//! and Calm Exception Signal Engine (Aiden Desk — fused with LMD `bits/RFQ`
//! falsification telemetry, 7 AM Stale-Feed Circuit Breakers, 1-Second Kill-Switches,
//! and UK-LDN / EU-FRA Legal-Entity Ring-Fencing).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{QuotedArtifact, QuotedSourceKind};

/// Interactive numeric controls for the Phase 1/2 What-If Specification Simulator
/// (50-client HTTP 504 retry collision & jittered exponential backoff model).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecSimulatorParams {
	/// Concurrent client burst count (10..=200).
	pub client_count:        u32,
	/// Base retry backoff in milliseconds (50..=2000).
	pub backoff_base_ms:     u32,
	/// Randomized full-jitter percentage (0..=100).
	pub jitter_pct:          u32,
	/// Maximum retry attempts per request (1..=6).
	pub max_retries:         u32,
	/// Stale-feed / failure circuit-breaker threshold percentage (5..=50).
	pub circuit_breaker_pct: u32,
}

impl Default for SpecSimulatorParams {
	fn default() -> Self {
		Self {
			client_count:        50,
			backoff_base_ms:     250,
			jitter_pct:          60,
			max_retries:         3,
			circuit_breaker_pct: 15,
		}
	}
}

/// Executable test probe verdict (`TC-001`, `TC-002`, `TS-1`) derived from the simulator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecTestProbe {
	/// Probe ID (`TC-001`, `TC-002`, `TS-1`).
	pub id:      String,
	/// Plain-language invariant description.
	pub title:   String,
	/// Whether the current simulator parameters satisfy the invariant.
	pub passed:  bool,
	/// Measured metric reading.
	pub reading: String,
}

/// Deterministic output computed at 120fps on every parameter slider/stepper change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpecSimulatorResult {
	/// Evaluated parameters.
	pub params:              SpecSimulatorParams,
	/// Predicted thundering-herd collision rate (%).
	pub collision_rate_pct:  f64,
	/// Predicted p99 recovery latency (ms).
	pub p99_recovery_ms:     u32,
	/// Predicted peak gateway saturation (%).
	pub peak_saturation_pct: u32,
	/// Whether the circuit breaker remains closed (healthy).
	pub breaker_healthy:     bool,
	/// Deterministic SHA-256 spec-lock digest of this parameter invariant.
	pub spec_lock_sha:       String,
	/// Executable probes (`TC-001`, `TC-002`, `TS-1`).
	pub probes:              Vec<SpecTestProbe>,
}

/// The collision rate (%) a locked retry specification may not pass (`TC-001`).
pub const COLLISION_CAP_PCT: f64 = 12.0;
/// The p99 recovery budget (ms) a locked retry specification keeps (`TC-002`).
pub const RECOVERY_BUDGET_MS: u32 = 1500;

impl SpecSimulatorParams {
	/// Predicted thundering-herd collision rate (%): the one reading of
	/// [`Self::evaluate`] a response curve samples, without its digest.
	#[must_use]
	pub fn collision_pct(self) -> f64 {
		let clients = f64::from(self.client_count.clamp(10, 200));
		let base = f64::from(self.backoff_base_ms.clamp(50, 2000));
		let jitter = f64::from(self.jitter_pct.min(100)) / 100.0;
		// Deterministic herd collision ratio: high concurrency + low jitter +
		// tiny base spikes collisions.
		let crowd_factor = (clients / 50.0).powf(1.15);
		let spread_factor = (1.0 - 0.82 * jitter) * (250.0 / base).clamp(0.25, 2.5);
		(28.0 * crowd_factor * spread_factor).clamp(0.4, 96.0)
	}

	/// Evaluates the deterministic retry collision & recovery model (zero RNG, exact parity).
	#[must_use]
	pub fn evaluate(self) -> SpecSimulatorResult {
		let clients = self.client_count.clamp(10, 200) as f64;
		let base = self.backoff_base_ms.clamp(50, 2000) as f64;
		let retries = self.max_retries.clamp(1, 6) as f64;
		let collision_rate_pct = self.collision_pct();

		let p99_recovery_ms = (base * (1.0 + 0.55 * retries) * (1.0 + collision_rate_pct / 45.0))
			.round() as u32;
		let peak_saturation_pct =
			((clients / 1.1) * (1.0 + collision_rate_pct / 60.0)).round().clamp(8.0, 100.0) as u32;
		let breaker_healthy = collision_rate_pct <= f64::from(self.circuit_breaker_pct);

		let canonical = format!(
			"clients={};backoff_ms={};jitter_pct={};retries={};breaker_pct={}",
			self.client_count,
			self.backoff_base_ms,
			self.jitter_pct,
			self.max_retries,
			self.circuit_breaker_pct
		);
		let mut hasher = Sha256::new();
		hasher.update(canonical.as_bytes());
		let digest = hasher.finalize();
		let mut spec_lock_sha = String::with_capacity(16);
		for b in &digest[..8] {
			use std::fmt::Write as _;
			let _ = write!(spec_lock_sha, "{b:02x}");
		}

		let probes = vec![
			SpecTestProbe {
				id:      String::from("TC-001"),
				title:   String::from("50-client HTTP 504 storm stays below collision cap"),
				passed:  collision_rate_pct <= COLLISION_CAP_PCT,
				reading: format!("{collision_rate_pct:.1}% collision (cap <= {COLLISION_CAP_PCT:.1}%)"),
			},
			SpecTestProbe {
				id:      String::from("TC-002"),
				title:   String::from("p99 recovery clears SLA budget under jittered backoff"),
				passed:  p99_recovery_ms <= RECOVERY_BUDGET_MS,
				reading: format!("{p99_recovery_ms} ms p99 (budget <= {RECOVERY_BUDGET_MS} ms)"),
			},
			SpecTestProbe {
				id:      String::from("TS-1"),
				title:   String::from("Stale-feed & retry circuit breaker stays closed"),
				passed:  breaker_healthy,
				reading: if breaker_healthy {
					format!("CLOSED (< {}% trip)", self.circuit_breaker_pct)
				} else {
					format!("TRIPPED (>= {}% cap)", self.circuit_breaker_pct)
				},
			},
		];

		SpecSimulatorResult {
			params: self,
			collision_rate_pct,
			p99_recovery_ms,
			peak_saturation_pct,
			breaker_healthy,
			spec_lock_sha,
			probes,
		}
	}

	/// Produces a Universal Click-to-Steer [`QuotedArtifact`] locking these parameters.
	#[must_use]
	pub fn to_locked_artifact(self, entity_tag: &str) -> QuotedArtifact {
		let res = self.evaluate();
		QuotedArtifact {
			kind:       QuotedSourceKind::SpecSimulatorParam,
			reference:  format!("aidlcx/inception/spec-simulator#sha256:{}", res.spec_lock_sha),
			line_start: None,
			line_end:   None,
			label:      format!("Locked Spec Curve ({})", res.spec_lock_sha),
			excerpt:    format!(
				"clients={} backoff={}ms jitter={}% retries={} -> collision={:.1}% p99={}ms",
				self.client_count,
				self.backoff_base_ms,
				self.jitter_pct,
				self.max_retries,
				res.collision_rate_pct,
				res.p99_recovery_ms,
			),
			entity_tag: entity_tag.to_owned(),
		}
	}
}

/// Falsifiable Latent Market Decoder (`lmd.py`) statistical evidence attached to a Desk signal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LmdEvidence {
	/// Held-out timing information gain (`bits/RFQ`); strictly > 0 proves anticipation.
	pub timing_bits_per_rfq: f64,
	/// Held-out static client-identity information gain (`bits/RFQ`).
	pub static_bits_per_rfq: f64,
	/// Lower bound of 95% bootstrap confidence interval on timing gain.
	pub ci95_low:            f64,
	/// Immutable Class-A PG17 / ArangoDB evidence pointer.
	pub class_a_provenance:  String,
}

impl LmdEvidence {
	/// True only when timing gain's 95% confidence interval clears zero (falsifiable alpha).
	#[must_use]
	pub fn has_verified_timing_lift(&self) -> bool {
		self.ci95_low > 0.0
	}
}

/// Calm Exception Signal Card rendered in Zero-Terminal **Aiden Desk** mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalmSignalCard {
	/// Stable card identifier.
	pub id:                 String,
	/// Instrument / desk bucket (`CAD-PROV-10Y`, `UK-GILT-5Y`, ...).
	pub bucket:             String,
	/// Counterparty parent group (`firm_group` tier).
	pub counterparty:       String,
	/// Legal-entity ring-fence (`CA-TOR`, `UK-LDN`, `EU-FRA`).
	pub entity:             String,
	/// Data feed lineage (`Bloomberg IB + Solace + Aiden Flow`).
	pub sources:            String,
	/// Concise calm synthesis (zero firehose noise).
	pub headline:           String,
	/// Exception severity (`calm`, `watch`, `alert`).
	pub severity:           String,
	/// Falsifiable LMD statistical evidence.
	pub lmd:                LmdEvidence,
	/// 1-second per-card governance kill-switch (`true` = muted/halted immediately).
	pub kill_switch_halted: bool,
}

/// 10-Second Floor Voice-Wish pinned from **Aiden Desk** straight into **Aiden Workbench**.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskVoiceWish {
	/// Unique intake ID (`VW-01`, ...).
	pub id:          String,
	/// Source legal entity.
	pub entity:      String,
	/// Frozen signal bucket reference.
	pub signal_ref:  String,
	/// Transcribed 10-second trader request.
	pub transcript:  String,
	/// Whether promoted into a Zero-Data Blueprint for cross-entity reuse.
	pub zero_data:   bool,
}

/// Living Desk Knowledge Base Glossary entry (Aiden Workbench).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
	/// Domain term.
	pub term:       String,
	/// Plain-language institutional definition.
	pub definition: String,
	/// Owning desk or compliance group.
	pub owner:      String,
}

/// One stage in the Two-Level Spider-to-River (`A -> H`) institutional data pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiverNode {
	/// Stage letter (`A`..`H`).
	pub code:       String,
	/// Capability name.
	pub label:      String,
	/// Health (`live`, `hollow`, `amber_blocker`).
	pub health:     String,
	/// Legal entity scope.
	pub entity:     String,
}

/// Combined live state powering Zero-Terminal **Aiden Workbench** & **Aiden Desk**.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeskState {
	/// 7 AM Stale-Feed Safety Circuit Breaker status (`healthy` | `tripped`).
	pub stale_feed_status:      String,
	/// Active calm exception signal cards (4–6 cards).
	pub signals:                Vec<CalmSignalCard>,
	/// Floor Voice-Wish intake queue bridging Desk → Workbench.
	pub intake_queue:           Vec<DeskVoiceWish>,
	/// Living Desk Knowledge Base Glossary.
	pub glossary:               Vec<GlossaryEntry>,
	/// Level-2 `A -> H` Data River lineage.
	pub data_river:             Vec<RiverNode>,
	/// Interactive Spec Simulator parameters.
	pub simulator:              SpecSimulatorParams,
	/// Count of Zero-Data Blueprint clones dispatched across legal ring-fences.
	pub zero_data_clones_count: usize,
}

impl Default for DeskState {
	fn default() -> Self {
		Self {
			stale_feed_status:      String::from("Feeds healthy, breaker armed at 07:00"),
			signals:                vec![
				CalmSignalCard {
					id:                 String::from("sig-cad-prov-10y"),
					bucket:             String::from("CAD-PROV-10Y"),
					counterparty:       String::from("Ontario Pension Asset Mgmt (LEI Verified)"),
					entity:             String::from("CA-TOR"),
					sources:            String::from("Bloomberg IB · Solace Flow · Aiden Flow"),
					headline:           String::from("Clustered 10Y Ontario/Quebec switch colour ahead of mid-morning auction."),
					severity:           String::from("watch"),
					lmd:                LmdEvidence {
						timing_bits_per_rfq: 0.19,
						static_bits_per_rfq: 0.42,
						ci95_low:            0.07,
						class_a_provenance:  String::from("pg17:trade_recon.trade_chat_link#88412"),
					},
					kill_switch_halted: false,
				},
				CalmSignalCard {
					id:                 String::from("sig-uk-gilt-5y"),
					bucket:             String::from("UK-GILT-5Y"),
					counterparty:       String::from("Thames Liability Driven Fund (UK Ring-Fenced)"),
					entity:             String::from("UK-LDN"),
					sources:            String::from("Bloomberg IB · Solace LDN · PG17 Bitemporal"),
					headline:           String::from("Asymmetric 5Y Gilt offer inquiry spike; counterparty alias LP/LLC reconciled."),
					severity:           String::from("alert"),
					lmd:                LmdEvidence {
						timing_bits_per_rfq: 0.24,
						static_bits_per_rfq: 0.31,
						ci95_low:            0.11,
						class_a_provenance:  String::from("pg17:trade_recon.execution_event#91044"),
					},
					kill_switch_halted: false,
				},
				CalmSignalCard {
					id:                 String::from("sig-eu-bund-10y"),
					bucket:             String::from("EU-BUND-10Y"),
					counterparty:       String::from("Rhein Sovereign Mandate (EU Ring-Fenced)"),
					entity:             String::from("EU-FRA"),
					sources:            String::from("Solace FRA · Aiden Flow LMD"),
					headline:           String::from(
						"Static client recall match only (timing CI <= 0), so it makes no alpha claim.",
					),
					severity:           String::from("calm"),
					lmd:                LmdEvidence {
						timing_bits_per_rfq: 0.02,
						static_bits_per_rfq: 0.38,
						ci95_low:            -0.03,
						class_a_provenance:  String::from("arango:messages#fra_20261222_0419"),
					},
					kill_switch_halted: false,
				},
				CalmSignalCard {
					id:                 String::from("sig-us-ig-corp"),
					bucket:             String::from("US-IG-CORP-7Y"),
					counterparty:       String::from("Northstar Fixed Income Group"),
					entity:             String::from("US-NYC"),
					sources:            String::from("Bloomberg IB · Solace NYC · Aiden Flow"),
					headline:           String::from("Three desks quoting overlapping 7Y financials; single-count attribution locked."),
					severity:           String::from("calm"),
					lmd:                LmdEvidence {
						timing_bits_per_rfq: 0.14,
						static_bits_per_rfq: 0.29,
						ci95_low:            0.04,
						class_a_provenance:  String::from("pg17:trade_recon.attribution#33018"),
					},
					kill_switch_halted: false,
				},
			],
			intake_queue:           vec![DeskVoiceWish {
				id:         String::from("VW-01"),
				entity:     String::from("UK-LDN"),
				signal_ref: String::from("UK-GILT-5Y"),
				transcript: String::from(
					"Apply the 90-second retry jitter cap to Gilt RFQ feed recovery and clone Zero-Data rules to EU-FRA.",
				),
				zero_data:  true,
			}],
			glossary:               vec![
				GlossaryEntry {
					term:       String::from("Two-Tier Counterparty Hierarchy"),
					definition: String::from("Maps Bloomberg LP/LLC aliases to parent LEI firm_group for zero-miss recall."),
					owner:      String::from("Front-Office Data Governance"),
				},
				GlossaryEntry {
					term:       String::from("Zero-Data Blueprint"),
					definition: String::from("Cross-border rule & spec clone carrying 0 client bytes across UK-LDN / EU-FRA ring-fences."),
					owner:      String::from("RBC Legal & Compliance"),
				},
				GlossaryEntry {
					term:       String::from("LMD Timing Gain (bits/RFQ)"),
					definition: String::from("Held-out point-process GLM anticipation lift destroyed by time-shifting chat."),
					owner:      String::from("Quant Alpha Research"),
				},
			],
			data_river:             vec![
				RiverNode { code: "A".into(), label: "BBG IB & Solace Ingest".into(), health: "live".into(), entity: "CA-TOR".into() },
				RiverNode { code: "B".into(), label: "Entity Ring-Fence Filter".into(), health: "live".into(), entity: "UK-LDN".into() },
				RiverNode { code: "C".into(), label: "LEI Counterparty Resolver".into(), health: "live".into(), entity: "UK-LDN".into() },
				RiverNode { code: "D".into(), label: "PG17 Class-A Append Ledger".into(), health: "live".into(), entity: "UK-LDN".into() },
				RiverNode { code: "E".into(), label: "LMD Timing Falsification".into(), health: "live".into(), entity: "UK-LDN".into() },
				RiverNode { code: "F".into(), label: "Calm Exception Ranker".into(), health: "amber_blocker".into(), entity: "EU-FRA".into() },
				RiverNode { code: "G".into(), label: "Aiden Desk Glass Surface".into(), health: "live".into(), entity: "UK-LDN".into() },
				RiverNode { code: "H".into(), label: "Single-Count Attribution".into(), health: "live".into(), entity: "CA-TOR".into() },
			],
			simulator:              SpecSimulatorParams::default(),
			zero_data_clones_count: 1,
		}
	}
}

impl DeskState {
	/// Toggles the 1-second governance kill-switch on card `card_id`.
	pub fn toggle_kill_switch(&mut self, card_id: &str) -> Option<bool> {
		let card = self.signals.iter_mut().find(|s| s.id == card_id)?;
		card.kill_switch_halted = !card.kill_switch_halted;
		Some(card.kill_switch_halted)
	}

	/// Appends a 10-second Floor Voice-Wish from Aiden Desk into Aiden Workbench intake.
	pub fn add_voice_wish(&mut self, entity: &str, signal_ref: &str, transcript: &str) -> DeskVoiceWish {
		let id = format!("VW-{:02}", self.intake_queue.len() + 1);
		let wish = DeskVoiceWish {
			id,
			entity: entity.to_owned(),
			signal_ref: signal_ref.to_owned(),
			transcript: transcript.trim().to_owned(),
			zero_data: true,
		};
		self.intake_queue.insert(0, wish.clone());
		wish
	}

	/// Clones a Zero-Data Blueprint across legal entities (0 client bytes transferred).
	pub fn clone_zero_data_blueprint(&mut self, target_entity: &str) -> usize {
		self.zero_data_clones_count += 1;
		for node in &mut self.data_river {
			if node.health == "amber_blocker" && node.entity.eq_ignore_ascii_case(target_entity) {
				node.health = String::from("live");
			}
		}
		self.zero_data_clones_count
	}
}

#[cfg(test)]
mod tests {
	use std::fs;

	use super::*;
	use crate::{
		bridge::{AidlcxCommand, BridgeError, StdioBridge, WriteMode},
		fold::{lossless_patch_answer, project_workspace},
		model::{AskType, BusinessCopy, StageMarker},
	};

	#[test]
	fn business_lens_jargon_isolation_fails_closed_and_sanitizes() {
		assert!(BusinessCopy::try_new("Architecture sign-off awaiting second reviewer.").is_ok());
		assert!(
			BusinessCopy::try_new("Commit a1b2c3d4e5f60718293a4b5c6d7e8f9012345678 ready")
				.is_err()
		);
		assert!(BusinessCopy::try_new("Run --force=true on **/*.rs").is_err());
		assert!(BusinessCopy::try_new("Push to refs/heads/intent/pay-1").is_err());

		let clean = BusinessCopy::sanitize(
			"Review a1b2c3d4e5f60718293a4b5c6d7e8f9012345678 in **/*.rs --dry-run=true",
		);
		assert!(BusinessCopy::try_new(clean.as_str()).is_ok());
		assert!(!clean.as_str().contains("--dry-run"));
		assert!(!clean.as_str().contains("**/*.rs"));
	}

	#[test]
	fn pure_rust_event_folder_projects_portable_workspace_and_lossless_answers() {
		let dir = tempfile::tempdir().expect("tempdir");
		let intent = dir.path().join("aidlcx/active/261222-payments-retry");
		fs::create_dir_all(intent.join("events")).unwrap();
		fs::create_dir_all(intent.join("construction/units/U1")).unwrap();

		fs::write(
			intent.join("intent.json"),
			r#"{
				"uuid": "01941234-0000-7000-8000-000000000001",
				"id": "261222-payments-retry",
				"title": "Idempotent Payments Retry",
				"scope": "build",
				"visibility": "team",
				"createdBy": "alice@rbc.com",
				"repos": ["orders-api", "orders-ui"]
			}"#,
		)
		.unwrap();

		fs::write(
			intent.join("events/alice-laptop1.jsonl"),
			concat!(
				"{\"eventId\":\"e1\",\"seq\":1,\"epoch\":1,\"type\":\"INTENT_CREATED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:00:00Z\",\"payload\":{\"phase\":\"inception\",\"stage\":\"2.4\"}}\n",
				"{\"eventId\":\"e2\",\"seq\":2,\"epoch\":1,\"type\":\"PHASE_CHANGED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T10:00:00Z\",\"payload\":{\"toPhase\":\"construction\",\"stage\":\"3.1\"}}\n",
				"{\"eventId\":\"e3\",\"seq\":3,\"epoch\":1,\"type\":\"UNIT_DEFINED\",\"unitId\":\"U1\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T10:05:00Z\",\"payload\":{\"unitId\":\"U1\",\"title\":\"Retry Backoff Engine\",\"repos\":[\"orders-api\"]}}\n",
				"{\"eventId\":\"e4\",\"seq\":4,\"epoch\":1,\"type\":\"GATE_OPENED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T10:10:00Z\",\"payload\":{\"gateId\":\"spec-lock\",\"kind\":\"formal_second_reviewer\",\"artifactTreeSha\":\"abcdef1234567890abcdef\"}}\n"
			),
		)
		.unwrap();

		fs::write(
			intent.join("construction/units/U1/code-binding.json"),
			r#"{"unitId":"U1","repos":["orders-api"],"dirtyLocalChanges":true,"dirtyFileCount":2,"branch":"intent/payments-retry-u1"}"#,
		)
		.unwrap();

		let qfile = intent.join("inception-questions.md");
		fs::write(
			&qfile,
			"# Questions\n\n## Q1: Backoff strategy\n- Full jitter 60%\n- Fixed 250ms\n[Answer]: \n\nKeep trailing note intact.\n",
		)
		.unwrap();

		let snap = project_workspace(dir.path());
		assert!(snap.found_on_disk);
		assert_eq!(snap.team_workspace.intents.len(), 1);
		let card = &snap.team_workspace.intents[0];
		assert_eq!(card.intent_id, "261222-payments-retry");
		assert_eq!(card.phase, crate::model::PhaseId::Construction);
		assert_eq!(card.ownership_mode, crate::model::TeamOwnershipMode::PerUnit);
		assert_eq!(card.units.len(), 1);
		assert!(card.dirty_code_warning);
		assert_eq!(snap.team_workspace.attention.open_gates, 1);
		assert_eq!(snap.team_workspace.attention.unclaimed_units, 1);
		assert!(BusinessCopy::try_new(card.role_copy.business.as_str()).is_ok());

		// Lossless [Answer]: patching preserves surrounding content verbatim
		lossless_patch_answer(&qfile, "Q1", "Full jitter 60%").unwrap();
		let patched = fs::read_to_string(&qfile).unwrap();
		assert!(patched.contains("[Answer]: Full jitter 60%\n"));
		assert!(patched.contains("Keep trailing note intact.\n"));
	}

	#[test]
	fn zero_port_stdio_bridge_enforces_observer_read_only_and_executes_real_ndjson_roundtrip() {
		let dir = tempfile::tempdir().expect("tempdir");

		// 1. Read-only observer fails closed on mutating commands
		let ro = StdioBridge::new(dir.path(), WriteMode::ReadOnlyObserver);
		let err = ro
			.execute(&AidlcxCommand::ClaimUnit {
				intent_id:         String::from("261222-pay"),
				unit_id:           String::from("U1"),
				expected_revision: 1,
				expected_epoch:    1,
			})
			.unwrap_err();
		assert!(matches!(err, BridgeError::ReadOnlyObserver));

		// 2. Real zero-port stdin/stdout NDJSON child process round-trip (zero mocks!)
		let bridge = StdioBridge::with_command(
			dir.path(),
			WriteMode::InteractiveWrite,
			vec![
				String::from("python3"),
				String::from("-c"),
				String::from(
					"import sys,json; req=json.loads(sys.stdin.readline()); print(json.dumps({'ok':True,'message':'claimed '+req['unit_id'],'new_epoch':req['expected_epoch']+1,'stale_epoch':False,'checkout_plan':None}))",
				),
			],
		);
		let resp = bridge
			.execute(&AidlcxCommand::ClaimUnit {
				intent_id:         String::from("261222-pay"),
				unit_id:           String::from("U1"),
				expected_revision: 1,
				expected_epoch:    2,
			})
			.expect("stdio ndjson roundtrip");
		assert!(resp.ok);
		assert_eq!(resp.message, "claimed U1");
		assert_eq!(resp.new_epoch, Some(3));
	}

	#[test]
	fn spec_simulator_and_desk_killswitch_are_deterministic() {
		let calm = SpecSimulatorParams {
			client_count:        50,
			backoff_base_ms:     400,
			jitter_pct:          85,
			max_retries:         3,
			circuit_breaker_pct: 15,
		}
		.evaluate();
		assert!(calm.probes[0].passed);
		assert!(calm.breaker_healthy);

		let storm = SpecSimulatorParams {
			client_count:        120,
			backoff_base_ms:     50,
			jitter_pct:          0,
			max_retries:         5,
			circuit_breaker_pct: 15,
		}
		.evaluate();
		assert!(!storm.probes[0].passed);
		assert!(!storm.breaker_healthy);

		let mut desk = DeskState::default();
		assert_eq!(desk.toggle_kill_switch("sig-uk-gilt-5y"), Some(true));
		assert!(desk.signals[1].kill_switch_halted);
		let wish = desk.add_voice_wish("UK-LDN", "UK-GILT-5Y", "Add 90s cooldown");
		assert_eq!(wish.id, "VW-02");
		assert_eq!(desk.intake_queue[0].transcript, "Add 90s cooldown");

		let clones = desk.clone_zero_data_blueprint("EU-FRA");
		assert_eq!(clones, 2);
		assert!(desk.data_river.iter().all(|n| n.health == "live"));
	}

	#[test]
	fn reference_preview_click_to_steer_and_atomic_checkout_preserve_charter_invariants() {
		let dir = tempfile::tempdir().expect("tempdir");
		let snap = crate::fold::reference_preview(dir.path());
		// Zero Invention on Disk: preview never writes files and reports found_on_disk == false
		assert!(!snap.found_on_disk);
		assert!(!dir.path().join("aidlcx").exists());
		assert_eq!(snap.team_workspace.intents.len(), 4);
		assert_eq!(snap.unit_dag.len(), 4);

		// Every intent card's Business Lens copy passes fail-closed jargon validation
		for card in &snap.team_workspace.intents {
			assert!(BusinessCopy::try_new(card.role_copy.business.as_str()).is_ok());
		}

		// QuotedArtifact formats a structured Click-4 prompt
		let locked = SpecSimulatorParams::default().to_locked_artifact("CA-TOR");
		let prompt = locked.to_click4_prompt("Apply locked jitter curve to Unit U2");
		assert!(prompt.contains("QuotedArtifact"));
		assert!(prompt.contains("entity=CA-TOR"));
		assert!(prompt.contains("Apply locked jitter curve to Unit U2"));

		// Atomic Unit Checkout builds a deterministic linked-worktree plan targeting `harness`
		let plan = StdioBridge::build_atomic_checkout_plan(
			dir.path(),
			"261222-payments-retry",
			"U3",
			vec![String::from("desk-spec-ui")],
			3,
		);
		assert_eq!(plan.agent_command, "harness");
		assert_eq!(plan.new_epoch, 3);
		assert!(plan.worktree_path.contains("261222-payments-retry-U3"));
	}

	#[test]
	fn following_an_intent_derives_its_own_stages_units_and_ask() {
		let dir = tempfile::tempdir().expect("tempdir");
		let mut snap = crate::fold::reference_preview(dir.path());
		assert!(!snap.follow("no-such-intent"));
		assert_eq!(snap.unit_dag.len(), 4);

		assert!(snap.follow("261218-solace-lmd-scoring"));
		let running: Vec<&str> = snap
			.stages
			.iter()
			.filter(|s| matches!(s.marker, StageMarker::Active | StageMarker::AwaitingApproval))
			.map(|s| s.number.as_str())
			.collect();
		assert_eq!(running, ["2.5"]);
		assert!(snap.unit_dag.is_empty());
		assert_eq!(
			snap.active_directive.as_ref().and_then(|d| d.ask_type),
			Some(AskType::GuardRecovery)
		);

		// Finished: every stage behind it, nothing left to ask.
		assert!(snap.follow("261210-lei-firm-group-recall"));
		assert!(
			snap
				.stages
				.iter()
				.all(|s| s.marker == StageMarker::Completed)
		);
		assert!(snap.active_directive.is_none());
	}
}
