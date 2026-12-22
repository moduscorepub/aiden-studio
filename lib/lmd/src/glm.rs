//! Discrete-time point-process GLM (Truccolo et al. 2005).
//!
//! Implements strictly causal exponential smoothing across multi-scale
//! timescales (`tau = 1.0, 5.0, 30.0`), nested feature matrix construction
//! (`history`, `history+chat`, `history+shifted chat`), weighted feature
//! standardization, and L2-penalized weighted logistic regression solved via
//! Newton-Raphson with exact step-halving line search.

use serde::{Deserialize, Serialize};

use crate::{EventDataset, LmdError};

/// Probability clamping epsilon matching `lmd.py::EPS`.
pub const PROB_EPS: f64 = 1e-9;

/// Exponential decay timescales (in bins) used for RFQ history smoothing.
pub const DECAY_TAUS: [f64; 3] = [1.0, 5.0, 30.0];

/// Number of calendar indicator columns appended to every design matrix.
pub const CALENDAR_FEATURES: usize = 5;

/// Hyperparameters for [`fit_weighted_logit`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LogitConfig {
	/// L2 ridge penalty applied to all non-intercept coefficients.
	pub l2:        f64,
	/// Maximum Newton-Raphson iterations.
	pub max_iters: usize,
	/// Convergence threshold on `max_k |step_k * line_search_scale|`.
	pub tol:       f64,
}

impl Default for LogitConfig {
	fn default() -> Self {
		Self { l2: 1.0, max_iters: 300, tol: 1e-6 }
	}
}

/// Fitted L2-penalized weighted logistic regression model and solver telemetry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogitFit {
	/// Parameter vector `[intercept, coef_0, ..., coef_{p-1}]`.
	pub beta:          Vec<f64>,
	/// Number of Newton-Raphson updates executed.
	pub iterations:    usize,
	/// Penalized negative log-likelihood at initialization.
	pub initial_loss:  f64,
	/// Penalized negative log-likelihood at termination.
	pub final_loss:    f64,
	/// L-infinity norm of the penalized gradient evaluated at [`Self::beta`].
	pub grad_inf_norm: f64,
	/// Whether the solver reached convergence within `max_iters`.
	pub converged:     bool,
	/// Penalized negative log-likelihood recorded after each accepted step.
	pub loss_trace:    Vec<f64>,
}

/// Weighted z-score feature standardizer (`sd < 1e-6` clamped to `1.0`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Standardizer {
	/// Weighted column means.
	pub mean:    Vec<f64>,
	/// Weighted column standard deviations (clamped to `1.0` when `< 1e-6`).
	pub std_dev: Vec<f64>,
}

impl Standardizer {
	/// Fits weighted column means and standard deviations on a row-major matrix.
	pub fn fit(
		x: &[f64],
		n_rows: usize,
		n_features: usize,
		weights: &[f64],
	) -> Result<Self, LmdError> {
		if x.len() != n_rows * n_features {
			return Err(LmdError::DimensionMismatch {
				expected: n_rows * n_features,
				actual:   x.len(),
				context:  "Standardizer::fit x",
			});
		}
		if weights.len() != n_rows {
			return Err(LmdError::DimensionMismatch {
				expected: n_rows,
				actual:   weights.len(),
				context:  "Standardizer::fit weights",
			});
		}
		let w_sum: f64 = weights.iter().copied().sum();
		if !(w_sum > 0.0 && w_sum.is_finite()) {
			return Err(LmdError::NumericalFailure(String::from(
				"Standardizer::fit requires strictly positive finite weight sum",
			)));
		}

		let mut mean = vec![0.0_f64; n_features];
		for (row, &w) in x.chunks_exact(n_features).take(n_rows).zip(weights.iter()) {
			for (m, &xv) in mean.iter_mut().zip(row.iter()) {
				*m += w * xv;
			}
		}
		for m in &mut mean {
			*m /= w_sum;
		}

		let mut var = vec![0.0_f64; n_features];
		for (row, &w) in x.chunks_exact(n_features).take(n_rows).zip(weights.iter()) {
			for ((v, &xv), &mu) in var.iter_mut().zip(row.iter()).zip(mean.iter()) {
				let d = xv - mu;
				*v += w * d * d;
			}
		}
		let mut std_dev = Vec::with_capacity(n_features);
		for v in var {
			let sd = (v / w_sum).max(0.0).sqrt();
			std_dev.push(if sd < 1e-6 { 1.0 } else { sd });
		}

		Ok(Self { mean, std_dev })
	}

