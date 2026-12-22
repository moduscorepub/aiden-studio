//! The liquid-glass droplet a surface stretches as it opens out of an
//! object and collapses back into it: per-edge springs sampled into the
//! rounded rectangles of its keyframes.
//!
//! [`droplet`] returns the samples; apps format them into keyframes (the
//! box's `left/top/width/height/border-radius`) the way their page needs.

use super::{DropRect, SAMPLE_HZ, Spring};

/// Stiffness/damping of the top edge, bottom edge and sides.
type DropKs = [(f64, f64); 3];

/// Droplet springs (`dropFrames`'s `K`): opening, the leading edge races
/// ahead and the trailing edge lags; closing is stiffer and damped.
const fn drop_ks(open: bool) -> DropKs {
	if open {
		[(240.0, 18.5), (105.0, 12.2), (88.0, 13.0)]
	} else {
		[(240.0, 27.0), (300.0, 30.0), (210.0, 26.0)]
	}
}

/// Samples the droplet stretch from `from` to `to` at [`SAMPLE_HZ`]
/// (`dropFrames`) and returns the samples and the duration in ms (rounded
/// like JavaScript's `Math.round`).
///
/// Per-edge springs (top, bottom, sides) move the edges, the waist pinches
/// with vertical speed and the corners bulge; `open` picks the opening
/// constants (the leading edge races ahead) over the stiffer, damped closing
/// ones. Width and height never drop below 8 px, and the last sample is
/// exactly `to`.
pub fn droplet(from: DropRect, to: DropRect, open: bool) -> (Vec<DropRect>, f64) {
	const DT: f64 = 1.0 / SAMPLE_HZ;
	let [kt, kb, ks] = drop_ks(open);
	let (mut st, mut sb, mut ss) = (Spring::default(), Spring::default(), Spring::default());
	let mut t = 0.0;
	let lerp = |a: f64, b: f64, k: f64| a + (b - a) * k;
	let rest = |s: &Spring| (s.x - 1.0).abs() < 0.002 && s.v.abs() < 0.03;
	let mut out = Vec::new();
	loop {
		let vy = (st.v * (to.rect.y - from.rect.y)).abs()
			+ (sb.v * (to.rect.bottom() - from.rect.bottom())).abs();
		let pinch = if open {
			(vy * 0.018).min(80.0)
		} else {
			(vy * 0.008).min(34.0)
		};
		let top = lerp(from.rect.y, to.rect.y, st.x);
		let bottom = lerp(from.rect.bottom(), to.rect.bottom(), sb.x);
		let left = lerp(from.rect.x, to.rect.x, ss.x) + pinch;
		let right = lerp(from.rect.right(), to.rect.right(), ss.x) - pinch;
		// The page's operation order, so formatted strings match it.
		let r = lerp(from.r, to.r, ss.x.clamp(0.0, 1.0)) + pinch * 0.7;
		out.push(DropRect {
			rect: aiden_math::DRect::new(
				left,
				top,
				(right - left).max(8.0),
				(bottom - top).max(8.0),
			),
			r,
		});
		if t > 2.0 || (t > 0.15 && rest(&st) && rest(&sb) && rest(&ss)) {
			break;
		}
		st.step(1.0, kt.0, kt.1, DT);
		sb.step(1.0, kb.0, kb.1, DT);
		ss.step(1.0, ks.0, ks.1, DT);
		t += DT;
	}
	if let Some(last) = out.last_mut() {
		*last = to;
	}
	// JavaScript's `Math.round`: ties toward +∞.
	(out, (t * 1000.0 + 0.5).floor())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn opening_droplet_top_edge_leads_overshoots_and_lands_on_target() {
		let from = DropRect::new(100.0, 400.0, 200.0, 160.0, 12.0);
		let to = DropRect::new(40.0, 14.0, 820.0, 772.0, 22.0);
		let (samples, ms) = droplet(from, to, true);
		assert_eq!(samples.first(), Some(&from));
		assert_eq!(samples.last(), Some(&to));
		#[expect(clippy::cast_precision_loss, reason = "sample counts are small")]
		let expected = (samples.len() - 1) as f64 * 1000.0 / SAMPLE_HZ;
		assert!((ms - expected).abs() <= 1.0, "{ms} vs {expected}");
		// 100 ms in, the top edge (240/18.5) has covered more of its way up
		// than the bottom edge (105/12.2) of its way down.
		let s = samples[12];
		let top = (from.rect.y - s.rect.y) / (from.rect.y - to.rect.y);
		let bottom = (s.rect.bottom() - from.rect.bottom()) / (to.rect.bottom() - from.rect.bottom());
		assert!(top > bottom + 0.1, "top {top} vs bottom {bottom}");
		let peak = samples
			.iter()
			.map(|s| s.rect.y)
			.fold(f64::INFINITY, f64::min);
		assert!(peak < to.rect.y - 1.0, "the top edge overshoots past {}: {peak}", to.rect.y);
	}

	#[test]
	fn closing_droplet_is_shorter_pinches_less_and_lands_on_the_source() {
		let big = DropRect::new(40.0, 14.0, 820.0, 772.0, 22.0);
		let small = DropRect::new(100.0, 400.0, 200.0, 160.0, 12.0);
		let (open, open_ms) = droplet(small, big, true);
		let (close, close_ms) = droplet(big, small, false);
		assert_eq!(close.last(), Some(&small));
		assert!(close_ms < open_ms, "closing {close_ms} ms vs opening {open_ms} ms");
		// How far the corners bulge past both ends' radii.
		let bulge = |s: &[DropRect]| s.iter().map(|d| d.r - big.r).fold(0.0, f64::max);
		assert!(bulge(&close) < bulge(&open), "{} vs {}", bulge(&close), bulge(&open));
		assert!(close.iter().all(|d| d.rect.w >= 8.0 && d.rect.h >= 8.0));
	}
}
