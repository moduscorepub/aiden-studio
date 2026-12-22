//! Synthetic market world generator and real `events.csv` dataset loader.

use std::{
	collections::BTreeMap,
	fs::File,
	io::{BufRead, BufReader, BufWriter, Write},
	path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
	BinUnit, CivilDateTime, EventDataset, LmdError, build_calendar_features, business_days_between,
	business_days_n, days_in_month, falsify::Rng64,
};

/// Trading-day hour range (`07:00` through `18:59`, 12 bins/day) for hourly CSV
/// binning.
const TRADING_HOURS: [u8; 12] = [7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];

/// Parameters for [`generate_world`], matching `lmd.py::world`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WorldConfig {
	/// Number of clients `C`.
	pub clients:        usize,
	/// Number of instrument buckets `B`.
	pub buckets:        usize,
	/// Number of business days `T`.
	pub days:           usize,
	/// Baseline median client need rate per day (`0.08` in `lmd.py`).
	pub base_need_rate: f64,
	/// Probability that a client need is preceded by chat in the signal world.
	pub p_talk:         f64,
	/// Mean chat lead time in business days before the RFQ.
	pub lead:           f64,
	/// Static chatter intensity multiplier (carries zero timing).
	pub noise:          f64,
	/// When `true`, generates the zero-timing null world (static chatter only).
	pub null_world:     bool,
	/// Deterministic PRNG seed.
	pub seed:           u64,
}

impl Default for WorldConfig {
	fn default() -> Self {
		Self {
			clients:        300,
			buckets:        24,
			days:           80,
			base_need_rate: 0.08,
			p_talk:         0.3,
			lead:           1.5,
			noise:          1.0,
			null_world:     false,
			seed:           1,
		}
	}
}

impl WorldConfig {
	/// Compact pilot-desk signal world (`C=36, B=8, T=60`) calibrated for active
	/// front-office desk volume and sub-150ms evaluation.
	pub const fn pilot_desk_signal(seed: u64) -> Self {
		Self {
			clients: 36,
			buckets: 8,
			days: 60,
			base_need_rate: 0.35,
			p_talk: 0.60,
			lead: 1.5,
			noise: 0.80,
			null_world: false,
			seed,
		}
	}

	/// Matching compact pilot-desk null control world (`C=36, B=8, T=60`) with
	/// static client-bucket chatter and zero temporal anticipation.
	pub const fn pilot_desk_null(seed: u64) -> Self {
		Self { null_world: true, ..Self::pilot_desk_signal(seed) }
	}
}