	/// Standardizes a row-major feature matrix in place.
	pub fn transform_in_place(&self, x: &mut [f64], n_features: usize) -> Result<(), LmdError> {
		if self.mean.len() != n_features || self.std_dev.len() != n_features {
			return Err(LmdError::DimensionMismatch {
				expected: self.mean.len(),
				actual:   n_features,
				context:  "Standardizer::transform_in_place",
			});
		}
		if !x.len().is_multiple_of(n_features) {
			return Err(LmdError::DimensionMismatch {
				expected: (x.len() / n_features) * n_features,
				actual:   x.len(),
				context:  "Standardizer::transform_in_place matrix length",
			});
		}
		for row in x.chunks_exact_mut(n_features) {
			for j in 0..n_features {
				row[j] = (row[j] - self.mean[j]) / self.std_dev[j];
			}
		}
		Ok(())
	}

	/// Standardizes a single feature vector in place.
	#[inline]
	pub fn transform_row_in_place(&self, row: &mut [f64]) {
		for ((val, &mu), &sd) in row
			.iter_mut()
			.zip(self.mean.iter())
			.zip(self.std_dev.iter())
		{
			*val = (*val - mu) / sd;
		}
	}
}

/// Strictly causal exponential smoothing across time along axis 0.
///
/// Computes `out[t, k] = sum_{u <= t} data[u, k] * exp(-(t - u) / tau)` for a
/// flattened `[t_bins, inner_len]` tensor with zero lookahead into `u > t`.
pub fn causal_decay(
	data: &[f32],
	t_bins: usize,
	inner_len: usize,
	tau: f64,
) -> Result<Vec<f32>, LmdError> {
	if !(tau > 0.0 && tau.is_finite()) {
		return Err(LmdError::InvalidConfig(format!("decay timescale tau must be > 0, got {tau}")));
	}
	let expected = t_bins * inner_len;
	if data.len() != expected {
		return Err(LmdError::DimensionMismatch {
			expected,
			actual: data.len(),
			context: "causal_decay",
		});
	}
	let alpha = (-1.0_f64 / tau).exp() as f32;
	let mut out = vec![0.0_f32; expected];
	let mut acc = vec![0.0_f32; inner_len];
	for t in 0..t_bins {
		let base = t * inner_len;
		let src = &data[base..base + inner_len];
		let dst = &mut out[base..base + inner_len];
		for k in 0..inner_len {
			let updated = acc[k] * alpha + src[k];
			acc[k] = updated;
			dst[k] = updated;
		}
	}
	Ok(out)
}

/// Strictly causal exponential smoothing on a single 1D time series.
pub fn causal_decay_1d(series: &[f32], tau: f64) -> Result<Vec<f32>, LmdError> {
	causal_decay(series, series.len(), 1, tau)
}

/// Precomputed strictly causal RFQ history decays and cross-cell couplings.
///
/// Reused across `history`, `history+chat`, and `history+shifted chat` models
/// to eliminate redundant decay passes.
#[derive(Debug, Clone)]
pub struct RfqFeatures {
	/// Time bins `T`.
	pub t_bins:     usize,
	/// Clients `C`.
	pub clients:    usize,
	/// Buckets `B`.
	pub buckets:    usize,
	/// Sides `S`.
	pub sides:      usize,
	/// `decay(R, 1.0)` of shape `[T, C, B, S]`.
	pub r1:         Vec<f32>,
	/// `decay(R, 5.0)` of shape `[T, C, B, S]`.
	pub r5:         Vec<f32>,
	/// `decay(R, 30.0)` of shape `[T, C, B, S]`.
	pub r30:        Vec<f32>,
	/// Client total `r5` across all buckets and sides, shape `[T, C]`.
	pub client_r5:  Vec<f32>,
	/// Client total `r30` across all buckets and sides, shape `[T, C]`.
	pub client_r30: Vec<f32>,
	/// Market bucket-side total `r1` across all clients, shape `[T, B, S]`.
	pub bucket_r1:  Vec<f32>,
	/// Market bucket-side total `r5` across all clients, shape `[T, B, S]`.
	pub bucket_r5:  Vec<f32>,
}

