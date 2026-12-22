//! `Solace` Event Mesh / `Bloomberg` IB Feed Adapter & 7 AM Stale-Feed Safety
//! Circuit Breaker.
//!
//! Enforces two hard operational safeguards on every live desk stream event:
//! 1. **Legal-Entity Ring-Fence DLP:** invokes
//!    [`EffectivePolicy::is_clipboard_transfer_allowed`] between the incoming
//!    message's `entity` and the workstation's `desk_entity` so cross-entity
//!    chatter (e.g. `UK-LDN` -> `EU-FRA`) is rejected fail-closed.
//! 2. **7 AM Stale-Feed Circuit Breaker ([`StaleFeedBreaker`]):** tracks
//!    per-feed transport lag against `max_lag_ms` (default `1500ms`) and
//!    heartbeat freshness; trips fail-closed ([`BreakerState::Tripped`]) on lag
//!    spikes or stale gaps so traders never act on stale market colour.

use std::{collections::BTreeMap, io::BufRead};

use aiden_policy::{EffectivePolicy, PolicyDecision};
use serde::{Deserialize, Serialize};

/// Default maximum permitted feed transport lag (`1500ms`) before tripping the
/// 7 AM stale-feed safety breaker.
pub const DEFAULT_MAX_LAG_MS: i64 = 1_500;
/// Default maximum gap (`30_000ms`) between consecutive feed heartbeats or
/// messages before tripping fail-closed.
pub const DEFAULT_HEARTBEAT_TIMEOUT_MS: i64 = 30_000;

/// Single inbound `Solace` / `Bloomberg` IB feed event serialized as `NDJSON`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolaceFeedMessage {
	/// `Solace` mesh topic (e.g. `BBGIB/V1/ROOM/RM-THAMES-GILT-01/POST`).
	pub topic:              String,
	/// Originating legal-entity ring-fence code (e.g. `UK-LDN`, `EU-FRA`,
	/// `CA-TOR`).
	pub entity:             String,
	/// Market liquidity bucket (e.g. `GILT_10Y`, `BUND_10Y`, `UST_5Y`).
	pub bucket:             String,
	/// Counterparty sender firm string from the feed header.
	pub sender_firm:        String,
	/// Source publish timestamp in Unix epoch milliseconds.
	pub published_epoch_ms: i64,
	/// Local receipt timestamp in Unix epoch milliseconds.
	pub received_epoch_ms:  i64,
	/// Short preview text of the feed payload.
	pub body_preview:       String,
}

impl SolaceFeedMessage {
	/// Observed feed transport lag (`received_epoch_ms - published_epoch_ms`).
	#[must_use]
	pub const fn lag_ms(&self) -> i64 {
		self
			.received_epoch_ms
			.saturating_sub(self.published_epoch_ms)
	}
}

/// Fail-closed operational state of [`StaleFeedBreaker`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BreakerState {
	/// Feed lag and heartbeats are within institutional thresholds.
	Healthy,
	/// Circuit breaker tripped fail-closed; all further events are rejected
	/// until an operator explicitly resets the breaker.
	Tripped {
		/// Human-readable reason for tripping.
		reason:              String,
		/// Timestamp (Unix epoch ms) when the breaker tripped.
		tripped_at_epoch_ms: i64,
		/// Observed lag or stale gap in milliseconds.
		observed_lag_ms:     i64,
	},
}

