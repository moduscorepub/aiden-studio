//! The power-off: the window's last frame fades out, shrinking a touch and
//! softening into a blur ([`quiet`]), or, with the CRT power-off setting on,
//! switches off like a CRT.
//!
//! It plays when the session showing closes or the daemon goes away. The
//! picture collapses about the middle into a band that washes out to white
//! while the rest of the window dims like the tube's black, the band becomes
//! a glowing line, the line shrinks to a dot, and the dim lifts as the dot's
//! afterglow fades, uncovering what the window shows next.
//!
//! It is a screen transition ([`effect`], a [`FilterTransition`]), not DOM:
//! the document renders its last frame into a GPU texture and a filter pass
//! Aiden registers (`power_off.wgsl`) maps that texture into the beam every
//! frame ([`aiden_effects::screen`]). It moves the exact pixels the window
//! showed, glass and terminal output included, at any window size.
//!
//! The timeline lives here ([`Beam::at`]): each frame hands the shader the
//! picture's size, wash and opacity, the halo's strength and the dim. The
//! shader only maps pixels into that rect, averaging the rows a squeezed
//! row stands for, and around it lays the dim and lights a halo that adds
//! light without covering what lies under it.
//!
//! The session asks for it with
//! [`Session::power_off`](crate::session::Session::power_off)
//! ([`Session::close_space`](crate::session::Session::close_space) sets it,
//! so does the daemon client when the connection drops). [`hold`] then keeps
//! the DOM as it was until the next paint has captured it, and renders the
//! change right after.

use std::{fmt, str::FromStr, sync::LazyLock};

use smallvec::{SmallVec, smallvec};
use aiden_effects::screen::{self, FilterTransition, ScreenTransition};
#[cfg(native)]
use aiden_harness::Settle;
use aiden_ui::gfx;
use aiden_window::grammar::Arg;

use super::Aiden;

/// Starts the power-off the session asked for. Returns whether the DOM must
/// hold still for the capture ([`Aiden::render`] skips syncing; the capture's
/// follow-up renders).
pub fn hold(app: &mut Aiden) -> bool {
	if std::mem::take(&mut app.session.power_off) {
		let played = chosen(app);
		screen::play_then(&mut app.ui, played, |doc| super::defer(doc, Aiden::render));
	}
	screen::capture_pending(&app.ui)
}

/// World command `power-off [progress]`: closes the current session through
/// the real path and lets `progress` (0–1, default 1) of the power-off play,
/// so a following `freeze-anims` holds it there.
#[cfg(native)]
pub fn run(app: &mut Aiden, progress: Progress) -> Settle<Aiden> {
	let space = app.session.space;
	app.session.close_space(space);
	app.render();
	Settle::After(chosen(app).duration() * f64::from(progress.0) / 1000.0)
}

/// How long the power-off plays, in ms of document time.
pub const DURATION: f64 = 1000.0;

/// Timeline position at which the picture has collapsed into a line.
pub const LINE: f32 = 0.35;

/// Timeline position at which the line has shrunk to a dot, which then
/// fades out.
pub const DOT: f32 = 0.65;

/// How dark the window around the beam gets: enough for the line to glow
/// over a light theme.
const DIM: f32 = 0.85;

/// The power-off the settings ask for: the CRT when it is turned on, else
/// the quiet exit.
fn chosen(app: &Aiden) -> ScreenTransition {
	if app.session.settings.crt_power_off {
		effect()
	} else {
		quiet()
	}
}

/// How long the quiet exit plays, in ms of document time.
pub const QUIET_DURATION: f64 = 220.0;

/// The quiet exit's final blur sigma, logical px.
pub const QUIET_BLUR: f32 = 4.0;

/// The default exit: the last frame shrinks to 98% about its middle and
/// blurs toward [`QUIET_BLUR`] as it fades, on `--out`, through the same
/// filter with no wash, halo or dim.
pub fn quiet() -> ScreenTransition {
	ScreenTransition::Filter(FilterTransition {
		kind:     filter(),
		duration: QUIET_DURATION,
		params:   quiet_params,
	})
}