impl RfqFeatures {
	/// Computes multi-scale RFQ decays (`tau = 1, 5, 30`) and couplings.
	pub fn compute(dataset: &EventDataset) -> Result<Self, LmdError> {
		dataset.validate()?;
		let cells = dataset.cells_per_bin();
		let r1 = causal_decay(&dataset.rfq, dataset.t_bins, cells, DECAY_TAUS[0])?;
		let r5 = causal_decay(&dataset.rfq, dataset.t_bins, cells, DECAY_TAUS[1])?;
		let r30 = causal_decay(&dataset.rfq, dataset.t_bins, cells, DECAY_TAUS[2])?;

		let mut client_r5 = vec![0.0_f32; dataset.t_bins * dataset.clients];
		let mut client_r30 = vec![0.0_f32; dataset.t_bins * dataset.clients];
		let mut bucket_r1 = vec![0.0_f32; dataset.t_bins * dataset.buckets * dataset.sides];
		let mut bucket_r5 = vec![0.0_f32; dataset.t_bins * dataset.buckets * dataset.sides];

		let bs = dataset.buckets * dataset.sides;
		for t in 0..dataset.t_bins {
			let t_r_off = t * cells;
			let t_c_off = t * dataset.clients;
			let t_bs_off = t * bs;
			for c in 0..dataset.clients {
				let mut sum5 = 0.0_f32;
				let mut sum30 = 0.0_f32;
				let tc_r_off = t_r_off + c * bs;
				for idx_bs in 0..bs {
					let v1 = r1[tc_r_off + idx_bs];
					let v5 = r5[tc_r_off + idx_bs];
					let v30 = r30[tc_r_off + idx_bs];
					sum5 += v5;
					sum30 += v30;
					bucket_r1[t_bs_off + idx_bs] += v1;
					bucket_r5[t_bs_off + idx_bs] += v5;
				}
				client_r5[t_c_off + c] = sum5;
				client_r30[t_c_off + c] = sum30;
			}
		}

		Ok(Self {
			t_bins: dataset.t_bins,
			clients: dataset.clients,
			buckets: dataset.buckets,
			sides: dataset.sides,
			r1,
			r5,
			r30,
			client_r5,
			client_r30,
			bucket_r1,
			bucket_r5,
		})
	}
}

/// Precomputed strictly causal chat decays (client-bucket, client-any,
/// peer-bucket).
#[derive(Debug, Clone)]
pub struct ChatFeatures {
	/// Time bins `T`.
	pub t_bins:    usize,
	/// Clients `C`.
	pub clients:   usize,
	/// Buckets `B`.
	pub buckets:   usize,
	/// `decay(I, 1.0)` of shape `[T, C, B]`.
	pub i1:        Vec<f32>,
	/// `decay(I, 5.0)` of shape `[T, C, B]`.
	pub i5:        Vec<f32>,
	/// `decay(sum_b I + Ic, 1.0)` of shape `[T, C]`.
	pub allchat_1: Vec<f32>,
	/// `decay(sum_b I + Ic, 5.0)` of shape `[T, C]`.
	pub allchat_5: Vec<f32>,
	/// Market bucket total `i1` across all clients, shape `[T, B]`.
	pub bucket_i1: Vec<f32>,
}

impl ChatFeatures {
	/// Computes strictly causal chat decays from bucketed `intent` (`[T, C, B]`)
	/// and unbucketed `intent_any` (`[T, C]`).
	pub fn compute(
		intent: &[f32],
		intent_any: &[f32],
		t_bins: usize,
		clients: usize,
		buckets: usize,
	) -> Result<Self, LmdError> {
		let cb = clients * buckets;
		let i1 = causal_decay(intent, t_bins, cb, DECAY_TAUS[0])?;
		let i5 = causal_decay(intent, t_bins, cb, DECAY_TAUS[1])?;

		if intent_any.len() != t_bins * clients {
			return Err(LmdError::DimensionMismatch {
				expected: t_bins * clients,
				actual:   intent_any.len(),
				context:  "ChatFeatures::compute intent_any",
			});
		}

		let mut allchat = vec![0.0_f32; t_bins * clients];
		let mut bucket_i1 = vec![0.0_f32; t_bins * buckets];
		for t in 0..t_bins {
			let t_cb = t * cb;
			let t_c = t * clients;
			let t_b = t * buckets;
			for c in 0..clients {
				let mut sum_i = intent_any[t_c + c];
				let tc_off = t_cb + c * buckets;
				for b in 0..buckets {
					sum_i += intent[tc_off + b];
					bucket_i1[t_b + b] += i1[tc_off + b];
				}
				allchat[t_c + c] = sum_i;
			}
		}

		let allchat_1 = causal_decay(&allchat, t_bins, clients, DECAY_TAUS[0])?;
		let allchat_5 = causal_decay(&allchat, t_bins, clients, DECAY_TAUS[1])?;

		Ok(Self { t_bins, clients, buckets, i1, i5, allchat_1, allchat_5, bucket_i1 })
	}
}

/// Row-major dense feature matrix constructed from causal RFQ, chat, and
/// calendar features.
#[derive(Debug, Clone)]
pub struct DesignMatrix {
	/// Number of rows `N`.
	pub n_rows:     usize,
	/// Number of feature columns `P` (excluding intercept).
	pub n_features: usize,
	/// Contiguous row-major feature values of length `n_rows * n_features`.
	pub data:       Vec<f64>,
}

