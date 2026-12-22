//! Time-shift falsification engine, deterministic PRNG, bin-block bootstrap
//! confidence intervals, and truthful signal verdict classification.

use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::{
	BinUnit, DatasetSummary, EventDataset, LmdError,
	glm::{
		ChatFeatures, LogitConfig, PROB_EPS, RfqFeatures, Standardizer, build_design_matrix,
		feature_count, fill_feature_row, fit_weighted_logit, predict_row_prob,
	},
	synth::{WorldConfig, generate_world},
};

/// Deterministic 64-bit pseudorandom number generator (`Xoshiro256**` seeded
/// via `SplitMix64`) requiring zero external randomness crates.
#[derive(Debug, Clone)]
pub struct Rng64 {
	s:            [u64; 4],
	spare_normal: Option<f64>,
}

impl Rng64 {
	/// Creates a deterministic PRNG from a 64-bit seed using `SplitMix64` state
	/// expansion.
	pub const fn from_seed(seed: u64) -> Self {
		let (s0, st) = splitmix64_next(seed);
		let (s1, st) = splitmix64_next(st);
		let (s2, st) = splitmix64_next(st);
		let (s3, _) = splitmix64_next(st);
		// Ensure non-zero state even on pathological seeds.
		let state = if (s0 | s1 | s2 | s3) == 0 {
			[0x9e37_79b9_7f4a_7c15, 0xbf58_476d_1ce4_e5b9, 0x94d0_49bb_1331_11eb, 1]
		} else {
			[s0, s1, s2, s3]
		};
		Self { s: state, spare_normal: None }
	}

	/// Advances the generator and returns the next uniformly distributed `u64`.
	#[inline]
	pub const fn next_u64(&mut self) -> u64 {
		let result = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
		let t = self.s[1] << 17;
		self.s[2] ^= self.s[0];
		self.s[3] ^= self.s[1];
		self.s[1] ^= self.s[2];
		self.s[0] ^= self.s[3];
		self.s[2] ^= t;
		self.s[3] = self.s[3].rotate_left(45);
		result
	}

	/// Uniform `f64` in `[0.0, 1.0)` with full 53-bit significand precision.
	#[inline]
	pub fn next_f64(&mut self) -> f64 {
		const SCALE: f64 = 1.0 / ((1_u64 << 53) as f64);
		((self.next_u64() >> 11) as f64) * SCALE
	}

	/// Unbiased uniform `usize` in `[0, upper)` via rejection sampling.
	#[inline]
	pub const fn next_usize(&mut self, upper: usize) -> usize {
		if upper <= 1 {
			return 0;
		}
		let span = upper as u64;
		let zone = u64::MAX - (u64::MAX % span);
		loop {
			let v = self.next_u64();
			if v < zone {
				return (v % span) as usize;
			}
		}
	}

	/// Unbiased uniform `usize` in inclusive range `[low, high]`.
	#[inline]
	pub const fn next_usize_inclusive(&mut self, low: usize, high: usize) -> usize {
		if high <= low {
			return low;
		}
		low + self.next_usize(high - low + 1)
	}

	/// Standard normal `N(0, 1)` sample via the polar/Box-Muller transform.
	pub fn next_normal(&mut self) -> f64 {
		if let Some(spare) = self.spare_normal.take() {
			return spare;
		}
		let u1 = (1.0 - self.next_f64()).max(f64::MIN_POSITIVE);
		let u2 = self.next_f64();
		let r = (-2.0 * u1.ln()).sqrt();
		let theta = std::f64::consts::TAU * u2;
		self.spare_normal = Some(r * theta.sin());
		r * theta.cos()
	}

	/// Log-normal sample `exp(mu + sigma * Z)`.
	pub fn next_lognormal(&mut self, mu: f64, sigma: f64) -> f64 {
		(mu + sigma * self.next_normal()).exp()
	}

	/// Gamma sample with shape `alpha > 0` and unit scale via Marsaglia-Tsang.
	pub fn next_gamma(&mut self, alpha: f64) -> f64 {
		if alpha < 1.0 {
			let g = self.next_gamma(alpha + 1.0);
			let u = (1.0 - self.next_f64()).max(f64::MIN_POSITIVE);
			return g * u.powf(1.0 / alpha);
		}
		let d = alpha - 1.0 / 3.0;
		let c = 1.0 / (9.0 * d).sqrt();
		loop {
			let x = self.next_normal();
			let v_base = 1.0 + c * x;
			if v_base <= 0.0 {
				continue;
			}
			let v = v_base * v_base * v_base;
			let u = self.next_f64();
			let x2 = x * x;
			if u < 1.0 - 0.0331 * x2 * x2 {
				return d * v;
			}
			if u.max(f64::MIN_POSITIVE).ln() < 0.5 * x2 + d * (1.0 - v + v.ln()) {
				return d * v;
			}
		}
	}

	/// Beta sample `Beta(a, b)`.
	pub fn next_beta(&mut self, a: f64, b: f64) -> f64 {
		let x = self.next_gamma(a);
		let y = self.next_gamma(b);
		x / (x + y)
	}

	/// Poisson count sample with rate `lambda >= 0`.
	pub fn next_poisson(&mut self, lambda: f64) -> u32 {
		if lambda <= 0.0 {
			return 0;
		}
		if lambda < 30.0 {
			let l = (-lambda).exp();
			let mut k = 0_u32;
			let mut p = 1.0_f64;
			loop {
				k += 1;
				p *= self.next_f64();
				if p <= l {
					return k - 1;
				}
			}
		}
		// Atkinson's Algorithm PA for larger lambda.
		let c = 0.767 - 3.36 / lambda;
		let beta = std::f64::consts::PI / (3.0 * lambda).sqrt();
		let alpha = beta * lambda;
		let k_const = c.ln() - lambda - beta.ln();
		loop {
			let u = self.next_f64().clamp(1e-15, 1.0 - 1e-15);
			let x = (alpha - ((1.0 - u) / u).ln()) / beta;
			if x < -0.5 {
				continue;
			}
			let n = (x + 0.5).floor();
			let v = self.next_f64().max(f64::MIN_POSITIVE);
			let y = alpha - beta * x;
			let ey = y.exp();
			let lhs = y + (v / ((1.0 + ey) * (1.0 + ey))).ln();
			let rhs = k_const + n * lambda.ln() - ln_factorial(n);
			if lhs <= rhs {
				return n as u32;
			}
		}
	}

