//! Snapshot filters (`filter`, `backdrop-filter`):
//! - `snapshot-warp(<progress>, x y width height [, <curvature>])`: the content
//!   curving into a target rectangle of the border box (a genie effect), gone
//!   at progress 1; the curvature (default 0.35) bends it;
//! - `dissolve(<progress> [, <seed>])`: seeded two-px grains of coverage
//!   eroding to transparency at progress 1.
//!
//! Under reduced motion both fade instead. Arguments interpolate
//! componentwise; a dissolve's changed seed switches discretely.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_ui::{
	ComputedStyle, FilterCx, FilterFnDesc, FilterFnId,
	css::{Absolutize, Length, Native, NativeValue, PResult, Parser, Value, grammar as css_grammar},
	gfx,
};

use crate::{gpu, grammar, shape::rect};

/// `snapshot-warp()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotWarp {
	/// Zero is unchanged; one has disappeared into the target.
	pub progress:  f32,
	/// Target x, y, width and height.
	pub target:    [Length; 4],
	/// Signed bend factor; defaults to 0.35.
	pub curvature: f32,
}

/// `progress, x y width height[, curvature]`; the default curvature is
/// omitted.
impl Display for SnapshotWarp {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y, w, h] = &self.target;
		write!(f, "{}, {x} {y} {w} {h}", self.progress)?;
		if self.curvature != 0.35 {
			write!(f, ", {}", self.curvature)?;
		}
		Ok(())
	}
}

impl Native for SnapshotWarp {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self {
			progress:  crate::lerp(self.progress, other.progress, t),
			target:    crate::lengths(&self.target, &other.target, t),
			curvature: crate::lerp(self.curvature, other.curvature, t),
		})
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		self.target.iter_mut().for_each(|l| cx.length(l));
	}
}

/// `snapshot-warp()`.
static WARP: LazyLock<FilterFnId> = LazyLock::new(|| {
	aiden_ui::register_filter_fn(FilterFnDesc {
		name:     "snapshot-warp",
		parse:    parse_warp,
		identity: Some(warp_identity),
		to_gfx:   warp_to_gfx,
		active:   Some(warp_active),
		spatial:  true,
		reach:    Some(warp_reach),
		escapes:  true,
	})
});

/// `dissolve()`.
static DISSOLVE: LazyLock<FilterFnId> = LazyLock::new(|| {
	aiden_ui::register_filter_fn(FilterFnDesc {
		name:     "dissolve",
		parse:    parse_dissolve,
		identity: Some(dissolve_identity),
		to_gfx:   dissolve_to_gfx,
		active:   Some(dissolve_active),
		spatial:  true,
		reach:    None,
		escapes:  false,
	})
});

/// Registers `snapshot-warp()` and `dissolve()`.
pub(crate) fn register() {
	LazyLock::force(&WARP);
	LazyLock::force(&DISSOLVE);
}

/// Parses the progress, target and curvature.
fn parse_warp(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let progress = css_grammar::number(i)?;
	i.expect_comma()?;
	let target = grammar::rect(i)?;
	let curvature = if grammar::comma(i) {
		css_grammar::number(i)?
	} else {
		0.35
	};
	Ok(vec![Value::Native(NativeValue::new(SnapshotWarp { progress, target, curvature }))])
}

/// The other side's warp not yet begun.
fn warp_identity(other: &[Value]) -> Option<Vec<Value>> {
	let warp = warp(other)?;
	Some(vec![Value::Native(NativeValue::new(SnapshotWarp { progress: 0.0, ..warp.clone() }))])
}

/// The warp `args` hold.
fn warp(args: &[Value]) -> Option<&SnapshotWarp> {
	args.first()?.native()
}

/// Whether the warp has begun.
fn warp_active(_: &ComputedStyle, args: &[Value]) -> bool {
	warp(args).is_some_and(|w| w.progress > 0.0)
}

/// `bounds` and, while the warp runs, its target.
fn warp_reach(
	style: &ComputedStyle,
	args: &[Value],
	size: gfx::Size,
	bounds: gfx::Rect,
) -> gfx::Rect {
	let (w, h) = (size.w, size.h);
	match warp(args) {
		Some(warp) if warp.progress > 0.0 => bounds.union(&rect(style, &warp.target, w, h)),
		_ => bounds,
	}
}

/// The warp, or under reduced motion a fade.
fn warp_to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let Some(warp) = warp(args) else {
		return;
	};
	let progress = warp.progress.clamp(0.0, 1.0);
	if progress <= 0.0 {
		return;
	}
	if cx.reduced_motion() {
		out.push(gfx::Filter::Opacity(1.0 - progress));
	} else {
		let (w, h) = (cx.size.w, cx.size.h);
		out.push(gpu::snapshot_warp(progress, rect(cx.style, &warp.target, w, h), warp.curvature));
	}
}

/// `dissolve()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Dissolve {
	/// Zero is unchanged; one is transparent.
	pub progress: f32,
	/// Stable coverage seed.
	pub seed:     u32,
}

/// `progress[, seed]`; seed 0 is omitted.
impl Display for Dissolve {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		match self.seed {
			0 => write!(f, "{}", self.progress),
			seed => write!(f, "{}, {seed}", self.progress),
		}
	}
}

impl Native for Dissolve {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.seed == other.seed).then(|| Self {
			progress: crate::lerp(self.progress, other.progress, t),
			seed:     self.seed,
		})
	}
}

/// Parses the progress and seed.
fn parse_dissolve(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let progress = css_grammar::number(i)?;
	let seed = if grammar::comma(i) {
		grammar::unsigned(i)?
	} else {
		0
	};
	Ok(vec![Value::Native(NativeValue::new(Dissolve { progress, seed }))])
}

/// The other side's dissolve (its seed kept) not yet begun.
fn dissolve_identity(other: &[Value]) -> Option<Vec<Value>> {
	let &Dissolve { seed, .. } = dissolve(other)?;
	Some(vec![Value::Native(NativeValue::new(Dissolve { progress: 0.0, seed }))])
}

/// The dissolve `args` hold.
fn dissolve(args: &[Value]) -> Option<&Dissolve> {
	args.first()?.native()
}

/// Whether the dissolve has begun.
fn dissolve_active(_: &ComputedStyle, args: &[Value]) -> bool {
	dissolve(args).is_some_and(|d| d.progress > 0.0)
}

/// The dissolve, or under reduced motion a fade.
fn dissolve_to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let Some(&Dissolve { progress, seed }) = dissolve(args) else {
		return;
	};
	let progress = progress.clamp(0.0, 1.0);
	if progress > 0.0 {
		out.push(if cx.reduced_motion() {
			gfx::Filter::Opacity(1.0 - progress)
		} else {
			gpu::dissolve(progress, seed)
		});
	}
}
