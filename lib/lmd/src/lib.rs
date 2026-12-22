//! Pure-Rust Latent Market Decoder (`aiden-lmd`).
//!
//! Falsifies one institutional front-office hypothesis (Hypothesis H1):
//!
//! > What clients say in chat carries information about the RFQs they send
//! > next, beyond everything already in RFQ history.
//!
//! Information gain is measured in held-out `bits/RFQ` (analogous to
//! neuroscience's "bits per spike") using a discrete-time point-process GLM
//! (Truccolo et al. 2005) fitted via L2-penalized weighted logistic regression
//! with step-halving Newton-Raphson, decomposed by a per-client time-shift
//! null control into:
//!
//! - **Static colour** (`chat_static`): who trades what, surviving circular
//!   time-shifts of each client's chat stream.
//! - **Timing lift** (`chat_timing`): anticipation of what comes next,
//!   destroyed by circular time-shifts.
//!
//! Hypothesis H1 passes only when the 95% bin-block bootstrap confidence
//! interval for `chat_timing` sits strictly above zero
//! ([`SignalVerdict::VerifiedTimingLift`]).

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod falsify;
pub mod glm;
pub mod synth;

pub use falsify::{
	CalibrationBucket, ConversionStats, EvalConfig, EvaluationReport, InfoGain, ModelFitDiagnostics,
	PilotLmdReport, Rng64, SignalVerdict, classify_signal, evaluate_dataset,
	evaluate_pilot_desk_benchmark, roc_auc, shift_chat,
};
pub use glm::{
	CALENDAR_FEATURES, ChatFeatures, DECAY_TAUS, DesignMatrix, LogitConfig, LogitFit, PROB_EPS,
	RfqFeatures, Standardizer, build_design_matrix, causal_decay, causal_decay_1d,
	fit_weighted_logit, predict_probs,
};
pub use synth::{
	WorldConfig, export_events_csv, generate_world, load_events_csv, load_events_csv_with_tz,
};

/// Errors returned by the Latent Market Decoder engine and dataset loaders.
#[derive(Debug, Error)]
pub enum LmdError {
	/// Configuration parameter failed validation.
	#[error("invalid LMD configuration: {0}")]
	InvalidConfig(String),
	/// Input slice or tensor length did not match declared dimensions.
	#[error("dimension mismatch in {context}: expected {expected}, got {actual}")]
	DimensionMismatch {
		/// Expected element count.
		expected: usize,
		/// Actual element count provided.
		actual:   usize,
		/// Subsystem or argument label.
		context:  &'static str,
	},
	/// Linear solver or optimization step encountered non-finite or singular
	/// state.
	#[error("numerical solver failure: {0}")]
	NumericalFailure(String),
	/// Filesystem read or write error.
	#[error("I/O error on '{path}': {source}")]
	Io {
		/// Target file path.
		path:   String,
		/// Underlying operating-system error.
		#[source]
		source: std::io::Error,
	},
	/// Required CSV header column was missing.
	#[error("invalid events CSV header: missing column '{missing}'")]
	InvalidCsvHeader {
		/// Name of the missing required column.
		missing: String,
	},
	/// Malformed CSV row structure or field value.
	#[error("invalid CSV row at line {line}: {detail}")]
	InvalidCsvRow {
		/// 1-based line number in the CSV file.
		line:   usize,
		/// Description of the validation failure.
		detail: String,
	},
	/// Unparseable ISO-8601 timestamp field.
	#[error("invalid ISO-8601 timestamp at line {line}: '{value}'")]
	InvalidTimestamp {
		/// 1-based line number in the CSV file.
		line:  usize,
		/// Raw timestamp text.
		value: String,
	},
	/// Unknown event kind (must be `rfq` or `intent`).
	#[error("invalid event kind at line {line}: '{kind}' (expected 'rfq' or 'intent')")]
	InvalidEventKind {
		/// 1-based line number in the CSV file.
		line: usize,
		/// Raw kind text.
		kind: String,
	},
	/// Dataset does not contain enough bins, clients, or RFQs to evaluate.
	#[error("insufficient dataset for evaluation: {0}")]
	InsufficientData(String),
}