/// Errors returned fail-closed by [`StaleFeedBreaker`] and stream ingestion.
#[derive(Debug, thiserror::Error)]
pub enum SolaceError {
	/// The breaker is already in [`BreakerState::Tripped`].
	#[error("7 AM stale-feed breaker is TRIPPED (since {tripped_at_epoch_ms}): {reason}")]
	BreakerTripped {
		/// Original trip reason.
		reason:              String,
		/// Trip timestamp in epoch milliseconds.
		tripped_at_epoch_ms: i64,
	},
	/// Message transport lag exceeded `max_lag_ms`, tripping the breaker.
	#[error(
		"feed lag {lag_ms}ms on topic '{topic}' exceeded max_lag_ms={max_lag_ms}ms; breaker tripped \
		 fail-closed"
	)]
	LagThresholdExceeded {
		/// Feed topic that exceeded the threshold.
		topic:      String,
		/// Observed lag in milliseconds.
		lag_ms:     i64,
		/// Configured maximum lag threshold in milliseconds.
		max_lag_ms: i64,
	},
	/// Heartbeat gap exceeded `heartbeat_timeout_ms`, tripping the breaker.
	#[error(
		"stale feed heartbeat gap {gap_ms}ms exceeded timeout {timeout_ms}ms; breaker tripped \
		 fail-closed"
	)]
	StaleHeartbeatGap {
		/// Observed silence gap in milliseconds.
		gap_ms:     i64,
		/// Configured maximum heartbeat timeout in milliseconds.
		timeout_ms: i64,
	},
	/// Cross-entity transfer violated
	/// [`EffectivePolicy::is_clipboard_transfer_allowed`].
	#[error("entity ring-fence DLP rejected message ({source_entity} -> {target_entity}): {reason}")]
	EntityRingFenceDenied {
		/// Incoming message entity.
		source_entity: String,
		/// Local workstation desk entity.
		target_entity: String,
		/// Policy audit reason.
		reason:        String,
		/// Whether enforced by a Tier-1 MDM lock.
		locked_by_mdm: bool,
	},
	/// Reset attempted without an explicit operator identity.
	#[error("breaker reset requires a non-empty operator_id for audit accountability")]
	MissingOperatorId,
	/// Underlying stream I/O error.
	#[error("Solace stream I/O error: {0}")]
	Io(#[from] std::io::Error),
}

/// Accepted feed message accompanied by measured lag and outbound redaction
/// count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestedFeedEvent {
	/// Accepted message (with `body_preview` scrubbed through outbound
	/// redaction).
	pub message:         SolaceFeedMessage,
	/// Measured end-to-end transport lag in milliseconds.
	pub lag_ms:          i64,
	/// Number of sensitive tokens scrubbed from `body_preview`.
	pub redacted_tokens: usize,
}

/// Record of a rejected `NDJSON` frame during
/// [`StaleFeedBreaker::ingest_from_reader`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedFeedLine {
	/// 1-based line number in the `NDJSON` stream.
	pub line:   usize,
	/// Machine-readable rejection category (`ring_fence_denied`,
	/// `breaker_tripped`, `lag_exceeded`, `stale_gap`, `parse_error`).
	pub kind:   String,
	/// Detailed diagnostic message.
	pub reason: String,
}

/// Summary returned by [`StaleFeedBreaker::ingest_from_reader`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamIngestSummary {
	/// Events that passed ring-fence DLP and lag checks.
	pub accepted:          Vec<IngestedFeedEvent>,
	/// Events rejected by ring-fence DLP, breaker trip, or malformed `JSON`.
	pub rejected:          Vec<RejectedFeedLine>,
	/// `true` when the breaker tripped or was already tripped during ingestion.
	pub halted_by_breaker: bool,
	/// Final [`BreakerState`] after processing the stream.
	pub breaker_state:     BreakerState,
}

/// Per-feed lag monitor, heartbeat watchdog, and legal-entity ring-fence guard.
#[derive(Clone, Debug)]
pub struct StaleFeedBreaker {
	desk_entity:               String,
	max_lag_ms:                i64,
	heartbeat_timeout_ms:      i64,
	state:                     BreakerState,
	last_heartbeat_epoch_ms:   Option<i64>,
	per_feed_max_lag_ms:       BTreeMap<String, i64>,
	ingested_count:            u64,
	rejected_ring_fence_count: u64,
	tripped_events_count:      u64,
}

impl StaleFeedBreaker {
	/// Creates a healthy breaker bound to `desk_entity` with default `1500ms`
	/// max lag and `30_000ms` heartbeat timeout.
	#[must_use]
	pub fn new(desk_entity: impl Into<String>) -> Self {
		Self {
			desk_entity:               desk_entity.into().trim().to_ascii_uppercase(),
			max_lag_ms:                DEFAULT_MAX_LAG_MS,
			heartbeat_timeout_ms:      DEFAULT_HEARTBEAT_TIMEOUT_MS,
			state:                     BreakerState::Healthy,
			last_heartbeat_epoch_ms:   None,
			per_feed_max_lag_ms:       BTreeMap::new(),
			ingested_count:            0,
			rejected_ring_fence_count: 0,
			tripped_events_count:      0,
		}
	}