/// Generates a synthetic fixed-income desk dataset matching `lmd.py::world`.
pub fn generate_world(config: &WorldConfig) -> Result<EventDataset, LmdError> {
	if config.clients < 2 {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.clients must be >= 2, got {}",
			config.clients
		)));
	}
	if config.buckets == 0 {
		return Err(LmdError::InvalidConfig(String::from("WorldConfig.buckets must be >= 1")));
	}
	if config.days < 12 {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.days must be >= 12, got {}",
			config.days
		)));
	}
	if !(config.base_need_rate > 0.0 && config.base_need_rate.is_finite()) {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.base_need_rate must be > 0, got {}",
			config.base_need_rate
		)));
	}
	if !(0.0..=1.0).contains(&config.p_talk) {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.p_talk must be in [0, 1], got {}",
			config.p_talk
		)));
	}
	if !(config.lead > 0.0 && config.lead.is_finite()) {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.lead must be > 0, got {}",
			config.lead
		)));
	}
	if !(config.noise >= 0.0 && config.noise.is_finite()) {
		return Err(LmdError::InvalidConfig(format!(
			"WorldConfig.noise must be >= 0, got {}",
			config.noise
		)));
	}

	let t_bins = config.days;
	let clients = config.clients;
	let buckets = config.buckets;
	let sides = 2_usize;

	let mut rng = Rng64::from_seed(config.seed);
	let days = business_days_n(CivilDateTime::date(2026, 3, 2), t_bins);
	let calendar = build_calendar_features(&days, BinUnit::Day);

	let log_base = config.base_need_rate.ln();
	let mut lam = Vec::with_capacity(clients);
	let mut share = Vec::with_capacity(clients);
	let mut sides_prob = Vec::with_capacity(clients);
	let mut month_end_client = Vec::with_capacity(clients);
	for _ in 0..clients {
		lam.push(rng.next_lognormal(log_base, 1.0));
		share.push(rng.next_beta(2.0, 3.0));
		let sell = rng.next_beta(2.0, 2.0);
		sides_prob.push([1.0 - sell, sell]);
		month_end_client.push(rng.next_f64() < 0.3);
	}

	// Low-rank latent client-bucket affinity matrix: aff = softmax(1.5 * U V^T /
	// sqrt(3)).
	let mut u_mat = Vec::with_capacity(clients);
	for _ in 0..clients {
		u_mat.push([rng.next_normal(), rng.next_normal(), rng.next_normal()]);
	}
	let mut v_mat = Vec::with_capacity(buckets);
	for _ in 0..buckets {
		v_mat.push([rng.next_normal(), rng.next_normal(), rng.next_normal()]);
	}

	let inv_sqrt3 = 1.5 / 3.0_f64.sqrt();
	let mut aff = vec![0.0_f64; clients * buckets];
	let mut aff_cdf = vec![0.0_f64; clients * buckets];
	for c in 0..clients {
		let mut row_sum = 0.0_f64;
		for b in 0..buckets {
			let dot =
				u_mat[c][0] * v_mat[b][0] + u_mat[c][1] * v_mat[b][1] + u_mat[c][2] * v_mat[b][2];
			let w = (inv_sqrt3 * dot).exp();
			aff[c * buckets + b] = w;
			row_sum += w;
		}
		let mut running = 0.0_f64;
		for b in 0..buckets {
			let p = aff[c * buckets + b] / row_sum;
			aff[c * buckets + b] = p;
			running += p;
			aff_cdf[c * buckets + b] = running;
		}
		aff_cdf[c * buckets + (buckets - 1)] = 1.0;
	}

	let weekday_mult = [1.0_f64, 1.0, 1.0, 0.95, 0.8];
	let mut rfq = vec![0.0_f32; t_bins * clients * buckets * sides];
	let mut intent = vec![0.0_f32; t_bins * clients * buckets];
	let intent_any = vec![0.0_f32; t_bins * clients];
	let mut heat = vec![0.0_f64; buckets];
	let geo_p = 1.0 / (1.0 + config.lead);

	let cells = clients * buckets * sides;
	let cb = clients * buckets;
	let bs = buckets * sides;

	for (t, &day) in days.iter().enumerate() {
		for h in &mut heat {
			*h = 0.7 * *h + if rng.next_f64() < 0.03 { 3.0 } else { 0.0 };
		}
		let wd = (day.weekday() as usize).min(4);
		let is_month_end = calendar[t][4] > 0.0;

		for c in 0..clients {
			let me_mult = if month_end_client[c] && is_month_end {
				2.5
			} else {
				1.0
			};
			let rate = lam[c] * weekday_mult[wd] * me_mult;
			let c_share = share[c];

			for b in 0..buckets {
				let base_cb = rate * aff[c * buckets + b] * (1.0 + heat[b]);
				let mut total_needs = 0_u32;
				for (s, &side_p) in sides_prob[c].iter().enumerate().take(sides) {
					let needs = rng.next_poisson(base_cb * side_p);
					total_needs += needs;
					if needs > 0 {
						let seen = rng.next_binomial(needs, c_share);
						if seen > 0 {
							let cell_off = c * bs + b * sides + s;
							rfq[t * cells + cell_off] += seen as f32;
							if t + 1 < t_bins {
								let w1 = rng.next_binomial(seen, 0.3);
								rfq[(t + 1) * cells + cell_off] += w1 as f32;
							}
							if t + 2 < t_bins {
								let w2 = rng.next_binomial(seen, 0.15);
								rfq[(t + 2) * cells + cell_off] += w2 as f32;
							}
						}
					}
				}
				if !config.null_world && total_needs > 0 {
					let talk = rng.next_binomial(total_needs, config.p_talk);
					for _ in 0..talk {
						let lag = rng.next_geometric(geo_p) - 1;
						if t >= lag {
							intent[(t - lag) * cb + c * buckets + b] += 1.0;
						}
					}
				}
			}

			let chatter_mult = if config.null_world {
				1.0 + config.noise
			} else {
				config.noise
			};
			let chatter = rng.next_poisson(chatter_mult * config.p_talk * lam[c]);
			let cdf = &aff_cdf[c * buckets..(c + 1) * buckets];
			for _ in 0..chatter {
				let b = rng.next_from_cdf(cdf);
				intent[t * cb + c * buckets + b] += 1.0;
			}
		}
	}

	let client_labels = (0..clients).map(|c| format!("c{c:04}")).collect();
	let bucket_labels = (0..buckets).map(|b| format!("b{b:02}")).collect();
	let label = if config.null_world {
		String::from("NULL world: static chatter carries zero timing")
	} else {
		String::from("SIGNAL world: planted chat precedes RFQs")
	};

	Ok(EventDataset {
		label,
		t_bins,
		clients,
		buckets,
		sides,
		rfq,
		intent,
		intent_any,
		calendar,
		bin_unit: BinUnit::Day,
		client_labels,
		bucket_labels,
		bin_starts: days,
		skipped_rfqs: 0,
	})
}