	/// Binomial count sample `Binomial(n, p)`.
	pub fn next_binomial(&mut self, n: u32, p: f64) -> u32 {
		if n == 0 || p <= 0.0 {
			return 0;
		}
		if p >= 1.0 {
			return n;
		}
		let mut hits = 0_u32;
		for _ in 0..n {
			if self.next_f64() < p {
				hits += 1;
			}
		}
		hits
	}

	/// Geometric sample on `{1, 2, ...}` with success probability `p in (0, 1]`,
	/// matching `NumPy`'s `rng.geometric(p)`.
	pub fn next_geometric(&mut self, p: f64) -> usize {
		if p >= 1.0 {
			return 1;
		}
		let u = (1.0 - self.next_f64()).max(f64::MIN_POSITIVE);
		let k = (u.ln() / (1.0 - p).ln()).floor() as usize + 1;
		k.max(1)
	}

	/// Samples an index from a precomputed cumulative probability distribution.
	pub fn next_from_cdf(&mut self, cdf: &[f64]) -> usize {
		if cdf.is_empty() {
			return 0;
		}
		let u = self.next_f64();
		let idx = cdf.partition_point(|&v| v < u);
		idx.min(cdf.len() - 1)
	}
}

/// Single `SplitMix64` transition returning `(output, next_state)`.
const fn splitmix64_next(state: u64) -> (u64, u64) {
	let next = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
	let mut z = next;
	z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	(z ^ (z >> 31), next)
}

/// Accurate `ln(n!)` via Stirling series for large `n` and exact sum for small
/// `n`.
fn ln_factorial(n: f64) -> f64 {
	if n <= 1.0 {
		return 0.0;
	}
	if n <= 20.0 {
		let limit = n.floor() as u32;
		let mut acc = 0.0_f64;
		for k in 2..=limit {
			acc += f64::from(k).ln();
		}
		return acc;
	}
	// Stirling approximation accurate to < 1e-11 for n > 20.
	let inv = 1.0 / n;
	let inv2 = inv * inv;
	n * n.ln() - n
		+ 0.5 * (std::f64::consts::TAU * n).ln()
		+ inv * (1.0 / 12.0 - inv2 * (1.0 / 360.0 - inv2 / 1260.0))
}

/// Held-out information gain in `bits/RFQ` with 95% bin-block bootstrap CI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct InfoGain {
	/// Point estimate in bits per held-out positive RFQ cell.
	pub estimate:  f64,
	/// Lower bound (`2.5%` percentile) of the 95% bin-block bootstrap CI.
	pub ci95_low:  f64,
	/// Upper bound (`97.5%` percentile) of the 95% bin-block bootstrap CI.
	pub ci95_high: f64,
}

/// Truthful falsification verdict for Hypothesis H1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalVerdict {
	/// Timing lift clears the 95% CI falsification gate (`chat_timing.ci95_low >
	/// 0.0`).
	VerifiedTimingLift,
	/// Timing lift fails the 95% CI gate, while static client-bucket colour
	/// clears it.
	StaticColourOnly,
	/// Neither timing lift nor static colour clears the 95% CI gate.
	NoChatSignal,
}

impl SignalVerdict {
	/// Concise institutional label for CLI and UI display.
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::VerifiedTimingLift => "VERIFIED_TIMING_LIFT",
			Self::StaticColourOnly => "STATIC_COLOUR_ONLY",
			Self::NoChatSignal => "NO_CHAT_SIGNAL",
		}
	}
}

/// Classifies a falsification result strictly according to the 95% CI gate.
pub const fn classify_signal(chat_timing: &InfoGain, chat_static: &InfoGain) -> SignalVerdict {
	if chat_timing.ci95_low > 0.0 {
		SignalVerdict::VerifiedTimingLift
	} else if chat_static.ci95_low > 0.0 {
		SignalVerdict::StaticColourOnly
	} else {
		SignalVerdict::NoChatSignal
	}
}

/// Predicted vs observed event rate in a top-quantile score tail.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CalibrationBucket {
	/// Mean predicted probability in the tail slice.
	pub predicted_mean: f64,
	/// Observed empirical RFQ frequency in the tail slice.
	pub observed_mean:  f64,
}

/// Empirical 3-bin forward RFQ conversion rates conditional on chat activity.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ConversionStats {
	/// `P(RFQ in next 3 bins | chat in bin)` over all held-out cells.
	pub p_rfq_given_chat:          f64,
	/// `P(RFQ in next 3 bins | no chat in bin)` over all held-out cells.
	pub p_rfq_given_no_chat:       f64,
	/// `P(RFQ in next 3 bins | chat in bin)` when no RFQ occurred in prior 5
	/// bins.
	pub p_rfq_given_chat_fresh:    f64,
	/// `P(RFQ in next 3 bins | no chat in bin)` when no RFQ occurred in prior 5
	/// bins.
	pub p_rfq_given_no_chat_fresh: f64,
}

/// Newton-Raphson convergence metrics for the three nested GLM fits.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelFitDiagnostics {
	/// Iterations taken by the `history` model.
	pub history_iters:              usize,
	/// Iterations taken by the `history+chat` model.
	pub history_chat_iters:         usize,
	/// Iterations taken by the `history+shifted chat` model.
	pub history_shifted_chat_iters: usize,
	/// Maximum gradient L-infinity norm across all three converged models.
	pub max_grad_inf_norm:          f64,
	/// True iff all three models converged cleanly.
	pub all_converged:              bool,
}

/// Configuration for [`evaluate_dataset`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EvalConfig {
	/// Fraction of post-burn-in bins held out for out-of-sample evaluation.
	pub test_frac:    f64,
	/// Deterministic PRNG seed for subsampling, time-shift control, and
	/// bootstrap.
	pub seed:         u64,
	/// Number of bin-block bootstrap replicates for 95% confidence intervals.
	pub n_boot:       usize,
	/// Target top-`k` cells per bin for ranking lift evaluation.
	pub top_k:        usize,
	/// Maximum non-event training rows retained before inverse-probability
	/// weighting.
	pub max_neg_rows: usize,
	/// L2 ridge regularization and Newton-Raphson tolerances.
	pub logit:        LogitConfig,
}

impl Default for EvalConfig {
	fn default() -> Self {
		Self {
			test_frac:    0.4,
			seed:         0,
			n_boot:       2_000,
			top_k:        50,
			max_neg_rows: 1_000_000,
			logit:        LogitConfig::default(),
		}
	}
}

