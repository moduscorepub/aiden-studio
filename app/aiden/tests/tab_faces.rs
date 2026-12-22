//! A session's icon on a tab (a card-form title's, as omp names its
//! sessions) spans the share of its face every icon's ink takes, centered
//! on it, at any interface size: fitted at the size it first shows at, and
//! again when the size changes.

use aiden_harness::{Session, Viewport};
use aiden_window::Json;
use aiden::view::Aiden;

/// How much of its face an icon's ink spans (`deck::FACE_INK`).
const FACE_INK: f32 = 0.78;

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// A fresh window `name` at 1000×300 px (device scale 1).
fn boot(name: &str) -> Session<Aiden> {
	let args = vec![String::from("--dir"), std::env::temp_dir().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 300.0, scale: 1.0 };
	session
		.open(name, std::env::temp_dir().join(format!("aiden-{name}")), viewport, false, "")
		.expect("aiden boots");
	session
}

/// Checks the strip's one session icon against its face at interface size
/// `px`: its ink's longer side spans [`FACE_INK`] of the face's side, its
/// center on the face's.
fn assert_fits(session: &mut Session<Aiden>, px: u16) {
	let ui = &mut session.app().ui;
	let faces = ui.query_all(".tt .tn-face.g").expect("a selector");
	let &[face] = faces.as_slice() else {
		panic!("at {px} px: one session icon in the strip, not {faces:?}");
	};
	let aiden_ui::gfx::Size { w, h } = ui.box_size(face);
	let ink = ui.glyph_ink(face).expect("the icon's ink");
	let share = ink.w.max(ink.h) / w.min(h);
	let off = [ink.x + (ink.w - w) / 2.0, ink.y + (ink.h - h) / 2.0];
	assert!((share - FACE_INK).abs() < 0.01, "at {px} px: the icon spans {share} of its face");
	assert!(
		off.iter().all(|d| d.abs() < 0.25),
		"at {px} px: the icon sits {off:?} px off its face's center"
	);
}

#[test]
fn a_session_icon_fits_its_face_at_every_interface_size() {
	let mut session = boot("tab-faces");
	for line in ["ready", "layout float", "ui-font-size 10", "feed goldens/fixtures/park-rust.txt"] {
		run(&mut session, line);
	}
	assert_fits(&mut session, 10);
	// The fed pane shows no prompt the size change could wait on.
	run(&mut session, "tab new");
	run(&mut session, "ui-font-size 18");
	assert_fits(&mut session, 18);
}