/// Exports an [`EventDataset`] to a standard `ts,client,bucket,side,kind` CSV
/// file.
///
/// Returns the number of event rows written (excluding the header).
pub fn export_events_csv(
	path: impl AsRef<Path>,
	dataset: &EventDataset,
	seed: u64,
) -> Result<usize, LmdError> {
	dataset.validate()?;
	let path_ref = path.as_ref();
	let file = File::create(path_ref)
		.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;
	let mut writer = BufWriter::new(file);
	writeln!(writer, "ts,client,bucket,side,kind")
		.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;

	let mut rng = Rng64::from_seed(seed);
	let mut written = 0_usize;

	let side_names: [&str; 2] = if dataset.sides == 2 {
		["buy", "sell"]
	} else {
		["", ""]
	};

	for t in 0..dataset.t_bins {
		let base_day = dataset.bin_starts[t];
		for c in 0..dataset.clients {
			let client = dataset.client_labels.get(c).map_or("c0000", String::as_str);
			for b in 0..dataset.buckets {
				let bucket = dataset.bucket_labels.get(b).map_or("b00", String::as_str);
				for s in 0..dataset.sides {
					let count = dataset.rfq[dataset.rfq_index(t, c, b, s)].round() as usize;
					for _ in 0..count {
						let ts = random_intraday_ts(base_day, dataset.bin_unit, &mut rng);
						writeln!(writer, "{},{client},{bucket},{},rfq", ts.format_iso(), side_names[s])
							.map_err(|source| LmdError::Io {
							path: path_ref.display().to_string(),
							source,
						})?;
						written += 1;
					}
				}
				let icount = dataset.intent[dataset.intent_index(t, c, b)].round() as usize;
				for _ in 0..icount {
					let ts = random_intraday_ts(base_day, dataset.bin_unit, &mut rng);
					writeln!(writer, "{},{client},{bucket},,intent", ts.format_iso()).map_err(
						|source| LmdError::Io { path: path_ref.display().to_string(), source },
					)?;
					written += 1;
				}
			}
			let any_count = dataset.intent_any[dataset.intent_any_index(t, c)].round() as usize;
			for _ in 0..any_count {
				let ts = random_intraday_ts(base_day, dataset.bin_unit, &mut rng);
				writeln!(writer, "{},{client},*,,intent", ts.format_iso())
					.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;
				written += 1;
			}
		}
	}

	writer
		.flush()
		.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;
	Ok(written)
}

const fn random_intraday_ts(base: CivilDateTime, unit: BinUnit, rng: &mut Rng64) -> CivilDateTime {
	let hour = match unit {
		BinUnit::Day => rng.next_usize_inclusive(8, 17) as u8,
		BinUnit::Hour => base.hour,
	};
	let minute = rng.next_usize(60) as u8;
	CivilDateTime { hour, minute, second: 0, ..base }
}

