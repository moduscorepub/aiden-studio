//! The Version widget in the bar: the Aiden this window runs, so checking it
//! takes no trip to Settings › General › Updates.
//!
//! - **Version** (the default): `0.9.18`.
//! - **Build**: with the commit it was built from, `0.9.18 (abc1234)` (`0.9.18
//!   · Development build` without one).
//!
//! Once an update is ready to install, both say which version a restart
//! brings, `0.9.18 → 0.9.19`, in the accent behind the download icon. The
//! card (`cards::version`) tells where updates stand and offers Restart to
//! Update or Check for Updates, and the release notes.

use super::{Cx, Face, StyleDef};
use crate::{view::widgets::face, widgets::Style};

/// Its styles, the default first.
pub const STYLES: &[StyleDef] =
	&[StyleDef { word: "text", label: "widgets.skins_version.version" }, StyleDef {
		word:  "build",
		label: "widgets.skins_version.build",
	}];

/// What it shows in style `style` (a word of [`STYLES`]).
pub fn face(cx: &Cx<'_>, style: &str) -> Face {
	Face::Meter(face::version(cx.app, style == "build"), Style::Text)
}