/// The params of [`quiet`] at `progress`.
fn quiet_params(progress: f32, _seed: u32) -> SmallVec<[[f32; 4]; 4]> {
	let t = progress.clamp(0.0, 1.0);
	// `--out`, close to a cubic ease-out; the old frame is gone by 60% of
	// the run, so it never sits over what comes in.
	let e = 1.0 - (1.0 - t).powi(3);
	let size = 1.0 - 0.02 * e;
	let alpha = (1.0 - (t / 0.6).min(1.0)).powi(2);
	Beam { width: size, height: size, white: 0.0, alpha, glow: 0.0, dim: 0.0, blur: QUIET_BLUR * e }
		.params()
}

/// The power-off as a screen transition.
pub fn effect() -> ScreenTransition {
	ScreenTransition::Filter(FilterTransition { kind: filter(), duration: DURATION, params })
}

/// The power-off's filter pass, registered on first use (every renderer
/// builds it at its next frame).
pub fn filter() -> gfx::FilterKind {
	static KIND: LazyLock<gfx::FilterKind> = LazyLock::new(|| {
		gfx::register_filter(gfx::FilterDesc {
			label:   "aiden power-off",
			wgsl:    include_str!("power_off.wgsl").into(),
			margin:  |_| 0.0,
			passes:  1,
			spatial: None,
		})
	});
	*KIND
}

/// The params of [`filter`] at `progress`; every play looks the same, so
/// the seed goes unused.
fn params(progress: f32, _seed: u32) -> SmallVec<[[f32; 4]; 4]> {
	Beam::at(progress).params()
}

/// What the captured frame looks like at one point of the power-off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
	/// Share of the window's width the picture spans.
	pub width:  f32,
	/// Share of the window's height the picture spans; the shader keeps it
	/// at least a line thick.
	pub height: f32,
	/// How far the picture has washed out to white, 0–1.
	pub white:  f32,
	/// The picture's opacity, 0–1.
	pub alpha:  f32,
	/// Strength of the halo around the picture, 0–1.
	pub glow:   f32,
	/// Opacity of the black laid over the window around the picture, 0–1.
	pub dim:    f32,
	/// Gaussian blur sigma of the picture, logical px (the quiet exit's;
	/// the CRT keeps it sharp).
	pub blur:   f32,
}

impl Beam {
	/// The beam at timeline position `progress` (0 the frame as captured,
	/// 1 nothing left): the picture squeezes into a line by [`LINE`], the
	/// line into a dot by [`DOT`], and the dot fades out by the end. Each
	/// squeeze starts fast and settles, as a CRT's deflection dies away; the
	/// window dims as the picture leaves it and lifts as the dot fades.
	pub fn at(progress: f32) -> Self {
		let t = progress.clamp(0.0, 1.0);
		if t < LINE {
			let u = t / LINE;
			let height = settle(u);
			Self {
				width: 1.0,
				height,
				white: u * u,
				alpha: 1.0,
				glow: smoothstep(0.6, 1.0, u),
				dim: DIM * (1.0 - height),
				blur: 0.0,
			}
		} else if t < DOT {
			let u = (t - LINE) / (DOT - LINE);
			Self {
				width:  settle(u),
				height: 0.0,
				white:  1.0,
				alpha:  1.0,
				glow:   1.0,
				dim:    DIM,
				blur:   0.0,
			}
		} else {
			let u = (t - DOT) / (1.0 - DOT);
			let fade = (1.0 - u) * (1.0 - u);
			Self {
				width:  0.0,
				height: 0.0,
				white:  1.0,
				alpha:  fade,
				glow:   fade,
				dim:    DIM * fade,
				blur:   0.0,
			}
		}
	}

	/// [`filter`]'s params drawing this beam (`power_off.wgsl` reads them).
	pub fn params(self) -> SmallVec<[[f32; 4]; 4]> {
		smallvec![[self.width, self.height, self.white, self.alpha], [
			self.glow, self.dim, self.blur, 0.0
		]]
	}
}