/// Loads a real `ts,client,bucket,side,kind` events CSV using UTC timestamps.
pub fn load_events_csv(
	path: impl AsRef<Path>,
	bin_hourly: bool,
	max_clients: usize,
	max_buckets: usize,
) -> Result<EventDataset, LmdError> {
	load_events_csv_with_tz(path, bin_hourly, 0.0, max_clients, max_buckets)
}

/// Loads a real `ts,client,bucket,side,kind` events CSV with an optional UTC
/// timezone offset (in hours, matching `lmd.py --tz-offset`).
pub fn load_events_csv_with_tz(
	path: impl AsRef<Path>,
	bin_hourly: bool,
	tz_offset_hours: f64,
	max_clients: usize,
	max_buckets: usize,
) -> Result<EventDataset, LmdError> {
	if max_clients == 0 || max_buckets == 0 {
		return Err(LmdError::InvalidConfig(format!(
			"max_clients ({max_clients}) and max_buckets ({max_buckets}) must be >= 1"
		)));
	}
	if !tz_offset_hours.is_finite() {
		return Err(LmdError::InvalidConfig(format!(
			"tz_offset_hours must be finite, got {tz_offset_hours}"
		)));
	}

	let path_ref = path.as_ref();
	let file = File::open(path_ref)
		.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;
	let reader = BufReader::new(file);

	let mut lines = reader.lines();
	let header_line = loop {
		match lines.next() {
			Some(Ok(raw)) => {
				let cleaned = raw.trim_start_matches('\u{feff}').trim();
				if !cleaned.is_empty() {
					break cleaned.to_owned();
				}
			},
			Some(Err(source)) => {
				return Err(LmdError::Io { path: path_ref.display().to_string(), source });
			},
			None => {
				return Err(LmdError::InsufficientData(String::from("events CSV file is empty")));
			},
		}
	};

	let header_cols = parse_csv_record(&header_line, 1)?;
	let col_idx = |name: &str| -> Result<usize, LmdError> {
		header_cols
			.iter()
			.position(|h| h.trim().eq_ignore_ascii_case(name))
			.ok_or_else(|| LmdError::InvalidCsvHeader { missing: name.to_owned() })
	};
	let idx_ts = col_idx("ts")?;
	let idx_client = col_idx("client")?;
	let idx_bucket = col_idx("bucket")?;
	let idx_side = col_idx("side")?;
	let idx_kind = col_idx("kind")?;
	let max_req_col = idx_ts
		.max(idx_client)
		.max(idx_bucket)
		.max(idx_side)
		.max(idx_kind);

	let tz_shift_secs = (tz_offset_hours * 3_600.0).round() as i64;
	let mut events = Vec::new();
	let mut line_no = 1_usize;

	for raw_res in lines {
		line_no += 1;
		let raw =
			raw_res.map_err(|source| LmdError::Io { path: path_ref.display().to_string(), source })?;
		if raw.trim().is_empty() {
			continue;
		}
		let fields = parse_csv_record(&raw, line_no)?;
		if fields.len() <= max_req_col {
			return Err(LmdError::InvalidCsvRow {
				line:   line_no,
				detail: format!("expected at least {} columns, got {}", max_req_col + 1, fields.len()),
			});
		}
		let kind_raw = fields[idx_kind].trim().to_ascii_lowercase();
		let is_rfq = match kind_raw.as_str() {
			"rfq" => true,
			"intent" => false,
			_ => return Err(LmdError::InvalidEventKind { line: line_no, kind: kind_raw }),
		};

		let ts_utc = parse_iso8601_utc(fields[idx_ts].trim(), line_no)?;
		let ts_local = CivilDateTime::from_unix_seconds(ts_utc.to_unix_seconds() + tz_shift_secs);

		let client = fields[idx_client].trim();
		if client.is_empty() {
			return Err(LmdError::InvalidCsvRow {
				line:   line_no,
				detail: String::from("client column must not be empty"),
			});
		}
		let bucket_trimmed = fields[idx_bucket].trim();
		let bucket = if bucket_trimmed.is_empty() {
			"*"
		} else {
			bucket_trimmed
		};

		let side = fields[idx_side].trim().to_ascii_lowercase();
		if !matches!(side.as_str(), "" | "buy" | "sell") {
			return Err(LmdError::InvalidCsvRow {
				line:   line_no,
				detail: format!("invalid side '{side}' (expected 'buy', 'sell', or blank)"),
			});
		}

		events.push(RawEvent {
			ts: ts_local,
			client: client.to_owned(),
			bucket: bucket.to_owned(),
			side,
			is_rfq,
		});
	}

	if events.is_empty() {
		return Err(LmdError::InsufficientData(String::from("CSV contains zero event rows")));
	}

	let mut client_counts: BTreeMap<String, usize> = BTreeMap::new();
	let mut bucket_counts: BTreeMap<String, usize> = BTreeMap::new();
	let mut has_directed_rfq = false;
	let mut min_ts = events[0].ts;
	let mut max_ts = events[0].ts;

	for ev in &events {
		if ev.ts < min_ts {
			min_ts = ev.ts;
		}
		if ev.ts > max_ts {
			max_ts = ev.ts;
		}
		if ev.is_rfq {
			*client_counts.entry(ev.client.clone()).or_insert(0) += 1;
			if ev.bucket != "*" {
				*bucket_counts.entry(ev.bucket.clone()).or_insert(0) += 1;
			}
			if ev.side == "buy" || ev.side == "sell" {
				has_directed_rfq = true;
			}
		}
	}

	if client_counts.is_empty() {
		return Err(LmdError::InsufficientData(String::from("CSV contains zero 'rfq' events")));
	}

	let client_labels = top_k_keys(client_counts, max_clients);
	let mut bucket_labels = top_k_keys(bucket_counts, max_buckets);
	bucket_labels.push(String::from("other"));

	let client_map: BTreeMap<&str, usize> = client_labels
		.iter()
		.enumerate()
		.map(|(i, k)| (k.as_str(), i))
		.collect();
	let bucket_map: BTreeMap<&str, usize> = bucket_labels
		.iter()
		.enumerate()
		.map(|(i, k)| (k.as_str(), i))
		.collect();

	let days = business_days_between(min_ts.midnight(), max_ts.midnight());
	if days.is_empty() {
		return Err(LmdError::InsufficientData(String::from(
			"no business days covered by CSV timestamp span",
		)));
	}
	let day_keys: Vec<i64> = days.iter().map(|d| d.days_since_epoch()).collect();
	let unit = if bin_hourly {
		BinUnit::Hour
	} else {
		BinUnit::Day
	};
	let bin_starts: Vec<CivilDateTime> = if bin_hourly {
		let mut out = Vec::with_capacity(days.len() * TRADING_HOURS.len());
		for &d in &days {
			for h in TRADING_HOURS {
				out.push(d.with_hour(h));
			}
		}
		out
	} else {
		days
	};

	let t_bins = bin_starts.len();
	let clients = client_labels.len();
	let buckets = bucket_labels.len();
	let sides = if has_directed_rfq { 2 } else { 1 };
	let other_bucket = buckets - 1;

	let mut rfq = vec![0.0_f32; t_bins * clients * buckets * sides];
	let mut intent = vec![0.0_f32; t_bins * clients * buckets];
	let mut intent_any = vec![0.0_f32; t_bins * clients];
	let mut skipped_rfqs = 0_usize;

	let cells = clients * buckets * sides;
	let cb = clients * buckets;
	let bs = buckets * sides;

	for ev in &events {
		let Some(&c_idx) = client_map.get(ev.client.as_str()) else {
			continue;
		};
		let ev_day = ev.ts.days_since_epoch();
		// Weekend events roll onto the next business day, matching lmd.py::load.
		let day_pos = day_keys.partition_point(|&d| d < ev_day);
		if day_pos >= day_keys.len() {
			continue;
		}
		let t_idx = if bin_hourly {
			let h = if day_keys[day_pos] == ev_day {
				ev.ts
					.hour
					.clamp(TRADING_HOURS[0], TRADING_HOURS[TRADING_HOURS.len() - 1])
			} else {
				TRADING_HOURS[0]
			};
			day_pos * TRADING_HOURS.len() + usize::from(h - TRADING_HOURS[0])
		} else {
			day_pos
		};

		if ev.is_rfq {
			let s_idx = if sides == 2 {
				match ev.side.as_str() {
					"buy" => 0,
					"sell" => 1,
					_ => {
						skipped_rfqs += 1;
						continue;
					},
				}
			} else {
				0
			};
			let b_idx = bucket_map
				.get(ev.bucket.as_str())
				.copied()
				.unwrap_or(other_bucket);
			rfq[t_idx * cells + c_idx * bs + b_idx * sides + s_idx] += 1.0;
		} else if ev.bucket == "*" {
			intent_any[t_idx * clients + c_idx] += 1.0;
		} else {
			let b_idx = bucket_map
				.get(ev.bucket.as_str())
				.copied()
				.unwrap_or(other_bucket);
			intent[t_idx * cb + c_idx * buckets + b_idx] += 1.0;
		}
	}

	let calendar = build_calendar_features(&bin_starts, unit);
	let dataset = EventDataset {
		label: path_ref.display().to_string(),
		t_bins,
		clients,
		buckets,
		sides,
		rfq,
		intent,
		intent_any,
		calendar,
		bin_unit: unit,
		client_labels,
		bucket_labels,
		bin_starts,
		skipped_rfqs,
	};
	dataset.validate()?;
	Ok(dataset)
}

