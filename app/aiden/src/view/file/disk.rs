//! The phone's disk and merge actions on a file page (`html.tn-phone`,
//! `styles/file-phone-diff.css`).
//!
//! A file changed on disk under unsaved text shows a card under the top
//! bar (`aiden_editor::FileView::set_touch`): it plays a warning once
//! when it appears on the page in front, and the disk version is fetched so
//! the card can say what changed and where ([`sync`], [`fetched`]). Use
//! disk takes the disk's text with an Undo toast that gives yours back
//! ([`use_disk`]). A file whose merge conflicts were all resolved in its
//! cards is saved, staged through the repository's git and left
//! ([`stage_resolved`]: `✓ Stage Resolved`, then back to the page under).
//!
//! The page's subtitle reads [`subtitle`].

use std::sync::Arc;

use aiden_editor::FileAction;
use aiden_git::{
	ops::Op,
	repos::{Opening, Place},
};
use aiden_kit::ToastLevel;
use aiden_textbuf::{ChangeSet, EditKind};

use super::{Fetch, Fetching, Leave, Aiden};
use crate::{
	session::{Pane, Toast},
	view::{
		phone, phone_sheet,
		touch::{self, Haptic},
	},
};

/// After every file sync on the phone: fetches the disk version each
/// changed-on-disk card wants, names `HEAD` for each merge view, and plays
/// the card's warning once when it appears on the page in front.
pub(super) fn sync(app: &mut Aiden) {
	if !phone::on(app) {
		return;
	}
	let focus = app.session.focus_id();
	let Aiden { ui, stage, files, .. } = app;
	let mut want = Vec::new();
	let mut heads = Vec::new();
	let mut warn = false;
	for shown in &files.blocks {
		let Some(handle) = stage
			.registered::<aiden_editor::FileHandle>(shown.id)
			.copied()
		else {
			continue;
		};
		let (appeared, wants_head) = handle
			.with_view(ui, |_, view| (view.take_disk_card_appeared(), view.wants_merge_head()))
			.unwrap_or((false, false));
		if appeared && focus == Some(shown.id) {
			warn = true;
		}
		let Some(doc) = files.docs.iter().find(|d| d.id == shown.doc) else {
			continue;
		};
		if let Some(disk) = doc.disk
			&& handle
				.with_view(ui, |_, view| view.wants_disk_version(disk.hash))
				.unwrap_or(false)
		{
			want.push(shown.id);
		}
		if wants_head {
			heads.push((shown.id, head_branch(&doc.file)));
		}
	}
	for (id, head) in heads {
		if let Some(handle) = app
			.stage
			.registered::<aiden_editor::FileHandle>(id)
			.copied()
		{
			handle.with_view(&mut app.ui, |ui, view| view.set_merge_head(ui, Some(head)));
		}
	}
	for id in want {
		let Some(file) = app
			.session
			.pane(id)
			.and_then(Pane::file)
			.map(|b| b.file.clone())
		else {
			continue;
		};
		let ticket = app.files.client.bytes(&file, 0..u64::MAX);
		app.files.fetches.push(Fetch {
			ticket,
			what: Fetching::Note(id),
			bytes: Vec::new(),
			size: 0,
		});
	}
	if warn {
		touch::haptic(app, Haptic::Warning);
	}
}

/// What `HEAD` is called in `file`'s checkout (`main`): its branch, else
/// `HEAD` (detached, a linked worktree, or another host).
fn head_branch(file: &super::FileRef) -> String {
	let branch = crate::session::hosts::on_this_machine(file.host)
		.then(|| crate::gitinfo::root_of(&file.path))
		.flatten()
		.and_then(|root| std::fs::read_to_string(root.join(".git").join("HEAD")).ok())
		.and_then(|head| {
			head
				.trim()
				.strip_prefix("ref: refs/heads/")
				.map(str::to_owned)
		});
	branch.unwrap_or_else(|| String::from("HEAD"))
}

/// The disk version block `block`'s card asked for arrived: the card
/// compares it with the buffer.
pub(super) fn fetched(app: &mut Aiden, block: u64, bytes: &[u8]) {
	let Aiden { ui, stage, files, .. } = app;
	let Some(text) = files.doc_of_block(block).and_then(|d| d.text.clone()) else {
		return;
	};
	let Some(handle) = stage
		.registered::<aiden_editor::FileHandle>(block)
		.copied()
	else {
		return;
	};
	let text = text.borrow();
	let disk = aiden_textbuf::encoding::decode_as(bytes, text.meta.stored.encoding);
	handle.with_view(ui, |ui, view| view.disk_version(ui, &text, &disk.rope));
}

/// The light tap of the card's and Compare's choices on the phone
/// (Compare, Keep mine); Use disk and Stage Resolved play their own.
pub(super) fn feel(app: &mut Aiden, action: FileAction) {
	if phone::on(app) && matches!(action, FileAction::Compare | FileAction::KeepMine) {
		touch::haptic(app, Haptic::Light);
	}
}