	/// Overrides the maximum permitted transport lag in milliseconds.
	#[must_use]
	pub const fn with_max_lag_ms(mut self, max_lag_ms: i64) -> Self {
		self.max_lag_ms = if max_lag_ms > 0 { max_lag_ms } else { 1 };
		self
	}

	/// Overrides the maximum permitted heartbeat silence gap in milliseconds.
	#[must_use]
	pub const fn with_heartbeat_timeout_ms(mut self, timeout_ms: i64) -> Self {
		self.heartbeat_timeout_ms = if timeout_ms > 0 { timeout_ms } else { 1 };
		self
	}

	/// Local desk legal-entity code enforced on every inbound message.
	#[must_use]
	pub fn desk_entity(&self) -> &str {
		&self.desk_entity
	}

	/// Configured maximum permitted transport lag in milliseconds.
	#[must_use]
	pub const fn max_lag_ms(&self) -> i64 {
		self.max_lag_ms
	}

	/// Configured heartbeat timeout in milliseconds.
	#[must_use]
	pub const fn heartbeat_timeout_ms(&self) -> i64 {
		self.heartbeat_timeout_ms
	}

	/// Current operational [`BreakerState`].
	#[must_use]
	pub const fn state(&self) -> &BreakerState {
		&self.state
	}

	/// Returns `true` when the breaker has tripped fail-closed.
	#[must_use]
	pub const fn is_tripped(&self) -> bool {
		matches!(self.state, BreakerState::Tripped { .. })
	}

	/// Highest observed transport lag (ms) per feed topic.
	#[must_use]
	pub const fn per_feed_max_lag_ms(&self) -> &BTreeMap<String, i64> {
		&self.per_feed_max_lag_ms
	}

	/// Count of accepted messages.
	#[must_use]
	pub const fn ingested_count(&self) -> u64 {
		self.ingested_count
	}

	/// Count of messages blocked by legal-entity ring-fence DLP.
	#[must_use]
	pub const fn rejected_ring_fence_count(&self) -> u64 {
		self.rejected_ring_fence_count
	}

	/// Count of messages that tripped or encountered a tripped breaker.
	#[must_use]
	pub const fn tripped_events_count(&self) -> u64 {
		self.tripped_events_count
	}

	/// Records a feed mesh heartbeat and trips fail-closed if the silence gap
	/// since the prior heartbeat exceeded `heartbeat_timeout_ms`.
	pub fn record_heartbeat(&mut self, now_epoch_ms: i64) -> Result<(), SolaceError> {
		if let BreakerState::Tripped { reason, tripped_at_epoch_ms, .. } = &self.state {
			return Err(SolaceError::BreakerTripped {
				reason:              reason.clone(),
				tripped_at_epoch_ms: *tripped_at_epoch_ms,
			});
		}
		if let Some(prev) = self.last_heartbeat_epoch_ms {
			let gap_ms = now_epoch_ms.saturating_sub(prev);
			if gap_ms > self.heartbeat_timeout_ms {
				self.trip(
					format!("stale heartbeat gap {gap_ms}ms > {}ms", self.heartbeat_timeout_ms),
					now_epoch_ms,
					gap_ms,
				);
				return Err(SolaceError::StaleHeartbeatGap {
					gap_ms,
					timeout_ms: self.heartbeat_timeout_ms,
				});
			}
		}
		self.last_heartbeat_epoch_ms = Some(now_epoch_ms);
		Ok(())
	}