struct RawEvent {
	ts:     CivilDateTime,
	client: String,
	bucket: String,
	side:   String,
	is_rfq: bool,
}

/// Returns up to `limit` keys sorted by descending frequency, breaking ties
/// lexicographically for deterministic indexing.
fn top_k_keys(counts: BTreeMap<String, usize>, limit: usize) -> Vec<String> {
	let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
	pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
	pairs.truncate(limit);
	pairs.into_iter().map(|(k, _)| k).collect()
}

/// RFC-4180 single-line CSV record parser supporting quoted fields and `""`
/// escapes.
fn parse_csv_record(line: &str, line_no: usize) -> Result<Vec<String>, LmdError> {
	let mut fields = Vec::new();
	let mut cur = String::new();
	let mut chars = line.chars().peekable();
	let mut in_quotes = false;

	while let Some(ch) = chars.next() {
		if in_quotes {
			if ch == '"' {
				if chars.peek() == Some(&'"') {
					let _ = chars.next();
					cur.push('"');
				} else {
					in_quotes = false;
				}
			} else {
				cur.push(ch);
			}
		} else {
			match ch {
				',' => {
					fields.push(std::mem::take(&mut cur));
				},
				'"' if cur.is_empty() => {
					in_quotes = true;
				},
				'\r' => {},
				other => cur.push(other),
			}
		}
	}
	if in_quotes {
		return Err(LmdError::InvalidCsvRow {
			line:   line_no,
			detail: String::from("unterminated quoted CSV field"),
		});
	}
	fields.push(cur);
	Ok(fields)
}