/// Time aggregation unit for discrete point-process bins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinUnit {
	/// One bin per business day.
	Day,
	/// One bin per trading hour (`07:00` through `18:59`) on business days.
	Hour,
}

impl BinUnit {
	/// Singular lowercase unit label (`"day"` or `"hour"`).
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Day => "day",
			Self::Hour => "hour",
		}
	}
}

impl fmt::Display for BinUnit {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

/// Lightweight Gregorian civil timestamp (UTC / local wall-clock after offset)
/// with exact business-day calendar arithmetic and zero external date
/// dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CivilDateTime {
	/// Full Gregorian year (e.g. `2026`).
	pub year:   i32,
	/// Month of year (`1..=12`).
	pub month:  u8,
	/// Day of month (`1..=31`).
	pub day:    u8,
	/// Hour of day (`0..=23`).
	pub hour:   u8,
	/// Minute of hour (`0..=59`).
	pub minute: u8,
	/// Second of minute (`0..=59`).
	pub second: u8,
}

impl CivilDateTime {
	/// Constructs a civil timestamp at midnight (`00:00:00`) on `(year, month,
	/// day)`.
	pub const fn date(year: i32, month: u8, day: u8) -> Self {
		Self { year, month, day, hour: 0, minute: 0, second: 0 }
	}

	/// Returns this timestamp with the time-of-day set to `00:00:00`.
	pub const fn midnight(self) -> Self {
		Self::date(self.year, self.month, self.day)
	}

	/// Returns this timestamp on the same date at `hour:00:00`.
	pub const fn with_hour(self, hour: u8) -> Self {
		Self { hour, minute: 0, second: 0, ..self }
	}

	/// Days since Unix epoch (`1970-01-01 = 0`) using Howard Hinnant's civil
	/// calendar algorithm.
	pub const fn days_since_epoch(self) -> i64 {
		days_from_civil(self.year, self.month, self.day)
	}

	/// Reconstructs a midnight civil date from days since `1970-01-01`.
	pub const fn from_days_since_epoch(days: i64) -> Self {
		let (year, month, day) = civil_from_days(days);
		Self::date(year, month, day)
	}

	/// Whole seconds since `1970-01-01T00:00:00Z`.
	pub const fn to_unix_seconds(self) -> i64 {
		self.days_since_epoch() * 86_400
			+ (self.hour as i64) * 3_600
			+ (self.minute as i64) * 60
			+ (self.second as i64)
	}

	/// Reconstructs a civil timestamp from seconds since `1970-01-01T00:00:00Z`.
	pub const fn from_unix_seconds(secs: i64) -> Self {
		let days = secs.div_euclid(86_400);
		let rem = secs.rem_euclid(86_400);
		let (year, month, day) = civil_from_days(days);
		let hour = (rem / 3_600) as u8;
		let minute = ((rem % 3_600) / 60) as u8;
		let second = (rem % 60) as u8;
		Self { year, month, day, hour, minute, second }
	}

	/// ISO weekday index matching Python's `datetime.weekday()` (`0` = Monday ..
	/// `6` = Sunday).
	pub const fn weekday(self) -> u8 {
		(self.days_since_epoch() + 3).rem_euclid(7) as u8
	}

	/// Next weekday (Monday through Friday) strictly after this date.
	pub const fn next_business_day(self) -> Self {
		let mut d = self.days_since_epoch() + 1;
		while (d + 3).rem_euclid(7) > 4 {
			d += 1;
		}
		Self::from_days_since_epoch(d)
	}

	/// Formats this timestamp as `YYYY-MM-DDTHH:MM:SS`.
	pub fn format_iso(self) -> String {
		format!(
			"{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
			self.year, self.month, self.day, self.hour, self.minute, self.second
		)
	}
}