/// Returns the number of feature columns (excluding intercept) for a model
/// with `sides` sides and optional chat features.
pub const fn feature_count(sides: usize, include_chat: bool) -> usize {
	let base = if sides == 2 { 8 } else { 7 };
	let chat = if include_chat { 5 } else { 0 };
	base + chat + CALENDAR_FEATURES
}

/// Fast `ln(1 + max(v, 0))` skipping `libm::log1p` on zero entries.
#[inline]
fn fast_ln_1p(v: f32) -> f64 {
	if v <= 0.0 { 0.0 } else { f64::from(v).ln_1p() }
}

/// Populates a single design-matrix row for cell `(t, c, b, s)` where features
/// are observed at end of bin `t` and calendar dummies describe target bin `t +
/// 1`.
#[inline]
pub fn fill_feature_row(
	out: &mut [f64],
	rfq: &RfqFeatures,
	chat: Option<&ChatFeatures>,
	calendar_next: &[f32; CALENDAR_FEATURES],
	t: usize,
	c: usize,
	b: usize,
	s: usize,
) {
	let cells = rfq.clients * rfq.buckets * rfq.sides;
	let bs = rfq.buckets * rfq.sides;
	let r_idx = t * cells + c * bs + b * rfq.sides + s;
	let c_idx = t * rfq.clients + c;
	let bs_idx = t * bs + b * rfq.sides + s;

	let r1_val = rfq.r1[r_idx];
	let r5_val = rfq.r5[r_idx];
	let r30_val = rfq.r30[r_idx];

	let mut col = 0;
	out[col] = fast_ln_1p(r1_val);
	col += 1;
	out[col] = fast_ln_1p(r5_val);
	col += 1;
	out[col] = fast_ln_1p(r30_val);
	col += 1;

	if rfq.sides == 2 {
		let other_idx = t * cells + c * bs + b * 2 + (1 - s);
		out[col] = fast_ln_1p(rfq.r5[other_idx]);
		col += 1;
	}

	out[col] = fast_ln_1p(rfq.client_r5[c_idx]);
	col += 1;
	out[col] = fast_ln_1p(rfq.client_r30[c_idx]);
	col += 1;

	out[col] = fast_ln_1p(rfq.bucket_r1[bs_idx] - r1_val);
	col += 1;
	out[col] = fast_ln_1p(rfq.bucket_r5[bs_idx] - r5_val);
	col += 1;

	if let Some(cf) = chat {
		let cb = cf.clients * cf.buckets;
		let i_idx = t * cb + c * cf.buckets + b;
		let b_idx = t * cf.buckets + b;
		let i1_val = cf.i1[i_idx];
		let i5_val = cf.i5[i_idx];

		out[col] = fast_ln_1p(i1_val);
		col += 1;
		out[col] = fast_ln_1p(i5_val);
		col += 1;
		out[col] = fast_ln_1p(cf.allchat_1[c_idx]);
		col += 1;
		out[col] = fast_ln_1p(cf.allchat_5[c_idx]);
		col += 1;
		out[col] = fast_ln_1p(cf.bucket_i1[b_idx] - i1_val);
		col += 1;
	}

	for &cal_v in calendar_next {
		out[col] = f64::from(cal_v);
		col += 1;
	}
}

/// Builds a dense row-major [`DesignMatrix`] for bins `t_start..t_end` (or only
/// the flat row indices specified in `selected_rows`).
pub fn build_design_matrix(
	dataset: &EventDataset,
	rfq: &RfqFeatures,
	chat: Option<&ChatFeatures>,
	t_start: usize,
	t_end: usize,
	selected_rows: Option<&[usize]>,
) -> Result<DesignMatrix, LmdError> {
	if t_start >= t_end || t_end >= dataset.t_bins {
		return Err(LmdError::InvalidConfig(format!(
			"invalid bin range [{t_start}, {t_end}) for T={}",
			dataset.t_bins
		)));
	}
	let n_features = feature_count(dataset.sides, chat.is_some());
	let cells = dataset.cells_per_bin();
	let bs = dataset.buckets * dataset.sides;
	let total_span_rows = (t_end - t_start) * cells;

	if let Some(indices) = selected_rows {
		let mut data = vec![0.0_f64; indices.len() * n_features];
		for (out_i, &flat_idx) in indices.iter().enumerate() {
			if flat_idx >= total_span_rows {
				return Err(LmdError::InvalidConfig(format!(
					"row index {flat_idx} out of bounds for span of {total_span_rows} rows"
				)));
			}
			let t = t_start + flat_idx / cells;
			let rem = flat_idx % cells;
			let c = rem / bs;
			let rem_bs = rem % bs;
			let b = rem_bs / dataset.sides;
			let s = rem_bs % dataset.sides;
			let row = &mut data[out_i * n_features..(out_i + 1) * n_features];
			fill_feature_row(row, rfq, chat, &dataset.calendar[t + 1], t, c, b, s);
		}
		return Ok(DesignMatrix { n_rows: indices.len(), n_features, data });
	}

	let mut data = vec![0.0_f64; total_span_rows * n_features];
	let mut out_i = 0;
	for t in t_start..t_end {
		let cal_next = &dataset.calendar[t + 1];
		for c in 0..dataset.clients {
			for b in 0..dataset.buckets {
				for s in 0..dataset.sides {
					let row = &mut data[out_i * n_features..(out_i + 1) * n_features];
					fill_feature_row(row, rfq, chat, cal_next, t, c, b, s);
					out_i += 1;
				}
			}
		}
	}
	Ok(DesignMatrix { n_rows: total_span_rows, n_features, data })
}