/// Parses an ISO-8601 timestamp (`YYYY-MM-DD[T| HH:MM[:SS[.fff]][Z|±HH[:]MM]]`)
/// into UTC [`CivilDateTime`].
pub fn parse_iso8601_utc(raw: &str, line_no: usize) -> Result<CivilDateTime, LmdError> {
	let bad = || LmdError::InvalidTimestamp { line: line_no, value: raw.to_owned() };
	if raw.len() < 10 {
		return Err(bad());
	}
	let bytes = raw.as_bytes();
	if bytes[4] != b'-' || bytes[7] != b'-' {
		return Err(bad());
	}
	let year: i32 = raw[0..4].parse().map_err(|_| bad())?;
	let month: u8 = raw[5..7].parse().map_err(|_| bad())?;
	let day: u8 = raw[8..10].parse().map_err(|_| bad())?;
	let max_day = days_in_month(year, month);
	if max_day == 0 || day == 0 || day > max_day {
		return Err(bad());
	}

	if raw.len() == 10 {
		return Ok(CivilDateTime::date(year, month, day));
	}

	let sep = bytes[10];
	if sep != b'T' && sep != b't' && sep != b' ' {
		return Err(bad());
	}
	let time_and_tz = &raw[11..];
	if time_and_tz.len() < 5 {
		return Err(bad());
	}
	let hour: u8 = time_and_tz[0..2].parse().map_err(|_| bad())?;
	if time_and_tz.as_bytes()[2] != b':' {
		return Err(bad());
	}
	let minute: u8 = time_and_tz[3..5].parse().map_err(|_| bad())?;
	let mut rest = &time_and_tz[5..];

	let mut second = 0_u8;
	if let Some(after_colon) = rest.strip_prefix(':') {
		if after_colon.len() < 2 {
			return Err(bad());
		}
		second = after_colon[0..2].parse().map_err(|_| bad())?;
		rest = &after_colon[2..];
		// Skip optional fractional seconds.
		if let Some(after_dot) = rest.strip_prefix('.') {
			let digits = after_dot.bytes().take_while(u8::is_ascii_digit).count();
			if digits == 0 {
				return Err(bad());
			}
			rest = &after_dot[digits..];
		}
	}

	if hour > 23 || minute > 59 || second > 59 {
		return Err(bad());
	}

	let tz_offset_secs = if rest.is_empty() || rest == "Z" || rest == "z" {
		0_i64
	} else {
		let sign = match rest.as_bytes()[0] {
			b'+' => 1_i64,
			b'-' => -1_i64,
			_ => return Err(bad()),
		};
		let tz = &rest[1..];
		let (oh, om): (u8, u8) = if tz.len() == 5 && tz.as_bytes()[2] == b':' {
			(tz[0..2].parse().map_err(|_| bad())?, tz[3..5].parse().map_err(|_| bad())?)
		} else if tz.len() == 4 {
			(tz[0..2].parse().map_err(|_| bad())?, tz[2..4].parse().map_err(|_| bad())?)
		} else if tz.len() == 2 {
			(tz[0..2].parse().map_err(|_| bad())?, 0)
		} else {
			return Err(bad());
		};
		if oh > 23 || om > 59 {
			return Err(bad());
		}
		sign * (i64::from(oh) * 3_600 + i64::from(om) * 60)
	};

	let dt = CivilDateTime { year, month, day, hour, minute, second };
	if tz_offset_secs == 0 {
		Ok(dt)
	} else {
		Ok(CivilDateTime::from_unix_seconds(dt.to_unix_seconds() - tz_offset_secs))
	}
}

