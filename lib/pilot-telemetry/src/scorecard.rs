//! Safety-constrained Phase 4 Pilot Scorecard aggregation and fail-closed
//! Bun-free cutover gate evaluation.

use aiden_policy::EffectivePolicy;
use serde::{Deserialize, Serialize};

use crate::metrics::{PilotEvent, PilotPod, PilotTelemetryRecord, build_chained_records};

/// Minimum passing bare-Git `TCK` drills required before authorizing Bun-free
/// cutover from the Artifactory TypeScript reference engine.
pub const MIN_SHADOW_PARITY_DRILLS: usize = 6;

/// Aggregated quantitative Phase 4 pilot productivity, governance, signal
/// truthfulness, shadow parity, and `DLP` safety scorecard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PilotScorecard {
	/// Median elapsed hours from insight to locked specification under Aiden
	/// Studio.
	pub median_insight_to_spec_hours:   f64,
	/// Median pre-pilot baseline hours for comparable specifications.
	pub baseline_insight_to_spec_hours: f64,
	/// Percentage lead-time compression `((baseline - actual) / baseline) *
	/// 100`.
	pub lead_time_compression_pct:      f64,
	/// Median formal second-reviewer gate turnaround in minutes.
	pub median_gate_turnaround_minutes: f64,
	/// Count of author self-approval attempts intercepted fail-closed.
	pub self_approval_attempts_blocked: usize,
	/// Percentage of `RegressionCheck` probes caught by `TS-1` prior to release.
	pub ts1_regression_catch_rate_pct:  f64,
	/// Count of regressions that escaped into production (must be `0`).
	pub regression_escapes:             usize,
	/// Percentage of scored `LMD` signals achieving verified timing lift
	/// (`ci95_low > 0`).
	pub lmd_verified_timing_lift_pct:   f64,
	/// Mean held-out timing information gain (`bits/RFQ`) across scored `LMD`
	/// signals.
	pub mean_timing_bits_per_rfq:       f64,
	/// Total passing bare-Git `TCK` shadow parity drills across recorded runs.
	pub shadow_parity_drills_passed:    usize,
	/// Total executed bare-Git `TCK` shadow parity drills across recorded runs.
	pub shadow_parity_drills_total:     usize,
	/// Total fold divergences detected against the TypeScript reference engine
	/// (must be `0`).
	pub shadow_parity_divergences:      usize,
	/// Effective shadow parity percentage (`100.0` iff all executed drills pass
	/// with `0` divergences).
	pub shadow_parity_pct:              f64,
	/// Count of cross-entity `DLP` violations blocked fail-closed.
	pub dlp_blocks:                     usize,
	/// Count of cross-entity `DLP` escapes (must be `0`).
	pub dlp_escapes:                    usize,
	/// Total telemetry events aggregated into this scorecard.
	pub total_events:                   usize,
	/// Count of `SpecLocked` events aggregated.
	pub spec_locks_count:               usize,
	/// Count of `GateReviewed` events aggregated.
	pub gates_reviewed_count:           usize,
	/// Count of `RegressionCheck` events aggregated.
	pub regression_checks_count:        usize,
	/// Count of `LmdSignalScored` events aggregated.
	pub lmd_signals_count:              usize,
	/// Count of `ShadowParityRun` events aggregated.
	pub shadow_runs_count:              usize,
	/// Count of `DlpEnforcement` events aggregated.
	pub dlp_checks_count:               usize,
	/// Count of events attributed to Pod 1 (`CoreEngineeringAidenCode`).
	pub pod1_events:                    usize,
	/// Count of events attributed to Pod 2 (`FrontOfficeAlphaDesk`).
	pub pod2_events:                    usize,
	/// Optional head `SHA-256` hash when aggregated from a verified hash-chained
	/// ledger.
	pub chain_head_hash:                Option<String>,
}

/// Fail-closed verdict governing transition from Shadow Mode to pure-Rust
/// Bun-free `AIDLCx` execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum CutoverVerdict {
	/// `100%` shadow parity (`>= 6` passing drills, `0` divergences), `0`
	/// regression or `DLP` escapes, and positive lead-time compression.
	ReadyForBunFreeCutover,
	/// Zero safety escapes occurred, but parity or productivity gates are not
	/// yet satisfied; remain in dual-engine Shadow Mode.
	HoldShadowMode {
		/// Exhaustive list of unmet cutover preconditions.
		blockers: Vec<String>,
	},
	/// One or more production regression escapes or legal-entity `DLP` escapes
	/// occurred; immediately halt rollout and execute rollback.
	RollbackRequired {
		/// Exhaustive list of safety violations requiring rollback.
		violations: Vec<String>,
	},
}