/// Numerically overflow-free `ln(1 + exp(z))` (`logaddexp(0, z)`).
#[inline]
fn log1p_exp(z: f64) -> f64 {
	if z > 0.0 {
		z + (-z).exp().ln_1p()
	} else {
		z.exp().ln_1p()
	}
}

/// Logistic sigmoid clipped to `[-30, 30]` matching `lmd.py`.
#[inline]
fn sigmoid_clipped(z: f64) -> f64 {
	let zc = z.clamp(-30.0, 30.0);
	1.0 / (1.0 + (-zc).exp())
}

/// Evaluates the L2-penalized weighted negative log-likelihood at `beta`.
pub fn penalized_nll(
	x: &[f64],
	n_rows: usize,
	n_features: usize,
	y: &[f64],
	weights: &[f64],
	beta: &[f64],
	l2: f64,
) -> f64 {
	let mut nll = 0.0_f64;
	let b0 = beta[0];
	let coefs = &beta[1..=n_features];
	for ((row, &yi), &wi) in x
		.chunks_exact(n_features)
		.take(n_rows)
		.zip(y.iter())
		.zip(weights.iter())
	{
		let mut z = b0;
		for (&xv, &cv) in row.iter().zip(coefs.iter()) {
			z += xv * cv;
		}
		nll += wi * (log1p_exp(z) - yi * z);
	}
	let mut pen = 0.0_f64;
	for &b in coefs {
		pen += b * b;
	}
	nll + 0.5 * l2 * pen
}

/// Evaluates the penalized gradient `g = X^T (w * (mu - y)) + reg * beta`
/// (with `reg[0] = 0` for the intercept).
pub fn penalized_gradient(
	x: &[f64],
	n_rows: usize,
	n_features: usize,
	y: &[f64],
	weights: &[f64],
	beta: &[f64],
	l2: f64,
) -> Vec<f64> {
	let d = n_features + 1;
	let mut g = vec![0.0_f64; d];
	let b0 = beta[0];
	let coefs = &beta[1..=n_features];
	for ((row, &yi), &wi) in x
		.chunks_exact(n_features)
		.take(n_rows)
		.zip(y.iter())
		.zip(weights.iter())
	{
		let mut z = b0;
		for (&xv, &cv) in row.iter().zip(coefs.iter()) {
			z += xv * cv;
		}
		let mu = sigmoid_clipped(z);
		let diff = wi * (mu - yi);
		g[0] += diff;
		for (gj, &xv) in g[1..].iter_mut().zip(row.iter()) {
			*gj += diff * xv;
		}
	}
	for j in 1..d {
		g[j] += l2 * beta[j];
	}
	g
}

/// Solves a dense linear system `A * sol = rhs` (`d x d`) via Gaussian
/// elimination with partial pivoting.
fn solve_linear_pivoted(a_in: &[f64], rhs_in: &[f64], d: usize) -> Option<Vec<f64>> {
	let mut a = a_in.to_vec();
	let mut b = rhs_in.to_vec();

	for col in 0..d {
		let mut pivot_row = col;
		let mut pivot_abs = a[col * d + col].abs();
		for row in (col + 1)..d {
			let v = a[row * d + col].abs();
			if v > pivot_abs {
				pivot_abs = v;
				pivot_row = row;
			}
		}
		if !(pivot_abs > 1e-14 && pivot_abs.is_finite()) {
			return None;
		}
		if pivot_row != col {
			for k in col..d {
				a.swap(col * d + k, pivot_row * d + k);
			}
			b.swap(col, pivot_row);
		}
		let diag = a[col * d + col];
		for row in (col + 1)..d {
			let factor = a[row * d + col] / diag;
			if factor == 0.0 {
				continue;
			}
			a[row * d + col] = 0.0;
			for k in (col + 1)..d {
				a[row * d + k] -= factor * a[col * d + k];
			}
			b[row] -= factor * b[col];
		}
	}

	let mut sol = vec![0.0_f64; d];
	for row in (0..d).rev() {
		let mut sum = b[row];
		for k in (row + 1)..d {
			sum -= a[row * d + k] * sol[k];
		}
		let val = sum / a[row * d + row];
		if !val.is_finite() {
			return None;
		}
		sol[row] = val;
	}
	Some(sol)
}