	/// Evaluates whether the feed has gone stale as of `now_epoch_ms` without
	/// advancing the heartbeat timestamp.
	pub fn check_staleness(&mut self, now_epoch_ms: i64) -> Result<(), SolaceError> {
		if let BreakerState::Tripped { reason, tripped_at_epoch_ms, .. } = &self.state {
			return Err(SolaceError::BreakerTripped {
				reason:              reason.clone(),
				tripped_at_epoch_ms: *tripped_at_epoch_ms,
			});
		}
		if let Some(prev) = self.last_heartbeat_epoch_ms {
			let gap_ms = now_epoch_ms.saturating_sub(prev);
			if gap_ms > self.heartbeat_timeout_ms {
				self.trip(
					format!("stale heartbeat gap {gap_ms}ms > {}ms", self.heartbeat_timeout_ms),
					now_epoch_ms,
					gap_ms,
				);
				return Err(SolaceError::StaleHeartbeatGap {
					gap_ms,
					timeout_ms: self.heartbeat_timeout_ms,
				});
			}
		}
		Ok(())
	}

	/// Explicitly resets a tripped breaker after operator acknowledgement.
	pub fn reset(&mut self, operator_id: &str, now_epoch_ms: i64) -> Result<(), SolaceError> {
		if operator_id.trim().is_empty() {
			return Err(SolaceError::MissingOperatorId);
		}
		self.state = BreakerState::Healthy;
		self.last_heartbeat_epoch_ms = Some(now_epoch_ms);
		Ok(())
	}

	/// Evaluates a single [`SolaceFeedMessage`] against the circuit breaker,
	/// legal-entity ring-fence DLP policy, heartbeat freshness, and lag cap.
	pub fn ingest_message(
		&mut self,
		mut msg: SolaceFeedMessage,
		policy: &EffectivePolicy,
	) -> Result<IngestedFeedEvent, SolaceError> {
		// 1. Fail-closed if already tripped
		if let BreakerState::Tripped { reason, tripped_at_epoch_ms, .. } = &self.state {
			self.tripped_events_count += 1;
			return Err(SolaceError::BreakerTripped {
				reason:              reason.clone(),
				tripped_at_epoch_ms: *tripped_at_epoch_ms,
			});
		}

		// 2. Legal-entity ring-fence DLP check via EffectivePolicy
		let decision = policy.is_clipboard_transfer_allowed(&msg.entity, &self.desk_entity);
		if let PolicyDecision::Denied { reason, locked_by_mdm } = decision {
			self.rejected_ring_fence_count += 1;
			return Err(SolaceError::EntityRingFenceDenied {
				source_entity: msg.entity,
				target_entity: self.desk_entity.clone(),
				reason,
				locked_by_mdm,
			});
		}

		// 3. Stale heartbeat gap check
		if let Some(prev) = self.last_heartbeat_epoch_ms {
			let gap_ms = msg.received_epoch_ms.saturating_sub(prev);
			if gap_ms > self.heartbeat_timeout_ms {
				self.tripped_events_count += 1;
				self.trip(
					format!(
						"stale gap {gap_ms}ms on topic '{}' > {}ms",
						msg.topic, self.heartbeat_timeout_ms
					),
					msg.received_epoch_ms,
					gap_ms,
				);
				return Err(SolaceError::StaleHeartbeatGap {
					gap_ms,
					timeout_ms: self.heartbeat_timeout_ms,
				});
			}
		}

		// 4. Transport lag check against max_lag_ms (default 1500ms)
		let lag_ms = msg.lag_ms();
		self
			.per_feed_max_lag_ms
			.entry(msg.topic.clone())
			.and_modify(|max_seen| {
				if lag_ms > *max_seen {
					*max_seen = lag_ms;
				}
			})
			.or_insert(lag_ms);

		if lag_ms > self.max_lag_ms {
			self.tripped_events_count += 1;
			self.trip(
				format!("lag {lag_ms}ms on topic '{}' exceeded {}ms", msg.topic, self.max_lag_ms),
				msg.received_epoch_ms,
				lag_ms,
			);
			return Err(SolaceError::LagThresholdExceeded {
				topic: msg.topic,
				lag_ms,
				max_lag_ms: self.max_lag_ms,
			});
		}

		// 5. Scrub sensitive tokens from body_preview
		let redacted = policy.redact_outbound(&msg.body_preview);
		msg.body_preview = redacted.text;

		self.last_heartbeat_epoch_ms = Some(msg.received_epoch_ms);
		self.ingested_count += 1;

		Ok(IngestedFeedEvent { message: msg, lag_ms, redacted_tokens: redacted.redacted_count })
	}

