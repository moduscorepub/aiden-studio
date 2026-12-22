//! Files pane layout and scrolling in a headless window.

use aiden_harness::{Session, Viewport};
use aiden::view::{Aiden, quicklook};

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"));
}

/// A fresh window `name`, `width` px wide (device scale 1), with the Files
/// pane open on a small tree of its own.
///
/// The pane is pinned to the tree (`files root`) rather than following the
/// block's shell into it (`files fixture`), which waits for the shell to
/// report its directory: a login shell without Aiden's integration (macOS's
/// bash 3.2, CI's runners' login shell) never does.
fn files(name: &str, width: f32) -> Session<Aiden> {
	let args = vec![String::from("--dir"), std::env::temp_dir().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width, height: 700.0, scale: 1.0 };
	session
		.open(name, std::env::temp_dir().join(format!("aiden-{name}")), viewport, false, "")
		.expect("aiden boots");
	// The session's own scratch directory: no other session sees it.
	let tree = aiden::session::scratch_dir().join(name);
	for rel in ["src/main.rs", "docs/guide.md", "Cargo.toml", "README.md"] {
		let path = tree.join(rel);
		std::fs::create_dir_all(path.parent().expect("a folder")).expect("the tree's folders");
		std::fs::write(path, "").expect("the tree's files");
	}
	for line in ["ready", &format!("files root {}", tree.display()), "files wait"] {
		run(&mut session, line);
	}
	session
}

/// Whether the pane floats over the stage (`html.ft-over`).
fn floats(session: &mut Session<Aiden>) -> bool {
	let ui = &session.app().ui;
	ui.has_class(ui.root(), "ft-over")
}

#[test]
fn virtual_rows_keep_each_icon_and_name_on_one_line() {
	let mut session = files("files-row-layout", 1280.0);
	let ui = &session.app().ui;
	let rows = ui.query_all(".ft-body .ft-row").unwrap();
	let [first, second, ..] = rows.as_slice() else {
		panic!("expected multiple file rows")
	};
	let row = ui.rect_now(*first).raw();
	let next = ui.rect_now(*second).raw();
	let part = |selector| {
		ui.rect_now(ui.query_all_in(*first, selector).unwrap()[0])
			.raw()
	};
	let icon = part(".ft-ic");
	let name = part(".lbl");
	assert!(row.h > 0.0 && row.bottom() <= next.y, "{row:?} overlaps {next:?}");
	assert!(icon.w > 0.0 && icon.right() <= name.x && name.w > 0.0, "{icon:?}, {name:?}");
	assert!(name.y <= icon.center().y && icon.center().y <= name.bottom(), "{icon:?}, {name:?}");
}

#[test]
fn scrolling_past_files_does_not_open_a_preview_for_each_row() {
	let mut session = files("files-scroll-preview", 1280.0);
	run(&mut session, "files model 10000");
	run(&mut session, "hover \".ft-row[data-name='file000_000006.rs']\"");
	run(&mut session, "wait 500");
	assert!(quicklook::row_card(session.app()).is_some(), "resting opens the preview");
	for _ in 0..4 {
		run(&mut session, "wheel 0 48");
		run(&mut session, "wait 30");
		assert!(quicklook::row_card(session.app()).is_none(), "the wheel dismissed the preview");
	}
	run(&mut session, "hover \".ft-row[data-name='file000_000017.rs']\"");
	run(&mut session, "wait 500");
	let (_, file) = quicklook::row_card(session.app()).expect("a new rest opens the new file");
	assert!(file.path.ends_with("file000_000017.rs"));
}

#[test]
fn widening_a_narrow_window_docks_the_pane() {
	let mut session = files("files-widen", 700.0);
	assert!(floats(&mut session), "a 700px window is narrow");
	run(&mut session, "size 1280 700");
	run(&mut session, "wait 50");
	assert!(!floats(&mut session), "a 1280px window has room for it beside the stage");
}

#[test]
fn narrowing_a_wide_window_floats_the_pane() {
	let mut session = files("files-narrow-down", 1280.0);
	assert!(!floats(&mut session));
	run(&mut session, "size 700 700");
	run(&mut session, "wait 50");
	assert!(floats(&mut session), "a 700px window is narrow");
}