/// Complete held-out LMD falsification evaluation report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluationReport {
	/// Label of the evaluated world or CSV file.
	pub label: String,
	/// Discrete time bin unit (`day` or `hour`).
	pub bin_unit: BinUnit,
	/// Summary activity counts across the full dataset.
	pub summary: DatasetSummary,
	/// Number of held-out time bins evaluated.
	pub test_bins: usize,
	/// Bin index separating training from held-out evaluation.
	pub split_bin: usize,
	/// Total held-out positive RFQ cells (`n`).
	pub held_out_rfq_cells: usize,
	/// Empirical positive cell rate on the training window.
	pub train_base_rate: f64,
	/// `history` vs constant baseline (`bits/RFQ`).
	pub skill_history: InfoGain,
	/// `history+chat` vs constant baseline (`bits/RFQ`).
	pub skill_history_chat: InfoGain,
	/// `history+shifted chat` vs constant baseline (`bits/RFQ`).
	pub skill_history_shifted_chat: InfoGain,
	/// Total chat gain over history (`history+chat - history`).
	pub chat_total: InfoGain,
	/// Static colour surviving time-shift (`history+shifted chat - history`).
	pub chat_static: InfoGain,
	/// Causal timing gain destroyed by time-shift (`history+chat -
	/// history+shifted chat`, H1).
	pub chat_timing: InfoGain,
	/// Effective top-`k` cells evaluated per bin.
	pub top_k: usize,
	/// Top-`k` hit-rate lift over base rate for `history`.
	pub lift_history: f64,
	/// Top-`k` hit-rate lift over base rate for `history+chat`.
	pub lift_history_chat: f64,
	/// Held-out ROC AUC for `history`.
	pub auc_history: f64,
	/// Held-out ROC AUC for `history+chat`.
	pub auc_history_chat: f64,
	/// Calibration of the top 1% `history+chat` scores.
	pub calibration_top_1pct: CalibrationBucket,
	/// Calibration of the top 0.1% `history+chat` scores.
	pub calibration_top_0_1pct: CalibrationBucket,
	/// Conditional 3-bin RFQ conversion rates for real chat.
	pub conversion_chat: ConversionStats,
	/// Conditional 3-bin RFQ conversion rates for time-shifted control chat.
	pub conversion_shifted_control: ConversionStats,
	/// Convergence telemetry across the three nested GLM fits.
	pub fit_diagnostics: ModelFitDiagnostics,
	/// Truthful falsification verdict for Hypothesis H1.
	pub verdict: SignalVerdict,
}

/// Compact dual-world pilot desk benchmark report for Desk UI and CLI
/// diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PilotLmdReport {
	/// PRNG seed used for both signal and null worlds.
	pub seed: u64,
	/// Wall-clock runtime of both worlds combined, in milliseconds.
	pub elapsed_ms: f64,
	/// Falsification report on the planted-signal desk world.
	pub signal_world: EvaluationReport,
	/// Falsification report on the zero-timing null control desk world.
	pub null_world: EvaluationReport,
	/// True iff signal world yields `VerifiedTimingLift` and null control does
	/// not.
	pub falsification_gate_passed: bool,
}

impl EvaluationReport {
	/// Serializes this evaluation report as pretty-printed JSON.
	pub fn to_json_pretty(&self) -> Result<String, LmdError> {
		serde_json::to_string_pretty(self)
			.map_err(|err| LmdError::NumericalFailure(format!("JSON serialization failed: {err}")))
	}
}

impl PilotLmdReport {
	/// Serializes this pilot-desk benchmark report as pretty-printed JSON.
	pub fn to_json_pretty(&self) -> Result<String, LmdError> {
		serde_json::to_string_pretty(self)
			.map_err(|err| LmdError::NumericalFailure(format!("JSON serialization failed: {err}")))
	}
}

/// Null control: circularly rolls each client's chat timeline by a random shift
/// in `T/3 ..= 2T/3` bins, preserving static per-client bucket affinity while
/// destroying temporal anticipation.
pub fn shift_chat(
	intent: &[f32],
	intent_any: &[f32],
	t_bins: usize,
	clients: usize,
	buckets: usize,
	rng: &mut Rng64,
) -> Result<(Vec<f32>, Vec<f32>), LmdError> {
	let cb = clients * buckets;
	if intent.len() != t_bins * cb {
		return Err(LmdError::DimensionMismatch {
			expected: t_bins * cb,
			actual:   intent.len(),
			context:  "shift_chat intent",
		});
	}
	if intent_any.len() != t_bins * clients {
		return Err(LmdError::DimensionMismatch {
			expected: t_bins * clients,
			actual:   intent_any.len(),
			context:  "shift_chat intent_any",
		});
	}
	let mut shifted_i = vec![0.0_f32; intent.len()];
	let mut shifted_ic = vec![0.0_f32; intent_any.len()];
	if t_bins == 0 {
		return Ok((shifted_i, shifted_ic));
	}
	let low = (t_bins / 3).max(1).min(t_bins - 1);
	let high = ((2 * t_bins) / 3).max(low).min(t_bins - 1);

	for c in 0..clients {
		let shift = rng.next_usize_inclusive(low, high);
		for t in 0..t_bins {
			let dst_t = (t + shift) % t_bins;
			shifted_ic[dst_t * clients + c] = intent_any[t * clients + c];
			let src_off = t * cb + c * buckets;
			let dst_off = dst_t * cb + c * buckets;
			shifted_i[dst_off..dst_off + buckets].copy_from_slice(&intent[src_off..src_off + buckets]);
		}
	}
	Ok((shifted_i, shifted_ic))
}

/// Computes tie-averaged ROC AUC via the Mann-Whitney U rank-sum statistic.
///
/// Returns `0.5` if all labels are identical.
pub fn roc_auc(scores: &[f64], labels: &[bool]) -> f64 {
	let n = scores.len().min(labels.len());
	if n == 0 {
		return 0.5;
	}
	let n_pos = labels[..n].iter().filter(|&&y| y).count();
	let n_neg = n - n_pos;
	if n_pos == 0 || n_neg == 0 {
		return 0.5;
	}

	let mut order: Vec<usize> = (0..n).collect();
	order.sort_by(|&a, &b| scores[a].total_cmp(&scores[b]));

	let mut rank_sum = 0.0_f64;
	let mut idx = 0;
	while idx < n {
		let mut end = idx + 1;
		let s = scores[order[idx]];
		while end < n && scores[order[end]] == s {
			end += 1;
		}
		// Average 1-based rank across tied scores in `[idx, end)`.
		let avg_rank = 0.5 * ((idx + 1 + end) as f64);
		for &orig in &order[idx..end] {
			if labels[orig] {
				rank_sum += avg_rank;
			}
		}
		idx = end;
	}

	let n1 = n_pos as f64;
	let n0 = n_neg as f64;
	(rank_sum - n1 * (n1 + 1.0) * 0.5) / (n1 * n0)
}

