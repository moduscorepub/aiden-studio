//! Touch audit of an app's scenarios (`<app> audit`): plays them headlessly,
//! usually under a phone's viewport and the app's own setup (`--prelude`).
//!
//! At every `shot` it reports what a finger can't use
//! ([`aiden_ui::a11y::touch`]): covered, cut-off, tiny and invisible
//! controls, colliding and tiny text, keycaps and resize handles.
//!
//! Beside each shot's PNG it writes `<shot>.touch.png`, the shot with every
//! finding outlined in its kind's color ([`color`]), and `<shot>.touch.json`;
//! `<out>/touch.json` holds every shot's findings, and the run ends with a
//! summary ranking the elements flagged most ([`summary`]).
//!
//! ```text
//! aiden audit --size 390x844@3 --prelude app/aiden/audit/phone.txt git-diff files-git
//! ```

use std::{
	collections::BTreeMap,
	fmt::Write as _,
	fs,
	path::{Path, PathBuf},
};

use serde::Serialize;
use aiden_platform::Rect;
use aiden_ui::{
	Document,
	a11y::touch::{self, Kind},
};
use aiden_window::MAIN;

use crate::{
	Harness, Session, dump,
	session::{RunError, SizeOverride, run_file_observed},
};

/// One finding, as reported.
#[derive(Clone, Debug, Serialize)]
pub struct Line {
	/// [`Kind::name`].
	pub kind:    &'static str,
	/// The element's class path from `<body>`.
	pub path:    String,
	/// Its border box (window px).
	pub rect:    Rect,
	/// The other element's class path ([`touch::Finding::other`]).
	pub other:   Option<String>,
	/// [`touch::Finding::measure`].
	pub measure: f32,
}

/// One shot's audit.
#[derive(Clone, Debug, Serialize)]
pub struct Shot {
	/// The scenario's file stem.
	pub scenario: String,
	/// The shot's name (with the theme's suffix).
	pub shot:     String,
	/// The shot's PNG.
	pub png:      PathBuf,
	/// Controls a finger can see and reach.
	pub targets:  usize,
	/// How many are narrower than 24, 32 and 44 px.
	pub under:    [usize; 3],
	/// The findings.
	pub lines:    Vec<Line>,
}

/// The audit of `doc` as it is now, as report lines.
pub fn audit(doc: &mut Document) -> (touch::Report, Vec<Line>) {
	let report = touch::audit(doc);
	let lines = report
		.findings
		.iter()
		.map(|f| Line {
			kind:    f.kind.name(),
			path:    dump::paths(doc, f.node).0,
			rect:    f.rect,
			other:   f.other.map(|o| dump::paths(doc, o).0),
			measure: f.measure,
		})
		.collect();
	(report, lines)
}

/// The outline color of a finding of `kind` (RGB).
pub const fn color(kind: Kind) -> [u8; 3] {
	match kind {
		Kind::Covered => [255, 40, 40],
		Kind::Cut => [255, 140, 0],
		Kind::Tiny => [255, 0, 200],
		Kind::Small => [255, 220, 0],
		Kind::Hidden | Kind::Ghost => [0, 220, 255],
		Kind::Overlap => [170, 0, 255],
		Kind::TinyText => [60, 120, 255],
		Kind::KeyHint => [0, 210, 90],
		Kind::Grip => [150, 150, 150],
	}
}

/// Every kind, in report order.
const KINDS: [Kind; 10] = [
	Kind::Covered,
	Kind::Cut,
	Kind::Overlap,
	Kind::Tiny,
	Kind::Small,
	Kind::Hidden,
	Kind::Ghost,
	Kind::TinyText,
	Kind::KeyHint,
	Kind::Grip,
];

/// The kind named `name`.
fn kind_named(name: &str) -> Option<Kind> {
	KINDS.into_iter().find(|k| k.name() == name)
}

/// Writes `out`: `png` with every finding of `lines` outlined (2 device px)
/// in its kind's color, at the shot's device scale (its width over the
/// viewport's `width`).
///
/// # Errors
/// The PNG can't be read, decoded or written.
pub fn overlay(png: &Path, out: &Path, width: f32, lines: &[Line]) -> Result<(), String> {
	let bytes = fs::read(png).map_err(|e| {
		aiden_i18n::tr!("cli.path_error", path = png.to_string_lossy(), error = e.to_string(),)
	})?;
	let mut image =
		aiden_image::decode(aiden_image::Format::Png, &bytes, aiden_image::Limits::NONE)
			.map_err(|e| {
				aiden_i18n::tr!("cli.path_error", path = png.to_string_lossy(), error = e.to_string(),)
			})?;
	let scale = image.width as f32 / width.max(1.0);
	let (w, h) = (image.width as i64, image.height as i64);
	for line in lines {
		let Some(kind) = kind_named(line.kind) else {
			continue;
		};
		let [r, g, b] = color(kind);
		let rect = line.rect;
		let (x, y, rw, rh) = (
			(rect.x * scale).round() as i64,
			(rect.y * scale).round() as i64,
			(rect.w * scale).round() as i64,
			(rect.h * scale).round() as i64,
		);
		let edge = scale.round().max(2.0) as i64;
		let mut paint = |px: i64, py: i64| {
			if (0..w).contains(&px) && (0..h).contains(&py) {
				image.pixels[(py * w + px) as usize].0 = [r, g, b, 255];
			}
		};
		for t in 0..edge {
			for px in x..x + rw {
				paint(px, y + t);
				paint(px, y + rh - 1 - t);
			}
			for py in y..y + rh {
				paint(x + t, py);
				paint(x + rw - 1 - t, py);
			}
		}
	}
	aiden_image::write_png(out, image.width, image.height, &image.pixels).map_err(|e| {
		aiden_i18n::tr!("cli.path_error", path = out.to_string_lossy(), error = e.to_string(),)
	})
}