/// Converts a Gregorian `(year, month, day)` date to days since `1970-01-01`.
pub const fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
	let y = (year as i64) - if month <= 2 { 1 } else { 0 };
	let era = y.div_euclid(400);
	let yoe = y.rem_euclid(400);
	let m = month as i64;
	let d = day as i64;
	let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146_097 + doe - 719_468
}

/// Converts days since `1970-01-01` back to Gregorian `(year, month, day)`.
pub const fn civil_from_days(days: i64) -> (i32, u8, u8) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = mp + if mp < 10 { 3 } else { -9 };
	let year = y + if m <= 2 { 1 } else { 0 };
	(year as i32, m as u8, d as u8)
}

/// Returns whether `year` is a Gregorian leap year.
pub const fn is_leap_year(year: i32) -> bool {
	(year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Returns the number of calendar days in `(year, month)`.
pub const fn days_in_month(year: i32, month: u8) -> u8 {
	match month {
		1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
		4 | 6 | 9 | 11 => 30,
		2 => {
			if is_leap_year(year) {
				29
			} else {
				28
			}
		},
		_ => 0,
	}
}

/// Generates business days (Monday through Friday) between `first` and `last`
/// inclusive.
pub fn business_days_between(first: CivilDateTime, last: CivilDateTime) -> Vec<CivilDateTime> {
	let mut cur = if first.weekday() < 5 {
		first.midnight()
	} else {
		first.midnight().next_business_day()
	};
	let end_days = last.days_since_epoch();
	let mut out = Vec::new();
	while cur.days_since_epoch() <= end_days {
		out.push(cur);
		cur = cur.next_business_day();
	}
	out
}

/// Generates `count` consecutive business days starting on or after `start`.
pub fn business_days_n(start: CivilDateTime, count: usize) -> Vec<CivilDateTime> {
	let mut cur = if start.weekday() < 5 {
		start.midnight()
	} else {
		start.midnight().next_business_day()
	};
	let mut out = Vec::with_capacity(count);
	for _ in 0..count {
		out.push(cur);
		cur = cur.next_business_day();
	}
	out
}

/// Builds the 5-column calendar dummy matrix matching `lmd.py::calendar`.
///
/// - For [`BinUnit::Hour`]: `[hour < 9, 9 <= hour < 12, 12 <= hour < 15,
///   Monday, Friday]`.
/// - For [`BinUnit::Day`]: `[Mon, Tue, Wed, Thu,
///   last_two_business_days_of_month]`.
pub fn build_calendar_features(starts: &[CivilDateTime], unit: BinUnit) -> Vec<[f32; 5]> {
	let mut out = Vec::with_capacity(starts.len());
	for &s in starts {
		let wd = s.weekday();
		let row = match unit {
			BinUnit::Hour => [
				f32::from(u8::from(s.hour < 9)),
				f32::from(u8::from((9..12).contains(&s.hour))),
				f32::from(u8::from((12..15).contains(&s.hour))),
				f32::from(u8::from(wd == 0)),
				f32::from(u8::from(wd == 4)),
			],
			BinUnit::Day => {
				let n1 = s.next_business_day();
				let n2 = n1.next_business_day();
				let month_end = n1.month != s.month || n2.month != s.month;
				[
					f32::from(u8::from(wd == 0)),
					f32::from(u8::from(wd == 1)),
					f32::from(u8::from(wd == 2)),
					f32::from(u8::from(wd == 3)),
					f32::from(u8::from(month_end)),
				]
			},
		};
		out.push(row);
	}
	out
}

/// Discrete-time market event tensor (`R`, `I`, `Ic`, and calendar covariates).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDataset {
	/// Human-readable dataset label.
	pub label:         String,
	/// Number of discrete time bins `T`.
	pub t_bins:        usize,
	/// Number of clients `C`.
	pub clients:       usize,
	/// Number of instrument buckets `B`.
	pub buckets:       usize,
	/// Number of sides `S` (`1` for undirected, `2` for buy/sell).
	pub sides:         usize,
	/// RFQ count tensor `R` of shape `[T, C, B, S]` in row-major order.
	pub rfq:           Vec<f32>,
	/// Bucket-addressed chat intent tensor `I` of shape `[T, C, B]` in row-major
	/// order.
	pub intent:        Vec<f32>,
	/// Unbucketed client chat intent tensor `Ic` of shape `[T, C]` in row-major
	/// order.
	pub intent_any:    Vec<f32>,
	/// Calendar feature matrix of shape `[T, 5]`.
	pub calendar:      Vec<[f32; 5]>,
	/// Discrete bin granularity (`day` or `hour`).
	pub bin_unit:      BinUnit,
	/// Client labels indexed by `0..C`.
	pub client_labels: Vec<String>,
	/// Bucket labels indexed by `0..B`.
	pub bucket_labels: Vec<String>,
	/// Bin start timestamps indexed by `0..T`.
	pub bin_starts:    Vec<CivilDateTime>,
	/// Number of RFQ rows skipped during loading (e.g. missing buy/sell side).
	pub skipped_rfqs:  usize,
}

/// Descriptive activity summary for an [`EventDataset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetSummary {
	/// Number of time bins `T`.
	pub t_bins: usize,
	/// Number of clients `C`.
	pub clients: usize,
	/// Number of buckets `B`.
	pub buckets: usize,
	/// Number of sides `S`.
	pub sides: usize,
	/// Total RFQ event count across all bins.
	pub total_rfqs: u64,
	/// Mean RFQs per time bin.
	pub rfqs_per_bin: f64,
	/// Total chat intent count (bucketed + unbucketed).
	pub total_chat_intents: u64,
	/// Mean chat intents per time bin.
	pub chat_per_bin: f64,
	/// Share (`0..=100`) of active `(t, c, b)` RFQ cells preceded by chat in the
	/// previous 3 bins.
	pub rfq_cells_with_prior_3bin_chat_pct: f64,
	/// Number of RFQ rows skipped during CSV parsing.
	pub skipped_rfqs: usize,
}