/// Linear-interpolated percentile matching `NumPy`'s `np.percentile` (`q` in
/// `[0, 1]`).
fn sorted_percentile(sorted: &[f64], q: f64) -> f64 {
	if sorted.is_empty() {
		return 0.0;
	}
	if sorted.len() == 1 {
		return sorted[0];
	}
	let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
	let lo = pos.floor() as usize;
	let hi = pos.ceil() as usize;
	let frac = pos - (lo as f64);
	sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

/// Computes point estimate and 95% bin-block bootstrap CI for `bits/RFQ` gain
/// of model `a` over model `b`.
fn bootstrap_info_gain(
	ll_a: &[f64],
	ll_b: &[f64],
	npos: &[f64],
	boot_indices: &[usize],
	n_boot: usize,
) -> InfoGain {
	let n_bins = npos.len();
	let diff: Vec<f64> = ll_a.iter().zip(ll_b.iter()).map(|(&a, &b)| a - b).collect();
	let total_diff: f64 = diff.iter().copied().sum();
	let total_pos: f64 = npos.iter().copied().sum::<f64>().max(1.0);
	let estimate = total_diff / total_pos;

	if n_boot == 0 || n_bins == 0 {
		return InfoGain { estimate, ci95_low: estimate, ci95_high: estimate };
	}

	let mut samples = Vec::with_capacity(n_boot);
	for b in 0..n_boot {
		let slice = &boot_indices[b * n_bins..(b + 1) * n_bins];
		let mut d_sum = 0.0_f64;
		let mut p_sum = 0.0_f64;
		for &t in slice {
			d_sum += diff[t];
			p_sum += npos[t];
		}
		samples.push(d_sum / p_sum.max(1.0));
	}
	samples.sort_by(f64::total_cmp);

	InfoGain {
		estimate,
		ci95_low: sorted_percentile(&samples, 0.025),
		ci95_high: sorted_percentile(&samples, 0.975),
	}
}

/// Evaluates top-`k` per-bin hit-rate lift over the held-out base rate.
fn top_k_lift(preds: &[f64], labels: &[bool], n_bins: usize, cells: usize, k: usize) -> f64 {
	let total_pos = labels.iter().filter(|&&y| y).count();
	if total_pos == 0 || n_bins == 0 || cells == 0 || k == 0 {
		return 0.0;
	}
	let base_rate = (total_pos as f64) / ((n_bins * cells) as f64);
	let mut indices: Vec<usize> = (0..cells).collect();
	let mut top_hits = 0_usize;
	for t in 0..n_bins {
		let p_bin = &preds[t * cells..(t + 1) * cells];
		let y_bin = &labels[t * cells..(t + 1) * cells];
		for (slot, val) in indices.iter_mut().enumerate() {
			*val = slot;
		}
		let nth = k.min(cells) - 1;
		indices.select_nth_unstable_by(nth, |&a, &b| p_bin[b].total_cmp(&p_bin[a]));
		for &cell in &indices[..k.min(cells)] {
			if y_bin[cell] {
				top_hits += 1;
			}
		}
	}
	let top_rate = (top_hits as f64) / ((n_bins * k.min(cells)) as f64);
	top_rate / base_rate
}

/// Evaluates predicted vs observed calibration in the top `share_pct` percent
/// of predicted scores in `O(n)` time via quickselect.
fn calibration_tail(preds: &[f64], labels: &[bool], share_pct: f64) -> CalibrationBucket {
	if preds.is_empty() {
		return CalibrationBucket { predicted_mean: 0.0, observed_mean: 0.0 };
	}
	let mut buf = preds.to_vec();
	let pos =
		((1.0 - share_pct / 100.0).clamp(0.0, 1.0) * ((buf.len() - 1) as f64)).floor() as usize;
	let (_, pivot, _) = buf.select_nth_unstable_by(pos, f64::total_cmp);
	let threshold = *pivot;
	let mut p_sum = 0.0_f64;
	let mut y_sum = 0.0_f64;
	let mut count = 0_usize;
	for (&p, &y) in preds.iter().zip(labels.iter()) {
		if p >= threshold {
			p_sum += p;
			if y {
				y_sum += 1.0;
			}
			count += 1;
		}
	}
	if count == 0 {
		return CalibrationBucket { predicted_mean: 0.0, observed_mean: 0.0 };
	}
	let denom = count as f64;
	CalibrationBucket { predicted_mean: p_sum / denom, observed_mean: y_sum / denom }
}

/// Computes 3-bin forward RFQ conversion rates conditional on chat activity,
/// matching `lmd.py::conversion`.
fn compute_conversion(dataset: &EventDataset, intent: &[f32], t0: usize) -> ConversionStats {
	let h = 3_usize;
	let t_bins = dataset.t_bins;
	let cb = dataset.clients * dataset.buckets;
	if t_bins <= t0 + h {
		return ConversionStats {
			p_rfq_given_chat:          0.0,
			p_rfq_given_no_chat:       0.0,
			p_rfq_given_chat_fresh:    0.0,
			p_rfq_given_no_chat_fresh: 0.0,
		};
	}

	let mut active = vec![false; t_bins * cb];
	for t in 0..t_bins {
		for c in 0..dataset.clients {
			for b in 0..dataset.buckets {
				let mut any_rfq = false;
				for s in 0..dataset.sides {
					if dataset.rfq[dataset.rfq_index(t, c, b, s)] > 0.0 {
						any_rfq = true;
						break;
					}
				}
				active[t * cb + c * dataset.buckets + b] = any_rfq;
			}
		}
	}

	let mut talk_n = 0_u64;
	let mut talk_hit = 0_u64;
	let mut no_talk_n = 0_u64;
	let mut no_talk_hit = 0_u64;
	let mut fresh_talk_n = 0_u64;
	let mut fresh_talk_hit = 0_u64;
	let mut fresh_no_talk_n = 0_u64;
	let mut fresh_no_talk_hit = 0_u64;

	for t in t0..(t_bins - h) {
		for idx in 0..cb {
			let talk = intent[t * cb + idx] > 0.0;
			let mut fut = false;
			for j in 1..=h {
				if active[(t + j) * cb + idx] {
					fut = true;
					break;
				}
			}
			let mut recent = false;
			for j in 0..5 {
				if t >= j && active[(t - j) * cb + idx] {
					recent = true;
					break;
				}
			}
			let fresh = !recent;
			if talk {
				talk_n += 1;
				if fut {
					talk_hit += 1;
				}
				if fresh {
					fresh_talk_n += 1;
					if fut {
						fresh_talk_hit += 1;
					}
				}
			} else {
				no_talk_n += 1;
				if fut {
					no_talk_hit += 1;
				}
				if fresh {
					fresh_no_talk_n += 1;
					if fut {
						fresh_no_talk_hit += 1;
					}
				}
			}
		}
	}

	let rate = |hits: u64, n: u64| {
		if n > 0 {
			(hits as f64) / (n as f64)
		} else {
			0.0
		}
	};
	ConversionStats {
		p_rfq_given_chat:          rate(talk_hit, talk_n),
		p_rfq_given_no_chat:       rate(no_talk_hit, no_talk_n),
		p_rfq_given_chat_fresh:    rate(fresh_talk_hit, fresh_talk_n),
		p_rfq_given_no_chat_fresh: rate(fresh_no_talk_hit, fresh_no_talk_n),
	}
}

/// Fits a single nested GLM on `train_indices` (or all rows in `burn..split`
/// when `train_indices` is `None`) and streams held-out predictions over bins
/// `split..(T - 1)` without materializing a dense test design matrix.
fn fit_and_predict_model(
	dataset: &EventDataset,
	rfq_feat: &RfqFeatures,
	chat_feat: Option<&ChatFeatures>,
	burn: usize,
	split: usize,
	train_indices: Option<&[usize]>,
	train_y: &[f64],
	train_w: &[f64],
	logit_cfg: LogitConfig,
) -> Result<(Vec<f64>, crate::glm::LogitFit), LmdError> {
	let mut dm = build_design_matrix(dataset, rfq_feat, chat_feat, burn, split, train_indices)?;
	let scaler = Standardizer::fit(&dm.data, dm.n_rows, dm.n_features, train_w)?;
	scaler.transform_in_place(&mut dm.data, dm.n_features)?;
	let fit = fit_weighted_logit(&dm.data, dm.n_rows, dm.n_features, train_y, train_w, logit_cfg)?;

	let n_test_bins = dataset.t_bins - 1 - split;
	let cells = dataset.cells_per_bin();
	let mut preds = Vec::with_capacity(n_test_bins * cells);
	let n_features = feature_count(dataset.sides, chat_feat.is_some());
	let mut row_buf = vec![0.0_f64; n_features];

	for t in split..(dataset.t_bins - 1) {
		let cal_next = &dataset.calendar[t + 1];
		for c in 0..dataset.clients {
			for b in 0..dataset.buckets {
				for s in 0..dataset.sides {
					fill_feature_row(&mut row_buf, rfq_feat, chat_feat, cal_next, t, c, b, s);
					scaler.transform_row_in_place(&mut row_buf);
					preds.push(predict_row_prob(&row_buf, &fit.beta));
				}
			}
		}
	}

	Ok((preds, fit))
}

/// Runs the complete held-out LMD falsification pipeline (`history`,
/// `history+chat`, `history+shifted chat`) with 95% bin-block bootstrap CIs.
pub fn evaluate_dataset(
	dataset: &EventDataset,
	config: &EvalConfig,
) -> Result<EvaluationReport, LmdError> {
	dataset.validate()?;
	if !(0.05..=0.90).contains(&config.test_frac) {
		return Err(LmdError::InvalidConfig(format!(
			"test_frac must be in [0.05, 0.90], got {}",
			config.test_frac
		)));
	}

	let t_bins = dataset.t_bins;
	let cells = dataset.cells_per_bin();
	let burn = 10_usize.min(t_bins / 4);
	let usable = t_bins - 1 - burn;
	let train_bins = ((usable as f64) * (1.0 - config.test_frac)).floor() as usize;
	let split = burn + train_bins;
	if split <= burn || split >= t_bins - 1 {
		return Err(LmdError::InsufficientData(format!(
			"cannot form non-empty train/test split from T={t_bins}, burn={burn}, test_frac={}",
			config.test_frac
		)));
	}

	let mut rng = Rng64::from_seed(config.seed);

	// Collect training positive and negative cells (Y[t] = R[t+1] > 0).
	let train_total = (split - burn) * cells;
	let mut pos_count = 0_usize;
	for t in burn..split {
		let target_off = (t + 1) * cells;
		for cell in 0..cells {
			if dataset.rfq[target_off + cell] > 0.0 {
				pos_count += 1;
			}
		}
	}
	if pos_count == 0 {
		return Err(LmdError::InsufficientData(String::from(
			"training window contains zero RFQ events",
		)));
	}

	let neg_count = train_total - pos_count;
	let train_base_rate =
		((pos_count as f64) / (train_total as f64)).clamp(PROB_EPS, 1.0 - PROB_EPS);
	let q = ((config.max_neg_rows as f64) / (neg_count.max(1) as f64)).min(1.0);

	let (train_indices, train_y, train_w): (Option<Vec<usize>>, Vec<f64>, Vec<f64>) = if q >= 1.0 {
		// Sequential zero-scatter path when no negative subsampling is needed.
		let mut y = Vec::with_capacity(train_total);
		for t in burn..split {
			let target_off = (t + 1) * cells;
			for cell in 0..cells {
				y.push(if dataset.rfq[target_off + cell] > 0.0 {
					1.0
				} else {
					0.0
				});
			}
		}
		(None, y, vec![1.0_f64; train_total])
	} else {
		let mut indices = Vec::with_capacity(pos_count + config.max_neg_rows);
		let mut y = Vec::with_capacity(pos_count + config.max_neg_rows);
		let mut w = Vec::with_capacity(pos_count + config.max_neg_rows);
		let neg_weight = 1.0 / q;
		for t in burn..split {
			let target_off = (t + 1) * cells;
			let rel_off = (t - burn) * cells;
			for cell in 0..cells {
				if dataset.rfq[target_off + cell] > 0.0 {
					indices.push(rel_off + cell);
					y.push(1.0);
					w.push(1.0);
				} else if rng.next_f64() < q {
					indices.push(rel_off + cell);
					y.push(0.0);
					w.push(neg_weight);
				}
			}
		}
		(Some(indices), y, w)
	};

	let (shifted_i, shifted_ic) = shift_chat(
		&dataset.intent,
		&dataset.intent_any,
		dataset.t_bins,
		dataset.clients,
		dataset.buckets,
		&mut rng,
	)?;

	let rfq_feat = RfqFeatures::compute(dataset)?;
	let chat_feat = ChatFeatures::compute(
		&dataset.intent,
		&dataset.intent_any,
		dataset.t_bins,
		dataset.clients,
		dataset.buckets,
	)?;
	let shifted_chat_feat = ChatFeatures::compute(
		&shifted_i,
		&shifted_ic,
		dataset.t_bins,
		dataset.clients,
		dataset.buckets,
	)?;

	let (pred_hist, fit_hist) = fit_and_predict_model(
		dataset,
		&rfq_feat,
		None,
		burn,
		split,
		train_indices.as_deref(),
		&train_y,
		&train_w,
		config.logit,
	)?;
	let (pred_chat, fit_chat) = fit_and_predict_model(
		dataset,
		&rfq_feat,
		Some(&chat_feat),
		burn,
		split,
		train_indices.as_deref(),
		&train_y,
		&train_w,
		config.logit,
	)?;
	let (pred_shifted, fit_shifted) = fit_and_predict_model(
		dataset,
		&rfq_feat,
		Some(&shifted_chat_feat),
		burn,
		split,
		train_indices.as_deref(),
		&train_y,
		&train_w,
		config.logit,
	)?;

	let n_test_bins = t_bins - 1 - split;
	let mut y_test = vec![false; n_test_bins * cells];
	let mut npos = vec![0.0_f64; n_test_bins];
	let mut ll_hist = vec![0.0_f64; n_test_bins];
	let mut ll_chat = vec![0.0_f64; n_test_bins];
	let mut ll_shifted = vec![0.0_f64; n_test_bins];
	let mut ll_const = vec![0.0_f64; n_test_bins];

	let log2_base = train_base_rate.log2();
	let log2_one_minus_base = (1.0 - train_base_rate).log2();

	for rel_t in 0..n_test_bins {
		let target_off = (split + rel_t + 1) * cells;
		let bin_off = rel_t * cells;
		let mut pos_in_bin = 0.0_f64;
		let mut s_h = 0.0_f64;
		let mut s_c = 0.0_f64;
		let mut s_s = 0.0_f64;
		for cell in 0..cells {
			let y = dataset.rfq[target_off + cell] > 0.0;
			y_test[bin_off + cell] = y;
			let ph = pred_hist[bin_off + cell];
			let pc = pred_chat[bin_off + cell];
			let ps = pred_shifted[bin_off + cell];
			if y {
				pos_in_bin += 1.0;
				s_h += ph.log2();
				s_c += pc.log2();
				s_s += ps.log2();
			} else {
				s_h += (1.0 - ph).log2();
				s_c += (1.0 - pc).log2();
				s_s += (1.0 - ps).log2();
			}
		}
		npos[rel_t] = pos_in_bin;
		ll_hist[rel_t] = s_h;
		ll_chat[rel_t] = s_c;
		ll_shifted[rel_t] = s_s;
		ll_const[rel_t] =
			pos_in_bin * log2_base + ((cells as f64) - pos_in_bin) * log2_one_minus_base;
	}

	let held_out_rfq_cells = npos.iter().copied().sum::<f64>().round() as usize;
	if held_out_rfq_cells == 0 {
		return Err(LmdError::InsufficientData(String::from(
			"held-out test window contains zero RFQ events",
		)));
	}

	// Deterministic shared bin-block bootstrap indices across all comparisons.
	let mut boot_rng = Rng64::from_seed(config.seed);
	let mut boot_indices = Vec::with_capacity(config.n_boot * n_test_bins);
	for _ in 0..(config.n_boot * n_test_bins) {
		boot_indices.push(boot_rng.next_usize(n_test_bins));
	}

	let skill_history =
		bootstrap_info_gain(&ll_hist, &ll_const, &npos, &boot_indices, config.n_boot);
	let skill_history_chat =
		bootstrap_info_gain(&ll_chat, &ll_const, &npos, &boot_indices, config.n_boot);
	let skill_history_shifted_chat =
		bootstrap_info_gain(&ll_shifted, &ll_const, &npos, &boot_indices, config.n_boot);
	let chat_total = bootstrap_info_gain(&ll_chat, &ll_hist, &npos, &boot_indices, config.n_boot);
	let chat_static =
		bootstrap_info_gain(&ll_shifted, &ll_hist, &npos, &boot_indices, config.n_boot);
	let chat_timing =
		bootstrap_info_gain(&ll_chat, &ll_shifted, &npos, &boot_indices, config.n_boot);

	let top_k = config.top_k.min((cells / 10).max(1)).min(cells);
	let lift_history = top_k_lift(&pred_hist, &y_test, n_test_bins, cells, top_k);
	let lift_history_chat = top_k_lift(&pred_chat, &y_test, n_test_bins, cells, top_k);
	let auc_history = roc_auc(&pred_hist, &y_test);
	let auc_history_chat = roc_auc(&pred_chat, &y_test);

	let calibration_top_1pct = calibration_tail(&pred_chat, &y_test, 1.0);
	let calibration_top_0_1pct = calibration_tail(&pred_chat, &y_test, 0.1);

	let conversion_chat = compute_conversion(dataset, &dataset.intent, split);
	let mut ctrl_rng = Rng64::from_seed(config.seed.wrapping_add(1));
	let (ctrl_shifted_i, _) = shift_chat(
		&dataset.intent,
		&dataset.intent_any,
		dataset.t_bins,
		dataset.clients,
		dataset.buckets,
		&mut ctrl_rng,
	)?;
	let conversion_shifted_control = compute_conversion(dataset, &ctrl_shifted_i, split);

	let fit_diagnostics = ModelFitDiagnostics {
		history_iters:              fit_hist.iterations,
		history_chat_iters:         fit_chat.iterations,
		history_shifted_chat_iters: fit_shifted.iterations,
		max_grad_inf_norm:          fit_hist
			.grad_inf_norm
			.max(fit_chat.grad_inf_norm)
			.max(fit_shifted.grad_inf_norm),
		all_converged:              fit_hist.converged && fit_chat.converged && fit_shifted.converged,
	};

	let verdict = classify_signal(&chat_timing, &chat_static);

	Ok(EvaluationReport {
		label: dataset.label.clone(),
		bin_unit: dataset.bin_unit,
		summary: dataset.summary(),
		test_bins: n_test_bins,
		split_bin: split,
		held_out_rfq_cells,
		train_base_rate,
		skill_history,
		skill_history_chat,
		skill_history_shifted_chat,
		chat_total,
		chat_static,
		chat_timing,
		top_k,
		lift_history,
		lift_history_chat,
		auc_history,
		auc_history_chat,
		calibration_top_1pct,
		calibration_top_0_1pct,
		conversion_chat,
		conversion_shifted_control,
		fit_diagnostics,
		verdict,
	})
}

/// Runs a compact, deterministic pilot-desk benchmark (`C=36, B=8, T=60`)
/// across both a planted-signal world and a zero-timing static-chatter null
/// world.
///
/// Designed to complete in under `150ms` in dev builds for interactive Desk UI
/// panels and CLI health checks.
pub fn evaluate_pilot_desk_benchmark(seed: u64) -> PilotLmdReport {
	let started = Instant::now();
	let eval_cfg = EvalConfig { seed, n_boot: 1_000, ..EvalConfig::default() };

	let signal_ds = generate_world(&WorldConfig::pilot_desk_signal(seed))
		.expect("pilot desk signal config is always valid");
	let signal_world =
		evaluate_dataset(&signal_ds, &eval_cfg).expect("pilot desk signal world always evaluates");

	let null_ds = generate_world(&WorldConfig::pilot_desk_null(seed))
		.expect("pilot desk null config is always valid");
	let null_world =
		evaluate_dataset(&null_ds, &eval_cfg).expect("pilot desk null world always evaluates");

	let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
	let falsification_gate_passed = signal_world.verdict == SignalVerdict::VerifiedTimingLift
		&& null_world.verdict != SignalVerdict::VerifiedTimingLift;

	PilotLmdReport { seed, elapsed_ms, signal_world, null_world, falsification_gate_passed }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn roc_auc_and_shift_chat_invariants() {
		// Perfect ranking -> 1.0, inverted -> 0.0, ties -> 0.5.
		assert!((roc_auc(&[0.1, 0.2, 0.8, 0.9], &[false, false, true, true]) - 1.0).abs() < 1e-12);
		assert!((roc_auc(&[0.9, 0.8, 0.2, 0.1], &[false, false, true, true]) - 0.0).abs() < 1e-12);
		assert!((roc_auc(&[0.5, 0.5, 0.5, 0.5], &[false, true, false, true]) - 0.5).abs() < 1e-12);
		// Partial tie: scores [0.1(F), 0.5(T), 0.5(F), 0.9(T)] -> avg rank of 0.5
		// is 2.5; pos ranks = 2.5 + 4 = 6.5 -> U = 6.5 - 3 = 3.5 -> AUC = 3.5 / 4
		// = 0.875.
		assert!((roc_auc(&[0.1, 0.5, 0.5, 0.9], &[false, true, false, true]) - 0.875).abs() < 1e-12);

		// shift_chat preserves per-(client, bucket) and per-client unbucketed
		// sums identically.
		let ds = generate_world(&WorldConfig::pilot_desk_signal(11)).expect("world");
		let mut rng = Rng64::from_seed(99);
		let (si, sic) =
			shift_chat(&ds.intent, &ds.intent_any, ds.t_bins, ds.clients, ds.buckets, &mut rng)
				.expect("shift_chat");
		for c in 0..ds.clients {
			for b in 0..ds.buckets {
				let orig_sum: f32 = (0..ds.t_bins)
					.map(|t| ds.intent[ds.intent_index(t, c, b)])
					.sum();
				let shifted_sum: f32 = (0..ds.t_bins).map(|t| si[ds.intent_index(t, c, b)]).sum();
				assert!((orig_sum - shifted_sum).abs() < 1e-4);
			}
			let orig_ic: f32 = (0..ds.t_bins)
				.map(|t| ds.intent_any[ds.intent_any_index(t, c)])
				.sum();
			let shifted_ic: f32 = (0..ds.t_bins).map(|t| sic[ds.intent_any_index(t, c)]).sum();
			assert!((orig_ic - shifted_ic).abs() < 1e-4);
		}

		// Truthful verdict truth table.
		let pos = InfoGain { estimate: 0.12, ci95_low: 0.04, ci95_high: 0.20 };
		let zero_cross = InfoGain { estimate: 0.01, ci95_low: -0.02, ci95_high: 0.04 };
		let exact_zero = InfoGain { estimate: 0.01, ci95_low: 0.0, ci95_high: 0.03 };
		assert_eq!(classify_signal(&pos, &pos), SignalVerdict::VerifiedTimingLift);
		assert_eq!(classify_signal(&pos, &zero_cross), SignalVerdict::VerifiedTimingLift);
		assert_eq!(classify_signal(&zero_cross, &pos), SignalVerdict::StaticColourOnly);
		assert_eq!(classify_signal(&exact_zero, &pos), SignalVerdict::StaticColourOnly);
		assert_eq!(classify_signal(&zero_cross, &zero_cross), SignalVerdict::NoChatSignal);
	}

	#[test]
	fn signal_world_detects_verified_timing_lift() {
		let cfg_world = WorldConfig {
			clients:        64,
			buckets:        12,
			days:           80,
			base_need_rate: 0.25,
			p_talk:         0.45,
			lead:           1.5,
			noise:          1.0,
			null_world:     false,
			seed:           1,
		};
		let ds = generate_world(&cfg_world).expect("signal world");
		let cfg = EvalConfig { seed: 1, n_boot: 1_000, ..EvalConfig::default() };
		let report = evaluate_dataset(&ds, &cfg).expect("evaluate signal world");
		eprintln!(
			"[LMD signal world C=64 B=12 T=80] verdict={} timing={:+.4} [{:+.4}, {:+.4}] \
			 static={:+.4} [{:+.4}, {:+.4}] chat_total={:+.4} auc={:.3}->{:.3} n={} iters={}/{}/{} \
			 max_grad={:.2e}",
			report.verdict.as_str(),
			report.chat_timing.estimate,
			report.chat_timing.ci95_low,
			report.chat_timing.ci95_high,
			report.chat_static.estimate,
			report.chat_static.ci95_low,
			report.chat_static.ci95_high,
			report.chat_total.estimate,
			report.auc_history,
			report.auc_history_chat,
			report.held_out_rfq_cells,
			report.fit_diagnostics.history_iters,
			report.fit_diagnostics.history_chat_iters,
			report.fit_diagnostics.history_shifted_chat_iters,
			report.fit_diagnostics.max_grad_inf_norm,
		);

		assert!(report.fit_diagnostics.all_converged);
		assert!(
			report.fit_diagnostics.max_grad_inf_norm < 1e-4,
			"unexpected residual gradient: {:.3e}",
			report.fit_diagnostics.max_grad_inf_norm
		);
		assert!(
			report.chat_timing.estimate > 0.0,
			"expected positive timing lift, got {}",
			report.chat_timing.estimate
		);
		assert!(
			report.chat_timing.ci95_low > 0.0,
			"expected timing 95% CI > 0, got [{}, {}]",
			report.chat_timing.ci95_low,
			report.chat_timing.ci95_high
		);
		assert_eq!(report.verdict, SignalVerdict::VerifiedTimingLift);
		assert!(report.auc_history_chat > report.auc_history);
	}

	#[test]
	fn null_world_rejects_fake_timing_alpha_while_detecting_static_colour() {
		let cfg_world = WorldConfig {
			clients:        64,
			buckets:        12,
			days:           80,
			base_need_rate: 0.25,
			p_talk:         0.45,
			lead:           1.5,
			noise:          1.0,
			null_world:     true,
			seed:           1,
		};
		let ds = generate_world(&cfg_world).expect("null world");
		let cfg = EvalConfig { seed: 1, n_boot: 1_000, ..EvalConfig::default() };
		let report = evaluate_dataset(&ds, &cfg).expect("evaluate null world");
		eprintln!(
			"[LMD null world   C=64 B=12 T=80] verdict={} timing={:+.4} [{:+.4}, {:+.4}] \
			 static={:+.4} [{:+.4}, {:+.4}] chat_total={:+.4} auc={:.3}->{:.3} n={} iters={}/{}/{} \
			 max_grad={:.2e}",
			report.verdict.as_str(),
			report.chat_timing.estimate,
			report.chat_timing.ci95_low,
			report.chat_timing.ci95_high,
			report.chat_static.estimate,
			report.chat_static.ci95_low,
			report.chat_static.ci95_high,
			report.chat_total.estimate,
			report.auc_history,
			report.auc_history_chat,
			report.held_out_rfq_cells,
			report.fit_diagnostics.history_iters,
			report.fit_diagnostics.history_chat_iters,
			report.fit_diagnostics.history_shifted_chat_iters,
			report.fit_diagnostics.max_grad_inf_norm,
		);

		assert!(report.fit_diagnostics.all_converged);
		assert!(
			report.chat_timing.ci95_low <= 0.0,
			"null world must not clear timing CI > 0, got [{}, {}]",
			report.chat_timing.ci95_low,
			report.chat_timing.ci95_high
		);
		assert_ne!(report.verdict, SignalVerdict::VerifiedTimingLift);
		assert!(
			report.chat_static.estimate > 0.0,
			"null world should still show positive static client-bucket colour, got {}",
			report.chat_static.estimate
		);
	}

	#[test]
	fn pilot_desk_benchmark_fast_and_truthful() {
		for seed in [1_u64, 7_u64] {
			let report = evaluate_pilot_desk_benchmark(seed);
			eprintln!(
				"[LMD pilot benchmark seed={seed}, {:.1} ms] SIGNAL verdict={} timing={:+.4} [{:+.4}, \
				 {:+.4}] static={:+.4} [{:+.4}, {:+.4}] auc={:.3}->{:.3} n={} | NULL verdict={} \
				 timing={:+.4} [{:+.4}, {:+.4}] static={:+.4} [{:+.4}, {:+.4}] auc={:.3}->{:.3} n={}",
				report.elapsed_ms,
				report.signal_world.verdict.as_str(),
				report.signal_world.chat_timing.estimate,
				report.signal_world.chat_timing.ci95_low,
				report.signal_world.chat_timing.ci95_high,
				report.signal_world.chat_static.estimate,
				report.signal_world.chat_static.ci95_low,
				report.signal_world.chat_static.ci95_high,
				report.signal_world.auc_history,
				report.signal_world.auc_history_chat,
				report.signal_world.held_out_rfq_cells,
				report.null_world.verdict.as_str(),
				report.null_world.chat_timing.estimate,
				report.null_world.chat_timing.ci95_low,
				report.null_world.chat_timing.ci95_high,
				report.null_world.chat_static.estimate,
				report.null_world.chat_static.ci95_low,
				report.null_world.chat_static.ci95_high,
				report.null_world.auc_history,
				report.null_world.auc_history_chat,
				report.null_world.held_out_rfq_cells,
			);
			assert!(
				report.falsification_gate_passed,
				"pilot desk falsification gate failed for seed={seed}: signal={:?} ({:+.3} [{:+.3}, \
				 {:+.3}]), null={:?} ({:+.3} [{:+.3}, {:+.3}])",
				report.signal_world.verdict,
				report.signal_world.chat_timing.estimate,
				report.signal_world.chat_timing.ci95_low,
				report.signal_world.chat_timing.ci95_high,
				report.null_world.verdict,
				report.null_world.chat_timing.estimate,
				report.null_world.chat_timing.ci95_low,
				report.null_world.chat_timing.ci95_high,
			);
			assert_eq!(report.signal_world.verdict, SignalVerdict::VerifiedTimingLift);
			assert_ne!(report.null_world.verdict, SignalVerdict::VerifiedTimingLift);
			assert!(
				report.elapsed_ms < 1_000.0,
				"pilot desk benchmark unexpectedly slow: {:.1} ms",
				report.elapsed_ms
			);

			if seed == 1 {
				let json = report.to_json_pretty().expect("serialize pilot report");
				let parsed: PilotLmdReport =
					serde_json::from_str(&json).expect("deserialize pilot report");
				assert_eq!(parsed.signal_world.verdict, SignalVerdict::VerifiedTimingLift);
				assert_eq!(parsed.null_world.verdict, report.null_world.verdict);
				assert!(parsed.falsification_gate_passed);

				let sig_json = report
					.signal_world
					.to_json_pretty()
					.expect("serialize eval report");
				let sig_parsed: EvaluationReport =
					serde_json::from_str(&sig_json).expect("deserialize eval report");
				assert_eq!(sig_parsed.held_out_rfq_cells, report.signal_world.held_out_rfq_cells);
			}
		}
	}
}