/// Plays scenario `file` (shots into `dir`, `suffix` on their names) and
/// audits the main document at every shot, writing each shot's overlay and
/// findings beside it.
///
/// # Errors
/// The scenario failed to run: the shots audited before the failure come
/// with the error.
pub fn run_file<A: Harness>(
	session: &mut Session<A>,
	file: &Path,
	dir: &Path,
	sizing: SizeOverride,
	dark: bool,
	suffix: &'static str,
) -> (Vec<Shot>, Option<RunError>) {
	let scenario = file
		.file_stem()
		.map_or_default(|s| s.to_string_lossy().into_owned());
	let mut shots = Vec::new();
	let mut seen = |session: &mut Session<A>, shot: &str| {
		if shot == "end" {
			return;
		}
		let name = format!("{shot}{suffix}");
		let Some((_, doc)) = session.documents().into_iter().find(|(n, _)| *n == MAIN) else {
			return;
		};
		let width = doc.viewport.w;
		let (report, lines) = audit(doc);
		let png = dir.join(format!("{name}.png"));
		if let Err(e) = overlay(&png, &dir.join(format!("{name}.touch.png")), width, &lines) {
			aiden_trace::errln!("{}", aiden_i18n::tr!("audit.overlay_failed", error = e));
		}
		let shot = Shot {
			scenario: scenario.clone(),
			shot: name,
			png,
			targets: report.targets,
			under: report.under,
			lines,
		};
		let json = dir.join(format!("{}.touch.json", shot.shot));
		if let Err(e) = serde_json::to_string_pretty(&shot).map(|s| fs::write(&json, s)) {
			aiden_trace::errln!(
				"{}",
				aiden_i18n::tr!("audit.report_failed", error = e.to_string()),
			);
		}
		shots.push(shot);
	};
	let run = run_file_observed(session, file, dir.to_owned(), sizing, dark, suffix, &mut seen);
	(shots, run.err())
}

/// Ranks what `shots` flagged: per kind, the elements flagged in the most
/// shots (their class path's last three segments), with a shot showing
/// each; then the shots with the most findings.
pub fn summary(shots: &[Shot], top: usize) -> String {
	let mut out = String::new();
	let targets: usize = shots.iter().map(|s| s.targets).sum();
	let under = shots
		.iter()
		.fold([0; 3], |acc, s| [acc[0] + s.under[0], acc[1] + s.under[1], acc[2] + s.under[2]]);
	let pct = |n: usize| {
		if targets == 0 {
			0.0
		} else {
			n as f32 * 100.0 / targets as f32
		}
	};
	let _ = writeln!(
		out,
		"{}",
		aiden_i18n::tr!(
			"audit.target_summary",
			shots = shots.len(),
			targets = targets,
			under24 = format!("{:.0}", pct(under[0])),
			under32 = format!("{:.0}", pct(under[1])),
			under44 = format!("{:.0}", pct(under[2])),
		),
	);
	for kind in KINDS {
		// signature → (shots it shows in, an example shot, an example measure)
		let mut by: BTreeMap<String, (usize, String, f32)> = BTreeMap::new();
		let mut total = 0;
		for shot in shots {
			let mut here = std::collections::BTreeSet::new();
			for line in shot.lines.iter().filter(|l| l.kind == kind.name()) {
				total += 1;
				let sig = signature(&line.path);
				if here.insert(sig.clone()) {
					let e = by
						.entry(sig)
						.or_insert_with(|| (0, shot.shot.clone(), line.measure));
					e.0 += 1;
				}
			}
		}
		if total == 0 {
			continue;
		}
		let _ = writeln!(
			out,
			"{}",
			aiden_i18n::tr!(
				"audit.finding_section",
				kind = kind.name(),
				total = total,
				description = kind.describe(),
			),
		);
		let mut ranked: Vec<_> = by.into_iter().collect();
		ranked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
		for (sig, (count, shot, measure)) in ranked.iter().take(top) {
			let _ = writeln!(
				out,
				"{}",
				aiden_i18n::tr!(
					"audit.finding_example",
					count = format!("{count:>4}"),
					sig = sig,
					shot = shot,
					measure = format!("{measure:.1}"),
				),
			);
		}
		if ranked.len() > top {
			let _ = writeln!(
				out,
				"{}",
				aiden_i18n::tr!("audit.more_findings", remaining = ranked.len() - top),
			);
		}
		out.push('\n');
	}
	let mut worst: Vec<&Shot> = shots.iter().filter(|s| !s.lines.is_empty()).collect();
	worst.sort_by_key(|s| std::cmp::Reverse(s.lines.len()));
	let _ = writeln!(out, "{}", aiden_i18n::tr!("audit.worst_shots"));
	for s in worst.iter().take(top) {
		let _ = writeln!(out, "  {:>4}  {}/{}", s.lines.len(), s.scenario, s.shot);
	}
	out
}

/// The last three segments of class path `path`, the part naming the
/// element across the screens it shows on, without generated ids (those
/// holding a digit, `#tree-NodeId(12v1)-0`).
fn signature(path: &str) -> String {
	let segs: Vec<String> = path
		.split('>')
		.map(|seg| match seg.split_once('#') {
			Some((tag, rest)) => {
				let (id, classes) = rest.split_once('.').map_or((rest, ""), |(i, c)| (i, c));
				if id.bytes().any(|b| b.is_ascii_digit()) {
					if classes.is_empty() {
						tag.to_owned()
					} else {
						format!("{tag}.{classes}")
					}
				} else {
					seg.to_owned()
				}
			},
			None => seg.to_owned(),
		})
		.collect();
	segs[segs.len().saturating_sub(3)..].join(">")
}
