//! Liquid glass: [`Glass`], the material of
//! [`Filter::Glass`](crate::Filter::Glass).
//!
//! What lies behind a slab of glass, drawn in one pass per backdrop region
//! after one low-resolution blur its whole batch shares:
//!
//! - **Face.** The backdrop's local mean (a wide Gaussian) plus a share of its
//!   detail, the detail on the far side of the glass's own tone mostly dropped
//!   (dark text fades under light glass, light text under dark), so labels on
//!   the glass stay legible over busy content. Its chroma rises and the whole
//!   blends toward a tint.
//! - **Lens.** Inside a band along the edge, 0.6 of the corner radius wide, the
//!   face shows the backdrop from further in: the band's outer third shows one
//!   ring smeared toward the rim (stripes turn into arcs around a capsule's
//!   end), easing back to the backdrop in place by three quarters of the band.
//!   Nothing outside the edge is sampled.
//! - **Light.** A soft bead of light about a px inside the edge, strongest
//!   along the top, about half along the bottom, fading around the curves and
//!   absent along the sides. Dark glass gets a third of it: the same white on a
//!   dark face reads as a drawn line.
//!
//! Frost 0 is Apple's clear style (macOS runtime: backdrop black → .20,
//! white → .95 under a 10% white veil, .05 / .80 under 5% in the dark, no
//! saturation boost), for controls over media; its detail share is that of
//! iOS's Tint Amount 0. Frosts ½ and 1 and the lens of chrome at rest are
//! fitted to device captures of iOS 27 in-app glass at Tint Amount 50 and 100
//! (<https://github.com/shayann07/liquidglass>, `docs/research/measured-model.md`),
//! linear between; the rim's bead starts from those captures, moved in and
//! widened so it doesn't sit on the antialiased edge. They are a
//! reconstruction from measurements, not Apple's shader. Thick glass frosts
//! past 1 (up to 2): what the face passes of the backdrop falls eightfold per
//! unit beyond frosted, so frost keeps acting on sheets and palettes after
//! their size alone has frosted them.
//!
//! The shader is `shaders/glass.wgsl`; the planner (`plan/glass.rs`) runs it.
//! CSS writes it as `backdrop-filter: glass()`, a filter function built into
//! the engine (`aiden-css`'s `FilterFn::Glass`, converted by `aiden-ui`).

use aiden_color::Rgba;

/// A liquid glass material over a backdrop
/// ([`Filter::Glass`](crate::Filter::Glass)).
///
/// Its region and geometry come from the layer: the backdrop under the
/// layer's [`shape`](crate::Layer::shape), else its
/// [`backdrop_shape`](crate::Layer::backdrop_shape). It applies only as a
/// backdrop filter ([`Layer::backdrop`](crate::Layer::backdrop)); among a
/// layer's own filters it changes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
	/// From 0 (clear: most of the backdrop's detail, the least tint) through
	/// ½ (regular) to 1 (frosted: the backdrop's mean alone under the most
	/// tint). Larger glass is thicker: from 64 to 160 px on its short side,
	/// the frost used grows to twice this, its face deepening toward the
	/// tint past 1.
	pub frost:  f32,
	/// The dark appearance: a gray tint over the backdrop, its dark detail
	/// kept instead of its light.
	pub dark:   bool,
	/// The color the face blends toward, its alpha scaling how far; `None`:
	/// the appearance's neutral (white in the light, a mid gray in the dark).
	pub tint:   Option<Rgba>,
	/// How far the glass has formed, from 0 (the backdrop unchanged) to 1:
	/// glass materializes by ramping this, not its element's opacity.
	pub amount: f32,
}

impl Glass {
	/// Dark: how far the face blends toward the tint, and the neutral tint.
	const DARK_ALPHA: [f32; 3] = [0.2875, 0.3985, 0.737];
	/// Dark at frost ½: the mid-tone lift `bow · y (1 - y)` after the tint
	/// and the chroma gain `g0 + g1 · y` on the backdrop (1.3 - 0.4 y after
	/// the tint).
	const DARK_BOW: f32 = 0.396;
	/// Dark: the face's luminance cap on small glass and on large (macOS
	/// runtime: .6 on controls, .35 on panels), so light ink stays legible
	/// over a bright backdrop.
	const DARK_CAP: [f32; 2] = [0.6, 0.35];
	const DARK_CHROMA: [f32; 2] = [2.161, -0.665];
	/// Dark: the rim bead's strength (light glass: 1).
	const DARK_LIGHT: f32 = 0.35;
	const DARK_TINT: [f32; 3] = [0.34, 0.311, 0.186];
	/// Past frosted, the share of frosted's backdrop the face still passes per
	/// further unit of frost (thicker glass absorbs geometrically): large
	/// glass at frost 1 passes an eighth of it.
	const DEEP: f32 = 0.125;
	/// Share of the backdrop's detail the face keeps at frosts 0, ½, 1.
	const DETAIL: [f32; 3] = [0.78, 0.275, 0.0];
	/// Light: how far the face blends toward the tint, and the neutral tint.
	const LIGHT_ALPHA: [f32; 3] = [0.325, 0.5, 0.733];
	/// Light: chroma gain on the backdrop at frost ½ (0.97 after the tint).
	const LIGHT_CHROMA: f32 = 1.94;
	const LIGHT_TINT: [f32; 3] = [0.86, 1.04, 0.945];
	/// The one-sided detail at frost ½: added to the share for detail on the
	/// glass's side of its surroundings, taken from it for the other.
	const SIDED: f32 = 0.22;
	/// Sigma of the wide blur under the face, logical px.
	const SIGMA: f32 = 15.5;