impl CutoverVerdict {
	/// Returns `true` strictly when Bun-free cutover is authorized.
	#[must_use]
	pub const fn is_ready(&self) -> bool {
		matches!(self, Self::ReadyForBunFreeCutover)
	}

	/// Returns `true` when safety violations mandate immediate rollback.
	#[must_use]
	pub const fn requires_rollback(&self) -> bool {
		matches!(self, Self::RollbackRequired { .. })
	}

	/// Canonical `snake_case` status string for CLI and JSON outputs.
	#[must_use]
	pub const fn as_str(&self) -> &'static str {
		match self {
			Self::ReadyForBunFreeCutover => "ready_for_bun_free_cutover",
			Self::HoldShadowMode { .. } => "hold_shadow_mode",
			Self::RollbackRequired { .. } => "rollback_required",
		}
	}
}

impl PilotScorecard {
	/// Aggregates a [`PilotScorecard`] from raw [`PilotEvent`] values.
	#[must_use]
	pub fn from_events(events: &[PilotEvent]) -> Self {
		let mut spec_hours = Vec::new();
		let mut baseline_hours = Vec::new();
		let mut gate_minutes = Vec::new();
		let mut self_approval_blocked = 0usize;

		let mut regression_checks = 0usize;
		let mut ts1_caught_count = 0usize;
		let mut regression_escapes = 0usize;

		let mut lmd_count = 0usize;
		let mut lmd_verified_count = 0usize;
		let mut lmd_bits_sum = 0.0f64;

		let mut shadow_runs = 0usize;
		let mut shadow_passed = 0usize;
		let mut shadow_total = 0usize;
		let mut shadow_divergences = 0usize;

		let mut dlp_checks = 0usize;
		let mut dlp_blocks = 0usize;
		let mut dlp_escapes = 0usize;

		let mut pod1_events = 0usize;
		let mut pod2_events = 0usize;

		for event in events {
			match event.pod() {
				Some(PilotPod::CoreEngineeringAidenCode) => pod1_events += 1,
				Some(PilotPod::FrontOfficeAlphaDesk) => pod2_events += 1,
				None => {},
			}
			match event {
				PilotEvent::SpecLocked { insight_to_spec_hours, baseline_hours: base, .. } => {
					spec_hours.push(*insight_to_spec_hours);
					baseline_hours.push(*base);
				},
				PilotEvent::GateReviewed {
					turnaround_minutes, self_approval_blocked: blocked, ..
				} => {
					gate_minutes.push(*turnaround_minutes);
					if *blocked {
						self_approval_blocked += 1;
					}
				},
				PilotEvent::RegressionCheck { ts1_caught, escaped_to_prod, .. } => {
					regression_checks += 1;
					if *ts1_caught {
						ts1_caught_count += 1;
					}
					if *escaped_to_prod {
						regression_escapes += 1;
					}
				},
				PilotEvent::LmdSignalScored {
					timing_bits_per_rfq, ci95_low, verified_lift, ..
				} => {
					lmd_count += 1;
					lmd_bits_sum += *timing_bits_per_rfq;
					// Fail-closed statistical truthfulness: require positive 95% CI
					// lower bound.
					if *verified_lift && *ci95_low > 0.0 {
						lmd_verified_count += 1;
					}
				},
				PilotEvent::ShadowParityRun { drills_passed, drills_total, divergences } => {
					shadow_runs += 1;
					shadow_passed += *drills_passed;
					shadow_total += *drills_total;
					shadow_divergences += *divergences;
				},
				PilotEvent::DlpEnforcement { blocked, escaped } => {
					dlp_checks += 1;
					if *blocked {
						dlp_blocks += 1;
					}
					if *escaped {
						dlp_escapes += 1;
					}
				},
			}
		}

		let median_spec = median(&spec_hours);
		let median_baseline = median(&baseline_hours);
		let lead_time_compression_pct = if median_baseline > 0.0 {
			((median_baseline - median_spec) / median_baseline) * 100.0
		} else {
			0.0
		};

		let median_gate_turnaround_minutes = median(&gate_minutes);

		let ts1_regression_catch_rate_pct = if regression_checks > 0 {
			(ts1_caught_count as f64 / regression_checks as f64) * 100.0
		} else {
			0.0
		};

		let lmd_verified_timing_lift_pct = if lmd_count > 0 {
			(lmd_verified_count as f64 / lmd_count as f64) * 100.0
		} else {
			0.0
		};
		let mean_timing_bits_per_rfq = if lmd_count > 0 {
			lmd_bits_sum / lmd_count as f64
		} else {
			0.0
		};

		let shadow_parity_pct = if shadow_total > 0 {
			let clean_drills = shadow_passed.saturating_sub(shadow_divergences);
			((clean_drills as f64 / shadow_total as f64) * 100.0).clamp(0.0, 100.0)
		} else {
			0.0
		};

		Self {
			median_insight_to_spec_hours: median_spec,
			baseline_insight_to_spec_hours: median_baseline,
			lead_time_compression_pct,
			median_gate_turnaround_minutes,
			self_approval_attempts_blocked: self_approval_blocked,
			ts1_regression_catch_rate_pct,
			regression_escapes,
			lmd_verified_timing_lift_pct,
			mean_timing_bits_per_rfq,
			shadow_parity_drills_passed: shadow_passed,
			shadow_parity_drills_total: shadow_total,
			shadow_parity_divergences: shadow_divergences,
			shadow_parity_pct,
			dlp_blocks,
			dlp_escapes,
			total_events: events.len(),
			spec_locks_count: spec_hours.len(),
			gates_reviewed_count: gate_minutes.len(),
			regression_checks_count: regression_checks,
			lmd_signals_count: lmd_count,
			shadow_runs_count: shadow_runs,
			dlp_checks_count: dlp_checks,
			pod1_events,
			pod2_events,
			chain_head_hash: None,
		}
	}