	/// Ingests newline-delimited `JSON` (`NDJSON`) [`SolaceFeedMessage`] frames
	/// from any [`BufRead`] source (e.g. a real loopback `TcpStream`).
	///
	/// Cross-entity frames are rejected without tripping the feed-health
	/// breaker; lag spikes or stale gaps trip the breaker fail-closed and cause
	/// all subsequent frames in the stream to be rejected.
	pub fn ingest_from_reader<R: BufRead>(
		&mut self,
		mut reader: R,
		policy: &EffectivePolicy,
	) -> Result<StreamIngestSummary, SolaceError> {
		let mut accepted = Vec::new();
		let mut rejected = Vec::new();
		let mut buf = String::new();
		let mut lineno = 0usize;

		loop {
			buf.clear();
			let read = reader.read_line(&mut buf)?;
			if read == 0 {
				break;
			}
			lineno += 1;
			let trimmed = buf.trim();
			if trimmed.is_empty() {
				continue;
			}
			let msg: SolaceFeedMessage = match serde_json::from_str(trimmed) {
				Ok(parsed) => parsed,
				Err(err) => {
					rejected.push(RejectedFeedLine {
						line:   lineno,
						kind:   String::from("parse_error"),
						reason: err.to_string(),
					});
					continue;
				},
			};

			match self.ingest_message(msg, policy) {
				Ok(event) => accepted.push(event),
				Err(err) => {
					let kind = match &err {
						SolaceError::EntityRingFenceDenied { .. } => "ring_fence_denied",
						SolaceError::LagThresholdExceeded { .. } => "lag_exceeded",
						SolaceError::StaleHeartbeatGap { .. } => "stale_gap",
						SolaceError::BreakerTripped { .. } => "breaker_tripped",
						SolaceError::MissingOperatorId => "missing_operator",
						SolaceError::Io(_) => "io_error",
					};
					rejected.push(RejectedFeedLine {
						line:   lineno,
						kind:   String::from(kind),
						reason: err.to_string(),
					});
				},
			}
		}

		Ok(StreamIngestSummary {
			accepted,
			rejected,
			halted_by_breaker: self.is_tripped(),
			breaker_state: self.state.clone(),
		})
	}

	fn trip(&mut self, reason: String, tripped_at_epoch_ms: i64, observed_lag_ms: i64) {
		self.state = BreakerState::Tripped { reason, tripped_at_epoch_ms, observed_lag_ms };
	}
}

#[cfg(test)]
mod tests {
	use std::{
		io::{BufReader, Write as _},
		net::{Shutdown, TcpListener, TcpStream},
	};

	use super::*;

	fn msg(entity: &str, pub_ms: i64, recv_ms: i64, body: &str) -> SolaceFeedMessage {
		SolaceFeedMessage {
			topic:              format!("SOLACE/RATES/{entity}/RFQ"),
			entity:             entity.to_owned(),
			bucket:             String::from("GILT_10Y"),
			sender_firm:        String::from("THAMES LDI"),
			published_epoch_ms: pub_ms,
			received_epoch_ms:  recv_ms,
			body_preview:       body.to_owned(),
		}
	}

