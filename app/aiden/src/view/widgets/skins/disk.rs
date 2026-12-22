//! The Disk widget in the bar: the volume holding home, in four styles.
//!
//! | Style | Draws |
//! |---|---|
//! | `free` (default) | the drive icon, the space left (`382 GB free`) and a hairline gauge of the space used under it |
//! | `capsule` | a battery-like capsule filling as the volume fills, and the share used |
//! | `platter` | a platter (a pie of the space used round a spindle), and the share used |
//! | `text` | the drive icon and the share used |
//!
//! Free space leads: it is what a full disk is about (a percent says
//! little of a 4 TB drive), and the gauge under it still tells how full at a
//! glance. Every gauge tints `warn` past 85% and `bad` past 95%, as the
//! card's. The styles' elements keep their shape as the samples arrive, so
//! fills slide rather than remount.
//!
//! Styles: `styles/skins/disk.css`.

use std::f64::consts::TAU;

use aiden_i18n::tr;
use aiden_ui::{InlineStyle, SvgElement, Tag};
use aiden_studio_icons::Icon;

use super::{
	super::{
		draw::{Glyph, Tree},
		tree::El,
	},
	BYTES_MAX, Cx, Face, StyleDef, reading,
};
use crate::{
	view::procs::units,
	widgets::{Builtin, Style},
};

/// Its styles, the default first.
pub const STYLES: &[StyleDef] = &[
	StyleDef { word: "free", label: "widgets.skins_disk.free_space" },
	StyleDef { word: "capsule", label: "widgets.skins_disk.capsule" },
	StyleDef { word: "platter", label: "widgets.skins_disk.platter" },
	Style::Text.def(),
];

/// Shares used past which the gauges warn, then alarm.
const LEVELS: (f64, f64) = (0.85, 0.95);
/// The platter's center, outer and hole radii, in its 14-unit box.
const PLATTER: (f64, f64, f64) = (7.0, 6.5, 2.4);

/// What it shows in style `style` (a word of [`STYLES`]).
pub fn face(cx: &Cx<'_>, style: &str) -> Face {
	let Some(now) = cx.app.widgets.feeds.latest() else {
		return Face::Blank(Builtin::Disk.name().to_owned());
	};
	let (used, total) = (now.disk_used.min(now.disk_total), now.disk_total);
	if total == 0 || style == Style::Text.word() {
		return super::generic(cx, Builtin::Disk, style);
	}
	let share = share(used, total);
	let free = total - used;
	let els = match style {
		"capsule" => capsule(share),
		"platter" => platter(share),
		_ => free_space(free, share),
	};
	Face::Tree(Tree {
		els,
		title: tr!(
			"widgets.skins_disk.home_volume_free_of_used",
			value1 = aiden_i18n::Arg::display(&(units::size(free))),
			value2 = aiden_i18n::Arg::display(&(units::size(total))),
			value3 = aiden_i18n::Arg::display(&(percent(share))),
		),
		level: level(share),
		tone: None,
		click: None,
	})
}

/// The `free` style: the drive icon, then the space left over a hairline
/// gauge of the space used, its figure and unit in the room of `999` `MB`.
fn free_space(free: u64, share: f64) -> Vec<El> {
	let (figure, unit) = super::bytes(free);
	vec![
		El::icon("wg-ico", Glyph::Icon(Icon::Cylinder)),
		El::span("wg-disk-stack").kids([
			reading("wg-disk-num", figure, BYTES_MAX),
			reading("wg-disk-unit", unit, "MB"),
			El::span("wg-disk-word").text(tr!("widgets.skins_disk.free")),
			El::span("wg-disk-track").kid(fill(share)),
		]),
	]
}

/// The `capsule` style: a capsule with a terminal nub filling as the volume
/// fills, then the share used.
fn capsule(share: f64) -> Vec<El> {
	vec![
		El::span("wg-disk-capsule")
			.attr("aria-hidden", "true")
			.kids([El::span("wg-disk-shell").kid(fill(share)), El::span("wg-disk-nub")]),
		used(share),
	]
}

/// The `platter` style: a platter, its used share a wedge round the
/// spindle, then the share used.
fn platter(share: f64) -> Vec<El> {
	let (c, outer, hole) = PLATTER;
	let mid = f64::midpoint(outer, hole);
	vec![
		El::svg("wg-disk-platter", 2.0 * c, 2.0 * c).kids([
			El::new(Tag::SvgElement(SvgElement::Circle), "wg-disk-plate")
				.attr("cx", num(c))
				.attr("cy", num(c))
				.attr("r", num(mid))
				.attr("stroke-width", num(outer - hole)),
			El::new(Tag::SvgElement(SvgElement::Path), "wg-disk-wedge").attr("d", wedge(share)),
			El::new(Tag::SvgElement(SvgElement::Circle), "wg-disk-spindle")
				.attr("cx", num(c))
				.attr("cy", num(c))
				.attr("r", "1.1"),
		]),
		used(share),
	]
}

/// The share used, in the room of `100%`.
fn used(share: f64) -> El {
	reading("wg-disk-v", percent(share), "100%")
}

/// The platter's wedge for `share` (0–1): an annular sector clockwise from
/// the top, between the hole and the rim; empty at 0.
fn wedge(share: f64) -> String {
	let (c, r, h) = PLATTER;
	if share <= 0.0 {
		return String::new();
	}
	// A full ring is two half ones (an arc can't end where it starts).
	let share = share.min(0.9999);
	let a = share * TAU;
	let (sin, cos) = a.sin_cos();
	let large = u8::from(share > 0.5);
	format!(
		"M{c} {top:.2}A{r} {r} 0 {large} 1 {ox:.2} {oy:.2}L{ix:.2} {iy:.2}A{h} {h} 0 {large} 0 {c} \
		 {hole:.2}Z",
		top = c - r,
		ox = r.mul_add(sin, c),
		oy = (-r).mul_add(cos, c),
		ix = h.mul_add(sin, c),
		iy = (-h).mul_add(cos, c),
		hole = c - h,
	)
}

/// `data-level` for a volume `share` full.
fn level(share: f64) -> Option<&'static str> {
	if share >= LEVELS.1 {
		Some("bad")
	} else if share >= LEVELS.0 {
		Some("warn")
	} else {
		None
	}
}

/// `part` of `whole`, 0–1.
fn share(part: u64, whole: u64) -> f64 {
	if whole == 0 {
		return 0.0;
	}
	#[expect(clippy::cast_precision_loss, reason = "a gauge's share")]
	let share = (part as f64 / whole as f64).clamp(0.0, 1.0);
	share
}

/// `share` as a whole percent (`62%`).
fn percent(share: f64) -> String {
	format!("{:.0}%", share * 100.0)
}

fn fill(share: f64) -> El {
	El::span("wg-disk-fill").style(InlineStyle::new().with_var("--v", super::gauge(share)))
}

/// An SVG number, short.
fn num(v: f64) -> String {
	format!("{v}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn disk_platter_wedge_turns_clockwise_from_the_top() {
		assert_eq!(wedge(0.0), "");
		let half = wedge(0.25);
		assert!(half.starts_with("M7 0.50A6.5 6.5 0 0 1 13.50 7.00"), "{half}");
		assert!(wedge(0.75).contains(" 0 1 1 "), "{}", wedge(0.75));
		assert!(wedge(1.0).ends_with('Z'));
	}
}