	/// Aggregates a [`PilotScorecard`] from verified hash-chained
	/// [`PilotTelemetryRecord`] entries and attaches the chain head hash.
	#[must_use]
	pub fn from_records(records: &[PilotTelemetryRecord]) -> Self {
		let events: Vec<PilotEvent> = records.iter().map(|r| r.event.clone()).collect();
		let mut card = Self::from_events(&events);
		card.chain_head_hash = records.last().map(|r| r.record_hash.clone());
		card
	}

	/// Evaluates the Bun-free cutover verdict for this scorecard.
	#[must_use]
	pub fn evaluate_cutover(&self) -> CutoverVerdict {
		evaluate_bun_cutover(self)
	}

	/// Returns the seeded realistic Day 61–90 RBC Pod 1 + Pod 2 pilot baseline
	/// ledger records (cryptographically hash-chained with `SHA-256`) used when
	/// no external `JSONL` ledger path is provided.
	#[must_use]
	pub fn rbc_pilot_baseline_records() -> Vec<PilotTelemetryRecord> {
		let policy = EffectivePolicy::default();
		let entries = rbc_pilot_baseline_entries();
		build_chained_records(&entries, &policy)
			.expect("static RBC Day 61-90 pilot baseline entries are valid")
	}

	/// Returns the seeded Day 61–90 Pod 1 + Pod 2 institutional pilot baseline
	/// scorecard for CLI and Governance UI evaluation when no external ledger is
	/// supplied.
	#[must_use]
	pub fn rbc_pilot_baseline() -> Self {
		let records = Self::rbc_pilot_baseline_records();
		Self::from_records(&records)
	}
}

