//! The Branch widget in the bar: where the focused pane's checkout stands.
//!
//! - `branch` (the default): the branch icon, the branch with its folders dim
//!   and its last part strong (`feat/` `widget-cards`; a detached `HEAD` its
//!   short commit, dimmed, by a commit icon), then the counts in the house git
//!   colors (`!` conflicted `--bad`, `●` modified `--warn`, `+` staged `--ok`,
//!   `?` untracked) and `↑` `↓` against the upstream. It says what the pane
//!   headers and the status line say, the same way, so it stays the default.
//! - `pill`: the branch on a soft capsule led by a state dot (hollow when
//!   clean; filled `--bad` with a conflict, `--warn` with edits, `--ok` with
//!   only staged ones, dim with only new files), and past a hairline in it how
//!   far the upstream is (`↑2 ↓1`, a check when in step, nothing without one).
//!   In the pills and outline looks the widget is the capsule.
//! - `changes`: the branch icon, the changes as one small bar split by kind in
//!   the git colors (a quiet `--ok` track when clean), their total, and `↑`
//!   `↓`: how much is in flight, without the name.
//! - `counts`: the narrowest: the counts and `↑` `↓` alone, a check when the
//!   tree is clean and in step.
//!
//! Every style keeps one shape whatever the counts (a count at 0 is
//! `.z`, hidden), so counts roll in place and bars ease. Outside a
//! checkout the widget is blank (hidden), in every style.
//!
//! A click reviews the checkout's changes over the tab, or closes that
//! review (palette › Review changes, `git::review`); its card shows on
//! hover.

use aiden_studio_icons::Icon;

use super::{
	super::{
		draw::{Act, Glyph, Tree},
		tree::El,
	},
	Cx, Face, StyleDef,
};
use crate::{gitinfo::Summary, view::commands::Command};

/// Its styles, the default first.
pub const STYLES: &[StyleDef] = &[
	StyleDef { word: "branch", label: "widgets.skins_git.branch" },
	StyleDef { word: "pill", label: "widgets.skins_git.pill" },
	StyleDef { word: "changes", label: "widgets.skins_git.change_bar" },
	StyleDef { word: "counts", label: "widgets.skins_git.counts" },
];

/// The counts' kinds, in [`counts`]' order: class.
const KINDS: [&str; 4] = ["bad", "mod", "stg", "new"];

/// What it shows in style `style` (a word of [`STYLES`]).
pub fn face(cx: &Cx<'_>, style: &str) -> Face {
	let Some(s) = cx.facts.and_then(|f| f.git.as_ref()) else {
		// No elements: blank, hidden outside the editor.
		return Face::Tree(Tree::default());
	};
	let els = match style {
		"pill" => pill(s),
		"changes" => changes(s),
		"counts" => counts_only(s),
		_ => branch(s),
	};
	Face::Tree(Tree {
		els,
		title: crate::gitinfo::chip(s).describe(),
		click: Some(Act::Command(Command::ReviewChanges.id().to_owned())),
		..Tree::default()
	})
}

/// `branch`: icon, name, counts, ahead and behind.
fn branch(s: &Summary) -> Vec<El> {
	let mut els = vec![lead(s), name(s)];
	els.extend(counts(s));
	els.extend(ahead_behind(s));
	els
}

/// `pill`: a capsule of the state dot, the name and the sync part.
fn pill(s: &Summary) -> Vec<El> {
	let state = match s {
		s if s.conflicted > 0 => "bad",
		s if s.modified > 0 => "mod",
		s if s.staged > 0 => "stg",
		s if s.untracked > 0 => "new",
		_ => "clean",
	};
	let dot = El::span(format!("wg-git-dot {state}")).attr("aria-hidden", "true");
	let sync = El::span("wg-git-sync")
		.class_if("z", s.upstream.is_none())
		.kids(ahead_behind(s))
		.kid(El::icon("wg-git-ok", Glyph::Icon(Icon::Check)).class_if("z", !in_step(s)));
	vec![El::span("wg-git-pill").kid(dot).kid(name(s)).kid(sync)]
}

/// `changes`: icon, the split bar, the total, ahead and behind.
fn changes(s: &Summary) -> Vec<El> {
	let values = values(s);
	let total: u32 = values.iter().sum();
	// Each segment spans the split and shows only [--a, --b] (clip), so shares
	// move without relayout.
	let mut at = 0.0_f64;
	let segs = KINDS.into_iter().zip(values).map(|(kind, n)| {
		let share = if total == 0 {
			0.0
		} else {
			f64::from(n) / f64::from(total)
		};
		let end = (at + share).min(1.0);
		let el = El::span(format!("wg-git-seg {kind}"))
			.class_if("z", n == 0)
			.style(super::clip(at, end));
		at = end;
		el
	});
	let mut els = vec![
		lead(s),
		El::span("wg-git-split")
			.class_if("clean", total == 0)
			.attr("aria-hidden", "true")
			.kids(segs),
		El::span("wg-git-total")
			.class_if("z", total == 0)
			.text(total.to_string()),
	];
	els.extend(ahead_behind(s));
	els
}

/// `counts`: the counts, ahead and behind, or a check.
fn counts_only(s: &Summary) -> Vec<El> {
	let clean = values(s).iter().all(|&n| n == 0);
	let mut els = counts(s);
	els.extend(ahead_behind(s));
	els.push(El::icon("wg-git-ok", Glyph::Icon(Icon::Check)).class_if("z", !(clean && in_step(s))));
	els
}

/// The leading icon: the branch, a commit when `HEAD` is detached.
fn lead(s: &Summary) -> El {
	let icon = if s.branch.is_some() {
		Icon::Branch
	} else {
		Icon::Commit
	};
	El::icon("wg-ico wg-git-ico", Glyph::Icon(icon))
}

/// The branch as dim folders and a strong last part; a detached `HEAD`'s
/// short commit (`.det`).
fn name(s: &Summary) -> El {
	let (pre, leaf) = match &s.branch {
		Some(branch) => match branch.rfind('/') {
			Some(at) => (branch[..=at].to_owned(), branch[at + 1..].to_owned()),
			None => (String::new(), branch.clone()),
		},
		None => (
			String::new(),
			s.commit
				.as_deref()
				.map_or_else(|| String::from("HEAD"), |c| c.chars().take(7).collect()),
		),
	};
	El::span("wg-git-br")
		.class_if("det", s.branch.is_none())
		.kid(El::span("wg-git-pre").text(pre))
		.kid(El::span("wg-git-leaf").text(leaf))
}

/// The counts, conflicted, modified, staged and untracked.
const fn values(s: &Summary) -> [u32; 4] {
	[s.conflicted, s.modified, s.staged, s.untracked]
}

/// The four counts, each `.z` (hidden) at 0; the text is the number (it
/// rolls), its mark the sheet's.
fn counts(s: &Summary) -> Vec<El> {
	KINDS
		.into_iter()
		.zip(values(s))
		.map(|(kind, n)| {
			El::span(format!("wg-git-n {kind}"))
				.class_if("z", n == 0)
				.text(n.to_string())
		})
		.collect()
}

/// Commits to push (`↑`) and to pull (`↓`), each `.z` at 0.
fn ahead_behind(s: &Summary) -> [El; 2] {
	[("up", s.ahead), ("dn", s.behind)].map(|(way, n)| {
		El::span(format!("wg-git-ab {way}"))
			.class_if("z", n == 0)
			.text(n.to_string())
	})
}

/// The branch has an upstream and is level with it.
const fn in_step(s: &Summary) -> bool {
	s.upstream.is_some() && s.ahead == 0 && s.behind == 0
}