#[cfg(test)]
mod tests {
	use std::fs;

	use tempfile::tempdir;

	use super::*;
	use crate::falsify::{EvalConfig, SignalVerdict, evaluate_dataset};

	#[test]
	fn events_csv_round_trip_preserves_verified_timing_lift() {
		let dir = tempdir().expect("tempdir");
		let csv_path = dir.path().join("desk_events.csv");

		let orig = generate_world(&WorldConfig::pilot_desk_signal(7)).expect("signal world");
		let orig_summary = orig.summary();
		let written = export_events_csv(&csv_path, &orig, 7).expect("export csv");
		assert_eq!(written as u64, orig_summary.total_rfqs + orig_summary.total_chat_intents);

		let loaded = load_events_csv(&csv_path, false, 2_000, 60).expect("load csv");
		let loaded_summary = loaded.summary();
		assert_eq!(loaded_summary.total_rfqs, orig_summary.total_rfqs);
		// Clients with zero RFQs are excluded by the RFQ-ranked client index
		// (matching lmd.py); every retained client's chat intents must round-trip
		// without loss.
		let mut expected_retained_chat = 0_u64;
		for c in 0..orig.clients {
			let mut has_rfq = false;
			for t in 0..orig.t_bins {
				for b in 0..orig.buckets {
					for s in 0..orig.sides {
						if orig.rfq[orig.rfq_index(t, c, b, s)] > 0.0 {
							has_rfq = true;
						}
					}
				}
			}
			if has_rfq {
				let mut c_chat = 0.0_f64;
				for t in 0..orig.t_bins {
					c_chat += f64::from(orig.intent_any[orig.intent_any_index(t, c)]);
					for b in 0..orig.buckets {
						c_chat += f64::from(orig.intent[orig.intent_index(t, c, b)]);
					}
				}
				expected_retained_chat += c_chat.round() as u64;
			}
		}
		assert_eq!(loaded_summary.total_chat_intents, expected_retained_chat);
		assert_eq!(loaded.sides, 2);

		let eval_cfg = EvalConfig { seed: 7, n_boot: 1_000, ..EvalConfig::default() };
		let report = evaluate_dataset(&loaded, &eval_cfg).expect("evaluate csv");
		assert!(
			report.chat_timing.estimate > 0.0 && report.chat_timing.ci95_low > 0.0,
			"round-trip CSV lost timing lift: {:+.3} [{:+.3}, {:+.3}]",
			report.chat_timing.estimate,
			report.chat_timing.ci95_low,
			report.chat_timing.ci95_high
		);
		assert_eq!(report.verdict, SignalVerdict::VerifiedTimingLift);
	}