	/// The material at `frost`, in `dark` or not, fully formed.
	pub const fn new(frost: f32, dark: bool) -> Self {
		Self { frost, dark, tint: None, amount: 1.0 }
	}

	/// How far it has formed, within 0..=1.
	const fn formed(&self) -> f32 {
		if self.amount.is_finite() {
			self.amount.clamp(0.0, 1.0)
		} else {
			0.0
		}
	}

	/// Whether it leaves the backdrop as it is.
	pub(crate) fn is_identity(&self) -> bool {
		self.formed() <= 0.0
	}

	/// Sigma of the wide blur, logical px.
	pub(crate) fn sigma(&self) -> f32 {
		Self::SIGMA * self.formed()
	}

	/// How far past its region it reads, logical px: the wide blur's reach
	/// (the lens reads only inward).
	pub(crate) fn margin(&self) -> f32 {
		3.0 * self.sigma()
	}

	/// The lens band of a shape whose largest corner radius is `radius`
	/// (logical px).
	pub(crate) fn band(radius: f32) -> f32 {
		0.6 * radius.max(0.0)
	}

	/// The shader's constants for a region whose short side is `short`
	/// logical px (`glass.wgsl`).
	pub(crate) fn face(&self, short: f32) -> Face {
		let formed = self.formed();
		let thick = smoothstep(64.0, 160.0, short);
		let frost = if self.frost.is_finite() {
			self.frost.clamp(0.0, 1.0)
		} else {
			0.5
		};
		let depth = frost * (1.0 + thick);
		let t = depth.min(1.0);
		// The weight of the frost-½ fit, whose terms the others lack.
		let lab = 1.0 - (t - 0.5).abs() * 2.0;
		let piece = |[a, b, c]: [f32; 3]| {
			if t <= 0.5 {
				lerp(a, b, t * 2.0)
			} else {
				lerp(b, c, t * 2.0 - 1.0)
			}
		};
		let (alpha, neutral, sided, bow, g0, g1) = if self.dark {
			let [g0, g1] = Self::DARK_CHROMA;
			(piece(Self::DARK_ALPHA), piece(Self::DARK_TINT), -Self::SIDED, Self::DARK_BOW, g0, g1)
		} else {
			(
				piece(Self::LIGHT_ALPHA),
				piece(Self::LIGHT_TINT),
				Self::SIDED,
				0.0,
				Self::LIGHT_CHROMA,
				0.0,
			)
		};
		let (tint, alpha) = match self.tint {
			Some(Rgba([r, g, b, a])) => ([r, g, b], alpha * a.clamp(0.0, 1.0)),
			None => ([neutral; 3], alpha),
		};
		let alpha = 1.0 - (1.0 - alpha) * Self::DEEP.powf(depth - t);
		let k = lerp(1.0, piece(Self::DETAIL), formed);
		let c = sided * lab * formed;
		let g0 = lerp(1.0, lerp(1.0, g0, lab), formed);
		let (cap, bead) = if self.dark {
			(lerp(1.0, lerp(Self::DARK_CAP[0], Self::DARK_CAP[1], thick), formed), Self::DARK_LIGHT)
		} else {
			(1.0, 1.0)
		};
		Face {
			tone: [k, c, alpha * formed, bow * lab * formed],
			tint: [tint[0], tint[1], tint[2], g0],
			light: [g1 * lab * formed, 0.0, formed * bead, formed],
			cap,
		}
	}
}

/// [`Glass`]'s constants for one region, as `glass.wgsl` reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
	/// `[k, c, alpha, bow]`: detail share, one-sided detail, tint blend,
	/// dark mid-tone lift.
	pub tone:  [f32; 4],
	/// `[tint rgb, g0]`: the tint (straight sRGB) and the chroma gain at luma 0.
	pub tint:  [f32; 4],
	/// `[g1, band, light, lens]`: the chroma gain's slope, the lens band
	/// (the region's, filled in by the planner), bead and lens strengths.
	pub light: [f32; 4],
	/// The face's highest luminance (1: none).
	pub cap:   f32,
}