/// Evaluates fail-closed readiness for cutting over from dual-engine Shadow
/// Mode to pure-Rust Bun-free `AIDLCx` execution.
///
/// # Rules
/// 1. Any `regression_escapes > 0` or `dlp_escapes > 0` returns
///    [`CutoverVerdict::RollbackRequired`].
/// 2. Any `shadow_parity_divergences > 0`, `shadow_parity_drills_passed < 6`,
///    sub-`100%` shadow parity, or non-positive `lead_time_compression_pct`
///    returns [`CutoverVerdict::HoldShadowMode`].
/// 3. Strictly `100%` shadow parity (`>= 6` passing drills, `0` divergences),
///    `0` escapes, and `lead_time_compression_pct > 0.0` returns
///    [`CutoverVerdict::ReadyForBunFreeCutover`].
#[must_use]
pub fn evaluate_bun_cutover(scorecard: &PilotScorecard) -> CutoverVerdict {
	let mut violations = Vec::new();
	if scorecard.regression_escapes > 0 {
		violations.push(format!(
			"{} production regression escape(s) recorded; zero escapes permitted",
			scorecard.regression_escapes
		));
	}
	if scorecard.dlp_escapes > 0 {
		violations.push(format!(
			"{} legal-entity ring-fence DLP escape(s) recorded; zero escapes permitted",
			scorecard.dlp_escapes
		));
	}
	if !violations.is_empty() {
		return CutoverVerdict::RollbackRequired { violations };
	}

	let mut blockers = Vec::new();
	if scorecard.shadow_parity_divergences > 0 {
		blockers.push(format!(
			"{} shadow parity divergence(s) detected against reference engine; 0 divergences required",
			scorecard.shadow_parity_divergences
		));
	}
	if scorecard.shadow_parity_drills_passed < MIN_SHADOW_PARITY_DRILLS {
		blockers.push(format!(
			"only {}/{} shadow parity drills passed; at least {MIN_SHADOW_PARITY_DRILLS} passing \
			 bare-Git TCK drills required",
			scorecard.shadow_parity_drills_passed, scorecard.shadow_parity_drills_total
		));
	}
	if scorecard.shadow_parity_drills_total == 0
		|| scorecard.shadow_parity_drills_passed < scorecard.shadow_parity_drills_total
		|| (scorecard.shadow_parity_pct - 100.0).abs() > 1e-9
	{
		blockers.push(format!(
			"shadow parity is {:.2}% ({}/{} drills, {} divergences); 100.00% parity required",
			scorecard.shadow_parity_pct,
			scorecard.shadow_parity_drills_passed,
			scorecard.shadow_parity_drills_total,
			scorecard.shadow_parity_divergences
		));
	}
	if !scorecard.lead_time_compression_pct.is_finite() || scorecard.lead_time_compression_pct <= 0.0
	{
		blockers.push(format!(
			"insight-to-spec lead-time compression is {:.2}%; positive compression (> 0%) required",
			scorecard.lead_time_compression_pct
		));
	}

	if !blockers.is_empty() {
		return CutoverVerdict::HoldShadowMode { blockers };
	}

	CutoverVerdict::ReadyForBunFreeCutover
}

fn median(values: &[f64]) -> f64 {
	if values.is_empty() {
		return 0.0;
	}
	let mut sorted = values.to_vec();
	sorted.sort_by(f64::total_cmp);
	let mid = sorted.len() / 2;
	if sorted.len() % 2 == 1 {
		sorted[mid]
	} else {
		f64::midpoint(sorted[mid - 1], sorted[mid])
	}
}