impl EventDataset {
	/// Number of `(client, bucket, side)` cells per time bin (`C * B * S`).
	pub const fn cells_per_bin(&self) -> usize {
		self.clients * self.buckets * self.sides
	}

	/// Flat row-major index into [`Self::rfq`] for `(t, c, b, s)`.
	#[inline]
	pub const fn rfq_index(&self, t: usize, c: usize, b: usize, s: usize) -> usize {
		(((t * self.clients + c) * self.buckets + b) * self.sides) + s
	}

	/// Flat row-major index into [`Self::intent`] for `(t, c, b)`.
	#[inline]
	pub const fn intent_index(&self, t: usize, c: usize, b: usize) -> usize {
		(t * self.clients + c) * self.buckets + b
	}

	/// Flat row-major index into [`Self::intent_any`] for `(t, c)`.
	#[inline]
	pub const fn intent_any_index(&self, t: usize, c: usize) -> usize {
		t * self.clients + c
	}

	/// Validates internal tensor lengths and dimensional bounds.
	pub fn validate(&self) -> Result<(), LmdError> {
		if self.t_bins < 4 {
			return Err(LmdError::InsufficientData(format!(
				"need at least 4 time bins, got {}",
				self.t_bins
			)));
		}
		if self.clients == 0 || self.buckets == 0 || !matches!(self.sides, 1 | 2) {
			return Err(LmdError::InvalidConfig(format!(
				"invalid dimensions C={} B={} S={} (expected C>=1, B>=1, S in {{1,2}})",
				self.clients, self.buckets, self.sides
			)));
		}
		let expected_rfq = self.t_bins * self.cells_per_bin();
		if self.rfq.len() != expected_rfq {
			return Err(LmdError::DimensionMismatch {
				expected: expected_rfq,
				actual:   self.rfq.len(),
				context:  "EventDataset.rfq",
			});
		}
		let expected_intent = self.t_bins * self.clients * self.buckets;
		if self.intent.len() != expected_intent {
			return Err(LmdError::DimensionMismatch {
				expected: expected_intent,
				actual:   self.intent.len(),
				context:  "EventDataset.intent",
			});
		}
		let expected_any = self.t_bins * self.clients;
		if self.intent_any.len() != expected_any {
			return Err(LmdError::DimensionMismatch {
				expected: expected_any,
				actual:   self.intent_any.len(),
				context:  "EventDataset.intent_any",
			});
		}
		if self.calendar.len() != self.t_bins {
			return Err(LmdError::DimensionMismatch {
				expected: self.t_bins,
				actual:   self.calendar.len(),
				context:  "EventDataset.calendar",
			});
		}
		Ok(())
	}

