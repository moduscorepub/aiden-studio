//! A hovering pen's shadow on the paper, as if lit from straight above: a
//! soft contact shadow under the nib and the instrument's silhouette from
//! the nib along the way it leans, as long as the barrel's projection
//! (none upright, [`LENGTH`] flat). Sizes are CSS px whatever the zoom.
//!
//! The silhouette is one vertex-colored mesh (`gfx::Paint::Mesh`, as the
//! laser's ribbons): each cross-section is four vertices, clear at the
//! feathered rims and shaded inside, so the edges are a gradient instead of
//! a blur and a hover move only rebuilds a few dozen vertices.

use std::f64::consts::TAU;

use aiden_color::Rgba;
use aiden_math::DVec2;

use super::{
	laser::{fill, vertex},
	overlay::Chromes,
};
use crate::overlay::{Instrument, Shadow};

/// The shadow's color (its opacity is the theme's).
const INK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);
/// Opacity at the nib over the light and the dark paper. A shadow
/// darkens what it falls on by a share of its brightness, so the dark
/// theme's is barely heavier than the light one's: over its light ink it
/// darkens about as much as the light theme's does over the paper,
/// instead of smearing it gray.
const ALPHA_LIGHT: f32 = 0.18;
const ALPHA_DARK: f32 = 0.2;
/// The share of the opacity the far end loses (it is higher above the
/// paper).
const FADE: f32 = 0.55;
/// The instrument's length, CSS px: the shadow of a flat one (60° casts
/// 0.87 of it, 143 px).
const LENGTH: f64 = 165.0;
/// Feather (the soft rim's half-width) at the nib, CSS px, and how much it
/// grows toward the far end of a flat instrument.
const FEATHER: f64 = 2.0;
const FEATHER_GROWTH: f64 = 8.0;
/// The far end fades out over this many feathers past it.
const END_FADE: f64 = 1.5;
/// Below this lean the silhouette is too short to draw.
const MIN_LEAN: f64 = 0.02;
/// The contact shadow's radius upright and flat, CSS px, and its share of
/// the opacity.
const CONTACT_UPRIGHT: f64 = 9.0;
const CONTACT_FLAT: f64 = 5.0;
const CONTACT: f32 = 0.7;
/// The contact shadow's rings: radius share and opacity share.
const CONTACT_RINGS: [(f64, f32); 3] = [(0.35, 0.85), (0.7, 0.4), (1.0, 0.0)];
/// Segments around the contact shadow.
const CONTACT_STEPS: usize = 32;

/// Draws the shadow under the tip preview.
pub(super) fn draw(cx: &mut Chromes<'_>, shadow: &Shadow) {
	let alpha = if cx.theme.dark {
		ALPHA_DARK
	} else {
		ALPHA_LIGHT
	};
	let nib = cx.at(shadow.at);
	let lean = shadow.lean.length().min(1.0);
	contact(cx, nib, CONTACT_UPRIGHT + (CONTACT_FLAT - CONTACT_UPRIGHT) * lean, alpha * CONTACT);
	if lean >= MIN_LEAN {
		silhouette(cx, nib, shadow.lean / lean, lean, profile(shadow.tool), alpha);
	}
}

/// The instrument's half-width along it: `(t, half-width)` with `t` from
/// the nib (0) to the top (1), CSS px, linear in between. The barrel's
/// samples are there for the opacity and feather that change along it.
const fn profile(tool: Instrument) -> &'static [(f64, f64)] {
	match tool {
		Instrument::Pen => {
			&[(0.0, 0.0), (0.06, 2.6), (0.12, 4.6), (0.4, 4.6), (0.7, 4.6), (1.0, 4.6)]
		},
		Instrument::Marker => {
			&[(0.0, 2.6), (0.04, 3.4), (0.1, 7.0), (0.4, 7.0), (0.7, 7.0), (1.0, 7.0)]
		},
		Instrument::Eraser => {
			&[(0.0, 3.4), (0.02, 4.8), (0.04, 5.4), (0.4, 5.4), (0.7, 5.4), (1.0, 5.4)]
		},
		Instrument::Pencil => &[(0.0, 0.0), (0.1, 4.0), (0.4, 4.0), (0.7, 4.0), (1.0, 4.0)],
	}
}

