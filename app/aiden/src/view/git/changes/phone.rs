//! The working tree's Changes page on the phone (`html.tn-phone`): a
//! pushed page of the git block (its inspector, full width), the top bar
//! naming it over its branch ([`super::super::phone_title`]).
//!
//! - A tools strip at the top of the list: a filter over the changed paths and
//!   the Path | Tree switch (a tree compacts single-child folder chains, each
//!   folder staging or unstaging its files with its own button), with Stash
//!   beside them.
//! - Unstaged over Staged, each a section with its labelled actions (AI stage
//!   and Stage all; Unstage all); finger-sized rows ([`super::files`]) with a
//!   trailing + or − button, swipes ([`super::swipe`]) and a long press
//!   ([`super::sheets`]).
//! - A clean tree shows its one next step: Push when the branch is ahead, else
//!   Fetch, with a quiet Back to the history.

use aiden_git::{ops::Op, repo::PendingKind};
use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, ui};
use aiden_studio_icons::Icon;

use super::files::{self, Sheet};
use crate::view::{
	Aiden,
	git::{self, dialog},
	touch::{self, Haptic},
};

/// Actions emitted by the phone working-tree tools and clean-state controls.
#[derive(Clone)]
enum PhoneAction {
	Filter(Sheet, String),
	Stash(Sheet),
	Push(Sheet),
	Fetch(Sheet),
	Back(u64),
}

fn on_phone_action(doc: &mut Document, node: NodeId) {
	doc.on_action::<PhoneAction>(node, |doc, act| {
		let act = act.clone();
		crate::view::defer(doc, move |app| {
			handle_action(app, &act);
		});
		true
	});
}

fn handle_action(app: &mut Aiden, act: &PhoneAction) -> bool {
	match act {
		PhoneAction::Filter(sheet, text) => {
			if let Some(p) = sheet.panel_mut(app) {
				p.lists.filter = text.clone();
			}
			files::relayout(app, *sheet);
		},
		PhoneAction::Stash(sheet) => {
			if let Some(origin) = sheet.origin(app) {
				dialog::open(app, &origin, dialog::Form::Stash);
			}
		},
		PhoneAction::Push(sheet) => {
			if let Some(origin) = sheet.origin(app) {
				git::run(app, &origin, Op::Push { force: false });
			}
			touch::haptic(app, Haptic::Light);
			app.render();
		},
		PhoneAction::Fetch(sheet) => {
			if let Some(root) = sheet.root(app) {
				app.session.repos.fetch(&root);
			}
			touch::haptic(app, Haptic::Light);
			app.render();
		},
		PhoneAction::Back(id) => git::phone_pop(app, *id, 1),
	}
	true
}

/// Patches the tools strip slot `slot` (`.kp-tools`) for `sheet`: the
/// filter (over `total` changes), Path | Tree and Stash.
pub fn tools(app: &mut Aiden, sheet: Sheet, slot: NodeId, total: usize) {
	let filter = sheet.panel(app).map_or_default(|p| p.lists.filter.clone());
	on_phone_action(&mut app.ui, slot);
	let mut input = NodeId::default();
	let mut mode = NodeId::default();
	ui!(patch &mut app.ui, slot =>
		<div class="kp-tools">
		<label class="kp-filter">
			<i:search/>
			<input ref={&mut input} type="search"
				placeholder={tr!("git.changes_phone.filter_count", count = total)}
				aria-label={tr!("git.changes_phone.filter_changes")}
				spellcheck="false" autocomplete="off"
				on:input={move |doc: &mut Document, ev| {
					let text = doc.input_value(ev.target).to_owned();
					doc.emit(ev.current, PhoneAction::Filter(sheet, text));
				}}/>
		</label>
		<div ref={&mut mode} class="kp-mode-seg"/>
		<button class="kp-ib tp-press tp-btn"
			title={tr!("git.changes_phone.stash_changes")}
			aria-label={tr!("git.changes_phone.stash_changes_2")}
			on:click={PhoneAction::Stash(sheet)}><i:stash/></button>
		</div>
	);
	if app.ui.input_value(input) != filter {
		app.ui.set_input_value(input, &filter);
	}
	files::mount_mode(app, mode, true);
}

/// Patches a clean tree's page slot `slot` (`.kp-clean`): its one next step,
/// Push when the branch is ahead of its upstream (`next`: the commits ahead,
/// whether a remote exists), else Fetch, and a quiet Back from a git
/// block's page.
pub fn clean(app: &mut Aiden, sheet: Sheet, slot: NodeId, next: Option<(Option<u32>, bool)>) {
	let (ahead, remote) = next.unwrap_or_default();
	let busy = sheet.repo(app).is_some_and(|r| {
		r.running.iter().any(|p| {
			matches!(
				r.pending_kind(p.ticket),
				Some(PendingKind::Push | PendingKind::PushTag | PendingKind::Fetch)
			)
		})
	});
	let body = match ahead {
		Some(n) if n > 0 => {
			tr!("git.changes_phone.nothing_to_commit_count_not_pushed", count = n as usize)
		},
		Some(_) => tr!("git.changes_phone.nothing_to_commit_and_the_branch").into_owned(),
		None => tr!("git.changes_phone.nothing_to_commit_edits_new_files").into_owned(),
	};
	on_phone_action(&mut app.ui, slot);
	let push_label = if busy {
		tr!("git.changes_phone.pushing").into_owned()
	} else if let Some(n) = ahead {
		tr!("git.changes_phone.push_n", n = n)
	} else {
		String::new()
	};
	let fetch_label = if busy {
		tr!("git.changes_phone.fetching")
	} else {
		tr!("git.changes_phone.fetch")
	};
	ui!(patch &mut app.ui, slot =>
		<div class="kp-clean">
		<span class="ring"><i:check/></span>
		<div class="t">{tr!("git.changes_phone.working_tree_clean")}</div>
		<div class="s">{body}</div>
		<div class="kp-clean-acts">
			if ahead.is_some_and(|n| n > 0) {
				<button class="kp-primary tp-press tp-btn" disabled={busy}
					on:click={PhoneAction::Push(sheet)}>
					<i:push/>{push_label}
				</button>
			} else if remote {
				<button class="kp-primary tp-press tp-btn" disabled={busy}
					on:click={PhoneAction::Fetch(sheet)}>
					<i:fetch/>{fetch_label}
				</button>
			}
			if let Sheet::Block(id) = sheet {
				<button class="kp-quiet tp-press tp-btn"
					on:click={PhoneAction::Back(id)}>
					{tr!("git.changes_phone.back")}
				</button>
			}
		</div>
		</div>
	);
}