	/// Computes descriptive counts and prior-3-bin chat overlap statistics.
	pub fn summary(&self) -> DatasetSummary {
		let total_rfqs_f: f64 = self.rfq.iter().map(|&v| f64::from(v)).sum();
		let total_chat_f: f64 = self.intent.iter().map(|&v| f64::from(v)).sum::<f64>()
			+ self.intent_any.iter().map(|&v| f64::from(v)).sum::<f64>();

		let cb = self.clients * self.buckets;
		let mut active_cells = 0_u64;
		let mut overlap_cells = 0_u64;

		for t in 0..self.t_bins {
			for c in 0..self.clients {
				for b in 0..self.buckets {
					let mut rfq_sum = 0.0_f32;
					for s in 0..self.sides {
						rfq_sum += self.rfq[self.rfq_index(t, c, b, s)];
					}
					if rfq_sum > 0.0 {
						active_cells += 1;
						let mut had_prior_chat = false;
						for lag in 1..=3 {
							if t >= lag && self.intent[(t - lag) * cb + c * self.buckets + b] > 0.0 {
								had_prior_chat = true;
								break;
							}
						}
						if had_prior_chat {
							overlap_cells += 1;
						}
					}
				}
			}
		}

		let t_f = self.t_bins.max(1) as f64;
		let overlap_pct = if active_cells > 0 {
			100.0 * (overlap_cells as f64) / (active_cells as f64)
		} else {
			0.0
		};

		DatasetSummary {
			t_bins: self.t_bins,
			clients: self.clients,
			buckets: self.buckets,
			sides: self.sides,
			total_rfqs: total_rfqs_f.round() as u64,
			rfqs_per_bin: total_rfqs_f / t_f,
			total_chat_intents: total_chat_f.round() as u64,
			chat_per_bin: total_chat_f / t_f,
			rfq_cells_with_prior_3bin_chat_pct: overlap_pct,
			skipped_rfqs: self.skipped_rfqs,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn calendar_and_business_day_invariants() {
		let d = CivilDateTime::date(2026, 3, 2);
		assert_eq!(d.weekday(), 0); // Monday
		assert_eq!(days_in_month(2024, 2), 29);
		assert_eq!(days_in_month(2026, 2), 28);

		let fri = CivilDateTime::date(2026, 3, 6);
		assert_eq!(fri.weekday(), 4);
		let mon = fri.next_business_day();
		assert_eq!((mon.year, mon.month, mon.day), (2026, 3, 9));
		assert_eq!(mon.weekday(), 0);

		let march_days =
			business_days_between(CivilDateTime::date(2026, 3, 27), CivilDateTime::date(2026, 4, 1));
		let cal = build_calendar_features(&march_days, BinUnit::Day);
		// 2026-03-27 (Fri): next bdays are Mar 30, Mar 31 -> not month-end
		assert_eq!(cal[0][4], 0.0);
		// 2026-03-30 (Mon): n2 is Apr 1 -> month-end
		assert_eq!(cal[1][4], 1.0);
		// 2026-03-31 (Tue): n1 is Apr 1 -> month-end
		assert_eq!(cal[2][4], 1.0);
		// 2026-04-01 (Wed): not month-end
		assert_eq!(cal[3][4], 0.0);

		let ts =
			CivilDateTime { year: 2026, month: 3, day: 15, hour: 14, minute: 35, second: 22 };
		assert_eq!(CivilDateTime::from_unix_seconds(ts.to_unix_seconds()), ts);
	}
}