	#[test]
	fn csv_loader_validation_and_hourly_binning() {
		let dir = tempdir().expect("tempdir");

		// Missing required header column.
		let bad_header = dir.path().join("bad_header.csv");
		fs::write(&bad_header, "ts,client,bucket,kind\n2026-03-02T09:00:00Z,c1,CAD-10Y,rfq\n")
			.expect("write");
		assert!(matches!(
			load_events_csv(&bad_header, false, 100, 20),
			Err(LmdError::InvalidCsvHeader { ref missing }) if missing == "side"
		));

		// Unknown event kind.
		let bad_kind = dir.path().join("bad_kind.csv");
		fs::write(
			&bad_kind,
			"ts,client,bucket,side,kind\n2026-03-02T09:00:00Z,c1,CAD-10Y,buy,quote\n",
		)
		.expect("write");
		assert!(matches!(
			load_events_csv(&bad_kind, false, 100, 20),
			Err(LmdError::InvalidEventKind { line: 2, ref kind }) if kind == "quote"
		));

		// Malformed timestamp.
		let bad_ts = dir.path().join("bad_ts.csv");
		fs::write(&bad_ts, "ts,client,bucket,side,kind\nnot-a-date,c1,CAD-10Y,buy,rfq\n")
			.expect("write");
		assert!(matches!(
			load_events_csv(&bad_ts, false, 100, 20),
			Err(LmdError::InvalidTimestamp { line: 2, .. })
		));

		// Hourly binning with weekend roll-forward, unbucketed '*' intent, and
		// UTC offset.
		let hourly_csv = dir.path().join("hourly.csv");
		let content = "\
ts,client,bucket,side,kind
2026-03-02T08:15:00-05:00,desk_a,CAD-PROV-10Y,buy,rfq
2026-03-02T14:30:00Z,desk_a,*,,intent
2026-03-07T11:00:00Z,desk_a,CAD-PROV-10Y,,intent
2026-03-09T10:00:00Z,desk_a,CAD-PROV-10Y,sell,rfq
";
		fs::write(&hourly_csv, content).expect("write");
		let ds = load_events_csv(&hourly_csv, true, 100, 20).expect("load hourly");
		assert_eq!(ds.bin_unit, BinUnit::Hour);
		// Business days Mar 2..Mar 9 = 6 business days * 12 hours = 72 bins.
		assert_eq!(ds.t_bins, 72);
		assert_eq!(ds.sides, 2);
		let any_total: f32 = ds.intent_any.iter().copied().sum();
		let bucketed_total: f32 = ds.intent.iter().copied().sum();
		assert_eq!(any_total, 1.0);
		assert_eq!(bucketed_total, 1.0);
		// Saturday Mar 7 intent must roll onto Monday Mar 9 hour 07:00 (day index
		// 5, bin 5*12 = 60).
		let b0 = ds
			.bucket_labels
			.iter()
			.position(|b| b == "CAD-PROV-10Y")
			.expect("bucket");
		assert_eq!(ds.intent[ds.intent_index(60, 0, b0)], 1.0);
	}
}