/// Solves `H * step = g`, falling back to tiny escalating diagonal ridge
/// damping only if `H` is numerically singular.
fn solve_newton_step(hess: &[f64], grad: &[f64], d: usize) -> Result<Vec<f64>, LmdError> {
	if let Some(sol) = solve_linear_pivoted(hess, grad, d) {
		return Ok(sol);
	}
	for &ridge in &[1e-10_f64, 1e-7, 1e-4, 1e-1] {
		let mut damped = hess.to_vec();
		for k in 0..d {
			damped[k * d + k] += ridge;
		}
		if let Some(sol) = solve_linear_pivoted(&damped, grad, d) {
			return Ok(sol);
		}
	}
	Err(LmdError::NumericalFailure(String::from(
		"Hessian remained singular even after diagonal ridge damping",
	)))
}

/// Fits L2-penalized weighted logistic regression via Newton-Raphson with exact
/// step-halving line search.
///
/// Minimizes `sum_i w_i * (log(1 + exp(z_i)) - y_i * z_i) + 0.5 * l2 *
/// ||beta_{1..}||^2` where `z_i = beta[0] + x_i · beta[1..]`. The intercept
/// `beta[0]` is never penalized.
pub fn fit_weighted_logit(
	x: &[f64],
	n_rows: usize,
	n_features: usize,
	y: &[f64],
	weights: &[f64],
	config: LogitConfig,
) -> Result<LogitFit, LmdError> {
	if n_rows == 0 {
		return Err(LmdError::InsufficientData(String::from(
			"fit_weighted_logit requires at least one row",
		)));
	}
	if x.len() != n_rows * n_features {
		return Err(LmdError::DimensionMismatch {
			expected: n_rows * n_features,
			actual:   x.len(),
			context:  "fit_weighted_logit x",
		});
	}
	if y.len() != n_rows {
		return Err(LmdError::DimensionMismatch {
			expected: n_rows,
			actual:   y.len(),
			context:  "fit_weighted_logit y",
		});
	}
	if weights.len() != n_rows {
		return Err(LmdError::DimensionMismatch {
			expected: n_rows,
			actual:   weights.len(),
			context:  "fit_weighted_logit weights",
		});
	}
	if !(config.l2 >= 0.0 && config.l2.is_finite()) {
		return Err(LmdError::InvalidConfig(format!("l2 must be >= 0, got {}", config.l2)));
	}

	let mut w_sum = 0.0_f64;
	let mut wy_sum = 0.0_f64;
	for i in 0..n_rows {
		let wi = weights[i];
		w_sum += wi;
		wy_sum += wi * y[i];
	}
	if !(w_sum > 0.0 && w_sum.is_finite()) {
		return Err(LmdError::NumericalFailure(String::from(
			"fit_weighted_logit requires positive total weight",
		)));
	}

	let d = n_features + 1;
	let ybar = (wy_sum / w_sum).clamp(PROB_EPS, 1.0 - PROB_EPS);
	let mut beta = vec![0.0_f64; d];
	beta[0] = (ybar / (1.0 - ybar)).ln();

	let initial_loss = penalized_nll(x, n_rows, n_features, y, weights, &beta, config.l2);
	let mut cur_loss = initial_loss;
	let mut loss_trace = Vec::with_capacity(16);
	loss_trace.push(initial_loss);

	let mut grad = vec![0.0_f64; d];
	let mut hess = vec![0.0_f64; d * d];
	let mut next_beta = vec![0.0_f64; d];
	let mut iterations = 0;
	let mut converged = false;

	for _ in 0..config.max_iters {
		grad.fill(0.0);
		hess.fill(0.0);

		let b0 = beta[0];
		let coefs = &beta[1..=n_features];
		// Single fused pass accumulating both gradient and upper triangle of H.
		for ((row, &yi), &wi) in x
			.chunks_exact(n_features)
			.take(n_rows)
			.zip(y.iter())
			.zip(weights.iter())
		{
			let mut z = b0;
			for (&xv, &cv) in row.iter().zip(coefs.iter()) {
				z += xv * cv;
			}
			let mu = sigmoid_clipped(z);
			let diff = wi * (mu - yi);
			let hw = wi * mu * (1.0 - mu);

			grad[0] += diff;
			hess[0] += hw;
			for (j, &xj) in row.iter().enumerate() {
				grad[j + 1] += diff * xj;
				let hxj = hw * xj;
				hess[j + 1] += hxj;
				let row_start = (j + 1) * d + (j + 1);
				for (h_dst, &xk) in hess[row_start..row_start + (n_features - j)]
					.iter_mut()
					.zip(&row[j..])
				{
					*h_dst += hxj * xk;
				}
			}
		}

		// Mirror symmetric Hessian and add L2 penalty to non-intercept entries.
		for j in 0..d {
			for k in (j + 1)..d {
				hess[k * d + j] = hess[j * d + k];
			}
		}
		for j in 1..d {
			grad[j] += config.l2 * beta[j];
			hess[j * d + j] += config.l2;
		}

		let g_norm = grad.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
		if g_norm < 1e-8 {
			converged = true;
			break;
		}

		let step = solve_newton_step(&hess, &grad, d)?;
		let loss_eps = 1e-12 * (1.0 + cur_loss.abs());

		let mut t = 1.0_f64;
		let mut accepted = false;
		let mut cand_loss;
		loop {
			for k in 0..d {
				next_beta[k] = beta[k] - t * step[k];
			}
			cand_loss = penalized_nll(x, n_rows, n_features, y, weights, &next_beta, config.l2);
			if cand_loss <= cur_loss + loss_eps {
				accepted = true;
				break;
			}
			t *= 0.5;
			if t <= 1e-8 {
				break;
			}
		}

		if !accepted || cand_loss > cur_loss + loss_eps {
			// Reached numerical precision floor; no further descent possible.
			converged = true;
			break;
		}

		let max_delta = step.iter().map(|&s| (t * s).abs()).fold(0.0_f64, f64::max);
		beta.copy_from_slice(&next_beta);
		cur_loss = cand_loss;
		iterations += 1;
		loss_trace.push(cur_loss);

		if max_delta < config.tol {
			converged = true;
			break;
		}
	}

	let final_grad = penalized_gradient(x, n_rows, n_features, y, weights, &beta, config.l2);
	let grad_inf_norm = final_grad.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);

	Ok(LogitFit {
		beta,
		iterations,
		initial_loss,
		final_loss: cur_loss,
		grad_inf_norm,
		converged,
		loss_trace,
	})
}