/// One cross-section of the silhouette: how far along it from the nib
/// (CSS px), its half-width, feather and inner opacity.
#[derive(Clone, Copy)]
struct Section {
	along:   f64,
	half:    f64,
	feather: f64,
	alpha:   f32,
}

/// The instrument's silhouette from view point `nib` along unit `dir`,
/// foreshortened to `lean` of its length: a strip of sections from a clear
/// lead-in just behind the nib to a clear end past its top.
fn silhouette(
	cx: &mut Chromes<'_>,
	nib: DVec2,
	dir: DVec2,
	lean: f64,
	profile: &[(f64, f64)],
	alpha: f32,
) {
	let section = |&(t, half): &(f64, f64)| {
		let feather = FEATHER + FEATHER_GROWTH * t * lean;
		// A rim narrower than its feather shades less: the strip keeps
		// about the area it covers.
		let body = (half / feather).min(1.0) as f32;
		Section {
			along: t * LENGTH * lean,
			half,
			feather,
			alpha: alpha * (1.0 - FADE * t as f32) * body,
		}
	};
	let (Some(first), Some(last)) = (profile.first().map(section), profile.last().map(section))
	else {
		return;
	};
	let lead = Section { along: -first.feather, alpha: 0.0, ..first };
	let end = Section { along: last.along + END_FADE * last.feather, alpha: 0.0, ..last };
	let sections = std::iter::once(lead)
		.chain(profile.iter().map(section))
		.chain(std::iter::once(end));
	let n = profile.len() + 2;
	let mut vertices = Vec::with_capacity(n * 4);
	let mut triangles = Vec::with_capacity((n - 1) * 6);
	let across = dir.perp();
	let clear = INK.with_alpha(0.0);
	for (i, s) in sections.enumerate() {
		let center = nib + dir * s.along;
		let inner = (s.half - s.feather).max(0.0);
		let outer = s.half + s.feather;
		let shade = INK.fade(s.alpha);
		for (offset, color) in [(-outer, clear), (-inner, shade), (inner, shade), (outer, clear)] {
			vertices.push(vertex(center + across * offset, color));
		}
		if i > 0 {
			let b = (i * 4) as u32;
			let a = b - 4;
			for r in 0..3 {
				triangles.push([a + r, a + r + 1, b + r]);
				triangles.push([a + r + 1, b + r + 1, b + r]);
			}
		}
	}
	fill(cx, vertices, triangles);
}

/// The soft contact shadow: a disc of radius `r` at view point `center`,
/// `alpha` in the middle easing out to nothing at its rim.
fn contact(cx: &mut Chromes<'_>, center: DVec2, r: f64, alpha: f32) {
	let k = CONTACT_STEPS;
	let mut vertices = Vec::with_capacity(1 + CONTACT_RINGS.len() * k);
	let mut triangles = Vec::with_capacity(k * (1 + 2 * (CONTACT_RINGS.len() - 1)));
	vertices.push(vertex(center, INK.fade(alpha)));
	for (share, a) in CONTACT_RINGS {
		vertices.extend((0..k).map(|s| {
			let angle = TAU * s as f64 / k as f64;
			vertex(center + DVec2::new(angle.cos(), angle.sin()) * (r * share), INK.fade(alpha * a))
		}));
	}
	let k = k as u32;
	let ring = |i: u32, s: u32| 1 + i * k + s % k;
	for s in 0..k {
		triangles.push([0, ring(0, s), ring(0, s + 1)]);
		for i in 0..CONTACT_RINGS.len() as u32 - 1 {
			let (a, b) = (ring(i, s), ring(i, s + 1));
			let (c, d) = (ring(i + 1, s), ring(i + 1, s + 1));
			triangles.push([a, c, b]);
			triangles.push([b, c, d]);
		}
	}
	fill(cx, vertices, triangles);
}