/// `a` → `b` at `t`.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
	a + (b - a) * t
}

/// Hermite step from `a` to `b`.
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
	let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
	t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The face's tone over a flat gray `y` (no detail, no chroma): the
	/// shader's `(1 - alpha) y + alpha tint + bow y (1 - y)`, capped.
	fn tone(glass: &Glass, short: f32, y: f32) -> f32 {
		let Face { tone: [_, _, alpha, bow], tint: [tint, ..], cap, .. } = glass.face(short);
		((1.0 - alpha) * y + alpha * tint + bow * y * (1.0 - y)).min(cap)
	}

	/// Regular glass reproduces the measured iOS tone curves at Tint 50:
	/// light 132.5 + 0.502 x (clipped), dark 31.72 + 254.40 x - 101.01 x²
	/// up to the dark cap.
	#[test]
	fn regular_glass_matches_the_measured_tone() {
		for x in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
			let light = tone(&Glass::new(0.5, false), 40.0, x).min(1.0);
			let want = ((132.5 + 0.502 * x * 255.0) / 255.0).min(1.0);
			assert!((light - want).abs() < 1.5 / 255.0, "light at {x}: {light} vs {want}");
			let dark = tone(&Glass::new(0.5, true), 40.0, x);
			let want = ((31.72 + 254.40 * x - 101.01 * x * x) / 255.0).min(0.6);
			assert!((dark - want).abs() < 1.5 / 255.0, "dark at {x}: {dark} vs {want}");
		}
	}

	/// Dark glass over white stays dark enough for light ink: at most .6
	/// on small glass, .35 on large.
	#[test]
	fn dark_glass_caps_its_face() {
		assert!((tone(&Glass::new(0.5, true), 40.0, 1.0) - 0.6).abs() < 1e-6);
		assert!((tone(&Glass::new(0.5, true), 200.0, 1.0) - 0.35).abs() < 1e-6);
		assert_eq!(Glass::new(0.5, false).face(200.0).cap, 1.0);
	}

	/// Large glass is thicker: past 160 px on its short side regular glass
	/// is frosted, below 64 px it is as given.
	#[test]
	fn larger_glass_frosts_more() {
		let regular = Glass::new(0.5, false);
		assert_eq!(regular.face(48.0), Glass::new(0.5, false).face(64.0));
		assert_eq!(regular.face(200.0), Glass::new(1.0, false).face(48.0));
		let k_small = regular.face(48.0).tone[0];
		let k_mid = regular.face(112.0).tone[0];
		assert!(k_mid < k_small, "more frost keeps less detail");
	}

	/// Unformed glass is the identity: all detail, no tint, no lens or light.
	#[test]
	fn unformed_glass_changes_nothing() {
		let glass = Glass { amount: 0.0, ..Glass::new(0.5, true) };
		let Face { tone: [k, c, alpha, bow], tint: [.., g0], light: [g1, _, light, lens], cap } =
			glass.face(40.0);
		assert_eq!([k, c, alpha, bow, g0, g1, light, lens, cap], [
			1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0
		]);
		assert!(glass.is_identity());
		assert_eq!(glass.margin(), 0.0);
	}

	/// Thick glass frosted past 1 passes less of the backdrop the further it
	/// goes, a translucent tint included, down to an eighth at frost 1;
	/// glass too thin to pass 1 stays as frosted.
	#[test]
	fn thick_glass_deepens_past_frosted() {
		let tinted =
			|frost| Glass { tint: Some(Rgba([0.1, 0.1, 0.2, 0.7])), ..Glass::new(frost, true) };
		let pass = |glass: Glass, short| 1.0 - glass.face(short).tone[2];
		let frosted = pass(tinted(0.5), 200.0);
		assert!((frosted - (1.0 - 0.737 * 0.7)).abs() < 1e-6);
		let between = pass(tinted(0.7), 200.0);
		assert!(between < frosted && between > frosted / 8.0, "{between} vs {frosted}");
		assert!((pass(tinted(1.0), 200.0) - frosted / 8.0).abs() < 1e-6);
		assert_eq!(tinted(1.0).face(48.0), Glass { frost: 1.0, ..tinted(0.5) }.face(48.0));
		assert!((pass(tinted(1.0), 48.0) - frosted).abs() < 1e-6);
	}

	/// A tint's alpha scales how far the face blends toward it.
	#[test]
	fn tint_alpha_scales_the_blend() {
		let half = Glass { tint: Some(Rgba([1.0, 0.0, 0.0, 0.5])), ..Glass::new(1.0, false) };
		let Face { tone: [_, _, alpha, _], tint: [r, g, b, _], .. } = half.face(40.0);
		assert_eq!([r, g, b], [1.0, 0.0, 0.0]);
		assert!((alpha - 0.733 * 0.5).abs() < 1e-6);
	}
}