/// Predicts calibrated RFQ cell probabilities clamped to `[PROB_EPS, 1 -
/// PROB_EPS]`.
pub fn predict_probs(
	x: &[f64],
	n_rows: usize,
	n_features: usize,
	beta: &[f64],
) -> Result<Vec<f64>, LmdError> {
	if x.len() != n_rows * n_features {
		return Err(LmdError::DimensionMismatch {
			expected: n_rows * n_features,
			actual:   x.len(),
			context:  "predict_probs x",
		});
	}
	if beta.len() != n_features + 1 {
		return Err(LmdError::DimensionMismatch {
			expected: n_features + 1,
			actual:   beta.len(),
			context:  "predict_probs beta",
		});
	}
	let b0 = beta[0];
	let coefs = &beta[1..];
	let mut out = Vec::with_capacity(n_rows);
	for i in 0..n_rows {
		let row = &x[i * n_features..(i + 1) * n_features];
		let mut z = b0;
		for j in 0..n_features {
			z += row[j] * coefs[j];
		}
		out.push(sigmoid_clipped(z).clamp(PROB_EPS, 1.0 - PROB_EPS));
	}
	Ok(out)
}

/// Predicts a single probability from an already-standardized feature row.
#[inline]
pub fn predict_row_prob(row: &[f64], beta: &[f64]) -> f64 {
	let mut z = beta[0];
	for (&val, &coef) in row.iter().zip(beta[1..].iter()) {
		z += val * coef;
	}
	sigmoid_clipped(z).clamp(PROB_EPS, 1.0 - PROB_EPS)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::falsify::Rng64;

	#[test]
	fn causal_decay_is_strictly_causal_and_exact() {
		let mut series = vec![1.0_f32, 0.0, 2.0, 0.5, 0.0, 3.0];
		for &tau in &DECAY_TAUS {
			let out = causal_decay_1d(&series, tau).expect("valid decay");
			let a = (-1.0_f64 / tau).exp() as f32;
			let mut acc = 0.0_f32;
			for (t, &x_t) in series.iter().enumerate() {
				acc = acc * a + x_t;
				assert!((out[t] - acc).abs() < 1e-6, "tau={tau} t={t}");
			}
			// Mutate future bins beyond t=2 and assert out[0..=2] is
			// bit-identical.
			let mut perturbed = series.clone();
			perturbed[3] = 999.0;
			perturbed[4] = 42.0;
			perturbed[5] = 1234.0;
			let out_perturbed = causal_decay_1d(&perturbed, tau).expect("valid decay");
			assert_eq!(&out[..=2], &out_perturbed[..=2]);
		}
		// Reject non-positive tau.
		assert!(causal_decay_1d(&series, 0.0).is_err());
		series[0] = 0.0;
		assert!(causal_decay_1d(&series, -5.0).is_err());
	}

	#[test]
	fn standardizer_weighted_mean_sd_and_zero_variance_clamp() {
		// 3 rows x 2 features: col 0 varies, col 1 is constant (sd < 1e-6 ->
		// 1.0).
		let mut x = vec![0.0, 7.0, 2.0, 7.0, 4.0, 7.0];
		let w = vec![1.0, 2.0, 1.0];
		let std = Standardizer::fit(&x, 3, 2, &w).expect("fit standardizer");
		assert!((std.mean[0] - 2.0).abs() < 1e-12);
		assert!((std.mean[1] - 7.0).abs() < 1e-12);
		// Weighted variance of [0, 2, 4] with weights [1, 2, 1]: (1*4 + 2*0 +
		// 1*4)/4 = 2.0.
		assert!((std.std_dev[0] - 2.0_f64.sqrt()).abs() < 1e-12);
		assert_eq!(std.std_dev[1], 1.0);

		std.transform_in_place(&mut x, 2).expect("transform");
		assert!((x[0] + 2.0_f64.sqrt()).abs() < 1e-12);
		assert!((x[1]).abs() < 1e-12);
		assert!((x[4] - 2.0_f64.sqrt()).abs() < 1e-12);
	}

	#[test]
	fn weighted_logit_analytical_parity_and_monotonic_descent() {
		let mut rng = Rng64::from_seed(2026);
		let n_rows = 400;
		let n_features = 4;
		let true_beta = [-1.8, 1.25, -0.9, 0.45, 0.75];
		let mut x = Vec::with_capacity(n_rows * n_features);
		let mut y = Vec::with_capacity(n_rows);
		let mut w = Vec::with_capacity(n_rows);

		for i in 0..n_rows {
			let mut z = true_beta[0];
			for j in 0..n_features {
				let v = rng.next_normal();
				x.push(v);
				z += v * true_beta[j + 1];
			}
			let p = 1.0 / (1.0 + (-z).exp());
			let label = if rng.next_f64() < p { 1.0 } else { 0.0 };
			y.push(label);
			w.push(if label > 0.5 {
				1.0
			} else if i % 3 == 0 {
				2.5
			} else {
				1.0
			});
		}

		let cfg = LogitConfig { l2: 1.5, max_iters: 300, tol: 1e-8 };
		let fit = fit_weighted_logit(&x, n_rows, n_features, &y, &w, cfg).expect("logit fit");

		assert!(fit.converged, "Newton solver must converge cleanly");
		assert!(fit.iterations >= 2, "expected multiple Newton iterations");
		assert!(fit.final_loss < fit.initial_loss, "loss must strictly decrease from intercept init");
		for pair in fit.loss_trace.windows(2) {
			assert!(
				pair[1] <= pair[0] + 1e-12,
				"penalized NLL must decrease monotonically: {} -> {}",
				pair[0],
				pair[1]
			);
		}
		assert!(fit.grad_inf_norm < 1e-5, "gradient L-inf norm too large: {:.3e}", fit.grad_inf_norm);

		// Finite-difference parity check against analytical penalized_gradient.
		let grad = penalized_gradient(&x, n_rows, n_features, &y, &w, &fit.beta, cfg.l2);
		let eps = 1e-6;
		for k in 0..fit.beta.len() {
			let mut b_plus = fit.beta.clone();
			let mut b_minus = fit.beta.clone();
			b_plus[k] += eps;
			b_minus[k] -= eps;
			let fd = (penalized_nll(&x, n_rows, n_features, &y, &w, &b_plus, cfg.l2)
				- penalized_nll(&x, n_rows, n_features, &y, &w, &b_minus, cfg.l2))
				/ (2.0 * eps);
			assert!(
				(grad[k] - fd).abs() < 1e-5,
				"gradient mismatch at dim {k}: analytic={} fd={}",
				grad[k],
				fd
			);
		}

		// Probability clamping check on extreme feature values.
		let extreme =
			vec![1_000.0, 1_000.0, -1_000.0, 1_000.0, -1_000.0, -1_000.0, 1_000.0, -1_000.0];
		let probs = predict_probs(&extreme, 2, n_features, &fit.beta).expect("predict");
		for p in probs {
			assert!((PROB_EPS..=(1.0 - PROB_EPS)).contains(&p), "prob out of clamp range: {p}");
		}
	}
}