/// Use disk on the phone: block `id`'s text becomes the disk's, with an
/// Undo toast that puts yours back (one undoable edit).
pub(super) fn use_disk(app: &mut Aiden, id: u64) {
	let Some(doc) = app.files.doc_of_block(id) else {
		return;
	};
	let doc_id = doc.id;
	let mine: Option<Arc<str>> = doc.text.as_ref().map(|t| {
		let t = t.borrow();
		let text = t.text.text(0..t.text.len());
		Arc::<str>::from(&*text)
	});
	app.files.client.revert(doc_id);
	if let Some(d) = app.files.doc_mut(doc_id) {
		d.bar = aiden_editor::Bar::None;
		d.restored = false;
	}
	touch::haptic(app, Haptic::Success);
	let Some(mine) = mine else {
		return;
	};
	phone_sheet::undo_toast(
		app,
		&aiden_i18n::tr!("files_companion.file_disk.using_the_disk_version"),
		move |app| {
			let Some(len) = app
				.files
				.doc_of_block(id)
				.and_then(|d| d.text.as_ref())
				.map(|t| t.borrow().text.len())
			else {
				return;
			};
			if let Some(file) = super::views::file_handle(app, id) {
				let changes = ChangeSet::replace(len, 0..len, Arc::clone(&mine));
				aiden_editor::apply_edit(&mut app.ui, file.root(), changes, EditKind::Other);
			}
		},
	);
}

/// `✓ Stage Resolved`: saves block `id`'s text when it has unsaved
/// changes, then stages the file ([`staged`]).
pub(super) fn stage_resolved(app: &mut Aiden, id: u64) {
	let Some(doc) = app.files.doc_of_block(id).map(|d| d.id) else {
		return;
	};
	if app.files.client.dirty(doc) {
		super::save_then(app, id, Leave::Stage);
	} else {
		staged(app, id);
	}
}

/// Block `id`'s resolved text is on disk: stages its file in its
/// repository, says so, and goes back to the page under it.
pub(super) fn staged(app: &mut Aiden, id: u64) {
	let Some(file) = app
		.session
		.pane(id)
		.and_then(Pane::file)
		.map(|b| b.file.clone())
	else {
		return;
	};
	let name = file
		.path
		.file_name()
		.map_or_else(|| file.path.display().to_string(), |n| n.to_string_lossy().into_owned());
	let fail = |app: &mut Aiden, why: String| {
		touch::haptic(app, Haptic::Error);
		app.session.out.toast(Toast {
			level: ToastLevel::Error,
			text:  aiden_i18n::tr!(
				"files_companion.file_disk.couldn_t_stage_name",
				name = aiden_i18n::Arg::display(&name)
			),
			sub:   why,
			pane:  Some(id),
		});
	};
	if !crate::session::hosts::on_this_machine(file.host) {
		fail(
			app,
			aiden_i18n::tr!("files_companion.file_disk.stage_it_from_changes_on_its_host").into_owned(),
		);
		return;
	}
	let Some(root) = crate::gitinfo::root_of(&file.path) else {
		fail(
			app,
			aiden_i18n::tr!("files_companion.file_disk.it_isn_t_in_a_git_repository").into_owned(),
		);
		return;
	};
	// Spelled as the repositories resolve roots (symlinks followed).
	let root = dunce::canonicalize(&root).unwrap_or(root);
	let path = dunce::canonicalize(&file.path).unwrap_or_else(|_| file.path.clone());
	let Ok(rel) = path.strip_prefix(&root) else {
		fail(
			app,
			aiden_i18n::tr!("files_companion.file_disk.it_isn_t_in_its_repository_s_worktree")
				.into_owned(),
		);
		return;
	};
	let rel = rel.to_string_lossy().replace('\\', "/");
	let place = Place::local(root);
	let root = match app.session.repos.open(&place) {
		Opening::Open(root) => root,
		Opening::Finding => {
			fail(
				app,
				aiden_i18n::tr!(
					"files_companion.file_disk.its_repository_is_still_being_opened_try_again"
				)
				.into_owned(),
			);
			return;
		},
		Opening::Failed(why) => {
			fail(app, why);
			return;
		},
	};
	crate::view::git::run(app, &crate::view::git::Origin::repo(root), Op::Stage(vec![rel]));
	{
		let Aiden { ui, stage, .. } = app;
		if let Some(handle) = stage.registered::<aiden_editor::FileHandle>(id).copied() {
			handle.with_view(ui, |ui, view| view.merge_staged(ui));
		}
	}
	touch::haptic(app, Haptic::Success);
	app.session.out.toast(Toast {
		level: ToastLevel::Success,
		text:  aiden_i18n::tr!(
			"files_companion.file_disk.name_resolved_staged",
			name = aiden_i18n::Arg::display(&name)
		),
		sub:   String::new(),
		pane:  None,
	});
	if app.session.covered(id).is_some() {
		super::phone_pop(app, id, 1);
	}
	app.render();
}

/// The page's subtitle for file block `id` on the phone, when the disk or
/// a merge has something to say: `⚠ Changed on disk`, `disk ≠ yours · 2
/// differences` (Compare), `! 1 conflict · 1 resolved`.
pub fn subtitle(app: &Aiden, id: u64) -> Option<String> {
	let view = app
		.stage
		.registered::<aiden_editor::FileHandle>(id)?
		.view(&app.ui)?;
	if let Some(summary) = view.compare_summary(&app.ui) {
		return Some(summary);
	}
	if view.disk_card_shown() {
		return Some(aiden_i18n::tr!("files_companion.file_disk.changed_on_disk").into_owned());
	}
	let (left, resolved) = view.conflicts()?;
	let left = match left {
		0 => String::from("✓ no conflicts left"),
		1 => String::from("! 1 conflict"),
		n => aiden_i18n::tr!("files_companion.file_disk.n_conflicts", n = n),
	};
	Some(if resolved > 0 {
		aiden_i18n::tr!(
			"files_companion.file_disk.left_resolved_resolved",
			left = aiden_i18n::Arg::display(&left),
			resolved = resolved
		)
	} else {
		left
	})
}