/// What a squeeze `u` (0–1) of the way through leaves: falls fast from 1,
/// then settles at 0.
fn settle(u: f32) -> f32 {
	let r = 1.0 - u;
	r * r * r
}

/// Hermite ramp from 0 at `lo` to 1 at `hi`.
fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
	let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
	t * t * (3.0 - 2.0 * t)
}

/// A power-off timeline position in thousandths (so world commands compare
/// exactly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress(pub u16);

impl Progress {
	/// The whole power-off.
	pub const END: Self = Self(1000);
}

/// `0`–`1` (`0.45`).
impl FromStr for Progress {
	type Err = &'static str;

	fn from_str(word: &str) -> Result<Self, Self::Err> {
		const RANGE: &str = "expected a progress from 0 to 1";
		let v: f64 = word.trim().parse().map_err(|_| RANGE)?;
		if !(0.0..=1.0).contains(&v) {
			return Err(RANGE);
		}
		u16::try_from((v * 1000.0).round() as i64)
			.map(Self)
			.map_err(|_| RANGE)
	}
}

impl fmt::Display for Progress {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}", f64::from(self.0) / 1000.0)
	}
}

impl Arg for Progress {}

#[cfg(test)]
mod tests {
	use super::*;

	/// The timeline sampled every thousandth.
	fn timeline() -> impl Iterator<Item = (f32, Beam)> {
		(0..=1000u16).map(|i| {
			let t = f32::from(i) / 1000.0;
			(t, Beam::at(t))
		})
	}

	#[test]
	fn starts_as_the_captured_frame_and_ends_with_nothing_left() {
		let whole = Beam {
			width:  1.0,
			height: 1.0,
			white:  0.0,
			alpha:  1.0,
			glow:   0.0,
			dim:    0.0,
			blur:   0.0,
		};
		assert_eq!(Beam::at(0.0), whole);
		let end = Beam::at(1.0);
		assert_eq!((end.alpha, end.glow, end.dim), (0.0, 0.0, 0.0), "{end:?}");
	}

	#[test]
	fn collapses_into_a_line_then_a_dot_then_fades() {
		for (t, b) in timeline() {
			assert!(b.width == 1.0 || b.height == 0.0, "narrows before it is a line at {t}: {b:?}");
			assert!(b.alpha == 1.0 || b.width == 0.0, "fades before it is a dot at {t}: {b:?}");
		}
		let line = Beam::at(LINE);
		assert_eq!((line.width, line.height, line.white), (1.0, 0.0, 1.0));
		let dot = Beam::at(DOT);
		assert_eq!((dot.width, dot.height, dot.alpha), (0.0, 0.0, 1.0));
	}

	#[test]
	fn the_quiet_exit_blurs_in_as_it_fades_and_the_crt_stays_sharp() {
		let at = |t: f32| quiet_params(t, 0)[1][2];
		assert_eq!(at(0.0), 0.0, "starts sharp");
		assert!((at(1.0) - QUIET_BLUR).abs() < 1e-4, "ends at the full blur");
		assert!(at(0.3) > 0.0 && at(0.3) < at(0.6), "ramps up");
		assert!(timeline().all(|(_, b)| b.blur == 0.0), "the CRT never blurs");
	}

	#[test]
	fn the_picture_never_grows_back_or_jumps() {
		for ((_, a), (t, b)) in timeline().zip(timeline().skip(1)) {
			assert!(b.width <= a.width && b.height <= a.height, "grows at {t}: {a:?} → {b:?}");
			let steps = [
				b.width - a.width,
				b.height - a.height,
				b.white - a.white,
				b.alpha - a.alpha,
				b.glow - a.glow,
				b.dim - a.dim,
			];
			assert!(steps.iter().all(|d| d.abs() < 0.02), "jumps at {t}: {a:?} → {b:?}");
		}
	}
}