	#[test]
	fn real_loopback_tcp_stream_enforces_ring_fence_and_trips_on_high_lag() {
		let policy = EffectivePolicy::default();
		let mut breaker = StaleFeedBreaker::new("EU-FRA");

		// Prepare real OS kernel loopback TCP listener + client on 127.0.0.1:0
		let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
		let addr = listener.local_addr().expect("local addr");
		let client = TcpStream::connect(addr).expect("connect loopback");
		let (mut server, _) = listener.accept().expect("accept loopback");

		let base_ms: i64 = 1_796_626_800_000; // 2026-12-07T07:00:00Z
		let frames = [
			// 1. Healthy EU-FRA frame (120ms lag) -> ACCEPTED
			msg("EU-FRA", base_ms, base_ms + 120, "25mm 10y bunds bid"),
			// 2. Cross-entity UK-LDN -> EU-FRA frame -> RING-FENCE REJECTED
			msg("UK-LDN", base_ms + 200, base_ms + 280, "uk gilt axe confidential"),
			// 3. Zero-Data Blueprint -> EU-FRA frame -> ALLOWED by policy
			msg("ZERO-DATA-BLUEPRINT", base_ms + 400, base_ms + 500, "anonymized curve template"),
			// 4. 7 AM lag spike (2400ms > 1500ms) -> TRIPS BREAKER FAIL-CLOSED
			msg("EU-FRA", base_ms + 1_000, base_ms + 3_400, "stale delayed axe"),
			// 5. Subsequent low-lag frame after trip -> REJECTED FAIL-CLOSED
			msg("EU-FRA", base_ms + 4_000, base_ms + 4_050, "fresh frame blocked while tripped"),
		];

		for frame in &frames {
			let line = serde_json::to_string(frame).expect("serialize frame");
			writeln!(server, "{line}").expect("write tcp frame");
		}
		server
			.shutdown(Shutdown::Write)
			.expect("shutdown tcp write");
		drop(server);

		let summary = breaker
			.ingest_from_reader(BufReader::new(client), &policy)
			.expect("ingest loopback tcp");

		assert_eq!(summary.accepted.len(), 2);
		assert_eq!(summary.accepted[0].message.entity, "EU-FRA");
		assert_eq!(summary.accepted[0].lag_ms, 120);
		assert_eq!(summary.accepted[1].message.entity, "ZERO-DATA-BLUEPRINT");

		assert_eq!(summary.rejected.len(), 3);
		assert_eq!(summary.rejected[0].kind, "ring_fence_denied");
		assert_eq!(summary.rejected[1].kind, "lag_exceeded");
		assert_eq!(summary.rejected[2].kind, "breaker_tripped");
		assert!(summary.halted_by_breaker);
		assert!(breaker.is_tripped());
		assert_eq!(breaker.rejected_ring_fence_count(), 1);
		assert_eq!(breaker.tripped_events_count(), 2);

		// Reset requires explicit operator identity
		assert!(matches!(breaker.reset("  ", base_ms + 5_000), Err(SolaceError::MissingOperatorId)));
		breaker
			.reset("desk-ops-ldn-01", base_ms + 5_000)
			.expect("operator reset");
		assert!(!breaker.is_tripped());
	}

	#[test]
	fn stale_heartbeat_gap_trips_breaker_fail_closed() {
		let mut breaker = StaleFeedBreaker::new("CA-TOR").with_heartbeat_timeout_ms(5_000);
		breaker
			.record_heartbeat(1_000_000)
			.expect("initial heartbeat");
		breaker
			.record_heartbeat(1_003_000)
			.expect("healthy heartbeat");

		let err = breaker.check_staleness(1_009_000);
		assert!(matches!(err, Err(SolaceError::StaleHeartbeatGap { gap_ms: 6_000, .. })));
		assert!(breaker.is_tripped());
	}

	#[test]
	fn outbound_secret_redaction_and_malformed_ndjson_handling() {
		let policy = EffectivePolicy::default();
		let mut breaker = StaleFeedBreaker::new("UK-LDN");
		let base_ms: i64 = 1_796_626_800_000;

		let secret_msg = msg(
			"UK-LDN",
			base_ms,
			base_ms + 80,
			"quote bearer=Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 path=/Users/trader/book.csv",
		);
		let stream = format!(
			"{{\"not_a_valid_message\":true}}\n{}\n",
			serde_json::to_string(&secret_msg).unwrap()
		);
		let summary = breaker
			.ingest_from_reader(BufReader::new(stream.as_bytes()), &policy)
			.expect("ingest reader");

		assert_eq!(summary.rejected.len(), 1);
		assert_eq!(summary.rejected[0].kind, "parse_error");
		assert_eq!(summary.accepted.len(), 1);
		assert_eq!(summary.accepted[0].redacted_tokens, 2);
		assert!(
			!summary.accepted[0]
				.message
				.body_preview
				.contains("eyJhbGci")
		);
		assert!(
			summary.accepted[0]
				.message
				.body_preview
				.contains("$HOME/book.csv")
		);
		assert!(!summary.halted_by_breaker);
	}
}