fn rbc_pilot_baseline_entries() -> Vec<(PilotEvent, Option<String>, String)> {
	vec![
		(
			PilotEvent::SpecLocked {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				insight_to_spec_hours: 7.5,
				baseline_hours:        36.0,
			},
			Some(String::from("Pod 1 core payments retry circuit-breaker spec sealed")),
			String::from("2026-12-01T14:15:00Z"),
		),
		(
			PilotEvent::SpecLocked {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("US-NYC"),
				insight_to_spec_hours: 9.0,
				baseline_hours:        44.0,
			},
			Some(String::from("Pod 1 internal gateway token-rotation architecture contract locked")),
			String::from("2026-12-04T16:30:00Z"),
		),
		(
			PilotEvent::SpecLocked {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("UK-LDN"),
				insight_to_spec_hours: 11.0,
				baseline_hours:        48.0,
			},
			Some(String::from("Pod 2 Gilt dealer RFQ sizing workflow spec locked in Aiden Workbench")),
			String::from("2026-12-06T11:20:00Z"),
		),
		(
			PilotEvent::SpecLocked {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("EU-FRA"),
				insight_to_spec_hours: 10.0,
				baseline_hours:        40.0,
			},
			Some(String::from("Pod 2 sovereign curve desk playbook locked via Zero-Data Blueprint")),
			String::from("2026-12-09T10:05:00Z"),
		),
		(
			PilotEvent::GateReviewed {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				turnaround_minutes:    18.0,
				self_approval_blocked: false,
			},
			Some(String::from("Second-reviewer SHA-256 architecture gate approved")),
			String::from("2026-12-02T15:00:00Z"),
		),
		(
			PilotEvent::GateReviewed {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("US-NYC"),
				turnaround_minutes:    24.0,
				self_approval_blocked: true,
			},
			Some(String::from(
				"Author self-approval blocked fail-closed; reassigned to peer reviewer",
			)),
			String::from("2026-12-05T17:10:00Z"),
		),
		(
			PilotEvent::GateReviewed {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("UK-LDN"),
				turnaround_minutes:    14.0,
				self_approval_blocked: false,
			},
			Some(String::from("Front-office desk MD risk gate signed via Executive Web Observer")),
			String::from("2026-12-07T09:45:00Z"),
		),
		(
			PilotEvent::GateReviewed {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("EU-FRA"),
				turnaround_minutes:    22.0,
				self_approval_blocked: true,
			},
			Some(String::from(
				"Self-approval intercepted on construction handoff; second reviewer signed",
			)),
			String::from("2026-12-10T13:25:00Z"),
		),
		(
			PilotEvent::RegressionCheck {
				pod:             PilotPod::CoreEngineeringAidenCode,
				ts1_caught:      true,
				escaped_to_prod: false,
			},
			Some(String::from(
				"TC-001 50-client HTTP 504 collision probe caught retry surge pre-merge",
			)),
			String::from("2026-12-08T18:00:00Z"),
		),
		(
			PilotEvent::RegressionCheck {
				pod:             PilotPod::CoreEngineeringAidenCode,
				ts1_caught:      true,
				escaped_to_prod: false,
			},
			Some(String::from(
				"TS-1 retry saturation circuit breaker caught pool exhaustion before ship",
			)),
			String::from("2026-12-11T19:20:00Z"),
		),
		(
			PilotEvent::RegressionCheck {
				pod:             PilotPod::FrontOfficeAlphaDesk,
				ts1_caught:      true,
				escaped_to_prod: false,
			},
			Some(String::from("7 AM Solace stale-feed circuit breaker tripped on >1500ms lag drill")),
			String::from("2026-12-12T07:04:00Z"),
		),
		(
			PilotEvent::RegressionCheck {
				pod:             PilotPod::FrontOfficeAlphaDesk,
				ts1_caught:      true,
				escaped_to_prod: false,
			},
			Some(String::from("PG17 single-count attribution guard blocked >1.0 double-counting")),
			String::from("2026-12-13T11:40:00Z"),
		),
		(
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("UK-LDN"),
				timing_bits_per_rfq: 0.048,
				ci95_low:            0.019,
				verified_lift:       true,
			},
			Some(String::from("10Y Gilt dealer IB stream passed H1 time-shift falsification")),
			String::from("2026-12-14T10:15:00Z"),
		),
		(
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("CA-TOR"),
				timing_bits_per_rfq: 0.036,
				ci95_low:            0.012,
				verified_lift:       true,
			},
			Some(String::from("GoC 5Y benchmark desk stream achieved verified timing lift")),
			String::from("2026-12-15T14:30:00Z"),
		),
		(
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("US-NYC"),
				timing_bits_per_rfq: 0.041,
				ci95_low:            0.015,
				verified_lift:       true,
			},
			Some(String::from("UST curve desk stream achieved verified timing lift")),
			String::from("2026-12-16T15:10:00Z"),
		),
		(
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("EU-FRA"),
				timing_bits_per_rfq: 0.004,
				ci95_low:            -0.009,
				verified_lift:       false,
			},
			Some(String::from("Static colour control rejected honestly by time-shift falsification")),
			String::from("2026-12-17T09:50:00Z"),
		),
		(
			PilotEvent::ShadowParityRun { drills_passed: 6, drills_total: 6, divergences: 0 },
			Some(String::from(
				"Day 70 shadow parity run: 6/6 bare-Git TCK drills matched reference fold",
			)),
			String::from("2026-12-18T16:00:00Z"),
		),
		(
			PilotEvent::ShadowParityRun { drills_passed: 6, drills_total: 6, divergences: 0 },
			Some(String::from(
				"Day 85 pre-cutover soak: 6/6 bare-Git TCK drills with zero divergences",
			)),
			String::from("2026-12-21T16:00:00Z"),
		),
		(
			PilotEvent::DlpEnforcement { blocked: true, escaped: false },
			Some(String::from(
				"Blocked UK-LDN to EU-FRA clipboard transfer; directed to Zero-Data Blueprint",
			)),
			String::from("2026-12-19T12:10:00Z"),
		),
		(
			PilotEvent::DlpEnforcement { blocked: true, escaped: false },
			Some(String::from("Blocked US-NYC to CA-TOR cross-entity handoff excerpt")),
			String::from("2026-12-20T14:45:00Z"),
		),
		(
			PilotEvent::DlpEnforcement { blocked: true, escaped: false },
			Some(String::from("Blocked unredacted cross-entity paste under Tier-1 MDM lock")),
			String::from("2026-12-21T11:30:00Z"),
		),
	]
}
