//! The phone's controls on the terminal's command blocks
//! (terminal-actions-01, git-repo-13), Aiden's side of them.
//!
//! The grid draws its touch controls itself on the phone
//! ([`aiden_termview::Grid::set_touch`], set by `stage.rs`): a failed
//! command's `✕ 101 · 1.4s · ⋯` pill (its tap opens the pane menu through
//! [`aiden_termview::TermHost::grid_menu`]), a fold's
//! `248 lines folded · Unfold` pill and the prompt stepper `↑ · ↓ · ⤓ Live`.
//! [`control`] gives each its haptic. A lens block's header pill
//! (`Native | Raw` and Copy, or the failed status) is the block's own,
//! always shown on the phone by `styles/term-blocks.css`.
//!
//! A long press on a commit's SHA in a git lens block ([`sha_menu`]) opens a
//! menu with Open in Git ([`open_commit_in_git`]) and Copy SHA.

use aiden_i18n::tr;
use aiden_kit::MenuItem;
use aiden_termview::Control;
use aiden_ui::TimerId;
use aiden_studio_icons::Icon;

use super::{
	Aiden, git, menus, phone,
	touch::{self, Haptic},
};

/// The phone's command block stylesheet (`styles/term-blocks.css`): the
/// grid's own bar, lens and pills (`.sf-block*`), drawn in every terminal
/// pane; the phone shell (`html.tn-phone`) gates it.
const SHEET: aiden_ui::Sheet = aiden_ui::sheet!("../../styles/term-blocks.css");

/// Registers the command block [stylesheet](SHEET) with the window, once: the
/// grid draws it in every pane, so the policy is window-wide.
pub(in crate::view) fn install(app: &mut Aiden) {
	aiden_kit::add_sheets(&mut app.ui, &[SHEET]);
}

/// How long [`open_commit_in_git`] waits between looks for the commit in
/// the repository it opens (ms), while the graph loads.
const SELECT_RETRY_MS: f64 = 150.0;
/// How many looks it takes before giving up (about 6 seconds).
const SELECT_TRIES: u32 = 40;

/// The pending selection on a mounted Git block. A new request supersedes it.
struct SelectRetry(TimerId);

/// The haptic of a touch control over the cells
/// ([`aiden_termview::TermHost::grid_control`]): a selection tick per
/// prompt step, a rigid tap landing at the live end, a light impact on
/// unfolding.
pub fn control(app: &mut Aiden, control: Control) {
	let h = match control {
		Control::Step => Haptic::Selection,
		Control::Live => Haptic::Rigid,
		Control::Fold => Haptic::Light,
	};
	touch::haptic(app, h);
}

/// A long press at viewport (`x`, `y`) on pane `pane` landed on a commit's
/// SHA in a git lens block, on the phone.
///
/// Opens its menu (Open in Git, Copy
/// SHA) with a medium impact. False anywhere else, for the pane menu.
pub fn sha_menu(app: &mut Aiden, pane: u64, x: f32, y: f32) -> bool {
	if !phone::on(app) {
		return false;
	}
	let Some(sha) = sha_at(app, x, y) else {
		return false;
	};
	touch::haptic(app, Haptic::Medium);
	let open = sha.clone();
	let items = vec![
		MenuItem::new(tr!("stage.term_blocks.open_in_git"))
			.lead(Icon::Branch)
			.on_click(move |doc| {
				let open = open.clone();
				super::defer(doc, move |app| open_commit_in_git(app, pane, &open));
			}),
		MenuItem::new(tr!("stage.term_blocks.copy_sha"))
			.lead(Icon::Hash)
			.on_click(move |doc| {
				doc.copy(sha.clone());
				super::defer(doc, |app| touch::haptic(app, Haptic::Success));
			}),
	];
	menus::open_at(app, x, y, items);
	true
}

/// The SHA under viewport (`x`, `y`): the text of a git lens block's object
/// name span (git's yellow, `sf-t-warning`; the lens draws it in sans with
/// tabular figures) when it is one.
fn sha_at(app: &Aiden, x: f32, y: f32) -> Option<String> {
	let ui = &app.ui;
	let hit = ui.hit_test(x, y)?;
	let block = ui.closest(hit, ".sf-block")?;
	let role = ui.attr(block, "data-role")?.text()?;
	if !role.starts_with("lens.git") {
		return None;
	}
	let el = ui.closest(hit, ".sf-t-warning")?;
	let text = ui.text_content(el);
	let sha = text.trim();
	is_sha(sha).then(|| sha.to_owned())
}

/// Whether `s` is an abbreviated or full object name: 7 to 40 hex digits.
fn is_sha(s: &str) -> bool {
	(7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Opens the Git block on pane `pane`'s repository at commit `sha` (full or
/// abbreviated).
///
/// The block on its checkout ([`git::open`]), then the commit
/// selected in it once the graph holds it. The one entry point the
/// terminal's commit actions go through.
pub fn open_commit_in_git(app: &mut Aiden, pane: u64, sha: &str) {
	app.session.focus(pane);
	git::open(app);
	let Some(block) = app
		.session
		.focus_id()
		.filter(|&id| id != pane && git::root(app, id).is_some())
	else {
		return;
	};
	select(app, block, sha.to_owned(), SELECT_TRIES);
}

/// Selects the commit `sha` names in git block `block`, looking again
/// [`SELECT_RETRY_MS`] later (`tries` more times) while the repository
/// loads.
fn select(app: &mut Aiden, block: u64, sha: String, tries: u32) {
	let Some(owner) = git::view(app, block).map(|view| view.regions.root) else {
		return;
	};
	if let Some(SelectRetry(timer)) = app.ui.take_state(owner) {
		app.ui.cancel_timer_for(owner, timer);
	}
	let mut found = false;
	git::with_repo(app, block, |repo, _| {
		let full = repo
			.snap
			.commits
			.iter()
			.find(|c| c.id.starts_with(&sha))
			.map(|c| c.id.clone());
		if let Some(full) = full {
			repo.select_commit(&full, false, false);
			found = true;
		}
	});
	if found {
		app.render();
	} else if tries > 0 {
		let timer = app.ui.after_for(owner, SELECT_RETRY_MS, move |doc| {
			super::defer(doc, move |app| {
				if git::view(app, block).is_some_and(|view| view.regions.root == owner) {
					select(app, block, sha, tries - 1);
				}
			});
		});
		app.ui.set_state(owner, SelectRetry(timer));
	} else {
		tracing::info!(sha = %sha, "commit not in the git block's graph");
	}
}

#[cfg(test)]
mod tests {
	use super::is_sha;

	#[test]
	fn object_names_are_seven_to_forty_hex_digits() {
		assert!(is_sha("5e1d0a4"));
		assert!(is_sha("c29b7f1e"));
		assert!(is_sha(&"a".repeat(40)));
		assert!(!is_sha("abc123"));
		assert!(!is_sha("main"));
		assert!(!is_sha("g29b7f1e"));
	}
}
